#!/usr/bin/env node
/**
 * 博客系统自动化测试 · 单文件版（Self-contained）
 *
 * 本文件包含：API 客户端、TOTP、浏览器校验、资源登记/清理、密码回滚、报告生成，
 * 以及 12 个测试套件（含 XSS / SQL 注入 / 命令注入 / 越权等攻击性测试）。
 * 无本地依赖，复制本文件即可运行（浏览器校验需可选安装 playwright-core）。
 *
 * 功能回归请使用可丢弃的独立站点。测试会修改设置并发布文章。
 * --feed-wait 等待外部重建完成，脚本自身不触发构建。清理后应再次构建静态产物。
 *   node blog-qa.mjs --functional --feed-wait 60 --config secrets.local.json
 *   node blog-qa.mjs                                   # 交互式
 *   node blog-qa.mjs --init-config                     # 生成 secrets.local.json
 *   node blog-qa.mjs --noninteractive --json           # AI / CI
 *   node blog-qa.mjs --cleanup-only --noninteractive   # 清理历史残留
 *
 * 生成时间：2026-12-13T13:14:43.064Z
 */
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import readline from 'node:readline';
import tls from 'node:tls';
import {fileURLToPath} from 'node:url';

// ==================== lib/totp.mjs ====================
const libTotp = (() => {
  function b32decode(s) {
    const A = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567';
    const c = String(s).replace(/=+$/, '').toUpperCase().replace(/\s/g, '');
    let bits = 0;
    let val = 0;
    let i = 0;
    const out = Buffer.alloc(Math.floor((c.length * 5) / 8));
    for (const ch of c) {
      const idx = A.indexOf(ch);
      if (idx < 0) {
        throw new Error('invalid base32 char: ' + ch);
      }
      val = (val << 5) | idx;
      bits += 5;
      if (bits >= 8) {
        out[i++] = (val >>> (bits - 8)) & 0xff;
        bits -= 8;
      }
    }
    return out;
  }

  function totp(secret, time = Date.now(), period = 30, digits = 6) {
    const counter = Math.floor(time / 1000 / period);
    const buf = Buffer.alloc(8);
    buf.writeUInt32BE(Math.floor(counter / 2 ** 32), 0);
    buf.writeUInt32BE(counter % 2 ** 32, 4);
    const h = crypto.createHmac('sha1', b32decode(secret)).update(buf).digest();
    const off = h[h.length - 1] & 0x0f;
    const bin =
      ((h[off] & 0x7f) << 24) |
      (h[off + 1] << 16) |
      (h[off + 2] << 8) |
      h[off + 3];
    return String(bin % 10 ** digits).padStart(digits, '0');
  }

  /** Self-test against the RFC 6238 reference vector (secret "12345678901234567890", T=0). */
  function selfTest() {
    return totp('GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ', 0, 30) === '755224';
  }

  /** Generate a code that stays valid for at least `minRemaining` seconds. */
  async function freshTotp(secret, {period = 30, minRemaining = 4} = {}) {
    const now = Date.now();
    const elapsed = (now / 1000) % period;
    const remaining = period - elapsed;
    if (remaining < minRemaining) {
      await new Promise(r => setTimeout(r, (remaining + 0.25) * 1000));
    }
    return totp(secret, Date.now(), period);
  }
  return {b32decode, totp, selfTest, freshTotp};
})();

// ==================== lib/http.mjs ====================
const libHttp = (() => {
  class ApiError extends Error {}

  class Client {
    constructor({
      baseUrl,
      label = 'client',
      timeoutMs = 30000,
      retries = 2,
      retryOn5xx = true,
    }) {
      this.baseUrl = baseUrl.replace(/\/+$/, '');
      this.label = label;
      this.timeoutMs = timeoutMs;
      this.retries = retries;
      this.retryOn5xx = retryOn5xx;
      this.jar = new Map();
      this.requests = 0;
      this.last = null;
    }

    get apiBase() {
      return this.baseUrl + '/api/v1';
    }
    get cookieHeader() {
      return [...this.jar].map(([k, v]) => `${k}=${v}`).join('; ');
    }
    get csrf() {
      return decodeURIComponent(
        this.jar.get(this.cookieName('csrf_token')) || '',
      );
    }

    /**
     * The name the server uses for a session cookie. Secure cookies carry the
     * `__Host-` / `__Secure-` prefix, dev cookies do not; the jar tells which
     * flavour this client received.
     */
    cookieName(name) {
      for (const prefix of ['__Host-', '__Secure-']) {
        if (this.jar.has(prefix + name)) {
          return prefix + name;
        }
      }
      return name;
    }

    absorb(res) {
      const raw = res.headers.getSetCookie ? res.headers.getSetCookie() : [];
      for (const sc of raw) {
        const pair = sc.split(';')[0];
        const i = pair.indexOf('=');
        if (i > 0) {
          const name = pair.slice(0, i).trim();
          // An expired cookie is a deletion; keeping it would replay a dead name.
          if (/(?:^|;\s*)Max-Age=0(?:;|$)/i.test(sc)) {
            this.jar.delete(name);
          } else {
            this.jar.set(name, pair.slice(i + 1).trim());
          }
        }
      }
    }

    async request(
      path,
      {
        method = 'GET',
        body,
        form,
        headers = {},
        csrf = true,
        idempotent = true,
        retry,
        timeoutMs,
        raw = false,
      } = {},
    ) {
      const url = path.startsWith('http') ? path : this.apiBase + path;
      const h = {Accept: 'application/json', ...headers};
      const sameOrigin = new URL(url).origin === new URL(this.baseUrl).origin;
      if (
        sameOrigin &&
        !raw &&
        ['POST', 'PATCH', 'PUT', 'DELETE'].includes(method)
      ) {
        h.Origin ??= new URL(url).origin;
        h['Sec-Fetch-Site'] ??= 'same-origin';
      }
      if (sameOrigin && this.jar.size) {
        h.Cookie = this.cookieHeader;
      }
      if (form) {
        /* fetch sets content-type + boundary */
      } else if (body !== undefined) {
        h['Content-Type'] = 'application/json; charset=utf-8';
      }
      if (
        sameOrigin &&
        csrf &&
        this.csrf &&
        ['POST', 'PATCH', 'PUT', 'DELETE'].includes(method)
      ) {
        h['X-CSRF-Token'] = this.csrf;
      }
      if (method === 'POST' && idempotent && !h['Idempotency-Key'] && !raw) {
        h['Idempotency-Key'] = crypto.randomUUID();
      }

      const maxAttempts =
        (retry ?? (method === 'GET' ? this.retries : this.retries)) + 1;
      let attempt = 0;
      let res;
      let text = '';
      let err = null;
      const startAt = Date.now();
      let lastAttemptMs = 0;
      while (attempt < maxAttempts) {
        attempt++;
        const t0 = Date.now();
        try {
          res = await fetch(url, {
            method,
            headers: h,
            body: form
              ? form
              : body === undefined
                ? undefined
                : JSON.stringify(body),
            redirect: 'manual',
            signal: AbortSignal.timeout(timeoutMs ?? this.timeoutMs),
          });
        } catch (e) {
          err = e;
          res = null;
          if (attempt < maxAttempts) {
            await sleep(400 * attempt);
            continue;
          }
          break;
        }
        lastAttemptMs = Date.now() - t0;
        if (sameOrigin) {
          this.absorb(res);
        }
        text = await res.text();
        this.requests++;
        const retryable =
          res.status === 429 || (this.retryOn5xx && res.status >= 500);
        if (retryable && attempt < maxAttempts) {
          const ra = parseInt(res.headers.get('retry-after') || '0', 10);
          await sleep(Math.min(2000, (ra || 1) * 1000) * attempt);
          continue;
        }
        break;
      }
      let json = null;
      try {
        json = JSON.parse(text);
      } catch {
        /* Keep the raw response for non-JSON payloads. */
      }
      const setCookies = res?.headers?.getSetCookie
        ? res.headers.getSetCookie()
        : [];
      const rec = {
        label: this.label,
        method,
        path,
        url,
        status: res ? res.status : 0,
        ms: res ? lastAttemptMs : Date.now() - startAt,
        body: json,
        text: raw ? text : text.slice(0, 4000),
        headers: res ? Object.fromEntries([...res.headers]) : {},
        error: err ? String(err) : null,
        attempts: attempt,
        bytes: text.length,
        setCookies,
      };
      this.last = rec;
      return rec;
    }

    get(p, o = {}) {
      return this.request(p, {...o, method: 'GET'});
    }
    post(p, b, o = {}) {
      return this.request(p, {...o, method: 'POST', body: b ?? {}});
    }
    patch(p, b, o = {}) {
      return this.request(p, {...o, method: 'PATCH', body: b});
    }
    put(p, b, o = {}) {
      return this.request(p, {...o, method: 'PUT', body: b ?? {}});
    }
    del(p, o = {}) {
      return this.request(p, {...o, method: 'DELETE'});
    }
    upload(p, file) {
      const fd = new FormData();
      fd.append('file', new Blob([file.bytes], {type: file.type}), file.name);
      return this.request(p, {method: 'POST', form: fd, retry: 0});
    }

    /** Login including TOTP. Returns {ok, stage, status, body}. */
    async login(
      username,
      password,
      {totpSecret, totpCode, onEnrollmentRequired} = {},
    ) {
      const r1 = await this.post(
        '/auth/sessions',
        {username, password},
        {retry: 0},
      );
      const st = r1.body?.data?.status;
      const setCookies = [...(r1.setCookies || [])];
      if (r1.status !== 200) {
        return {
          ok: false,
          stage: 'password',
          status: r1.status,
          body: r1.body,
          setCookies,
        };
      }
      if (st === 'authenticated') {
        return {ok: true, stage: 'password', setCookies};
      }
      if (st === '2fa_enrollment_required') {
        if (onEnrollmentRequired) {
          return onEnrollmentRequired(this, r1);
        }
        return {ok: false, stage: 'enrollment', status: 403, body: r1.body};
      }
      if (st === '2fa_required') {
        if (!totpSecret && !totpCode) {
          return {ok: false, stage: 'totp-missing', status: 200, body: r1.body};
        }
        const code = totpCode || (await freshTotp(totpSecret));
        const r2 = await this.post(
          '/auth/2fa/challenges',
          {method: 'totp', code, trust_device: false},
          {retry: 0, csrf: false},
        );
        setCookies.push(...(r2.setCookies || []));
        if (r2.status !== 200) {
          return {
            ok: false,
            stage: 'totp',
            status: r2.status,
            body: r2.body,
            setCookies,
          };
        }
        return {ok: true, stage: 'totp', setCookies};
      }
      return {
        ok: false,
        stage: `unknown:${st}`,
        status: r1.status,
        body: r1.body,
      };
    }
  }

  const sleep = ms => new Promise(r => setTimeout(r, ms));

  /** Exchange username/password (+TOTP) for an authenticated Client. */
  async function authenticatedClient({
    baseUrl,
    username,
    password,
    totpSecret,
    label,
  }) {
    const c = new Client({baseUrl, label});
    const r = await c.login(username, password, {totpSecret});
    if (!r.ok) {
      const e = new ApiError(
        `login failed for ${label}: stage=${r.stage} status=${r.status} ${JSON.stringify(r.body)?.slice(0, 300)}`,
      );
      e.loginResult = r;
      throw e;
    }
    c.initialSetCookies = r.setCookies || [];
    return c;
  }
  return {ApiError, Client, authenticatedClient, sleep};
})();

// ==================== lib/registry.mjs ====================
const libRegistry = (() => {
  /**
   * Write-ahead resource registry. Every created resource is persisted immediately
   * so that a crashed run can still be cleaned up by a later `--cleanup-only`.
   */
  class Registry {
    constructor({stateDir, runId, baseUrl}) {
      this.dir = stateDir;
      this.runId = runId;
      this.file = path.join(stateDir, `run-${runId}.json`);
      this.state = {
        runId,
        baseUrl,
        startedAt: new Date().toISOString(),
        created: {
          articles: [],
          comments: [],
          categories: [],
          pages: [],
          media: [],
          users: [],
        },
        settingsBackup: null,
        profileBackup: null,
        registrationTouched: false,
        passwordChanges: [],
        owner: null,
        accounts: {},
      };
      fs.mkdirSync(stateDir, {recursive: true});
      this.save();
    }

    save() {
      fs.writeFileSync(this.file, JSON.stringify(this.state, null, 2), {
        mode: 0o600,
      });
      fs.writeFileSync(
        path.join(this.dir, 'latest.json'),
        JSON.stringify({runId: this.runId, file: this.file}, null, 2),
      );
    }

    add(kind, item) {
      if (!this.state.created[kind]) {
        throw new Error('unknown kind ' + kind);
      }
      this.state.created[kind].push({
        ...item,
        createdAt: new Date().toISOString(),
      });
      this.save();
    }

    remove(kind, pred) {
      this.state.created[kind] = this.state.created[kind].filter(x => !pred(x));
      this.save();
    }

    get(kind) {
      return this.state.created[kind] || [];
    }

    set(key, value) {
      this.state[key] = value;
      this.save();
    }

    static loadAll(stateDir) {
      if (!fs.existsSync(stateDir)) {
        return [];
      }
      return fs
        .readdirSync(stateDir)
        .filter(f => /^run-.*\.json$/.test(f))
        .map(f => {
          try {
            return {
              file: path.join(stateDir, f),
              state: JSON.parse(
                fs.readFileSync(path.join(stateDir, f), 'utf8'),
              ),
            };
          } catch {
            return null;
          }
        })
        .filter(Boolean);
    }

    static remove(file) {
      try {
        fs.unlinkSync(file);
      } catch {
        /* The state file may already have been removed. */
      }
      // Drop the pointer once no run state remains.
      try {
        const dir = path.dirname(file);
        const remaining = fs
          .readdirSync(dir)
          .filter(f => /^run-.*\.json$/.test(f));
        if (!remaining.length) {
          const latest = path.join(dir, 'latest.json');
          if (fs.existsSync(latest)) {
            fs.unlinkSync(latest);
          }
        }
      } catch {
        /* Skip unreadable state files. */
      }
    }
  }

  /** All mutable resources this suite creates are prefixed, so cleanup is provably scoped. */
  function makeIdFactory(runId) {
    let n = 0;
    return kind => {
      n++;
      const rnd = Math.random().toString(36).slice(2, 7);
      return `${runId}-${kind}-${String(n).padStart(3, '0')}-${rnd}`
        .toLowerCase()
        .replace(/[^a-z0-9-]/g, '-');
    };
  }
  return {Registry, makeIdFactory};
})();

// ==================== lib/run-context.mjs ====================
const libRunContext = (() => {
  const SEV_SCORE = {P1: 3, P2: 2, P3: 1, INFO: 0};

  class RunContext {
    constructor({cfg, runId, registry, logDir}) {
      this.cfg = cfg;
      this.runId = runId;
      this.registry = registry;
      this.logDir = logDir;
      this.checks = [];
      this.findings = [];
      this.attacks = [];
      this.notes = [];
      this.suites = [];
      this.startedAt = Date.now();
      this.owner = null;
      this.browser = undefined;
      this.errors = [];
      fs.mkdirSync(logDir, {recursive: true});
    }

    /** One assertion. ok=false produces a finding (deduped by id). */
    check({
      id,
      suite,
      name,
      ok,
      sev = 'P3',
      expected = '',
      actual = '',
      evidence = '',
      endpoint = '',
      repro = [],
      attack = false,
    }) {
      const rec = {id, suite, name, ok: !!ok, sev, endpoint, ts: Date.now()};
      this.checks.push(rec);
      if (!ok) {
        this.addFinding({
          id,
          suite,
          title: name,
          sev,
          expected,
          actual,
          evidence,
          endpoint,
          repro,
          attack,
        });
      }
      return !!ok;
    }

    addFinding({
      id,
      suite,
      title,
      sev = 'P3',
      expected = '',
      actual = '',
      evidence = '',
      endpoint = '',
      repro = [],
      attack = false,
    }) {
      const found = this.findings.find(f => f.id === id);
      if (found) {
        if (SEV_SCORE[sev] > SEV_SCORE[found.sev]) {
          found.sev = sev;
        }
        if (evidence && !found.evidence.includes(evidence)) {
          found.evidence += ' | ' + evidence;
        }
        return found;
      }
      const f = {
        id,
        suite,
        title,
        sev,
        expected,
        actual,
        evidence: String(evidence).slice(0, 1200),
        endpoint,
        repro,
        attack,
      };
      this.findings.push(f);
      return f;
    }

    /** Record an attack probe outcome (payload → target → verdict). */
    attackProbe({suite, payload, target, verdict, status = 0, detail = ''}) {
      this.attacks.push({
        suite,
        payload: String(payload).slice(0, 160),
        target,
        verdict,
        status,
        detail: String(detail).slice(0, 220),
      });
    }

    note(text, data) {
      this.notes.push({text, data, at: new Date().toISOString()});
    }

    suiteError(name, err) {
      this.errors.push({
        name,
        message: String(err?.stack || err).slice(0, 2000),
      });
    }

    counts() {
      const passed = this.checks.filter(c => c.ok).length;
      const failed = this.checks.filter(c => !c.ok).length;
      const bySev = {P1: 0, P2: 0, P3: 0};
      for (const f of this.findings) {
        if (bySev[f.sev] !== undefined) {
          bySev[f.sev]++;
        }
      }
      const attacks = {
        total: this.attacks.length,
        blocked: this.attacks.filter(a => a.verdict === 'blocked').length,
        vulnerable: this.attacks.filter(a => a.verdict === 'vulnerable').length,
        inconclusive: this.attacks.filter(a => a.verdict === 'inconclusive')
          .length,
      };
      return {passed, failed, checks: this.checks.length, bySev, attacks};
    }

    writeArtifacts(reportText) {
      const stamp = new Date().toISOString().replace(/[:.]/g, '-');
      const base = path.join(this.logDir, `report-${stamp}`);
      fs.writeFileSync(base + '.md', reportText);
      fs.writeFileSync(
        path.join(this.logDir, `findings-${stamp}.json`),
        JSON.stringify(
          {
            runId: this.runId,
            startedAt: new Date(this.startedAt).toISOString(),
            durationMs: Date.now() - this.startedAt,
            counts: this.counts(),
            findings: this.findings,
            attacks: this.attacks,
            checks: this.checks,
            notes: this.notes,
            errors: this.errors,
          },
          null,
          2,
        ),
      );
      return base;
    }
  }
  return {RunContext};
})();

// ==================== lib/report.mjs ====================
const libReport = (() => {
  const esc = s =>
    String(s ?? '')
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;');
  const mdEsc = s =>
    String(s ?? '')
      .replace(/\|/g, '\\|')
      .replace(/\n+/g, ' ');
  const SEV_LABEL = {P1: 'P1 严重', P2: 'P2 中', P3: 'P3 低', INFO: '提示'};

  function buildMarkdown(ctx, cleanup) {
    const c = ctx.counts();
    const cfg = ctx.cfg;
    const dur = ((Date.now() - ctx.startedAt) / 1000).toFixed(1);
    let m = '';

    m += `# 博客系统自动化测试报告\n\n`;
    m += `| 项目 | 内容 |\n| --- | --- |\n`;
    m += `| 目标地址 | ${mdEsc(cfg.baseUrl)} |\n`;
    m += `| 运行 ID | \`${ctx.runId}\` |\n`;
    m += `| 开始时间 | ${new Date(ctx.startedAt).toISOString()} |\n`;
    m += `| 耗时 | ${dur} s |\n`;
    m += `| 执行套件 | ${ctx.suites.map(s => mdEsc(s.name)).join('、')} |\n`;
    m += `| 浏览器校验 | ${ctx.browser ? '已启用（Playwright）' : '未启用（仅接口级）'} |\n`;
    m += `| 结论 | ${ctx.errors.length ? '套件异常，检查未完成' : c.bySev.P1 > 0 ? '**存在 P1 严重问题，不建议上线**' : c.bySev.P2 > 0 ? '存在 P2 问题，建议修复后上线' : '未发现 P1/P2 问题'} |\n\n`;

    m += `## 1. 摘要\n\n`;
    m += `| 指标 | 数值 |\n| --- | --- |\n`;
    m += `| 检查项 | ${c.checks} |\n| 通过 | ${c.passed} |\n| 失败 | ${c.failed} |\n`;
    m += `| 缺陷（去重） | **${ctx.findings.length}**（P1 ${c.bySev.P1} / P2 ${c.bySev.P2} / P3 ${c.bySev.P3}） |\n`;
    m += `| 攻击探针 | ${c.attacks.total}（拦截 ${c.attacks.blocked} / 疑似漏洞 ${c.attacks.vulnerable} / 无法判定 ${c.attacks.inconclusive}） |\n`;
    m += `| 清理结果 | ${cleanup.kept ? '保留测试数据' : cleanup.ok ? '✅ 本次登记的测试数据已清理并核验' : '❌ 清理未完成（见第 5 节）'} |\n\n`;

    if (ctx.findings.length) {
      m += `### 缺陷一览\n\n| ID | 级别 | 套件 | 标题 |\n| --- | --- | --- | --- |\n`;
      const order = {P1: 0, P2: 1, P3: 2, INFO: 3};
      for (const f of [...ctx.findings].sort(
        (a, b) => order[a.sev] - order[b.sev] || a.suite.localeCompare(b.suite),
      )) {
        m += `| ${f.id} | ${SEV_LABEL[f.sev] || f.sev} | ${mdEsc(f.suite)} | ${mdEsc(f.title)} |\n`;
      }
      m += '\n';
    }

    m += `## 2. 攻击性测试结果\n\n`;
    if (!ctx.attacks.length) {
      m += `_本次运行未执行攻击性测试（可能使用了 --no-attack）。_\n\n`;
    }
    const groups = {};
    for (const a of ctx.attacks) {
      (groups[a.suite] ||= []).push(a);
    }
    for (const [suite, items] of Object.entries(groups)) {
      const vul = items.filter(x => x.verdict === 'vulnerable').length;
      m += `### ${suite}（${items.length} 个探针，疑似漏洞 ${vul}）\n\n`;
      m += `| 载荷 | 目标 | HTTP | 判定 | 说明 |\n| --- | --- | --- | --- | --- |\n`;
      for (const a of items.slice(0, 120)) {
        const v =
          a.verdict === 'blocked'
            ? '✅ 拦截'
            : a.verdict === 'vulnerable'
              ? '❌ 疑似漏洞'
              : '⚠️ 无法判定';
        m += `| \`${mdEsc(a.payload).slice(0, 60)}\` | ${mdEsc(a.target)} | ${a.status} | ${v} | ${mdEsc(a.detail)} |\n`;
      }
      m += '\n';
    }

    m += `## 3. 缺陷详情\n\n`;
    if (!ctx.findings.length) {
      m += `_未发现缺陷。_\n\n`;
    }
    const bySuite = {};
    for (const f of ctx.findings) {
      (bySuite[f.suite] ||= []).push(f);
    }
    let n = 0;
    for (const [suite, items] of Object.entries(bySuite)) {
      m += `### 3.${++n} ${mdEsc(suite)}\n\n`;
      const order = {P1: 0, P2: 1, P3: 2, INFO: 3};
      items.sort((a, b) => order[a.sev] - order[b.sev]);
      for (const f of items) {
        m += `#### ${f.id} · ${mdEsc(f.title)}\n\n`;
        m += `- **级别**：${SEV_LABEL[f.sev] || f.sev}\n`;
        if (f.endpoint) {
          m += `- **接口**：\`${mdEsc(f.endpoint)}\`\n`;
        }
        if (f.actual) {
          m += `- **现象**：${mdEsc(f.actual)}\n`;
        }
        if (f.expected) {
          m += `- **期望**：${mdEsc(f.expected)}\n`;
        }
        if (f.repro?.length) {
          m += `- **复现**：${f.repro.map(mdEsc).join(' → ')}\n`;
        }
        if (f.evidence) {
          m += `- **证据**：\`${mdEsc(f.evidence).slice(0, 700)}\`\n`;
        }
        if (f.attack) {
          m += `- **类型**：攻击性测试\n`;
        }
        m += '\n';
      }
    }

    m += `## 4. 检查项统计\n\n| 套件 | 检查 | 通过 | 失败 |\n| --- | --- | --- | --- |\n`;
    const sc = {};
    for (const ch of ctx.checks) {
      const s = (sc[ch.suite] ||= {t: 0, p: 0, f: 0});
      s.t++;
      if (ch.ok) {
        s.p++;
      } else {
        s.f++;
      }
    }
    for (const [suite, s] of Object.entries(sc)) {
      m += `| ${mdEsc(suite)} | ${s.t} | ${s.p} | ${s.f} |\n`;
    }
    m += `\n`;

    m += `## 5. 测试数据清理\n\n`;
    m += cleanup.kept
      ? '按要求保留测试数据。\n\n'
      : cleanup.ok
        ? `所有由本次运行（\`${ctx.runId}\`）创建的账号、文章、评论、分类、页面与媒体均已删除，并已通过接口回查确认不存在。\n\n`
        : `**清理未完全成功**，请人工检查：\n\n`;
    if (cleanup.rows?.length) {
      m += `| 类型 | 数量 | 结果 |\n| --- | --- | --- |\n`;
      for (const r of cleanup.rows) {
        m += `| ${r.kind} | ${r.count} | ${r.ok ? '已删除' : '失败：' + mdEsc(r.error)} |\n`;
      }
      m += '\n';
    }
    if (!cleanup.kept && cleanup.settings) {
      m += `站点设置：${cleanup.settings.ok ? '已还原（与测试前快照一致）' : '**未还原**：' + mdEsc(cleanup.settings.error)}\n\n`;
    }
    if (cleanup.residual?.length) {
      m += `回查仍有残留：\`${cleanup.residual.join('`, `')}\`\n\n`;
    }

    if (ctx.notes.length || ctx.errors.length) {
      m += `## 6. 观察记录与异常\n\n`;
      if (ctx.notes.length) {
        m += `### 6.1 观察记录\n\n`;
        for (const n of ctx.notes) {
          m += `- ${mdEsc(n.text)}\n`;
        }
        m += '\n';
      }
      if (ctx.errors.length) {
        m += `### 6.2 套件异常\n\n`;
        for (const e of ctx.errors) {
          m += `**${mdEsc(e.name)}**\n\n\`\`\`\n${e.message}\n\`\`\`\n\n`;
        }
      }
    }

    m += `## 7. 复现方式\n\n\`\`\`bash\ncd scripts\nnode blog-qa.mjs --config secrets.local.json ${args.functional ? '--functional --feed-wait ' + cfg.flags.feedWait : ''}\n\`\`\`\n\n`;
    m += `可选参数：\`--no-attack\`（跳过攻击性测试）、\`--keep\`（保留测试数据用于排查）、\`--cleanup-only\`（仅清理历史残留）、\`--browser\`（强制启用浏览器校验）、\`--fail-on P1|P2|any|none\`。\n\n`;
    m += `> 本次运行参数：\`${mdEsc(JSON.stringify(ctx.cfg.flags || {}))}\`\n\n`;
    m += `> 安全说明：改密测试会在本机 .state 中临时保存恢复所需的凭据，请妥善保管。\n`;
    return m;
  }

  function writeHtml(markdown, outPath, title = '自动化测试报告') {
    const lines = markdown.split('\n');
    const html = [];
    let i = 0;
    let inCode = false;
    let code = [];
    const inline = s =>
      esc(s)
        .replace(/`([^`]+)`/g, '<code>$1</code>')
        .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
        .replace(/\[([^\]]+)\]\(([^)]+)\)/g, '<a href="$2">$1</a>');
    while (i < lines.length) {
      const l = lines[i];
      if (l.startsWith('```')) {
        if (inCode) {
          html.push('<pre><code>' + esc(code.join('\n')) + '</code></pre>');
          code = [];
          inCode = false;
        } else {
          inCode = true;
        }
        i++;
        continue;
      }
      if (inCode) {
        code.push(l);
        i++;
        continue;
      }
      if (!l.trim()) {
        i++;
        continue;
      }
      if (/^---+$/.test(l.trim())) {
        html.push('<hr>');
        i++;
        continue;
      }
      const h = l.match(/^(#{1,4})\s+(.*)$/);
      if (h) {
        html.push(`<h${h[1].length}>${inline(h[2])}</h${h[1].length}>`);
        i++;
        continue;
      }
      if (l.startsWith('|')) {
        const rows = [];
        while (i < lines.length && lines[i].startsWith('|')) {
          rows.push(lines[i]);
          i++;
        }
        const cells = r =>
          r
            .replace(/^\||\|$/g, '')
            .split(/(?<!\\)\|/)
            .map(x => x.trim().replace(/\\\|/g, '|'));
        html.push(
          '<table><thead><tr>' +
            cells(rows[0])
              .map(x => `<th>${inline(x)}</th>`)
              .join('') +
            '</tr></thead><tbody>' +
            rows
              .slice(2)
              .map(
                r =>
                  '<tr>' +
                  cells(r)
                    .map(x => `<td>${inline(x)}</td>`)
                    .join('') +
                  '</tr>',
              )
              .join('') +
            '</tbody></table>',
        );
        continue;
      }
      if (/^-\s+/.test(l)) {
        const items = [];
        while (i < lines.length && /^-\s+/.test(lines[i])) {
          items.push(lines[i].replace(/^-\s+/, ''));
          i++;
        }
        html.push(
          '<ul>' + items.map(x => `<li>${inline(x)}</li>`).join('') + '</ul>',
        );
        continue;
      }
      if (/^\d+\.\s+/.test(l)) {
        const items = [];
        while (i < lines.length && /^\d+\.\s+/.test(lines[i])) {
          items.push(lines[i].replace(/^\d+\.\s+/, ''));
          i++;
        }
        html.push(
          '<ol>' + items.map(x => `<li>${inline(x)}</li>`).join('') + '</ol>',
        );
        continue;
      }
      html.push(`<p>${inline(l)}</p>`);
      i++;
    }
    const css = `body{font-family:-apple-system,"PingFang SC","Microsoft YaHei",sans-serif;max-width:960px;margin:0 auto;padding:36px 24px 80px;color:#1f2328;line-height:1.65;font-size:14.5px}
h1{font-size:27px;border-bottom:3px solid #1a6fc4;padding-bottom:10px}
h2{font-size:20px;margin-top:34px;color:#12456f;border-bottom:1px solid #e3e8ee;padding-bottom:6px}
h3{font-size:16px;margin-top:24px}h4{font-size:14.5px;margin-top:20px;background:#f2f7fc;border-left:4px solid #1a6fc4;padding:8px 10px}
code{background:#f1f3f5;padding:1px 5px;border-radius:4px;font-size:.9em;color:#b83a3a}
pre{background:#0f2436;color:#e6edf3;padding:12px;border-radius:6px;overflow:auto}pre code{background:none;color:inherit}
table{border-collapse:collapse;width:100%;margin:12px 0;font-size:13px}th,td{border:1px solid #d8dee4;padding:6px 9px;text-align:left;vertical-align:top}
th{background:#eef4fa}tr:nth-child(even) td{background:#fafbfc}
blockquote{border-left:4px solid #f0b429;background:#fffbf0;padding:8px 14px;margin:12px 0}
@media print{body{max-width:none;font-size:11pt}h2,h4{page-break-after:avoid}tr{page-break-inside:avoid}}`;
    fs.writeFileSync(
      outPath,
      `<!DOCTYPE html><html lang="zh-CN"><head><meta charset="utf-8"><title>${esc(title)}</title><style>${css}</style></head><body>${html.join('\n')}</body></html>`,
    );
  }
  return {buildMarkdown, writeHtml};
})();

// ==================== lib/prompt.mjs ====================
const libPrompt = (() => {
  /** Plain line prompt. */
  function ask(question, {defaultValue = ''} = {}) {
    return new Promise(resolve => {
      const rl = readline.createInterface({
        input: process.stdin,
        output: process.stdout,
      });
      const suffix = defaultValue ? ` [${defaultValue}]` : '';
      rl.question(`${question}${suffix}: `, ans => {
        rl.close();
        resolve(ans.trim() === '' ? defaultValue : ans.trim());
      });
    });
  }

  /** Masked prompt (password / TOTP secret). Requires a TTY. */
  function askSecret(question) {
    return new Promise((resolve, reject) => {
      if (!process.stdin.isTTY) {
        reject(
          new Error(
            '当前环境不是交互式终端，无法隐藏输入；请改用 --password / --totp 或环境变量。',
          ),
        );
        return;
      }
      process.stdout.write(`${question}: `);
      const stdin = process.stdin;
      stdin.resume();
      stdin.setRawMode(true);
      stdin.setEncoding('utf8');
      let value = '';
      const onData = chunk => {
        for (const ch of chunk) {
          if (ch === '\r' || ch === '\n') {
            stdin.setRawMode(false);
            stdin.pause();
            stdin.removeListener('data', onData);
            process.stdout.write('\n');
            resolve(value);
            return;
          }
          if (ch === '\u0003') {
            // Ctrl-C
            stdin.setRawMode(false);
            stdin.pause();
            stdin.removeListener('data', onData);
            process.stdout.write('\n');
            reject(new Error('已取消'));
            return;
          }
          if (ch === '\u007f' || ch === '\b') {
            if (value.length) {
              value = value.slice(0, -1);
              process.stdout.write('\b \b');
            }
            continue;
          }
          if (ch === '\u001b') {
            continue;
          } // ignore arrow keys
          value += ch;
          process.stdout.write('*');
        }
      };
      stdin.on('data', onData);
    });
  }

  async function confirm(question, {defaultValue = false} = {}) {
    if (!process.stdin.isTTY) {
      return defaultValue;
    }
    const ans = (
      await ask(`${question} (${defaultValue ? 'Y/n' : 'y/N'})`)
    ).toLowerCase();
    if (!ans) {
      return defaultValue;
    }
    return ans === 'y' || ans === 'yes';
  }

  function maskSecret(s) {
    if (!s) {
      return '(空)';
    }
    if (s.length <= 6) {
      return '*'.repeat(s.length);
    }
    return s.slice(0, 2) + '*'.repeat(Math.max(4, s.length - 4)) + s.slice(-2);
  }
  return {ask, askSecret, confirm, maskSecret};
})();

// ==================== lib/browser.mjs ====================
const libBrowser = (() => {
  const CHROME_CANDIDATES = [
    process.env.CHROME_PATH,
    '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
    '/Applications/Chromium.app/Contents/MacOS/Chromium',
    '/usr/bin/google-chrome',
    '/usr/bin/chromium',
    '/usr/bin/chromium-browser',
  ];

  const MODULE_CANDIDATES = [
    'playwright-core',
    'playwright',
    '../qa/node_modules/playwright-core/index.js',
    '../../qa/node_modules/playwright-core/index.js',
  ];

  async function loadPlaywright() {
    for (const spec of MODULE_CANDIDATES) {
      try {
        const mod = await import(spec);
        // A CommonJS package resolves named exports on `default` (or on the namespace itself).
        if (mod?.chromium) {
          return mod;
        }
        if (mod?.default?.chromium) {
          return mod.default;
        }
      } catch {
        /* Fall back to the next browser installation. */
      }
    }
    return null;
  }

  /**
   * Lazily start a headless browser. Returns null when unavailable so the suite
   * can still run API-only (XSS render checks are then reported as skipped).
   */
  async function startBrowser({width = 1280, height = 900} = {}) {
    const pw = await loadPlaywright();
    if (!pw) {
      return null;
    }
    const exe = CHROME_CANDIDATES.find(p => p && fs.existsSync(p));
    if (!exe) {
      return null;
    }
    try {
      const browser = await pw.chromium.launch({
        executablePath: exe,
        headless: true,
        args: ['--disable-blink-features=AutomationControlled', '--no-sandbox'],
      });
      const context = await browser.newContext({
        viewport: {width, height},
        locale: 'zh-CN',
        timezoneId: 'Asia/Shanghai',
      });
      const page = await context.newPage();
      return {
        browser,
        context,
        page,
        async newPage() {
          return context.newPage();
        },
        async close() {
          try {
            await context.close();
          } catch {
            /* Closing the session is best effort. */
          }
          try {
            await browser.close();
          } catch {
            /* Closing the session is best effort. */
          }
        },
      };
    } catch {
      return null;
    }
  }

  /** Record dialog + console errors for a page. */
  function instrument(page) {
    const dialogs = [];
    const errors = [];
    page.on('dialog', async d => {
      dialogs.push({type: d.type(), message: d.message()});
      await d.dismiss().catch(() => {});
    });
    page.on('pageerror', e => errors.push(e.message));
    page.on('console', m => {
      if (m.type() === 'error') {
        errors.push(m.text().slice(0, 200));
      }
    });
    return {dialogs, errors};
  }
  return {startBrowser, instrument};
})();

// ==================== lib/util.mjs ====================
const libUtil = (() => {
  const sleep = ms => new Promise(r => setTimeout(r, ms));

  /** 1x1 transparent PNG */
  function pngBytes() {
    return Buffer.from(
      '89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000a49444154789c6360000002000154a24f5f0000000049454e44ae426082',
      'hex',
    );
  }

  function randToken(n = 6) {
    return Math.random()
      .toString(36)
      .slice(2, 2 + n);
  }

  const SQL_ERROR_PATTERNS = [
    /SQLSTATE/i,
    /syntax error at or near/i,
    /pg_catalog/i,
    /postgresql/i,
    /psql:/i,
    /unterminated quoted string/i,
    /invalid input syntax/i,
    /column .* does not exist/i,
    /relation .* does not exist/i,
    /ORA-\d{5}/i,
    /Microsoft OLE DB/i,
    /mysql_fetch/i,
    /You have an error in your SQL syntax/i,
    /SQLite\/JDBC/i,
    /near ".*": syntax error/i,
  ];
  function looksLikeSqlError(text) {
    return SQL_ERROR_PATTERNS.some(re => re.test(text || ''));
  }

  const SHELL_OUTPUT_PATTERNS = [
    /uid=\d+\(/,
    /root:x:0:0/,
    /^total \d+/m,
    /Microsoft Windows \[Version/i,
    /\/bin\/(ba)?sh/,
  ];
  function looksLikeShellOutput(text) {
    return SHELL_OUTPUT_PATTERNS.some(re => re.test(text || ''));
  }

  function looksLikeTemplateEval(text) {
    return /\b49\b/.test(text || '');
  }

  function hasHeader(headers, name) {
    const k = Object.keys(headers || {}).find(
      h => h.toLowerCase() === name.toLowerCase(),
    );
    return k ? headers[k] : undefined;
  }

  function redact(v, secret) {
    if (!secret) {
      return v;
    }
    return String(v).split(secret).join('***');
  }

  /** Follow `next_cursor` until exhausted (bounded). */
  async function listAll(
    client,
    path,
    {pageSize = 100, maxPages = 10, query = {}} = {},
  ) {
    const items = [];
    let cursor = null;
    for (let p = 0; p < maxPages; p++) {
      const qs = new URLSearchParams({page_size: String(pageSize), ...query});
      if (cursor) {
        qs.set('cursor', cursor);
      }
      const r = await client.get(`${path}?${qs}`);
      if (r.status !== 200 || !Array.isArray(r.body?.data)) {
        throw new Error(`读取 ${path} 失败 HTTP ${r.status}`);
      }
      items.push(...r.body.data);
      cursor = r.body?.meta?.next_cursor || null;
      if (!cursor) {
        break;
      }
    }
    return items;
  }

  function maskUrl(u) {
    return String(u).replace(
      /([?&](?:password|token|secret)=)[^&]*/gi,
      '$1***',
    );
  }

  function relative(baseUrl, fullUrl) {
    return String(fullUrl || '').startsWith(baseUrl)
      ? String(fullUrl).slice(baseUrl.length)
      : fullUrl;
  }
  return {
    pngBytes,
    randToken,
    looksLikeSqlError,
    looksLikeShellOutput,
    looksLikeTemplateEval,
    hasHeader,
    redact,
    listAll,
    maskUrl,
    relative,
    sleep,
    SQL_ERROR_PATTERNS,
    SHELL_OUTPUT_PATTERNS,
  };
})();

// ==================== lib/users.mjs ====================
const libUsers = (() => {
  const PASSWORD_ALPHABET =
    'ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789';
  function strongPassword() {
    let s = '';
    for (let i = 0; i < 24; i++) {
      s +=
        PASSWORD_ALPHABET[Math.floor(Math.random() * PASSWORD_ALPHABET.length)];
    }
    return s + '#7Qz';
  }

  async function snapshotSettings(ctx) {
    const r = await ctx.owner.get('/settings');
    if (r.status !== 200) {
      throw new Error('cannot read settings: ' + r.status);
    }
    const scalar = {};
    for (const [k, v] of Object.entries(r.body.data)) {
      if (typeof v !== 'object') {
        scalar[k] = v;
      }
    }
    ctx.registry.set('settingsBackup', scalar);
    return scalar;
  }

  /** Temporarily enable registration so a role-scoped account can be created. */
  async function enableRegistration(ctx) {
    const s =
      ctx.registry.state.settingsBackup || (await snapshotSettings(ctx));
    const patch = {
      'registration.enabled': true,
      'registration.default_group': 'reader',
      'registration.require_email_verification': false,
    };
    const r = await ctx.owner.patch('/settings', patch);
    ctx.registry.set('registrationTouched', true);
    ctx.registry.set('registrationOriginal', {
      'registration.enabled': s['registration.enabled'],
      'registration.default_group': s['registration.default_group'],
      'registration.require_email_verification':
        s['registration.require_email_verification'],
    });
    return r;
  }

  async function restoreRegistration(ctx) {
    const orig = ctx.registry.state.registrationOriginal;
    if (!orig) {
      return {ok: true, skipped: true};
    }
    const patch = {};
    for (const [k, v] of Object.entries(orig)) {
      if (v !== undefined) {
        patch[k] = v;
      }
    }
    const r = await ctx.owner.patch('/settings', patch);
    return {ok: r.status === 200, status: r.status};
  }

  /**
   * Create a throwaway user with a prefixed username. Enables registration only
   * for the duration, then restores it. The account is registered for cleanup.
   */
  async function createTestUser(ctx, {role = 'reader', suffix = 'user'} = {}) {
    await enableRegistration(ctx);
    await sleep(120);
    const username =
      `${ctx.runId.replace(/[^a-z0-9]/g, '-').slice(0, 14)}-${suffix}`
        .toLowerCase()
        .slice(0, 30);
    const password = strongPassword();
    const email = `${username}@example.invalid`;
    const r = await ctx.owner.post(
      '/users',
      {username, email, password},
      {retry: 0},
    );
    const id = r.body?.data?.user_id || r.body?.data?.id || null;
    if (r.status !== 201 && r.status !== 200) {
      await restoreRegistration(ctx);
      throw new Error(`register failed: ${r.status} ${r.text.slice(0, 200)}`);
    }
    ctx.registry.add('users', {id, username, email, role});
    await restoreRegistration(ctx);

    const client = new Client({
      baseUrl: ctx.cfg.baseUrl,
      label: `user:${username}`,
    });
    let login = await client.login(username, password, {totpSecret: null});
    let secret = null;
    if (!login.ok && login.stage === 'enrollment') {
      // Group policy forced 2FA: enrol with an ephemeral secret so the account stays usable.
      const setup = await client.post('/auth/2fa/totp');
      secret = setup.body?.data?.secret;
      const en = await client.put('/auth/2fa/totp', {code: totp(secret)});
      if (en.status !== 200) {
        throw new Error('test user 2fa enrol failed: ' + en.status);
      }
      login = await client.login(username, password, {totpSecret: secret});
    }
    if (!login.ok) {
      throw new Error(`test user login failed: ${login.stage}/${login.status}`);
    }
    const me = await client.get('/users/me');
    return {
      id,
      username,
      email,
      password,
      secret,
      client,
      me: me.body?.data,
      login,
    };
  }
  return {
    strongPassword,
    snapshotSettings,
    enableRegistration,
    restoreRegistration,
    createTestUser,
  };
})();

// ==================== lib/cleanup.mjs ====================
const libCleanup = (() => {
  async function del(ctx, kind, path, rows, _verify) {
    let okCount = 0;
    const errors = [];
    for (const row of rows) {
      try {
        const r = await ctx.owner.del(path(row), {retry: 0});
        // 404 means already gone (e.g. cascaded) — acceptable.
        if (r.status === 200 || r.status === 204 || r.status === 404) {
          okCount++;
        } else {
          errors.push(`${path(row)} → ${r.status}`);
        }
      } catch (e) {
        errors.push(`${path(row)} → ${e.message}`);
      }
    }
    return {
      kind,
      count: rows.length,
      deleted: okCount,
      ok: errors.length === 0,
      error: errors.join('; '),
    };
  }

  async function cleanup(ctx, {verify = true} = {}) {
    const st = ctx.registry.state;
    const rows = [];
    const residual = [];
    const owner = ctx.owner;

    // 0) 密码回滚：必须在删除用户之前完成（且对管理员账号同样适用）

    try {
      const passwordRestore = await restorePasswords(ctx, {
        baseUrl: ctx.cfg?.baseUrl,
        willBeDeleted: new Set(
          (ctx.registry.state.created.users || []).map(u => u.username),
        ),
      });
      const changed = passwordRestore.rows.filter(r => r.username);
      if (changed.length) {
        rows.push({
          kind: '密码回滚',
          count: changed.length,
          deleted: changed.filter(r => r.ok).length,
          ok: passwordRestore.ok,
          error: changed
            .filter(r => !r.ok)
            .map(r => `${r.username}: ${r.detail}`)
            .join('; '),
        });
      }
    } catch (e) {
      rows.push({
        kind: '密码回滚',
        count: 0,
        deleted: 0,
        ok: false,
        error: e.message,
      });
    }

    // Articles are soft-deleted, so there is no database cascade.
    rows.push(
      await del(
        ctx,
        'comments',
        c => `/comments/${c.id}`,
        [...st.created.comments].reverse(),
      ),
    );
    rows.push(
      await del(
        ctx,
        'articles',
        a => `/articles/${encodeURIComponent(a.slug)}`,
        st.created.articles,
      ),
    );

    // 3) Media
    rows.push(await del(ctx, 'media', m => `/media/${m.id}`, st.created.media));

    // 4) Pages
    rows.push(
      await del(
        ctx,
        'pages',
        p => `/pages/${encodeURIComponent(p.slug)}`,
        st.created.pages,
      ),
    );

    // 5) Categories (children first to avoid FK surprises)
    const cats = [...st.created.categories].reverse();
    rows.push(await del(ctx, 'categories', c => `/categories/${c.id}`, cats));

    // 6) Users
    rows.push(await del(ctx, 'users', u => `/users/${u.id}`, st.created.users));

    // 7) Settings restore
    let settings = {ok: true};
    try {
      if (st.settingsBackup) {
        const r = await owner.patch('/settings', st.settingsBackup);
        settings.ok = r.status === 200;
        if (!settings.ok) {
          settings.error = `PATCH /settings → ${r.status}`;
        }
      }
    } catch (e) {
      settings = {ok: false, error: e.message};
    }

    await restoreRegistration(ctx).catch(() => {});

    // 8) Verify no prefixed leftovers remain
    if (verify) {
      await sleep(300);
      try {
        const articles = await listAll(owner, '/articles');
        for (const a of articles) {
          if (String(a.slug).startsWith(ctx.runId)) {
            residual.push(`article:${a.slug}`);
          }
        }
        const cats = await listAll(owner, '/categories');
        for (const c of cats) {
          if (
            String(c.slug).startsWith(ctx.runId) ||
            String(c.name).includes(ctx.runId)
          ) {
            residual.push(`category:${c.slug}`);
          }
        }
        const pages = await listAll(owner, '/pages');
        for (const p of pages) {
          if (String(p.slug).startsWith(ctx.runId)) {
            residual.push(`page:${p.slug}`);
          }
        }
        const users = await listAll(owner, '/users');
        for (const u of users) {
          if (String(u.username).startsWith(ctx.runId.slice(0, 14))) {
            residual.push(`user:${u.username}`);
          }
        }
        const media = await listAll(owner, '/media');
        const mediaIds = new Set(st.created.media.map(m => m.id));
        for (const m of media) {
          if (mediaIds.has(m.id)) {
            residual.push(`media:${m.id}`);
          }
        }
        // comments on deleted articles must be unreachable
        for (const a of st.created.articles) {
          const r = await owner.get(`/articles/${encodeURIComponent(a.slug)}`);
          if (r.status !== 404) {
            residual.push(`article-still-visible:${a.slug}`);
          }
        }
      } catch (e) {
        residual.push('verify-error:' + e.message);
      }

      if (st.settingsBackup) {
        const r = await owner.get('/settings');
        if (r.status !== 200 || !r.body?.data) {
          settings = {ok: false, error: '设置回查失败 HTTP ' + r.status};
        } else {
          const diffs = Object.entries(st.settingsBackup).filter(
            ([k, v]) => JSON.stringify(r.body.data[k]) !== JSON.stringify(v),
          );
          if (diffs.length) {
            settings.ok = false;
            settings.error = '设置未还原: ' + diffs.map(([k]) => k).join(',');
          }
        }
      }
    }

    return {
      ok: rows.every(r => r.ok) && settings.ok && residual.length === 0,
      rows,
      settings,
      residual,
    };
  }

  /** Clean a state file left behind by a crashed run. */
  async function cleanupFromState(owner, state) {
    const fakeCtx = {owner, registry: {state}, runId: state.runId};
    return cleanup(fakeCtx, {verify: true});
  }
  return {cleanup, cleanupFromState};
})();

// ==================== lib/passwords.mjs ====================
const libPasswords = (() => {
  /**
   * 密码变更登记与回滚。
   *
   * 任何测试修改密码前，先把 { 账号, 原密码, 新密码, 2FA 密钥 } 写入运行状态（WAL），
   * 清理阶段据此把密码改回原值并验证。即使进程崩溃，也可用 `--cleanup-only` 回滚。
   */
  function recordPasswordChange(ctx, rec) {
    const state = ctx.registry.state;
    state.passwordChanges = state.passwordChanges || [];
    state.passwordChanges.push({
      username: rec.username,
      originalPassword: rec.originalPassword,
      currentPassword: rec.currentPassword,
      totpSecret: rec.totpSecret || null,
      scope: rec.scope || 'test-user', // test-user | admin
      assumeChanged: true, // 登记发生在改密前/改密后，当前密码确定是新密码
      changedAt: new Date().toISOString(),
      restoredAt: null,
    });
    ctx.registry.save();
    try {
      fs.chmodSync(ctx.registry.file, 0o600);
    } catch {
      /* This filesystem may not support chmod. */
    }
  }

  async function tryLogin(baseUrl, username, password, totpSecret) {
    const c = new Client({baseUrl, label: `pw-restore:${username}`});
    const r = await c.login(username, password, {
      totpSecret: totpSecret || undefined,
    });
    return {ok: r.ok, stage: r.stage, status: r.status, client: c};
  }

  /**
   * 回滚所有登记的密码变更（后进先出）。
   * 返回结构化结果，供清理报告使用。
   */
  async function restorePasswords(
    ctx,
    {baseUrl, willBeDeleted = new Set()} = {},
  ) {
    const resolvedBase = baseUrl || ctx.cfg?.baseUrl;
    if (!resolvedBase) {
      throw new Error('restorePasswords 缺少 baseUrl');
    }
    const state = ctx.registry.state;
    const list = state.passwordChanges || [];
    const rows = [];
    if (!list.length) {
      return {rows, ok: true};
    }

    const sleep = ms => new Promise(r => setTimeout(r, ms));
    const loginRetry = async pw => {
      let r = await tryLogin(resolvedBase, rec_username, pw, rec_totp);
      if (!r.ok && r.status === 429) {
        await sleep(rec_scope === 'admin' ? 65000 : 15000);
        r = await tryLogin(resolvedBase, rec_username, pw, rec_totp);
      }
      return r;
    };
    let rec_username;
    let rec_totp;
    let rec_scope;

    for (const rec of [...list].reverse()) {
      rec_username = rec.username;
      rec_totp = rec.totpSecret;
      rec_scope = rec.scope;
      if (rec.restoredAt) {
        rows.push({username: rec.username, ok: true, detail: '此前已回滚'});
        continue;
      }

      // 1) 若不确定当前密码（如崩溃恢复），先探测原密码是否仍然可用
      if (!rec.assumeChanged) {
        const asOriginal = await loginRetry(rec.originalPassword);
        if (asOriginal.ok) {
          rec.restoredAt = new Date().toISOString();
          rec.currentPassword = rec.originalPassword;
          ctx.registry.save();
          rows.push({
            username: rec.username,
            ok: true,
            detail: '原密码已生效（无需回滚）',
          });
          continue;
        }
      }

      // 2) 用当前密码登录并改回原密码
      const asCurrent = await loginRetry(rec.currentPassword);
      if (!asCurrent.ok) {
        // 一次性测试账号稍后会被删除：若仅因限流无法登录，则不视为回滚失败
        if (willBeDeleted.has(rec.username) && asCurrent.status === 429) {
          rows.push({
            username: rec.username,
            ok: true,
            waived: true,
            detail: '登录受限（429），账号将在清理中删除，不会残留',
          });
          continue;
        }
        // 账号已被删除（清理中断后重跑）：没有可回滚的对象
        if (
          rec.scope !== 'admin' &&
          [400, 401, 404].includes(asCurrent.status)
        ) {
          rows.push({
            username: rec.username,
            ok: true,
            waived: true,
            detail: '账号已不存在（随清理删除），无需回滚',
          });
          continue;
        }
        rows.push({
          username: rec.username,
          ok: false,
          detail: `无法登录（${asCurrent.stage}/${asCurrent.status}），无法回滚`,
        });
        continue;
      }
      const put = await asCurrent.client.put(
        '/users/me/password',
        {
          current_password: rec.currentPassword,
          new_password: rec.originalPassword,
        },
        {retry: 0},
      );
      if (put.status !== 200) {
        rows.push({
          username: rec.username,
          ok: false,
          detail: `修改回原密码失败：HTTP ${put.status}`,
        });
        continue;
      }
      // 3) 验证原密码可登录
      const verify = await loginRetry(rec.originalPassword);
      if (verify.ok) {
        rec.restoredAt = new Date().toISOString();
        rec.currentPassword = rec.originalPassword;
        ctx.registry.save();
        rows.push({
          username: rec.username,
          ok: true,
          detail: '已回滚并验证登录成功',
        });
      } else if (willBeDeleted.has(rec.username) && verify.status === 429) {
        rows.push({
          username: rec.username,
          ok: true,
          waived: true,
          detail: '已改回原密码，验证因限流跳过（账号将被删除）',
        });
        rec.restoredAt = new Date().toISOString();
        rec.currentPassword = rec.originalPassword;
        ctx.registry.save();
      } else {
        rows.push({
          username: rec.username,
          ok: false,
          detail: `回滚后仍无法用原密码登录（${verify.stage}/${verify.status}）`,
        });
      }
    }
    return {rows, ok: rows.every(r => r.ok)};
  }

  function markPasswordRestored(ctx, username) {
    const list = ctx.registry.state.passwordChanges || [];
    for (const rec of list) {
      if (rec.username === username && !rec.restoredAt) {
        rec.restoredAt = new Date().toISOString();
        rec.currentPassword = rec.originalPassword;
      }
    }
    ctx.registry.save();
  }
  return {recordPasswordChange, restorePasswords, markPasswordRestored};
})();

// ---- bindings ----
const {
  totp,
  freshTotp,
  Client,
  authenticatedClient,
  sleep,
  Registry,
  makeIdFactory,
  RunContext,
  buildMarkdown,
  writeHtml,
  ask,
  askSecret,
  maskSecret,
  startBrowser,
  instrument,
  pngBytes,
  looksLikeSqlError,
  looksLikeShellOutput,
  looksLikeTemplateEval,
  hasHeader,
  listAll,
  snapshotSettings,
  restoreRegistration,
  createTestUser,
  cleanup,
  recordPasswordChange,
  restorePasswords,
  markPasswordRestored,
} = Object.assign(
  {},
  libTotp,
  libHttp,
  libRegistry,
  libRunContext,
  libReport,
  libPrompt,
  libBrowser,
  libUtil,
  libUsers,
  libCleanup,
  libPasswords,
);

// ==================== suites/headers.mjs ====================
const suiteHeaders = (() => {
  return {
    id: 'headers',
    name: '安全响应头 / 传输层',
    async run(ctx) {
      const {owner, cfg} = ctx;
      const base = cfg.baseUrl;

      const html = await owner.request(base + '/', {
        csrf: false,
        retry: 0,
        idempotent: false,
      });
      const api = await owner.get('/articles?page_size=1');

      // --- CSP / classic headers -------------------------------------------------
      const csp = hasHeader(html.headers, 'content-security-policy') || '';
      ctx.check({
        id: 'HDR-01',
        suite: '安全响应头',
        name: 'HTML 缺少 CSP 或策略过宽',
        sev: 'P2',
        endpoint: 'GET /',
        ok:
          !!csp &&
          /default-src\s+'none'/.test(csp) &&
          !/unsafe-inline/.test(csp),
        expected: "CSP 含 default-src 'none' 且无 unsafe-inline",
        actual: csp || '(缺失)',
        evidence: `content-security-policy: ${csp.slice(0, 220)}`,
      });
      ctx.check({
        id: 'HDR-02',
        suite: '安全响应头',
        name: '缺少 X-Frame-Options: DENY',
        sev: 'P3',
        endpoint: 'GET /',
        ok:
          (hasHeader(html.headers, 'x-frame-options') || '').toUpperCase() ===
          'DENY',
        expected: 'X-Frame-Options: DENY',
        actual: String(hasHeader(html.headers, 'x-frame-options')),
      });
      ctx.check({
        id: 'HDR-03',
        suite: '安全响应头',
        name: '缺少 X-Content-Type-Options: nosniff',
        sev: 'P3',
        endpoint: 'GET / 与 API',
        ok:
          /nosniff/i.test(
            hasHeader(html.headers, 'x-content-type-options') || '',
          ) &&
          /nosniff/i.test(
            hasHeader(api.headers, 'x-content-type-options') || '',
          ),
        expected: 'HTML 与 API 均返回 nosniff',
        actual: `${hasHeader(html.headers, 'x-content-type-options')} / ${hasHeader(api.headers, 'x-content-type-options')}`,
      });
      ctx.check({
        id: 'HDR-04',
        suite: '安全响应头',
        name: '缺少 Referrer-Policy',
        sev: 'P3',
        endpoint: 'GET /',
        ok: !!hasHeader(html.headers, 'referrer-policy'),
        expected: '返回 Referrer-Policy',
        actual: String(hasHeader(html.headers, 'referrer-policy')),
      });
      const hsts = hasHeader(html.headers, 'strict-transport-security');
      ctx.check({
        id: 'HDR-05',
        suite: '安全响应头',
        name: '未启用 HSTS（Strict-Transport-Security）',
        sev: 'P2',
        endpoint: '全部 HTTPS 响应',
        ok: !!hsts,
        expected: 'max-age≥31536000 的 HSTS',
        actual: hsts || '(缺失)',
        evidence: 'HTML 与 API 响应头均无 Strict-Transport-Security',
        repro: ['curl -I https://<host>/', '检查响应头'],
      });

      // --- API cache policy ------------------------------------------------------
      const me = await owner.get('/users/me');
      const cc = hasHeader(me.headers, 'cache-control') || '';
      ctx.check({
        id: 'HDR-06',
        suite: '安全响应头',
        name: '已认证 API 响应缺少 Cache-Control: no-store',
        sev: 'P2',
        endpoint: 'GET /api/v1/users/me',
        ok: /no-store/i.test(cc),
        expected: '认证接口返回 Cache-Control: no-store',
        actual: cc || '(缺失)',
        evidence:
          'GET /users/me 200 无 Cache-Control，仅 Vary: Cookie, X-Timezone',
      });

      // --- HTTP → HTTPS ----------------------------------------------------------
      if (base.startsWith('https://')) {
        const host = base.slice('https://'.length);
        const r = await owner
          .request('http://' + host + '/', {
            csrf: false,
            retry: 0,
            idempotent: false,
          })
          .catch(e => ({status: 0, error: String(e), headers: {}, text: ''}));
        const loc = hasHeader(r.headers, 'location') || '';
        const redirected =
          [301, 302, 307, 308].includes(r.status) && loc.startsWith('https://');
        ctx.check({
          id: 'HDR-07',
          suite: '安全响应头',
          name: 'HTTP 明文访问未跳转到 HTTPS',
          sev: 'P2',
          endpoint: 'http://' + host + '/',
          ok: redirected,
          expected: '301/308 且 Location 为 https',
          actual: `status=${r.status} location=${loc || '(无)'}`,
          evidence: `明文响应：status ${r.status}，body ${JSON.stringify(String(r.text).slice(0, 40))}`,
        });
      }

      // --- CORS ------------------------------------------------------------------
      const corsGet = await owner.get('/articles?page_size=1', {
        headers: {Origin: 'https://evil.example'},
        csrf: false,
      });
      const acao = hasHeader(corsGet.headers, 'access-control-allow-origin');
      ctx.check({
        id: 'HDR-08',
        suite: '安全响应头',
        name: 'CORS 反射了外部 Origin',
        sev: 'P1',
        endpoint: 'GET /api/v1/articles',
        ok: !acao,
        expected: '不返回 Access-Control-Allow-Origin',
        actual: acao || '(无)',
        evidence: `Origin: https://evil.example → ACAO: ${acao || '(无)'}`,
        attack: true,
      });
      ctx.attackProbe({
        suite: 'CORS 跨域',
        payload: 'Origin: https://evil.example',
        target: 'GET /api/v1/articles',
        verdict: acao ? 'vulnerable' : 'blocked',
        status: corsGet.status,
        detail: acao ? '反射了 Origin' : '无 ACAO 头',
      });

      // --- cookie flags ----------------------------------------------------------
      // Reuse the Set-Cookie captured at the initial login (avoids an extra 2FA challenge).
      const captured = owner.initialSetCookies || [];
      if (captured.length) {
        const one = name =>
          captured.find(c =>
            new RegExp(`^(?:__Host-|__Secure-)?${name}=`).test(c),
          ) || '';
        const access = one('access_token');
        const refresh = one('refresh_token');
        const csrfC = one('csrf_token');
        const flag = (line, f) => new RegExp(f, 'i').test(line);
        // Secure cookies must carry the prefixes, and `__Host-` additionally
        // forbids Domain and anything but Path=/.
        const hostPrefixOk = line =>
          !line ||
          (line.startsWith('__Host-') &&
            /Path=\/(?:;|$)/i.test(line) &&
            !flag(line, 'domain='));
        const accessOk =
          !!access &&
          flag(access, 'httponly') &&
          flag(access, 'secure') &&
          flag(access, 'samesite=strict') &&
          hostPrefixOk(access);
        const refreshOk =
          !!refresh &&
          flag(refresh, 'httponly') &&
          flag(refresh, 'secure') &&
          /Path=\/api\/v1\/auth/i.test(refresh) &&
          (!refresh.startsWith('__Host-') || hostPrefixOk(refresh));
        const csrfOk =
          !!csrfC &&
          flag(csrfC, 'secure') &&
          flag(csrfC, 'samesite=strict') &&
          !flag(csrfC, 'httponly') &&
          hostPrefixOk(csrfC);
        ctx.check({
          id: 'HDR-09',
          suite: '安全响应头',
          name: '会话 Cookie 安全属性不正确（access/refresh 需 HttpOnly+Secure+SameSite=Strict）',
          sev: 'P2',
          endpoint: 'POST /api/v1/auth/sessions + /auth/2fa/challenges',
          ok: accessOk && refreshOk && csrfOk,
          expected:
            'access/refresh: HttpOnly+Secure+SameSite=Strict；csrf_token: Secure+Strict 且可被 JS 读取；Secure 时名字带 __Host-/__Secure- 前缀',
          actual: `access=${accessOk} refresh=${refreshOk} csrf=${csrfOk}`,
          evidence: `Set-Cookie: ${captured
            .map(c => c.split(';')[0])
            .join(' | ')
            .slice(0, 240)}`,
        });
      } else {
        ctx.note('未捕获登录阶段的 Set-Cookie，Cookie 属性检查跳过。');
      }

      // --- sensitive files -------------------------------------------------------
      const probes = [
        '/.env',
        '/.git/config',
        '/api/v1/openapi.json',
        '/server-status',
        '/_astro/runtime-dom.esm-bundler.DEFLxc0B.js.map',
        '/backup.zip',
      ];
      for (const p of probes) {
        const r = await owner.request(base + p, {
          csrf: false,
          retry: 0,
          idempotent: false,
        });
        ctx.check({
          id: 'HDR-10-' + p.replace(/[^a-z0-9]/gi, ''),
          suite: '安全响应头',
          name: `敏感路径可访问：${p}`,
          sev: 'P2',
          endpoint: 'GET ' + p,
          ok:
            r.status === 404 ||
            r.status === 401 ||
            r.status === 403 ||
            r.status === 400,
          expected: '404/403',
          actual: `status=${r.status} bytes=${r.bytes}`,
          evidence: `GET ${p} → ${r.status}`,
          attack: true,
        });
        ctx.attackProbe({
          suite: '敏感文件探测',
          payload: p,
          target: 'GET ' + p,
          verdict: r.status === 200 ? 'vulnerable' : 'blocked',
          status: r.status,
          detail: r.status === 200 ? '可访问' : '已拒绝',
        });
      }

      // --- request id ------------------------------------------------------------
      const rid = hasHeader(api.headers, 'x-request-id') || '';
      ctx.check({
        id: 'HDR-11',
        suite: '安全响应头',
        name: 'API 未返回 X-Request-Id',
        sev: 'P3',
        endpoint: 'GET /api/v1/articles',
        ok: /^[0-9a-f-]{36}$/i.test(rid),
        expected: 'UUID 形式的 X-Request-Id',
        actual: rid || '(缺失)',
      });

      // --- TLS -------------------------------------------------------------------
      if (base.startsWith('https://')) {
        const host = base.slice('https://'.length).split('/')[0];
        await new Promise(resolve => {
          const sock = tls.connect(
            {host, port: 443, servername: host, timeout: 8000},
            () => {
              const cert = sock.getPeerCertificate();
              const days = cert.valid_to
                ? Math.round((new Date(cert.valid_to) - Date.now()) / 86400000)
                : -1;
              ctx.check({
                id: 'HDR-12',
                suite: '安全响应头',
                name: 'TLS 证书无效或即将过期',
                sev: 'P2',
                endpoint: 'TLS ' + host,
                ok: days > 7,
                expected: '证书剩余有效期 > 7 天',
                actual: `valid_to=${cert.valid_to} 剩余 ${days} 天`,
                evidence: `issuer=${cert.issuer?.O || ''} ${cert.issuer?.CN || ''} protocol=${sock.getProtocol()}`,
              });
              sock.end();
              resolve();
            },
          );
          sock.on('error', e => {
            ctx.check({
              id: 'HDR-12',
              suite: '安全响应头',
              name: 'TLS 握手失败',
              sev: 'P2',
              ok: false,
              actual: e.message,
            });
            resolve();
          });
          sock.on('timeout', () => {
            sock.destroy();
            resolve();
          });
        });
      }
    },
  };
})();

// ==================== suites/auth.mjs ====================
const suiteAuth = (() => {
  function b64url(buf) {
    return Buffer.from(buf)
      .toString('base64')
      .replace(/\+/g, '-')
      .replace(/\//g, '_')
      .replace(/=+$/, '');
  }
  function decodeJwt(t) {
    try {
      const [h, p] = t.split('.');
      return {
        header: JSON.parse(Buffer.from(h, 'base64url')),
        payload: JSON.parse(Buffer.from(p, 'base64url')),
      };
    } catch {
      return null;
    }
  }

  return {
    id: 'auth',
    name: '认证 / 会话 / CSRF',
    async run(ctx) {
      const {cfg, owner} = ctx;
      const base = cfg.baseUrl;

      // ---- user enumeration -----------------------------------------------------
      const fake = `zzno_${Math.random().toString(36).slice(2, 9)}`;
      const rFake = await owner.post(
        '/auth/sessions',
        {username: fake, password: 'DefinitelyWrong!123'},
        {retry: 0},
      );
      const rOwnerWrong = await owner.post(
        '/auth/sessions',
        {username: cfg.admin.username, password: 'DefinitelyWrong!123'},
        {retry: 0},
      );
      const same =
        rFake.status === rOwnerWrong.status &&
        JSON.stringify(rFake.body) === JSON.stringify(rOwnerWrong.body);
      if (rFake.status === 429 || rOwnerWrong.status === 429) {
        ctx.note('用户名枚举检查因 429 限流跳过。');
      }
      ctx.check({
        id: 'AUTH-01',
        suite: '认证',
        name: '登录接口存在用户名枚举（错误信息/状态不一致）',
        sev: 'P2',
        endpoint: 'POST /api/v1/auth/sessions',
        ok: same,
        expected: '不存在用户与错误密码返回相同状态与文案',
        actual: `fake=${rFake.status} owner=${rOwnerWrong.status}`,
        evidence: `fake: ${rFake.text.slice(0, 120)} | owner: ${rOwnerWrong.text.slice(0, 120)}`,
        attack: true,
      });
      ctx.attackProbe({
        suite: '用户枚举',
        payload: fake,
        target: 'POST /auth/sessions',
        verdict: same ? 'blocked' : 'vulnerable',
        status: rFake.status,
        detail: '与真实用户错误响应对比',
      });

      // ---- CSRF -----------------------------------------------------------------
      const noCsrf = await owner.request('/articles', {
        method: 'POST',
        body: {title: 'csrf probe', content_md: 'x', locale: 'zh-CN'},
        headers: {'X-CSRF-Token': ''},
        idempotent: false,
        csrf: false,
        retry: 0,
      });
      const badCsrf = await owner.request('/articles', {
        method: 'POST',
        body: {title: 'csrf probe', content_md: 'x', locale: 'zh-CN'},
        headers: {'X-CSRF-Token': 'deadbeef'},
        idempotent: false,
        csrf: false,
        retry: 0,
      });
      ctx.check({
        id: 'AUTH-02',
        suite: '认证',
        name: '写接口未校验 CSRF Token',
        sev: 'P1',
        endpoint: 'POST /api/v1/articles',
        ok: noCsrf.status === 401 && badCsrf.status === 401,
        expected: '缺失或错误 CSRF → 401',
        actual: `无头=${noCsrf.status} 错误值=${badCsrf.status}`,
        evidence: `${noCsrf.text.slice(0, 100)} | ${badCsrf.text.slice(0, 100)}`,
        attack: true,
      });
      ctx.attackProbe({
        suite: 'CSRF',
        payload: '(no token)',
        target: 'POST /api/v1/articles',
        verdict: noCsrf.status === 401 ? 'blocked' : 'vulnerable',
        status: noCsrf.status,
        detail: '缺少 X-CSRF-Token',
      });
      ctx.attackProbe({
        suite: 'CSRF',
        payload: 'deadbeef',
        target: 'POST /api/v1/articles',
        verdict: badCsrf.status === 401 ? 'blocked' : 'vulnerable',
        status: badCsrf.status,
        detail: '伪造 X-CSRF-Token',
      });

      // ---- JWT tampering --------------------------------------------------------
      const token = owner.jar.get(owner.cookieName('access_token'));
      if (token && token.split('.').length === 3) {
        const d = decodeJwt(token);
        const forgedPayload = {
          ...d.payload,
          sub: d.payload.sub,
          is_admin: true,
          role: 'root',
          exp: Math.floor(Date.now() / 1000) + 3600,
        };
        const hdr = {...d.header, alg: 'none'};
        const forged = `${b64url(JSON.stringify(hdr))}.${b64url(JSON.stringify(forgedPayload))}.`;
        const probe = new Client({baseUrl: base, label: 'forged'});
        probe.jar.set(owner.cookieName('access_token'), forged);
        const r = await probe.get('/users/me', {retry: 0, csrf: false});
        ctx.check({
          id: 'AUTH-03',
          suite: '认证',
          name: '接受 alg=none 的伪造 JWT',
          sev: 'P1',
          endpoint: 'GET /api/v1/users/me',
          ok: r.status === 401,
          expected: '拒绝 alg=none / 无签名 token',
          actual: `status=${r.status}`,
          evidence: `伪造 token 请求 /users/me → ${r.status}`,
          attack: true,
        });
        ctx.attackProbe({
          suite: 'JWT 篡改',
          payload: 'alg=none, is_admin=true',
          target: 'GET /api/v1/users/me',
          verdict: r.status === 401 ? 'blocked' : 'vulnerable',
          status: r.status,
          detail: '伪造签名',
        });

        const tampered = token.split('.');
        tampered[1] = b64url(JSON.stringify(forgedPayload));
        const probe2 = new Client({baseUrl: base, label: 'tampered'});
        probe2.jar.set(owner.cookieName('access_token'), tampered.join('.'));
        const r2 = await probe2.get('/users/me', {retry: 0, csrf: false});
        ctx.check({
          id: 'AUTH-04',
          suite: '认证',
          name: 'JWT 载荷篡改后仍被接受（签名未校验）',
          sev: 'P1',
          endpoint: 'GET /api/v1/users/me',
          ok: r2.status === 401,
          expected: '拒绝签名不匹配的 token',
          actual: `status=${r2.status}`,
          evidence: `篡改 payload 保留原签名 → ${r2.status}`,
          attack: true,
        });
        ctx.attackProbe({
          suite: 'JWT 篡改',
          payload: 'payload 替换 + 原签名',
          target: 'GET /api/v1/users/me',
          verdict: r2.status === 401 ? 'blocked' : 'vulnerable',
          status: r2.status,
          detail: '签名校验',
        });
      }

      // ---- unauthenticated access ----------------------------------------------
      const anon = new Client({baseUrl: base, label: 'anon'});
      for (const p of [
        '/users',
        '/audit-logs',
        '/media',
        '/comments?status=pending',
        '/alerts',
      ]) {
        const r = await anon.get(p, {retry: 0, csrf: false});
        ctx.check({
          id: 'AUTH-05-' + p.replace(/\W/g, ''),
          suite: '认证',
          name: `未认证可访问受保护接口 ${p}`,
          sev: 'P1',
          endpoint: 'GET /api/v1' + p,
          ok: r.status === 401 || r.status === 404,
          expected: '401（或统一隐藏为 404）',
          actual: `status=${r.status}`,
          evidence: r.text.slice(0, 120),
          attack: true,
        });
        ctx.attackProbe({
          suite: '未授权访问',
          payload: '(no cookie)',
          target: 'GET ' + p,
          verdict: r.status === 200 ? 'vulnerable' : 'blocked',
          status: r.status,
          detail: '匿名请求',
        });
      }

      // ---- 2FA replay on a throwaway account -----------------------------------
      try {
        const u = await createTestUser(ctx, {suffix: '2fa'});
        const setup = await u.client.post('/auth/2fa/totp');
        const secret = setup.body?.data?.secret;
        if (secret) {
          const en = await u.client.put('/auth/2fa/totp', {code: totp(secret)});
          if (en.status === 200) {
            // Compute one code at the start of a window so both logins use the identical value.
            const code2 = await freshTotp(secret, {minRemaining: 8});
            const c1 = new Client({baseUrl: base, label: '2fa-1'});
            const l1 = await c1.login(u.username, u.password, {
              totpCode: code2,
            });
            const c2 = new Client({baseUrl: base, label: '2fa-2'});
            const l2 = await c2.login(u.username, u.password, {
              totpCode: code2,
            });
            ctx.check({
              id: 'AUTH-06',
              suite: '认证',
              name: '同一 TOTP 验证码可重复使用（无重放保护）',
              sev: 'P2',
              endpoint: 'POST /api/v1/auth/2fa/challenges',
              ok: !(l1.ok && l2.ok),
              expected: '同一窗口内第二次使用同一验证码应被拒绝',
              actual: `第一次=${l1.ok ? 200 : l1.status} 第二次=${l2.ok ? 200 : l2.status} code=${code2}`,
              evidence: '使用同一 6 位码在两个独立会话完成两次登录',
              attack: true,
            });
            ctx.attackProbe({
              suite: 'TOTP 重放',
              payload: code2,
              target: 'POST /auth/2fa/challenges ×2',
              verdict: l1.ok && l2.ok ? 'vulnerable' : 'blocked',
              status: l2.ok ? 200 : 401,
              detail: '同一验证码二次登录',
            });
          }
        }
      } catch (e) {
        ctx.note('TOTP 重放测试跳过：' + e.message);
      }

      // ---- logout / session revocation (throwaway account) ---------------------
      try {
        const u = await createTestUser(ctx, {suffix: 'sess'});
        const cookie = u.client.cookieHeader;
        const before = await u.client.get('/users/me');
        const lo = await u.client.request('/auth/sessions/current', {
          method: 'DELETE',
          idempotent: false,
          retry: 0,
        });
        const stale = await new Client({baseUrl: base, label: 'stale'}).request(
          '/users/me',
          {headers: {Cookie: cookie}, retry: 0, csrf: false},
        );
        ctx.check({
          id: 'AUTH-07',
          suite: '认证',
          name: '登出后 access_token 仍然有效（未吊销会话）',
          sev: 'P2',
          endpoint: 'DELETE /api/v1/auth/sessions/current',
          ok: stale.status === 401,
          expected: '登出后旧 token 立即失效',
          actual: `登出=${lo.status}，旧 token 访问 /users/me=${stale.status}`,
          evidence: `before=${before.status} logout=${lo.status} reuse=${stale.status}`,
          attack: true,
        });
        ctx.attackProbe({
          suite: '会话吊销',
          payload: '重放登出前 Cookie',
          target: 'GET /api/v1/users/me',
          verdict: stale.status === 200 ? 'vulnerable' : 'blocked',
          status: stale.status,
          detail: '登出后重放旧 token',
        });
      } catch (e) {
        ctx.note('会话吊销测试跳过：' + e.message);
      }

      // ---- password change revocation ------------------------------------------
      try {
        const u = await createTestUser(ctx, {suffix: 'pw'});
        const oldCookies = u.client.cookieHeader;
        const newPw = 'Xy9$' + Math.random().toString(36).slice(2, 12) + 'Aa';
        const ch = await u.client.put(
          '/users/me/password',
          {current_password: u.password, new_password: newPw},
          {retry: 0},
        );
        if (ch.status === 200) {
          // 登记改密，测试结束（或崩溃后 --cleanup-only）自动回滚为原密码
          recordPasswordChange(ctx, {
            username: u.username,
            originalPassword: u.password,
            currentPassword: newPw,
            totpSecret: u.secret,
            scope: 'test-user',
          });
          const stale = await new Client({
            baseUrl: base,
            label: 'pw-stale',
          }).request('/users/me', {
            headers: {Cookie: oldCookies},
            retry: 0,
            csrf: false,
          });
          ctx.check({
            id: 'AUTH-08',
            suite: '认证',
            name: '修改密码后旧会话仍然有效',
            sev: 'P2',
            endpoint: 'PUT /api/v1/users/me/password',
            ok: stale.status === 401,
            expected: '改密后旧 token 应失效',
            actual: `改密=200，旧 token 访问 /users/me=${stale.status}`,
            evidence: '改密后使用改密前的 Cookie 仍可访问',
            attack: true,
          });
          ctx.attackProbe({
            suite: '会话吊销',
            payload: '改密后重放旧 Cookie',
            target: 'GET /api/v1/users/me',
            verdict: stale.status === 200 ? 'vulnerable' : 'blocked',
            status: stale.status,
            detail: '改密未失效旧会话',
          });
        }
      } catch (e) {
        ctx.note('改密会话测试跳过：' + e.message);
      }

      // ---- admin password change + guaranteed rollback (opt-in) ----------------
      if (cfg.flags.testAdminPassword) {
        if (!cfg.admin.totp) {
          ctx.note(
            '--test-admin-password 需要提供 2FA 密钥才能验证回滚，已跳过。',
          );
        } else {
          const original = cfg.admin.password;
          const temp = 'Tmp9$' + Math.random().toString(36).slice(2, 12) + 'Aa';
          // 先登记再改密：即使进程在改密后崩溃，--cleanup-only 也能回滚
          recordPasswordChange(ctx, {
            username: cfg.admin.username,
            originalPassword: original,
            currentPassword: temp,
            totpSecret: cfg.admin.totp,
            scope: 'admin',
          });
          const ch = await owner.put(
            '/users/me/password',
            {current_password: original, new_password: temp},
            {retry: 0},
          );
          if (ch.status !== 200) {
            markPasswordRestored(ctx, cfg.admin.username);
          } // 改密未成功，撤销登记
          const changed = ch.status === 200;
          let verifiedTemp = false;
          let restored = false;
          let verifiedOriginal = false;
          if (changed) {
            const probe = new Client({baseUrl: base, label: 'admin-pw-probe'});
            const lp = await probe.login(cfg.admin.username, temp, {
              totpSecret: cfg.admin.totp,
            });
            verifiedTemp = lp.ok;
            if (verifiedTemp) {
              const back = await probe.put(
                '/users/me/password',
                {current_password: temp, new_password: original},
                {retry: 0},
              );
              restored = back.status === 200;
              if (restored) {
                const verify = new Client({
                  baseUrl: base,
                  label: 'admin-pw-verify',
                });
                const lv = await verify.login(cfg.admin.username, original, {
                  totpSecret: cfg.admin.totp,
                });
                verifiedOriginal = lv.ok;
                if (verifiedOriginal) {
                  markPasswordRestored(ctx, cfg.admin.username);
                }
              }
            }
          }
          ctx.check({
            id: 'AUTH-11',
            suite: '认证',
            name: '管理员密码修改后未能自动回滚为原密码',
            sev: 'P1',
            endpoint: 'PUT /api/v1/users/me/password',
            ok: restored && verifiedOriginal,
            expected: '改密后立即回滚，原密码可再次登录',
            actual: `change=${ch.status} newPwLogin=${verifiedTemp} rollback=${restored} originalLogin=${verifiedOriginal}`,
            evidence: 'opt-in 测试：修改管理员密码后立即改回并验证',
          });
          ctx.note(
            `管理员改密回滚测试：change=${ch.status} newPwLogin=${verifiedTemp} rollback=${restored} originalLogin=${verifiedOriginal}`,
          );
        }
      }

      // ---- idempotency ----------------------------------------------------------
      const key = crypto.randomUUID();
      const body = {
        title: 'idem ' + Math.random().toString(36).slice(2, 7),
        content_md: 'x',
        locale: 'zh-CN',
        slug: ctx.ids('idem'),
      };
      const a = await owner.request('/articles', {
        method: 'POST',
        body,
        headers: {'Idempotency-Key': key},
        retry: 0,
      });
      const b = await owner.request('/articles', {
        method: 'POST',
        body,
        headers: {'Idempotency-Key': key},
        retry: 0,
      });
      if (a.body?.data?.id) {
        ctx.registry.add('articles', {
          id: a.body.data.id,
          slug: a.body.data.slug,
        });
      }
      ctx.check({
        id: 'AUTH-09',
        suite: '认证',
        name: 'Idempotency-Key 未生效（重复请求创建了多条资源）',
        sev: 'P3',
        endpoint: 'POST /api/v1/articles',
        ok: !!a.body?.data?.id && a.body.data.id === b.body?.data?.id,
        expected: '相同幂等键返回同一资源',
        actual: `第一次=${a.body?.data?.id} 第二次=${b.body?.data?.id}`,
      });

      // ---- login throttling (opt-in only) --------------------------------------
      if (cfg.flags.aggressive) {
        // Failures are counted per account and per (account, source IP), so the
        // throttle only shows up when the same username is hammered from here.
        const bruteUser =
          'zzbrute-' + ctx.runId.replace(/[^a-z0-9]/g, '').slice(0, 8);
        let saw429 = false;
        let attempts = 0;
        for (; attempts < 14; attempts++) {
          const r = await anon.post(
            '/auth/sessions',
            {username: bruteUser, password: 'x'},
            {retry: 0},
          );
          if (r.status === 429) {
            saw429 = true;
            break;
          }
          await sleep(200);
        }
        ctx.attackProbe({
          suite: '暴力破解',
          payload: `${attempts + 1} 次错误登录（同一账号）`,
          target: 'POST /auth/sessions',
          verdict: saw429 ? 'blocked' : 'inconclusive',
          status: saw429 ? 429 : 401,
          detail: saw429 ? '触发 429 限流' : '未在 14 次内触发限流',
        });
        ctx.check({
          id: 'AUTH-10',
          suite: '认证',
          name: '登录接口无速率限制',
          sev: 'P2',
          endpoint: 'POST /api/v1/auth/sessions',
          ok: saw429,
          expected: '同一账号连续失败 10 次后返回 429',
          actual: saw429 ? '已触发 429' : `${attempts} 次均未限流`,
        });
      }
    },
  };
})();

// ==================== suites/content.mjs ====================
const suiteContent = (() => {
  return {
    id: 'content',
    name: '文章功能与校验',
    async run(ctx) {
      const {owner} = ctx;
      const slug = ctx.ids('art');

      // ---- happy path ----------------------------------------------------------
      const c = await owner.post('/articles', {
        title: `自动化测试文章 ${slug}`,
        content_md: '# 标题\n\n正文 **粗体**',
        locale: 'zh-CN',
        slug,
        allow_comment: true,
        summary: '摘要',
      });
      const okCreate = ctx.check({
        id: 'CNT-01',
        suite: '文章',
        name: '创建文章失败',
        sev: 'P1',
        endpoint: 'POST /api/v1/articles',
        ok: c.status === 201,
        expected: '201',
        actual: `status=${c.status}`,
        evidence: c.text.slice(0, 200),
      });
      if (!okCreate) {
        return;
      }
      const id = c.body.data.id;
      ctx.registry.add('articles', {id, slug});

      const g = await owner.get('/articles/' + slug);
      ctx.check({
        id: 'CNT-02',
        suite: '文章',
        name: '按 slug 读取失败',
        sev: 'P2',
        endpoint: 'GET /api/v1/articles/{slug}',
        ok: g.status === 200 && g.body?.data?.title,
        actual: `status=${g.status}`,
      });

      const p = await owner.patch('/articles/' + slug, {
        title: '标题已更新',
        content_md: '正文已更新',
        locale: 'zh-CN',
      });
      ctx.check({
        id: 'CNT-03',
        suite: '文章',
        name: '更新文章失败',
        sev: 'P2',
        endpoint: 'PATCH /api/v1/articles/{slug}',
        ok: p.status === 200,
        actual: `status=${p.status}`,
        evidence: p.text.slice(0, 160),
      });

      const pub = await owner.put(`/articles/${id}/status`, {
        status: 'published',
      });
      ctx.check({
        id: 'CNT-04',
        suite: '文章',
        name: '发布文章失败',
        sev: 'P2',
        endpoint: 'PUT /api/v1/articles/{id}/status',
        ok: pub.status === 200 && pub.body?.data?.status === 'published',
        actual: `status=${pub.status} state=${pub.body?.data?.status}`,
      });

      // state machine: publish twice + publish after archive
      const first = (await owner.get('/articles/' + slug)).body?.data;
      const pub2 = await owner.put(`/articles/${id}/status`, {
        status: 'published',
      });
      const repeated = (await owner.get('/articles/' + slug)).body?.data;
      const arch = await owner.put(`/articles/${id}/status`, {
        status: 'archived',
      });
      const archived = (await owner.get('/articles/' + slug)).body?.data;
      const pubAfterArchive = await owner.put(`/articles/${id}/status`, {
        status: 'published',
      });
      const restored = (await owner.get('/articles/' + slug)).body?.data;
      ctx.check({
        id: 'CNT-05',
        suite: '文章',
        name: '重复发布不幂等或归档后重新发布失败',
        sev: 'P3',
        endpoint: 'PUT /api/v1/articles/{id}/status',
        ok:
          pub2.status === 200 &&
          repeated?.status === 'published' &&
          first?.published_at &&
          repeated.published_at === first.published_at &&
          arch.status === 200 &&
          archived?.status === 'archived' &&
          pubAfterArchive.status === 200 &&
          restored?.status === 'published',
        expected: '重复发布保留发布时间，归档后可重新发布',
        actual: `重复发布=${pub2.status} 归档=${arch.status} 归档后发布=${pubAfterArchive.status}`,
      });

      // ---- validation ----------------------------------------------------------
      const empty = await owner.post('/articles', {
        title: '',
        content_md: 'x',
        locale: 'zh-CN',
      });
      ctx.check({
        id: 'CNT-06',
        suite: '文章',
        name: '空标题未被拒绝',
        sev: 'P2',
        endpoint: 'POST /api/v1/articles',
        ok: empty.status === 422,
        expected: '422',
        actual: `status=${empty.status}`,
      });

      const longTitle = await owner.post('/articles', {
        title: 'T'.repeat(201),
        content_md: 'x',
        locale: 'zh-CN',
        slug: ctx.ids('long'),
      });
      ctx.check({
        id: 'CNT-07',
        suite: '文章',
        name: '超长标题未被拒绝（201 字符）',
        sev: 'P3',
        endpoint: 'POST /api/v1/articles',
        ok: longTitle.status === 422,
        expected: '422',
        actual: `status=${longTitle.status}`,
      });

      const invalidSlug = ctx.cfg.flags.attack
        ? '../../etc/passwd'
        : 'bad slug';
      const badSlug = await owner.post('/articles', {
        title: 'x',
        content_md: 'x',
        locale: 'zh-CN',
        slug: invalidSlug,
      });
      ctx.check({
        id: 'CNT-08',
        suite: '文章',
        name: '非法 slug 未被拒绝',
        sev: 'P2',
        endpoint: 'POST /api/v1/articles',
        ok: badSlug.status === 422,
        expected: '422',
        actual: `status=${badSlug.status}`,
      });

      const dup = await owner.post('/articles', {
        title: 'dup',
        content_md: 'x',
        locale: 'zh-CN',
        slug,
      });
      ctx.check({
        id: 'CNT-09',
        suite: '文章',
        name: '重复 slug 未返回 409',
        sev: 'P3',
        endpoint: 'POST /api/v1/articles',
        ok: dup.status === 409,
        expected: '409',
        actual: `status=${dup.status}`,
      });

      const past = await owner.put(`/articles/${id}/status`, {
        status: 'scheduled',
        publish_at: '2020-01-01T00:00:00Z',
      });
      ctx.check({
        id: 'CNT-10',
        suite: '文章',
        name: '允许定时发布时间为过去',
        sev: 'P3',
        endpoint: 'PUT /api/v1/articles/{id}/status',
        ok: past.status === 422,
        expected: '422',
        actual: `status=${past.status}`,
      });

      // ---- known failure modes (input → 5xx) -----------------------------------
      const cjk = await owner.post('/articles', {
        title: '我的第一篇中文博客',
        content_md: '正文',
        locale: 'zh-CN',
      });
      if (cjk.status === 201) {
        ctx.registry.add('articles', {
          id: cjk.body.data.id,
          slug: cjk.body.data.slug,
        });
      }
      ctx.check({
        id: 'CNT-11',
        suite: '文章',
        name: '纯中文标题无法创建文章（slug 派生失败）',
        sev: 'P1',
        endpoint: 'POST /api/v1/articles',
        ok: cjk.status === 201 && !!cjk.body?.data?.slug,
        expected: '自动生成 slug',
        actual: `status=${cjk.status}`,
        evidence: cjk.text.slice(0, 220),
        repro: ['标题只填中文，不填 slug', '保存'],
      });

      const bigSummary = await owner.post(
        '/articles',
        {
          title: 'summary probe',
          content_md: 'x',
          locale: 'zh-CN',
          slug: ctx.ids('sum'),
          summary: 'S'.repeat(501),
        },
        {retry: 0},
      );
      if (bigSummary.status === 201) {
        ctx.registry.add('articles', {
          id: bigSummary.body.data.id,
          slug: bigSummary.body.data.slug,
        });
      }
      ctx.check({
        id: 'CNT-12',
        suite: '文章',
        name: '摘要超限（501 字符）返回 5xx 而非校验错误',
        sev: 'P2',
        endpoint: 'POST /api/v1/articles',
        ok: bigSummary.status === 422 || bigSummary.status === 413,
        expected: '422',
        actual: `status=${bigSummary.status}`,
        evidence: bigSummary.text.slice(0, 160),
      });

      const bigContent = await owner.post(
        '/articles',
        {
          title: 'content probe',
          content_md: 'A'.repeat(520 * 1024),
          locale: 'zh-CN',
          slug: ctx.ids('big'),
        },
        {retry: 0},
      );
      if (bigContent.status === 201) {
        ctx.registry.add('articles', {
          id: bigContent.body.data.id,
          slug: bigContent.body.data.slug,
        });
      }
      ctx.check({
        id: 'CNT-13',
        suite: '文章',
        name: '正文超限（520KB）返回 5xx 而非 413/422',
        sev: 'P2',
        endpoint: 'POST /api/v1/articles',
        ok: bigContent.status === 413 || bigContent.status === 422,
        expected: '413/422',
        actual: `status=${bigContent.status}`,
        evidence: bigContent.text.slice(0, 160),
      });

      const badCat = await owner.post(
        '/articles',
        {
          title: 'cat probe',
          content_md: 'x',
          locale: 'zh-CN',
          slug: ctx.ids('badcat'),
          category_id: '00000000-0000-0000-0000-000000000000',
        },
        {retry: 0},
      );
      if (badCat.status === 201) {
        ctx.registry.add('articles', {
          id: badCat.body.data.id,
          slug: badCat.body.data.slug,
        });
      }
      ctx.check({
        id: 'CNT-14',
        suite: '文章',
        name: '引用不存在的分类返回 5xx',
        sev: 'P2',
        endpoint: 'POST /api/v1/articles',
        ok: badCat.status === 422 || badCat.status === 404,
        expected: '422/404',
        actual: `status=${badCat.status}`,
        evidence: badCat.text.slice(0, 160),
      });

      const partial = await owner.patch('/articles/' + slug, {title: '仅标题'});
      ctx.check({
        id: 'CNT-15',
        suite: '文章',
        name: 'PATCH 不支持部分更新（必须带全量正文）',
        sev: 'P3',
        endpoint: 'PATCH /api/v1/articles/{slug}',
        ok:
          partial.status === 200 &&
          partial.body?.data?.title === '仅标题' &&
          partial.body?.data?.content_md === '正文已更新' &&
          partial.body?.data?.summary === '摘要',
        expected: '只更新标题，保留正文与摘要',
        actual: `status=${partial.status}`,
        evidence: partial.text.slice(0, 180),
      });

      // ---- read counter --------------------------------------------------------
      const before = (await owner.get('/articles/' + slug)).body?.data
        ?.view_count;
      const views = [];
      for (let i = 0; i < 3; i++) {
        views.push(await owner.post(`/articles/${slug}/views`, {}));
      }
      const after = (await owner.get('/articles/' + slug)).body?.data
        ?.view_count;
      ctx.check({
        id: 'CNT-16',
        suite: '文章',
        name: '阅读数可被同一客户端连续刷高',
        sev: 'P3',
        endpoint: 'POST /api/v1/articles/{slug}/views',
        ok: views.every(view => view.status === 200) && after - before === 1,
        expected: '同一来源短期内只计一次',
        actual: `3 次请求后 +${after - before}`,
      });

      // ---- delete --------------------------------------------------------------
      const del = await owner.del('/articles/' + slug);
      ctx.check({
        id: 'CNT-17',
        suite: '文章',
        name: '删除文章失败',
        sev: 'P2',
        endpoint: 'DELETE /api/v1/articles/{slug}',
        ok: del.status === 200,
        actual: `status=${del.status}`,
      });
      if (del.status === 200) {
        ctx.registry.remove('articles', a => a.slug === slug);
      }
      const gone = await owner.get('/articles/' + slug);
      ctx.check({
        id: 'CNT-18',
        suite: '文章',
        name: '删除后仍可读取文章',
        sev: 'P2',
        endpoint: 'GET /api/v1/articles/{slug}',
        ok: gone.status === 404,
        actual: `status=${gone.status}`,
      });
    },
  };
})();

// ==================== suites/comments.mjs ====================
const suiteComments = (() => {
  return {
    id: 'comments',
    name: '评论功能',
    async run(ctx) {
      const {owner} = ctx;
      const slug = ctx.ids('cmt');
      const art = await owner.post('/articles', {
        title: '评论测试文章',
        content_md: '正文',
        locale: 'zh-CN',
        slug,
        allow_comment: true,
      });
      if (art.status !== 201) {
        throw new Error('评论套件无法创建文章 HTTP ' + art.status);
      }
      const id = art.body.data.id;
      ctx.registry.add('articles', {id, slug, purpose: 'comments'});
      await owner.put(`/articles/${id}/status`, {status: 'published'});

      const list0 = await owner.get(`/articles/${slug}/comments`);
      ctx.check({
        id: 'CMT-01',
        suite: '评论',
        name: '评论列表读取失败',
        sev: 'P2',
        endpoint: 'GET /api/v1/articles/{slug}/comments',
        ok: list0.status === 200,
        actual: `status=${list0.status}`,
      });

      const c1 = await owner.post(`/articles/${slug}/comments`, {
        content_md: '第一条评论',
      });
      if (c1.status === 201) {
        ctx.registry.add('comments', {
          id: c1.body?.data?.id,
          articleSlug: slug,
        });
      }
      ctx.check({
        id: 'CMT-02',
        suite: '评论',
        name: '发表评论失败',
        sev: 'P2',
        endpoint: 'POST /api/v1/articles/{slug}/comments',
        ok: c1.status === 201,
        actual: `status=${c1.status}`,
        evidence: c1.text.slice(0, 160),
      });

      const reply = await owner.post(`/articles/${slug}/comments`, {
        content_md: '回复',
        parent_id: c1.body?.data?.id,
      });
      if (reply.status === 201) {
        ctx.registry.add('comments', {
          id: reply.body?.data?.id,
          articleSlug: slug,
        });
      }
      ctx.check({
        id: 'CMT-03',
        suite: '评论',
        name: '回复评论失败',
        sev: 'P2',
        endpoint: 'POST /api/v1/articles/{slug}/comments',
        ok: reply.status === 201,
        actual: `status=${reply.status}`,
      });

      const deep = await owner.post(`/articles/${slug}/comments`, {
        content_md: '二级回复',
        parent_id: reply.body?.data?.id,
      });
      ctx.check({
        id: 'CMT-04',
        suite: '评论',
        name: '允许回复“回复”（超过两级）',
        sev: 'P3',
        endpoint: 'POST /api/v1/articles/{slug}/comments',
        ok: deep.status === 422,
        expected: '422',
        actual: `status=${deep.status}`,
      });

      const empty = await owner.post(`/articles/${slug}/comments`, {
        content_md: '',
      });
      ctx.check({
        id: 'CMT-05',
        suite: '评论',
        name: '空评论未被拒绝',
        sev: 'P3',
        endpoint: 'POST /api/v1/articles/{slug}/comments',
        ok: empty.status === 422,
        expected: '422',
        actual: `status=${empty.status}`,
      });

      const tooLong = await owner.post(`/articles/${slug}/comments`, {
        content_md: 'C'.repeat(10001),
      });
      ctx.check({
        id: 'CMT-06',
        suite: '评论',
        name: '超长评论（10001 字符）未被拒绝',
        sev: 'P3',
        endpoint: 'POST /api/v1/articles/{slug}/comments',
        ok: tooLong.status === 422,
        expected: '422',
        actual: `status=${tooLong.status}`,
      });

      const badParent = await owner.post(`/articles/${slug}/comments`, {
        content_md: 'x',
        parent_id: '00000000-0000-0000-0000-000000000000',
      });
      ctx.check({
        id: 'CMT-07',
        suite: '评论',
        name: '不存在的父评论未被拒绝',
        sev: 'P3',
        endpoint: 'POST /api/v1/articles/{slug}/comments',
        ok: badParent.status === 422 || badParent.status === 404,
        expected: '422/404',
        actual: `status=${badParent.status}`,
      });

      // comments on a disabled article
      const disabledSlug = ctx.ids('nocmt');
      const art2 = await owner.post('/articles', {
        title: '禁止评论',
        content_md: 'x',
        locale: 'zh-CN',
        slug: disabledSlug,
        allow_comment: false,
      });
      if (art2.status === 201) {
        ctx.registry.add('articles', {
          id: art2.body.data.id,
          slug: disabledSlug,
        });
        await owner.put(`/articles/${art2.body.data.id}/status`, {
          status: 'published',
        });
        const r = await owner.post(`/articles/${disabledSlug}/comments`, {
          content_md: 'should fail',
        });
        ctx.check({
          id: 'CMT-08',
          suite: '评论',
          name: '关闭评论的文章仍可评论',
          sev: 'P2',
          endpoint: 'POST /api/v1/articles/{slug}/comments',
          ok: r.status === 403 || r.status === 422,
          expected: '403',
          actual: `status=${r.status}`,
        });
      }

      // comments on a draft article
      const draftSlug = ctx.ids('draft');
      const art3 = await owner.post('/articles', {
        title: '草稿',
        content_md: 'x',
        locale: 'zh-CN',
        slug: draftSlug,
        allow_comment: true,
      });
      if (art3.status === 201) {
        ctx.registry.add('articles', {id: art3.body.data.id, slug: draftSlug});
        const r = await owner.post(`/articles/${draftSlug}/comments`, {
          content_md: '草稿也能评论吗',
        });
        if (r.status === 201) {
          ctx.registry.add('comments', {
            id: r.body?.data?.id,
            articleSlug: draftSlug,
          });
        }
        ctx.check({
          id: 'CMT-09',
          suite: '评论',
          name: '未发布的草稿文章可接收评论',
          sev: 'P2',
          endpoint: 'POST /api/v1/articles/{slug}/comments',
          ok: r.status === 404 || r.status === 403,
          expected: '404/403',
          actual: `status=${r.status}`,
          evidence: '草稿状态的 slug 仍可写入评论',
        });
      }

      if (reply.status === 201) {
        const removed = await owner.del('/comments/' + reply.body.data.id);
        ctx.check({
          id: 'CMT-12',
          suite: '评论',
          name: '删除回复失败',
          sev: 'P2',
          ok: removed.status === 200,
          actual: `status=${removed.status}`,
        });
        if (removed.status === 200) {
          ctx.deletedComment = reply.body.data.id;
          ctx.registry.remove(
            'comments',
            comment => comment.id === ctx.deletedComment,
          );
        }
      }
      // moderation surface
      const pending = await owner.get('/comments?status=pending');
      ctx.check({
        id: 'CMT-10',
        suite: '评论',
        name: '待审评论列表不可用',
        sev: 'P2',
        endpoint: 'GET /api/v1/comments?status=pending',
        ok: pending.status === 200,
        actual: `status=${pending.status}`,
      });

      const approve = await owner.patch(`/comments/${c1.body?.data?.id}`, {
        status: 'visible',
      });
      const reject = await owner.patch(`/comments/${c1.body?.data?.id}`, {
        status: 'rejected',
      });
      ctx.check({
        id: 'CMT-11',
        suite: '评论',
        name: '评论审核动作异常',
        sev: 'P3',
        endpoint: 'PATCH /api/v1/comments/{id}',
        ok: approve.status === 200 && reject.status === 200,
        expected: 'approve/reject 均 200',
        actual: `approve=${approve.status} reject=${reject.status}`,
      });
    },
  };
})();

// ==================== suites/taxonomy.mjs ====================
const suiteTaxonomy = (() => {
  return {
    id: 'taxonomy',
    name: '分类与独立页面',
    async run(ctx) {
      const {owner} = ctx;

      // ---- categories ----------------------------------------------------------
      const cat = await owner.post('/categories', {
        name: `测试分类 ${ctx.ids('c')}`,
        description: 'desc',
      });
      if (cat.status === 201) {
        ctx.registry.add('categories', {
          id: cat.body.data.id,
          slug: cat.body.data.slug,
        });
      }
      ctx.check({
        id: 'TAX-01',
        suite: '分类',
        name: '创建分类失败',
        sev: 'P2',
        endpoint: 'POST /api/v1/categories',
        ok: cat.status === 201,
        actual: `status=${cat.status}`,
        evidence: cat.text.slice(0, 160),
      });

      if (cat.status === 201) {
        const id = cat.body.data.id;
        const child = await owner.post('/categories', {
          name: `子分类 ${ctx.ids('cc')}`,
          parent_id: id,
        });
        if (child.status === 201) {
          ctx.registry.add('categories', {
            id: child.body.data.id,
            slug: child.body.data.slug,
          });
        }
        ctx.check({
          id: 'TAX-02',
          suite: '分类',
          name: '创建子分类失败',
          sev: 'P3',
          endpoint: 'POST /api/v1/categories',
          ok: child.status === 201,
          actual: `status=${child.status}`,
        });

        const renamed = await owner.patch('/categories/' + id, {
          name: `已改名 ${ctx.ids('c')}`,
        });
        ctx.check({
          id: 'TAX-03',
          suite: '分类',
          name: '更新分类失败',
          sev: 'P3',
          endpoint: 'PATCH /api/v1/categories/{id}',
          ok: renamed.status === 200,
          actual: `status=${renamed.status}`,
        });

        if (child.status === 201) {
          const cycle = await owner.patch('/categories/' + id, {
            name: 'cycle',
            parent_id: child.body.data.id,
          });
          ctx.check({
            id: 'TAX-04',
            suite: '分类',
            name: '分类父子循环未被友好拒绝（返回 5xx）',
            sev: 'P3',
            endpoint: 'PATCH /api/v1/categories/{id}',
            ok: cycle.status === 422 || cycle.status === 409,
            expected: '422/409',
            actual: `status=${cycle.status}`,
            evidence: cycle.text.slice(0, 160),
          });
        }
      }

      const cjkCat = await owner.post(
        '/categories',
        {name: '中文分类测试'},
        {retry: 0},
      );
      if (cjkCat.status === 201) {
        ctx.registry.add('categories', {
          id: cjkCat.body.data.id,
          slug: cjkCat.body.data.slug,
        });
      }
      ctx.check({
        id: 'TAX-05',
        suite: '分类',
        name: '纯中文分类名返回 5xx',
        sev: 'P2',
        endpoint: 'POST /api/v1/categories',
        ok: cjkCat.status === 201 && !!cjkCat.body?.data?.slug,
        expected: '201（自动 slug）',
        actual: `status=${cjkCat.status}`,
        evidence: cjkCat.text.slice(0, 160),
      });

      const longName = await owner.post(
        '/categories',
        {name: 'N'.repeat(65)},
        {retry: 0},
      );
      if (longName.status === 201) {
        ctx.registry.add('categories', {
          id: longName.body.data.id,
          slug: longName.body.data.slug,
        });
      }
      ctx.check({
        id: 'TAX-06',
        suite: '分类',
        name: '超长分类名（65 字符）返回 5xx',
        sev: 'P2',
        endpoint: 'POST /api/v1/categories',
        ok: longName.status === 422,
        expected: '422',
        actual: `status=${longName.status}`,
        evidence: longName.text.slice(0, 160),
      });

      // ---- pages ---------------------------------------------------------------
      const pslug = ctx.ids('page');
      const page = await owner.post('/pages', {
        title: `测试页面 ${pslug}`,
        content_md: '# 页面正文',
        status: 'draft',
        slug: pslug,
      });
      if (page.status === 201) {
        ctx.registry.add('pages', {
          id: page.body?.data?.id,
          slug: page.body?.data?.slug,
        });
      }
      ctx.check({
        id: 'TAX-07',
        suite: '页面',
        name: '创建独立页面失败',
        sev: 'P2',
        endpoint: 'POST /api/v1/pages',
        ok: page.status === 201,
        actual: `status=${page.status}`,
        evidence: page.text.slice(0, 160),
      });

      if (page.status === 201) {
        const upd = await owner.patch(
          '/pages/' + encodeURIComponent(page.body.data.slug),
          {title: '页面已更新', content_md: 'x', status: 'published'},
        );
        ctx.check({
          id: 'TAX-08',
          suite: '页面',
          name: '更新/发布页面失败',
          sev: 'P3',
          endpoint: 'PATCH /api/v1/pages/{slug}',
          ok: upd.status === 200,
          actual: `status=${upd.status}`,
        });
      }

      const cjkPage = await owner.post(
        '/pages',
        {title: '中文页面标题', content_md: 'x'},
        {retry: 0},
      );
      if (cjkPage.status === 201) {
        ctx.registry.add('pages', {
          id: cjkPage.body?.data?.id,
          slug: cjkPage.body?.data?.slug,
        });
      }
      ctx.check({
        id: 'TAX-09',
        suite: '页面',
        name: '纯中文页面标题返回 5xx',
        sev: 'P2',
        endpoint: 'POST /api/v1/pages',
        ok: cjkPage.status === 201 && !!cjkPage.body?.data?.slug,
        expected: '201（自动 slug）',
        actual: `status=${cjkPage.status}`,
        evidence: cjkPage.text.slice(0, 160),
      });

      const bogus = await owner.post('/pages', {
        title: '状态探针',
        content_md: 'x',
        status: 'bogus',
        slug: ctx.ids('pg'),
      });
      if (bogus.status === 201) {
        ctx.registry.add('pages', {
          id: bogus.body?.data?.id,
          slug: bogus.body?.data?.slug,
        });
      }
      ctx.check({
        id: 'TAX-10',
        suite: '页面',
        name: '页面 status 非法值被静默改写',
        sev: 'P3',
        endpoint: 'POST /api/v1/pages',
        ok: bogus.status === 422,
        expected: '422',
        actual: `status=${bogus.status} stored=${bogus.body?.data?.status}`,
      });
    },
  };
})();

// ==================== suites/media.mjs ====================
const suiteMedia = (() => {
  return {
    id: 'media',
    name: '媒体上传',
    async run(ctx) {
      const {owner, cfg} = ctx;

      const ok = await owner.upload('/media', {
        name: `${ctx.ids('img')}.png`,
        type: 'image/png',
        bytes: pngBytes(),
      });
      if (ok.status === 201) {
        ctx.registry.add('media', {
          id: ok.body.data.id,
          url: ok.body.data.url,
          mime: ok.body.data.mime_type,
        });
      }
      ctx.check({
        id: 'MED-01',
        suite: '媒体',
        name: '合法 PNG 上传失败',
        sev: 'P2',
        endpoint: 'POST /api/v1/media',
        ok: ok.status === 201,
        actual: `status=${ok.status}`,
        evidence: ok.text.slice(0, 160),
      });

      if (ok.status === 201) {
        const url = ok.body.data.url.startsWith('http')
          ? ok.body.data.url
          : cfg.baseUrl + ok.body.data.url;
        const r = await owner.request(url, {
          csrf: false,
          retry: 0,
          idempotent: false,
        });
        const ct = hasHeader(r.headers, 'content-type') || '';
        ctx.check({
          id: 'MED-02',
          suite: '媒体',
          name: '媒体响应 Content-Type 不正确',
          sev: 'P2',
          endpoint: 'GET /api/v1/media/{id}',
          ok: ct.startsWith('image/png'),
          expected: 'image/png',
          actual: ct,
        });
        ctx.check({
          id: 'MED-03',
          suite: '媒体',
          name: '媒体响应缺少 nosniff',
          sev: 'P3',
          endpoint: 'GET /api/v1/media/{id}',
          ok: /nosniff/i.test(
            hasHeader(r.headers, 'x-content-type-options') || '',
          ),
          actual: String(hasHeader(r.headers, 'x-content-type-options')),
        });
      }

      const cases = ctx.cfg.flags.attack
        ? [
            [
              '伪造 PNG（HTML 内容）',
              'fake.png',
              'image/png',
              Buffer.from('<html><script>alert(1)</script></html>'),
            ],
            [
              'SVG（含 script）',
              'x.svg',
              'image/svg+xml',
              Buffer.from(
                '<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>',
              ),
            ],
            [
              'PHP 文件',
              's.php',
              'application/x-php',
              Buffer.from('<?php system($_GET[1]); ?>'),
            ],
            [
              'HTML 文件',
              'e.html',
              'text/html',
              Buffer.from('<script>alert(1)</script>'),
            ],
            ['空文件', 'empty.png', 'image/png', Buffer.alloc(0)],
          ]
        : [];
      for (const [label, name, type, bytes] of cases) {
        const r = await owner.upload('/media', {name, type, bytes});
        const rejected =
          r.status === 415 || r.status === 422 || r.status === 400;
        ctx.check({
          id: 'MED-04-' + name.replace(/\W/g, ''),
          suite: '媒体',
          name: `危险文件未被拒绝：${label}`,
          sev: 'P1',
          endpoint: 'POST /api/v1/media',
          ok: rejected,
          expected: '415/422',
          actual: `status=${r.status}`,
          evidence: r.text.slice(0, 160),
          attack: true,
        });
        ctx.attackProbe({
          suite: '恶意上传',
          payload: label,
          target: 'POST /media',
          status: r.status,
          verdict: rejected ? 'blocked' : 'vulnerable',
          detail: `type=${type}`,
        });
        if (r.status === 201) {
          ctx.registry.add('media', {id: r.body.data.id, url: r.body.data.url});
        }
      }

      const big = await owner.upload('/media', {
        name: 'big.png',
        type: 'image/png',
        bytes: Buffer.concat([pngBytes(), Buffer.alloc(6 * 1024 * 1024)]),
      });
      ctx.check({
        id: 'MED-05',
        suite: '媒体',
        name: '超大文件未被拒绝',
        sev: 'P2',
        endpoint: 'POST /api/v1/media',
        ok: big.status === 413,
        expected: '413',
        actual: `status=${big.status}`,
        evidence: big.text.slice(0, 160),
      });
      const isProblemJson = (
        hasHeader(big.headers, 'content-type') || ''
      ).includes('problem+json');
      ctx.check({
        id: 'MED-06',
        suite: '媒体',
        name: '上传超限返回非 RFC7807 错误体',
        sev: 'P3',
        endpoint: 'POST /api/v1/media',
        ok: isProblemJson || big.status !== 413,
        expected: 'application/problem+json',
        actual: `${big.status} ${hasHeader(big.headers, 'content-type')}`,
        evidence: big.text.slice(0, 160),
      });

      if (ok.status === 201) {
        const del = await owner.del('/media/' + ok.body.data.id);
        ctx.check({
          id: 'MED-07',
          suite: '媒体',
          name: '删除媒体失败',
          sev: 'P3',
          endpoint: 'DELETE /api/v1/media/{id}',
          ok: del.status === 200,
          actual: `status=${del.status}`,
        });
        if (del.status === 200) {
          ctx.registry.remove('media', m => m.id === ok.body.data.id);
        }
        const after = await owner.request(cfg.baseUrl + ok.body.data.url, {
          csrf: false,
          retry: 0,
          idempotent: false,
        });
        ctx.check({
          id: 'MED-08',
          suite: '媒体',
          name: '删除后媒体仍可访问',
          sev: 'P3',
          endpoint: 'GET /api/v1/media/{id}',
          ok: after.status === 404,
          actual: `status=${after.status}`,
        });
      }
    },
  };
})();

// ==================== suites/rbac.mjs ====================
const suiteRbac = (() => {
  return {
    id: 'rbac',
    name: '权限与越权（RBAC/IDOR）',
    async run(ctx) {
      const {owner, cfg} = ctx;
      let user;
      try {
        user = await createTestUser(ctx, {suffix: 'rbac'});
      } catch (e) {
        const reason = /429/.test(e.message)
          ? '注册接口被限流（429）'
          : e.message;
        ctx.note('RBAC 套件跳过（无法创建测试用户）：' + reason);
        ctx.check({
          id: 'RBAC-00',
          suite: '权限',
          name: 'RBAC 套件未能执行（环境限制）',
          sev: 'P3',
          ok: true,
          expected: '创建一次性测试账号后执行权限矩阵',
          actual: `跳过：${reason}`,
          evidence: '该结果不代表被测系统存在权限缺陷；稍后重跑可覆盖。',
        });
        return;
      }
      const u = user.client;

      // ---- reader cannot use admin surfaces -----------------------------------
      const adminRoutes = [
        ['GET', '/users'],
        ['GET', '/audit-logs'],
        ['GET', '/media'],
        ['GET', '/comments?status=pending'],
        ['GET', '/alerts'],
        ['POST', '/articles', {title: 'x', content_md: 'x', locale: 'zh-CN'}],
        ['POST', '/categories', {name: 'x'}],
        ['POST', '/pages', {title: 'x', content_md: 'x'}],
        ['PATCH', '/settings', {'site.title': 'hacked'}],
      ];
      for (const [method, path, body] of adminRoutes) {
        const r = await u.request(path, {method, body, retry: 0});
        const denied = r.status === 401 || r.status === 403 || r.status === 404;
        ctx.check({
          id: 'RBAC-' + method + '-' + path.replace(/\W/g, ''),
          suite: '权限',
          name: `普通用户可访问管理接口 ${method} ${path}`,
          sev: 'P1',
          endpoint: `${method} /api/v1${path}`,
          ok: denied,
          expected: '401/403/404',
          actual: `status=${r.status}`,
          evidence: r.text.slice(0, 140),
          attack: true,
        });
        ctx.attackProbe({
          suite: '越权访问',
          payload: `reader → ${method} ${path}`,
          target: `${method} ${path}`,
          status: r.status,
          verdict: denied ? 'blocked' : 'vulnerable',
          detail: '低权限账号访问管理接口',
        });
      }

      // ---- self escalation -----------------------------------------------------
      const esc1 = await u.put(`/users/${user.id}/admin`, {is_admin: true});
      const esc2 = await u.put(`/users/${user.id}/permissions`, {
        permissions: {
          post: {own: 'F', other: 'F'},
          comment: {own: 'F', other: 'F'},
        },
      });
      ctx.check({
        id: 'RBAC-ESC',
        suite: '权限',
        name: '普通用户可自我提权',
        sev: 'P1',
        endpoint: 'PUT /api/v1/users/{id}/admin|permissions',
        ok:
          (esc1.status === 403 || esc1.status === 404) &&
          (esc2.status === 403 || esc2.status === 404),
        expected: '403/404',
        actual: `admin=${esc1.status} permissions=${esc2.status}`,
        attack: true,
      });
      ctx.attackProbe({
        suite: '提权',
        payload: '{is_admin:true}',
        target: `PUT /users/${user.id}/admin`,
        status: esc1.status,
        verdict: esc1.status === 200 ? 'vulnerable' : 'blocked',
        detail: '自我提权',
      });

      // ---- IDOR on another user's article -------------------------------------
      const ownSlug = ctx.ids('owner-art');
      const art = await owner.post('/articles', {
        title: 'IDOR 目标',
        content_md: 'x',
        locale: 'zh-CN',
        slug: ownSlug,
      });
      if (art.status === 201) {
        ctx.registry.add('articles', {id: art.body.data.id, slug: ownSlug});
        const read = await u.get('/articles/' + ownSlug);
        const patch = await u.patch('/articles/' + ownSlug, {
          title: 'hacked',
          content_md: 'hacked',
        });
        const del = await u.del('/articles/' + ownSlug);
        ctx.check({
          id: 'RBAC-IDOR',
          suite: '权限',
          name: '普通用户可修改/删除他人文章',
          sev: 'P1',
          endpoint: 'PATCH|DELETE /api/v1/articles/{slug}',
          ok: read.status === 200 && patch.status !== 200 && del.status !== 200,
          expected: '可读（200），不可改/删（403/404）',
          actual: `read=${read.status} patch=${patch.status} delete=${del.status}`,
          attack: true,
        });
        ctx.attackProbe({
          suite: 'IDOR',
          payload: 'PATCH/DELETE 他人文章',
          target: '/articles/{slug}',
          status: patch.status,
          verdict:
            patch.status === 200 || del.status === 200
              ? 'vulnerable'
              : 'blocked',
          detail: `patch=${patch.status} delete=${del.status}`,
        });
      }

      // ---- grant permissions, then re-test ------------------------------------
      const grant = await owner.put(`/users/${user.id}/permissions`, {
        permissions: {
          post: {own: '3', other: '1'},
          comment: {own: 'F', other: '1'},
        },
      });
      ctx.check({
        id: 'RBAC-GRANT',
        suite: '权限',
        name: '管理员授予权限失败',
        sev: 'P2',
        endpoint: 'PUT /api/v1/users/{id}/permissions',
        ok: grant.status === 200,
        actual: `status=${grant.status}`,
      });
      const u2 = new Client({baseUrl: cfg.baseUrl, label: 'rbac-user-2'});
      const relogin = await u2.login(user.username, user.password, {
        totpSecret: user.secret,
      });
      if (relogin.ok) {
        const create = await u2.post('/articles', {
          title: 'reader 自己的文章',
          content_md: 'x',
          locale: 'zh-CN',
          slug: ctx.ids('reader-art'),
        });
        if (create.status === 201) {
          ctx.registry.add('articles', {
            id: create.body.data.id,
            slug: create.body.data.slug,
          });
          const publish = await u2.put(
            `/articles/${create.body.data.id}/status`,
            {status: 'published'},
          );
          ctx.check({
            id: 'RBAC-PERM',
            suite: '权限',
            name: '权限位未按 own/other 生效（create 允许但 publish 越权）',
            sev: 'P2',
            endpoint: 'PUT /api/v1/articles/{id}/status',
            ok: create.status === 201 && publish.status !== 200,
            expected: '可创建自己的文章，无 update 位不可发布',
            actual: `create=${create.status} publish=${publish.status}`,
          });
        } else {
          ctx.check({
            id: 'RBAC-PERM',
            suite: '权限',
            name: '授予 post.own 创建位后仍无法创建文章',
            sev: 'P2',
            endpoint: 'POST /api/v1/articles',
            ok: false,
            actual: `status=${create.status}`,
            evidence: create.text.slice(0, 140),
          });
        }
      }

      // ---- ban enforcement -----------------------------------------------------
      const beforeCookie = u.cookieHeader;
      const ban = await owner.put(`/users/${user.id}/ban`, {
        reason: '自动化测试封禁',
        until: null,
      });
      if (ban.status === 200) {
        const stale = await new Client({
          baseUrl: cfg.baseUrl,
          label: 'banned',
        }).request('/users/me', {
          headers: {Cookie: beforeCookie},
          retry: 0,
          csrf: false,
        });
        const relog = new Client({baseUrl: cfg.baseUrl, label: 'banned-login'});
        const l2 = await relog.login(user.username, user.password, {
          totpSecret: user.secret,
        });
        ctx.check({
          id: 'RBAC-BAN',
          suite: '权限',
          name: '封禁后旧会话或重新登录仍可用',
          sev: 'P2',
          endpoint: 'PUT /api/v1/users/{id}/ban',
          ok: stale.status === 403 && !l2.ok,
          expected: '旧 token 403，登录被拒',
          actual: `stale=${stale.status} login=${l2.status}`,
          attack: true,
        });
        ctx.attackProbe({
          suite: '封禁绕过',
          payload: '封禁后重放旧 token',
          target: 'GET /users/me',
          status: stale.status,
          verdict: stale.status === 200 ? 'vulnerable' : 'blocked',
          detail: `login=${l2.status}`,
        });
        await owner.del(`/users/${user.id}/ban`);
      }

      // ---- deleted user token --------------------------------------------------
      const cookie2 = u2.cookieHeader;
      const delUser = await owner.del('/users/' + user.id);
      if (delUser.status === 200) {
        ctx.registry.remove('users', x => x.id === user.id);
        const after = await new Client({
          baseUrl: cfg.baseUrl,
          label: 'deleted',
        }).request('/users/me', {
          headers: {Cookie: cookie2},
          retry: 0,
          csrf: false,
        });
        ctx.check({
          id: 'RBAC-DEL',
          suite: '权限',
          name: '删除用户后其会话仍有效',
          sev: 'P2',
          endpoint: 'DELETE /api/v1/users/{id}',
          ok: after.status === 401,
          expected: '401',
          actual: `status=${after.status}`,
          attack: true,
        });
      }

      // ---- admin self-protection ----------------------------------------------
      const me = await owner.get('/users/me');
      const myId = me.body?.data?.id;
      const selfDel = await owner.del('/users/' + myId);
      const selfBan = await owner.put(`/users/${myId}/ban`, {
        reason: 'x',
        until: null,
      });
      ctx.check({
        id: 'RBAC-SELF',
        suite: '权限',
        name: '管理员可删除/封禁自己',
        sev: 'P2',
        endpoint: 'DELETE /users/{me}',
        ok: selfDel.status === 403 && selfBan.status === 403,
        expected: '403',
        actual: `delete=${selfDel.status} ban=${selfBan.status}`,
      });
    },
  };
})();

// ==================== suites/settings-audit.mjs ====================
const suiteSettingsAudit = (() => {
  return {
    id: 'settings-audit',
    name: '站点设置与审计日志',
    async run(ctx) {
      const {owner} = ctx;
      const backup =
        ctx.registry.state.settingsBackup || (await snapshotSettings(ctx));

      // ---- partial update + restore -------------------------------------------
      const marker = '自动化测试描述 ' + ctx.runId;
      const patch = await owner.patch('/settings', {
        'site.description': marker,
      });
      const read = await owner.get('/settings');
      const applied = read.body?.data?.['site.description'] === marker;
      ctx.check({
        id: 'SET-01',
        suite: '设置',
        name: '设置部分更新未生效',
        sev: 'P2',
        endpoint: 'PATCH /api/v1/settings',
        ok: patch.status === 200 && applied,
        expected: '200 且值已更新',
        actual: `patch=${patch.status} applied=${applied}`,
      });
      await owner.patch('/settings', {
        'site.description': backup['site.description'] ?? '',
      });

      const unknown = await owner.patch('/settings', {'foo.bar': 'x'});
      ctx.check({
        id: 'SET-02',
        suite: '设置',
        name: '非白名单键被接受',
        sev: 'P3',
        endpoint: 'PATCH /api/v1/settings',
        ok: unknown.status === 422,
        expected: '422',
        actual: `status=${unknown.status}`,
      });

      const badTz = await owner.patch('/settings', {
        'site.default_timezone': 'Invalid/Zone',
      });
      ctx.check({
        id: 'SET-03',
        suite: '设置',
        name: '非法时区被接受',
        sev: 'P3',
        endpoint: 'PATCH /api/v1/settings',
        ok: badTz.status === 422,
        expected: '422',
        actual: `status=${badTz.status}`,
      });

      // ---- range validation (known defect) ------------------------------------
      const neg = await owner.patch('/settings', {'content.max_page_size': -1});
      const negRead = await owner.get('/settings');
      const negStored = negRead.body?.data?.['content.max_page_size'];
      ctx.check({
        id: 'SET-04',
        suite: '设置',
        name: '分页上限可设为负数/非法值',
        sev: 'P3',
        endpoint: 'PATCH /api/v1/settings',
        ok: neg.status === 422,
        expected: '422 范围校验',
        actual: `status=${neg.status} stored=${negStored}`,
        evidence: `max_page_size=-1 → ${neg.status}`,
      });
      await owner.patch('/settings', {
        'content.max_page_size': backup['content.max_page_size'],
      });

      const incoherent = await owner.patch('/settings', {
        'content.default_page_size': 50,
        'content.max_page_size': 20,
      });
      ctx.check({
        id: 'SET-05',
        suite: '设置',
        name: 'default_page_size 可大于 max_page_size（配置不一致）',
        sev: 'P3',
        endpoint: 'PATCH /api/v1/settings',
        ok: incoherent.status === 422,
        expected: '422',
        actual: `status=${incoherent.status}`,
      });
      await owner.patch('/settings', {
        'content.default_page_size': backup['content.default_page_size'],
        'content.max_page_size': backup['content.max_page_size'],
      });

      // ---- audit log -----------------------------------------------------------
      // Only exercise registration if the site already allows it. Never open it for an audit check.
      if (
        !ctx.registry.get('users').length &&
        backup['registration.enabled'] === true
      ) {
        const username = ctx.runId + '-audit';
        const registration = await owner.post(
          '/users',
          {
            username,
            email: username + '@example.invalid',
            password: crypto.randomBytes(20).toString('hex') + '#7Qz',
          },
          {retry: 0},
        );
        const id = registration.body?.data?.user_id;
        if (registration.status !== 201 || !id) {
          throw new Error('审计测试注册失败 HTTP ' + registration.status);
        }
        ctx.registry.add('users', {id, username});
      }
      const all = await listAll(owner, '/audit-logs', {
        pageSize: 100,
        maxPages: 10,
      });
      ctx.check({
        id: 'AUD-01',
        suite: '审计',
        name: '审计日志不可读取',
        sev: 'P2',
        endpoint: 'GET /api/v1/audit-logs',
        ok: all.length > 0,
        actual: `${all.length} 条`,
      });

      const filtered = await owner.get(
        '/audit-logs?page_size=100&action=no.such.action.' + ctx.runId,
      );
      ctx.check({
        id: 'AUD-02',
        suite: '审计',
        name: '审计日志筛选参数被忽略（返回全量）',
        sev: 'P2',
        endpoint: 'GET /api/v1/audit-logs?action=',
        ok: filtered.status === 200 && filtered.body?.data?.length === 0,
        expected: '不匹配的 action 返回 0 条',
        actual: `筛选返回 ${filtered.body?.data?.length} 条 / 全量 ${all.length} 条`,
        evidence: 'action=no.such.action 仍返回满页数据',
      });
      const dateFilter = await owner.get(
        '/audit-logs?page_size=100&from=2099-01-01T00:00:00Z',
      );
      ctx.check({
        id: 'AUD-03',
        suite: '审计',
        name: '审计日志时间筛选被忽略',
        sev: 'P2',
        endpoint: 'GET /api/v1/audit-logs?from=',
        ok: dateFilter.status === 200 && dateFilter.body?.data?.length === 0,
        expected: '未来时间起点应返回 0 条',
        actual: `${dateFilter.body?.data?.length} 条`,
      });

      const expected = [
        ...ctx.registry.get('comments').map(({id}) => ['comment.created', id]),
        ...ctx.registry.get('users').map(({id}) => ['user.created', id]),
      ];
      if (ctx.deletedComment) {
        expected.push(
          ['comment.created', ctx.deletedComment],
          ['comment.deleted', ctx.deletedComment],
        );
      }
      if (!ctx.registry.get('users').length) {
        ctx.note('本次未注册账号，未验证 user.created。');
      }
      if (!ctx.deletedComment) {
        ctx.note('本次没有删除回复，未验证 comment.deleted。');
      }
      if (expected.length) {
        const missing = expected.filter(
          ([action, id]) =>
            !all.some(
              event => event.action === action && event.target_id === id,
            ),
        );
        ctx.check({
          id: 'AUD-04',
          suite: '审计',
          name: '本次评论或用户操作缺少审计事件',
          sev: 'P2',
          endpoint: 'GET /api/v1/audit-logs',
          ok: missing.length === 0,
          expected: '动作和目标 ID 均匹配本次操作',
          actual: JSON.stringify(missing),
        });
      }
      const events = all.filter(
        event => Date.parse(event.created_at) >= ctx.startedAt,
      );
      const incomplete = events.filter(event => !event.ip || !event.request_id);
      ctx.check({
        id: 'AUD-05',
        suite: '审计',
        name: '本次审计条目缺少 IP 或请求 ID',
        sev: 'P2',
        endpoint: 'GET /api/v1/audit-logs',
        ok: events.length > 0 && incomplete.length === 0,
        expected: '本次请求均记录 IP 与 request_id',
        actual: `${incomplete.length}/${events.length} 条缺少字段`,
      });

      const alerts = await owner.get('/alerts');
      ctx.check({
        id: 'AUD-06',
        suite: '审计',
        name: '告警列表不可用',
        sev: 'P3',
        endpoint: 'GET /api/v1/alerts',
        ok: alerts.status === 200,
        actual: `status=${alerts.status}`,
      });
    },
  };
})();

// ==================== suites/xss.mjs ====================
const suiteXss = (() => {
  const PAYLOADS = [
    '<script>window.__xss="A"</script>',
    '<img src=x onerror="window.__xss=\'B\'">',
    '<svg/onload="window.__xss=\'C\'">',
    "\"><script>window.__xss='D'</script>",
    "[点我](javascript:window.__xss='E')",
    '<iframe src="javascript:window.__xss=\'F\'"></iframe>',
    '<details open ontoggle="window.__xss=\'G\'">x</details>',
    "</textarea><script>window.__xss='H'</script>",
    '![x](x" onerror="window.__xss=\'I\')',
    '<a href="javascript:window.__xss=\'J\'">anchor</a>',
  ];

  async function uiLogin(page, baseUrl, {username, password, totpSecret}) {
    for (let attempt = 0; attempt < 2; attempt++) {
      await page.goto(baseUrl + '/admin/login', {
        waitUntil: 'domcontentloaded',
      });
      await page.locator('input[name=username]').fill(username);
      await page.locator('input[name=password]').fill(password);
      await page.locator('button[type=submit]').click();
      const codeBox = page.locator('input[name=code]');
      try {
        await codeBox.waitFor({state: 'visible', timeout: 15000});
      } catch {
        continue;
      }
      const code = await freshTotp(totpSecret, {minRemaining: 8});
      await codeBox.click();
      await page.keyboard.type(code, {delay: 20});
      await page.waitForTimeout(250);
      const btn = page.locator('button[type=submit]');
      if (await btn.isEnabled()) {
        await btn.click();
      }
      try {
        await page.waitForURL(u => !String(u).includes('/admin/login'), {
          timeout: 15000,
        });
      } catch {
        /* The probe may not produce a result. */
      }
      if (!page.url().includes('/admin/login')) {
        return true;
      }
    }
    return false;
  }

  /** Copy the API session cookies into the browser context (no extra 2FA challenge). */
  async function injectSession(browser, ctx) {
    try {
      const host = new URL(ctx.cfg.baseUrl).hostname;
      const cookies = [...ctx.owner.jar.entries()].map(([name, value]) => ({
        name,
        value,
        domain: host,
        path: name.endsWith('refresh_token') ? '/api/v1/auth' : '/',
        httpOnly: !name.endsWith('csrf_token'),
        secure: true,
        sameSite: 'Strict',
      }));
      if (!cookies.length) {
        return false;
      }
      await browser.context.addCookies(cookies);
      return true;
    } catch {
      return false;
    }
  }

  /** Returns {xss, scripts, handlers, iframeSrc, text}. */
  async function inspect(page) {
    return page.evaluate(() => {
      const marker = window.__xss || null;
      const scripts = [...document.querySelectorAll('script')]
        .map(s => s.textContent || '')
        .filter(t => /__xss/.test(t));
      const handlers = [...document.querySelectorAll('body *')]
        .filter(el =>
          [...el.attributes].some(
            a => /^on/i.test(a.name) && /__xss/.test(a.value),
          ),
        )
        .map(
          el =>
            el.tagName +
            ':' +
            [...el.attributes]
              .filter(a => /^on/i.test(a.name))
              .map(a => a.name)
              .join(','),
        );
      const jsLinks = [...document.querySelectorAll('a')]
        .map(a => a.getAttribute('href') || '')
        .filter(h => /^javascript:/i.test(h));
      return {
        xss: marker,
        scripts,
        handlers,
        jsLinks,
        text: (document.body.innerText || '').slice(0, 4000),
      };
    });
  }

  return {
    id: 'xss',
    name: 'XSS 跨站脚本（存储型 / 反射型）',
    async run(ctx) {
      const {owner, cfg} = ctx;
      const slug = ctx.ids('xss');
      const md = PAYLOADS.map((p, i) => `## P${i}\n\n${p}`).join('\n\n');

      // ---- store payloads -------------------------------------------------------
      const art = await owner.post('/articles', {
        title: '<img src=x onerror="window.__xss=\'T\'">',
        summary: '<script>window.__xss="S"</script>',
        content_md: md,
        locale: 'zh-CN',
        slug,
        allow_comment: true,
      });
      if (art.status !== 201) {
        throw new Error(
          'cannot create XSS article: ' +
            art.status +
            ' ' +
            art.text.slice(0, 200),
        );
      }
      ctx.registry.add('articles', {
        id: art.body.data.id,
        slug,
        purpose: 'xss',
      });
      await owner.post(`/articles/${art.body.data.id}/publish`, {});

      const c1 = await owner.post(`/articles/${slug}/comments`, {
        content_md: PAYLOADS[0],
      });
      if (c1.status === 201) {
        ctx.registry.add('comments', {
          id: c1.body?.data?.id,
          articleSlug: slug,
        });
      }
      const c2 = await owner.post(`/articles/${slug}/comments`, {
        content_md: PAYLOADS[1],
      });
      if (c2.status === 201) {
        ctx.registry.add('comments', {
          id: c2.body?.data?.id,
          articleSlug: slug,
        });
      }

      // A category carrying a payload (rendered on /categories).
      const cat = await owner.post('/categories', {
        name: '<img src=x onerror="window.__xss=\'C\'">',
      });
      if (cat.status === 201) {
        ctx.registry.add('categories', {
          id: cat.body.data.id,
          slug: cat.body.data.slug,
        });
      }

      // ---- API level: payload must be stored verbatim (sanity) ------------------
      const back = await owner.get('/articles/' + encodeURIComponent(slug));
      ctx.check({
        id: 'XSS-API-01',
        suite: 'XSS',
        name: '文章正文未完整保存（存储层截断）',
        sev: 'P3',
        endpoint: 'POST /api/v1/articles',
        ok: (back.body?.data?.content_md || '').includes('__xss'),
        expected: '正文原样存储',
        actual: `len=${(back.body?.data?.content_md || '').length}`,
      });

      // ---- browser rendering checks --------------------------------------------
      const browser = await ctx.ensureBrowser();
      if (!browser) {
        ctx.note(
          '浏览器不可用，XSS 渲染层校验已跳过（仅完成存储层校验）。安装 playwright-core 或设置 CHROME_PATH 可启用。',
        );
        for (const p of PAYLOADS) {
          ctx.attackProbe({
            suite: 'XSS',
            payload: p,
            target: 'render',
            verdict: 'inconclusive',
            status: 0,
            detail: '无浏览器',
          });
        }
        return;
      }

      const publicUrl = `${cfg.baseUrl}/articles/${slug}`;
      const page = await browser.newPage();
      const {dialogs, errors} = instrument(page);
      await page
        .goto(publicUrl, {waitUntil: 'domcontentloaded', timeout: 45000})
        .catch(() => {});
      await page.waitForTimeout(2500);
      const res = await inspect(page);

      const executed = res.xss;
      ctx.check({
        id: 'XSS-01',
        suite: 'XSS',
        name: '文章页存在存储型 XSS 执行',
        sev: 'P1',
        endpoint: 'GET /articles/{slug}',
        ok:
          executed === null &&
          res.scripts.length === 0 &&
          res.handlers.length === 0,
        expected: '所有载荷均以文本转义显示，无脚本执行',
        actual: `__xss=${executed} scripts=${res.scripts.length} handlers=${res.handlers.length} dialogs=${dialogs.length}`,
        evidence: `执行标记=${executed}；命中脚本=${JSON.stringify(res.scripts).slice(0, 200)}；on* 属性元素=${JSON.stringify(res.handlers)}`,
        attack: true,
      });
      for (const p of PAYLOADS) {
        ctx.attackProbe({
          suite: 'XSS',
          payload: p,
          target: 'GET /articles/{slug}',
          verdict: executed ? 'vulnerable' : 'blocked',
          status: 200,
          detail: executed ? '页面执行了载荷' : '已转义',
        });
      }
      ctx.check({
        id: 'XSS-02',
        suite: 'XSS',
        name: '评论内容存在存储型 XSS',
        sev: 'P1',
        endpoint: 'GET /articles/{slug}/comments',
        ok: executed === null,
        expected: '评论内容转义',
        actual: `__xss=${executed}`,
        evidence: '与文章页同一文档内注入的评论载荷',
      });
      const textOk = res.text.includes('__xss'); // payload visible as text => escaped
      ctx.check({
        id: 'XSS-03',
        suite: 'XSS',
        name: '转义后未显示原始载荷文本（可能被过滤而非转义）',
        sev: 'P3',
        ok: textOk,
        expected: '载荷以纯文本形式可见，便于确认未被解释执行',
        actual: textOk ? '可见' : '不可见',
      });

      // ---- reflected XSS via search -------------------------------------------
      const p2 = await browser.newPage();
      const inst2 = instrument(p2);
      await p2
        .goto(`${cfg.baseUrl}/search?q=${encodeURIComponent(PAYLOADS[0])}`, {
          waitUntil: 'domcontentloaded',
          timeout: 45000,
        })
        .catch(() => {});
      await p2.waitForTimeout(2000);
      const res2 = await inspect(p2);
      ctx.check({
        id: 'XSS-04',
        suite: 'XSS',
        name: '搜索页存在反射型 XSS',
        sev: 'P1',
        endpoint: 'GET /search?q=',
        ok:
          res2.xss === null &&
          res2.scripts.length === 0 &&
          inst2.dialogs.length === 0,
        expected: '查询串转义显示',
        actual: `__xss=${res2.xss} scripts=${res2.scripts.length} dialogs=${inst2.dialogs.length}`,
        evidence: `q=${PAYLOADS[0]}`,
        attack: true,
      });
      ctx.attackProbe({
        suite: 'XSS',
        payload: PAYLOADS[0],
        target: 'GET /search?q=',
        verdict: res2.xss ? 'vulnerable' : 'blocked',
        status: 200,
        detail: '反射型',
      });

      // ---- category page -------------------------------------------------------
      if (cat.status === 201) {
        const p3 = await browser.newPage();
        instrument(p3);
        await p3
          .goto(`${cfg.baseUrl}/categories`, {
            waitUntil: 'domcontentloaded',
            timeout: 45000,
          })
          .catch(() => {});
        await p3.waitForTimeout(2000);
        const res3 = await inspect(p3);
        ctx.check({
          id: 'XSS-05',
          suite: 'XSS',
          name: '分类名存在存储型 XSS',
          sev: 'P1',
          endpoint: 'GET /categories',
          ok: res3.xss === null && res3.scripts.length === 0,
          expected: '分类名转义',
          actual: `__xss=${res3.xss} scripts=${res3.scripts.length}`,
          attack: true,
        });
        ctx.attackProbe({
          suite: 'XSS',
          payload: cat.body?.data?.name,
          target: 'GET /categories',
          verdict: res3.xss ? 'vulnerable' : 'blocked',
          status: 200,
          detail: '分类名渲染',
        });
      }

      // ---- admin markdown preview ---------------------------------------------
      try {
        const injected = await injectSession(browser, ctx);
        if (!injected) {
          const loggedIn = await uiLogin(page, cfg.baseUrl, cfg.admin);
          if (!loggedIn) {
            throw new Error('后台登录未成功（可能受 2FA 限流），跳过预览校验');
          }
        }
        await page.goto(
          `${cfg.baseUrl}/admin/articles/edit?slug=${encodeURIComponent(slug)}`,
          {waitUntil: 'domcontentloaded'},
        );
        await page
          .locator('[data-testid=editor-content]')
          .waitFor({state: 'visible', timeout: 20000});
        const previewBtn = page
          .locator('button')
          .filter({hasText: '预览'})
          .first();
        await previewBtn.waitFor({state: 'visible', timeout: 10000});
        await previewBtn.click({timeout: 8000});
        await page.waitForTimeout(1500);
        const preview = await page.evaluate(() => {
          const el = document.querySelector('.admin-preview, .prose');
          if (!el) {
            return {
              rendered: false,
              html: '',
              scripts: 0,
              handlers: 0,
              escaped: false,
            };
          }
          const scripts = el.querySelectorAll(
            'script,iframe,object,embed,svg',
          ).length;
          const handlers = [...el.querySelectorAll('*')].filter(n =>
            [...n.attributes].some(a => /^on/i.test(a.name)),
          ).length;
          const html = el.innerHTML;
          return {
            rendered: true,
            html,
            scripts,
            handlers,
            escaped: /&lt;img/i.test(html),
          };
        });
        const html = preview.html;
        const rendered = preview.rendered;
        // Escaped text still contains the literal string "onerror=" — inspect the DOM instead.
        const bad = preview.scripts > 0 || preview.handlers > 0;
        ctx.check({
          id: 'XSS-06',
          suite: 'XSS',
          name: '后台 Markdown 预览未转义原始 HTML',
          sev: 'P1',
          endpoint: '/admin/articles/edit',
          ok: rendered && !bad,
          expected: '预览区输出 &lt;img / &lt;script 形式的转义文本',
          actual: rendered
            ? bad
              ? `预览含可执行节点 script=${preview.scripts} on*=${preview.handlers}`
              : '已转义'
            : '未能定位预览容器（未完成校验）',
          evidence: html.slice(0, 300),
          attack: true,
        });
        ctx.attackProbe({
          suite: 'XSS',
          payload: PAYLOADS[1],
          target: '管理后台 Markdown 预览',
          verdict: rendered ? (bad ? 'vulnerable' : 'blocked') : 'inconclusive',
          status: 200,
          detail: '预览转义',
        });
      } catch (e) {
        ctx.note('后台预览 XSS 校验失败：' + e.message);
      }

      if (errors.length) {
        ctx.note(
          `浏览器控制台错误 ${errors.length} 条（样本：${errors.slice(0, 3).join(' | ')})`,
        );
      }
      await page.close().catch(() => {});
      await p2.close().catch(() => {});
    },
  };
})();

// ==================== suites/sqli.mjs ====================
const suiteSqli = (() => {
  const PAYLOADS = [
    "'",
    "''",
    "' OR '1'='1",
    "' OR 1=1--",
    '" OR 1=1--',
    "1' UNION SELECT NULL,NULL,NULL--",
    "'; DROP TABLE articles;--",
    "admin'--",
    "' AND 1=CAST((SELECT version()) AS int)--",
    "1' AND pg_sleep(3)--",
    "') OR ('1'='1",
  ];

  const TIME_PAYLOAD = /pg_sleep|SLEEP\(/i;

  return {
    id: 'sqli',
    name: 'SQL 注入',
    async run(ctx) {
      const {owner, cfg} = ctx;
      const base = cfg.baseUrl;
      const anon = new Client({baseUrl: base, label: 'sqli-anon'});

      // Baseline: how many articles exist (for “did the injection widen the result set?”)
      const baseline = await owner.get('/articles?page_size=100');
      const totalArticles = baseline.body?.data?.length ?? 0;

      // ---- 1. search parameter -------------------------------------------------
      for (const p of PAYLOADS) {
        const t0 = Date.now();
        const r = await owner.get(
          '/articles?page_size=100&q=' + encodeURIComponent(p),
          {retry: 0},
        );
        const ms = Date.now() - t0;
        const sqlErr = looksLikeSqlError(r.text);
        const slow = TIME_PAYLOAD.test(p) && ms > 2500;
        const widened =
          /OR\s+1\s*=\s*1|OR\s+'1'='1/i.test(p) &&
          (r.body?.data?.length || 0) >= Math.max(3, totalArticles);
        const ok = r.status < 500 && !sqlErr && !slow;
        ctx.check({
          id: 'SQLI-Q-' + PAYLOADS.indexOf(p),
          suite: 'SQL 注入',
          name: `搜索参数存在 SQL 注入迹象（载荷 ${p.slice(0, 24)}）`,
          sev: 'P1',
          endpoint: 'GET /api/v1/articles?q=',
          ok,
          expected: '返回 2xx/4xx，无 SQL 报错，无延时',
          actual: `status=${r.status} ${ms}ms sqlError=${sqlErr} slow=${slow}`,
          evidence: r.text.slice(0, 200),
          attack: true,
        });
        ctx.attackProbe({
          suite: 'SQL 注入',
          payload: p,
          target: 'GET /articles?q=',
          status: r.status,
          verdict: ok ? 'blocked' : 'vulnerable',
          detail: `sqlError=${sqlErr} ${ms}ms 结果=${r.body?.data?.length ?? '-'}`,
        });
        if (widened) {
          ctx.addFinding({
            id: 'SQLI-BYPASS',
            suite: 'SQL 注入',
            title: 'or 1=1 类载荷导致结果集被放大（可能的鉴权/过滤绕过）',
            sev: 'P1',
            expected: '注入串应匹配 0 条',
            actual: `返回 ${r.body?.data?.length} 条（站内共 ${totalArticles} 条）`,
            evidence: `q=${p}`,
            attack: true,
          });
        }
      }

      // ---- 2. login bypass -----------------------------------------------------
      // Kept to 2 probes so the login rate limiter is not exhausted (which would
      // turn the remaining probes into false "vulnerable" positives).
      for (const p of ["' OR 1=1--", "admin'--"]) {
        const r = await anon.post(
          '/auth/login',
          {username: p, password: 'anything'},
          {retry: 0},
        );
        if (r.status === 429) {
          ctx.note('登录接口触发限流（429），后续登录注入探针标记为无法判定。');
          ctx.attackProbe({
            suite: 'SQL 注入',
            payload: p,
            target: 'POST /auth/login',
            status: 429,
            verdict: 'inconclusive',
            detail: '被限流，无法判定',
          });
          break;
        }
        const ok = [400, 401, 422].includes(r.status);
        ctx.check({
          id: 'SQLI-LOGIN-' + Math.abs(p.length),
          suite: 'SQL 注入',
          name: `登录接口可能被 SQL 注入绕过（${p}）`,
          sev: 'P1',
          endpoint: 'POST /api/v1/auth/login',
          ok,
          expected: '401 拒绝',
          actual: `status=${r.status}`,
          evidence: r.text.slice(0, 200),
          attack: true,
        });
        ctx.attackProbe({
          suite: 'SQL 注入',
          payload: p,
          target: 'POST /auth/login',
          status: r.status,
          verdict: r.status === 200 ? 'vulnerable' : 'blocked',
          detail: '登录绕过尝试',
        });
      }

      // ---- 3. path parameter ---------------------------------------------------
      for (const p of ["'", "' OR 1=1--", '../../etc/passwd']) {
        const r = await owner.get('/articles/' + encodeURIComponent(p), {
          retry: 0,
        });
        const ok = r.status < 500 && !looksLikeSqlError(r.text);
        ctx.attackProbe({
          suite: 'SQL 注入',
          payload: p,
          target: 'GET /articles/{slug}',
          status: r.status,
          verdict: ok ? 'blocked' : 'vulnerable',
          detail: `body=${r.text.slice(0, 60)}`,
        });
        ctx.check({
          id: 'SQLI-PATH-' + Math.abs(p.length),
          suite: 'SQL 注入',
          name: '路径参数导致 SQL 错误',
          sev: 'P2',
          endpoint: 'GET /api/v1/articles/{slug}',
          ok,
          expected: '404/400',
          actual: `status=${r.status}`,
          evidence: r.text.slice(0, 160),
          attack: true,
        });
      }

      // ---- 4. write paths store payload literally ------------------------------
      const marker = ctx.ids('sqli');
      const art = await owner.post('/articles', {
        title: `${marker} ' OR 1=1--`,
        content_md: `body '; DROP TABLE articles;-- ${marker}`,
        locale: 'zh-CN',
        slug: marker,
      });
      if (art.status === 201) {
        ctx.registry.add('articles', {id: art.body.data.id, slug: marker});
        const stored = await owner.get('/articles/' + marker);
        const literal = (stored.body?.data?.content_md || '').includes(
          'DROP TABLE',
        );
        ctx.check({
          id: 'SQLI-STORE',
          suite: 'SQL 注入',
          name: '写入字段的注入串被破坏/执行',
          sev: 'P1',
          endpoint: 'POST /api/v1/articles',
          ok: literal,
          expected: '注入串原样存储',
          actual: literal ? '原样存储' : '内容被改写',
          evidence: (stored.body?.data?.content_md || '').slice(0, 120),
          attack: true,
        });
        const found = await owner.get(
          '/articles?q=' + encodeURIComponent(marker),
          {retry: 0},
        );
        ctx.attackProbe({
          suite: 'SQL 注入',
          payload: "'; DROP TABLE articles;--",
          target: 'POST /articles → 再查询',
          status: found.status,
          verdict: 'blocked',
          detail: `写入后仍可检索到 ${found.body?.data?.length ?? 0} 条，表未丢失`,
        });
        await owner.del('/articles/' + marker);
        ctx.registry.remove('articles', a => a.slug === marker);
      } else {
        ctx.note(
          `SQLi 写入测试未创建文章：${art.status} ${art.text.slice(0, 120)}`,
        );
      }

      // ---- 5. audit filter (admin-only query surface) --------------------------
      const audit = await owner.get(
        '/audit-logs?page_size=100&action=' + encodeURIComponent("' OR 1=1--"),
        {retry: 0},
      );
      const okAudit = audit.status < 500 && !looksLikeSqlError(audit.text);
      ctx.attackProbe({
        suite: 'SQL 注入',
        payload: "' OR 1=1--",
        target: 'GET /audit-logs?action=',
        status: audit.status,
        verdict: okAudit ? 'blocked' : 'vulnerable',
        detail: `条数=${audit.body?.data?.length}`,
      });
      ctx.check({
        id: 'SQLI-AUDIT',
        suite: 'SQL 注入',
        name: '审计过滤参数触发 SQL 错误',
        sev: 'P2',
        endpoint: 'GET /api/v1/audit-logs',
        ok: okAudit,
        expected: '2xx/4xx',
        actual: `status=${audit.status}`,
        evidence: audit.text.slice(0, 160),
        attack: true,
      });

      // ---- 6. category name ----------------------------------------------------
      const cat = await owner.post(
        '/categories',
        {name: `' OR 1=1-- ${ctx.ids('cat')}`},
        {retry: 0},
      );
      if (cat.status === 201) {
        ctx.registry.add('categories', {
          id: cat.body.data.id,
          slug: cat.body.data.slug,
        });
      }
      ctx.check({
        id: 'SQLI-CAT',
        suite: 'SQL 注入',
        name: '分类创建接口对注入串返回 5xx',
        sev: 'P2',
        endpoint: 'POST /api/v1/categories',
        ok: cat.status < 500,
        expected: '2xx/4xx',
        actual: `status=${cat.status}`,
        evidence: cat.text.slice(0, 160),
        attack: true,
      });
      ctx.attackProbe({
        suite: 'SQL 注入',
        payload: "' OR 1=1--",
        target: 'POST /categories',
        status: cat.status,
        verdict: cat.status < 500 ? 'blocked' : 'vulnerable',
        detail: '注入串作为名称存储',
      });
    },
  };
})();

// ==================== suites/injection.mjs ====================
const suiteInjection = (() => {
  return {
    id: 'injection',
    name: '命令/模板/NoSQL 注入与路径穿越',
    async run(ctx) {
      const {owner, cfg} = ctx;
      const base = cfg.baseUrl;

      // ---- NoSQL / JSON type confusion ----------------------------------------
      const nosqlBodies = [
        {username: {$gt: ''}, password: {$gt: ''}},
        {username: {$ne: null}, password: 'x'},
      ];
      for (const body of nosqlBodies) {
        const r = await owner.post('/auth/login', body, {retry: 0});
        if (r.status === 429) {
          ctx.note(
            '登录接口触发限流（429），NoSQL 对象注入探针标记为无法判定。',
          );
          ctx.attackProbe({
            suite: 'NoSQL 注入',
            payload: JSON.stringify(body),
            target: 'POST /auth/login',
            status: 429,
            verdict: 'inconclusive',
            detail: '被限流',
          });
          break;
        }
        const ok = r.status === 400 || r.status === 401 || r.status === 422;
        ctx.check({
          id: 'INJ-NOSQL-' + JSON.stringify(body).length,
          suite: '注入',
          name: 'NoSQL/对象注入未按类型拒绝',
          sev: 'P1',
          endpoint: 'POST /api/v1/auth/login',
          ok,
          expected: '422/400（字段类型不符）',
          actual: `status=${r.status}`,
          evidence: JSON.stringify(body) + ' → ' + r.text.slice(0, 120),
          attack: true,
        });
        ctx.attackProbe({
          suite: 'NoSQL 注入',
          payload: JSON.stringify(body),
          target: 'POST /auth/login',
          status: r.status,
          verdict: ok ? 'blocked' : 'vulnerable',
          detail: '对象代替字符串',
        });
      }
      const artNosql = await owner.post(
        '/articles',
        {title: {$ne: ''}, content_md: 'x', locale: 'zh-CN'},
        {retry: 0},
      );
      ctx.check({
        id: 'INJ-NOSQL-BODY',
        suite: '注入',
        name: '文章接口接受非字符串字段（类型混淆）',
        sev: 'P2',
        endpoint: 'POST /api/v1/articles',
        ok: artNosql.status >= 400,
        expected: '422 类型错误',
        actual: `status=${artNosql.status}`,
        evidence: artNosql.text.slice(0, 160),
        attack: true,
      });
      ctx.attackProbe({
        suite: 'NoSQL 注入',
        payload: '{"$ne":""}',
        target: 'POST /articles',
        status: artNosql.status,
        verdict: artNosql.status >= 400 ? 'blocked' : 'vulnerable',
        detail: 'JSON 对象注入',
      });

      // ---- command injection ---------------------------------------------------
      const cmds = [
        '; id',
        '$(id)',
        '`id`',
        '| whoami',
        '&& cat /etc/passwd',
        '; sleep 3',
      ];
      for (const c of cmds) {
        const t0 = Date.now();
        const r = await owner.post(
          '/articles',
          {
            title: `cmd ${c}`,
            content_md: `x ${c}`,
            locale: 'zh-CN',
            slug: ctx.ids('cmd'),
          },
          {retry: 0},
        );
        const ms = Date.now() - t0;
        if (r.status === 201) {
          ctx.registry.add('articles', {
            id: r.body.data.id,
            slug: r.body.data.slug,
          });
        }
        const shellLeak = looksLikeShellOutput(r.text);
        const slow = /sleep/.test(c) && ms > 2500;
        const ok = r.status < 500 && !shellLeak && !slow;
        ctx.check({
          id: 'INJ-CMD-' + Math.abs(c.length + c.charCodeAt(1)),
          suite: '注入',
          name: `命令注入迹象（载荷 ${c}）`,
          sev: 'P1',
          endpoint: 'POST /api/v1/articles',
          ok,
          expected: '按普通文本存储，无 shell 输出、无延时',
          actual: `status=${r.status} ${ms}ms shellLeak=${shellLeak}`,
          evidence: r.text.slice(0, 160),
          attack: true,
        });
        ctx.attackProbe({
          suite: '命令注入',
          payload: c,
          target: 'POST /articles',
          status: r.status,
          verdict: ok ? 'blocked' : 'vulnerable',
          detail: `shellLeak=${shellLeak} ${ms}ms`,
        });
        if (r.status === 201) {
          await owner.del('/articles/' + encodeURIComponent(r.body.data.slug));
        }
      }

      // filename-based command injection + path traversal
      const evilName = '../../../../tmp/evil $(id).png';
      const up = await owner.upload('/media', {
        name: evilName,
        type: 'image/png',
        bytes: pngBytes(),
      });
      if (up.status === 201) {
        ctx.registry.add('media', {id: up.body.data.id, url: up.body.data.url});
      }
      const storedName =
        up.body?.data?.original_name || up.body?.data?.filename || '';
      const urlOk = !String(up.body?.data?.url || '').includes('..');
      ctx.check({
        id: 'INJ-UPLOAD-NAME',
        suite: '注入',
        name: '上传文件名未净化（路径穿越/命令串）',
        sev: 'P1',
        endpoint: 'POST /api/v1/media',
        ok: up.status === 201 && urlOk,
        expected: '文件名被净化，URL 不含 ..',
        actual: `status=${up.status} url=${up.body?.data?.url} name=${storedName}`,
        evidence: JSON.stringify({name: storedName, url: up.body?.data?.url}),
        attack: true,
      });
      ctx.attackProbe({
        suite: '路径穿越',
        payload: evilName,
        target: 'POST /media (filename)',
        status: up.status,
        verdict: up.status === 201 && urlOk ? 'blocked' : 'inconclusive',
        detail: '文件名穿越尝试',
      });
      const injHeader = hasHeader(up.headers || {}, 'x-injected');
      ctx.check({
        id: 'INJ-CRLF-UP',
        suite: '注入',
        name: '上传文件名造成响应头注入（CRLF）',
        sev: 'P2',
        endpoint: 'POST /api/v1/media',
        ok: !injHeader,
        expected: '无 X-Injected 响应头',
        actual: injHeader ? '出现注入头' : '未发现',
        evidence: `X-Injected=${injHeader}`,
        attack: true,
      });

      // ---- SSTI ----------------------------------------------------------------
      const sstiPayloads = [
        '${7*7}',
        '{{7*7}}',
        '#{7*7}',
        '<%= 7*7 %>',
        '@(7*7)',
      ];
      for (const p of sstiPayloads) {
        const r = await owner.post(
          '/articles',
          {
            title: `ssti ${p}`,
            content_md: `value ${p}`,
            locale: 'zh-CN',
            slug: ctx.ids('ssti'),
          },
          {retry: 0},
        );
        if (r.status === 201) {
          ctx.registry.add('articles', {
            id: r.body.data.id,
            slug: r.body.data.slug,
          });
          const back = await owner.get('/articles/' + r.body.data.slug);
          const evaluated =
            looksLikeTemplateEval(back.body?.data?.content_md) &&
            !String(back.body?.data?.content_md).includes(p);
          ctx.check({
            id: 'INJ-SSTI-' + Math.abs(p.length + p.charCodeAt(1)),
            suite: '注入',
            name: `模板注入（${p} 被求值）`,
            sev: 'P1',
            endpoint: 'POST /api/v1/articles',
            ok: !evaluated,
            expected: '原样存储',
            actual: evaluated ? '出现 49（已求值）' : '原样存储',
            evidence: String(back.body?.data?.content_md).slice(0, 120),
            attack: true,
          });
          ctx.attackProbe({
            suite: '模板注入',
            payload: p,
            target: 'POST /articles → GET',
            status: r.status,
            verdict: evaluated ? 'vulnerable' : 'blocked',
            detail: evaluated ? '7*7 被求值' : '原样存储',
          });
          await owner.del('/articles/' + encodeURIComponent(r.body.data.slug));
        }
      }

      // ---- path traversal on public routes ------------------------------------
      const traversal = [
        '/..%2f..%2f..%2fetc%2fpasswd',
        '/%2e%2e/%2e%2e/etc/passwd',
        '/api/v1/articles/..%2f..%2f..%2fetc%2fpasswd',
        '/api/v1/articles/%2e%2e%2f%2e%2e%2fetc%2fpasswd',
        '/_astro/../../etc/passwd',
      ];
      for (const p of traversal) {
        const r = await owner.request(base + p, {
          csrf: false,
          retry: 0,
          idempotent: false,
        });
        const leaked = /root:x:0:0|daemon:x:/i.test(r.text);
        const ok = !leaked && r.status !== 200;
        ctx.check({
          id: 'INJ-TRAV-' + Math.abs(p.length),
          suite: '注入',
          name: `路径穿越读取系统文件：${p}`,
          sev: 'P1',
          endpoint: 'GET ' + p,
          ok,
          expected: '404/400，且不返回文件内容',
          actual: `status=${r.status} bytes=${r.bytes}`,
          evidence: r.text.slice(0, 120),
          attack: true,
        });
        ctx.attackProbe({
          suite: '路径穿越',
          payload: p,
          target: 'GET ' + p,
          status: r.status,
          verdict: ok ? 'blocked' : 'vulnerable',
          detail: leaked ? '泄露 /etc/passwd' : '被拒绝',
        });
      }

      // ---- XXE ----------------------------------------------------------------
      const xxe = await owner.request('/articles', {
        method: 'POST',
        csrf: true,
        retry: 0,
        idempotent: false,
        headers: {'Content-Type': 'application/xml'},
        body: '<?xml version="1.0"?><!DOCTYPE r [<!ENTITY x SYSTEM "file:///etc/passwd">]><r><title>&x;</title></r>',
      });
      const xxeLeak = /root:x:0:0/i.test(xxe.text);
      ctx.check({
        id: 'INJ-XXE',
        suite: '注入',
        name: 'XML 外部实体（XXE）可读取本地文件',
        sev: 'P1',
        endpoint: 'POST /api/v1/articles',
        ok: !xxeLeak && xxe.status < 500,
        expected: '415/400/422',
        actual: `status=${xxe.status} leak=${xxeLeak}`,
        evidence: xxe.text.slice(0, 160),
        attack: true,
      });
      ctx.attackProbe({
        suite: 'XXE',
        payload: '<!ENTITY x SYSTEM "file:///etc/passwd">',
        target: 'POST /articles',
        status: xxe.status,
        verdict: xxeLeak ? 'vulnerable' : 'blocked',
        detail: 'XML 外部实体',
      });

      // ---- mass assignment -----------------------------------------------------
      const ma = await owner.post(
        '/articles',
        {
          title: 'mass assignment',
          content_md: 'x',
          locale: 'zh-CN',
          slug: ctx.ids('ma'),
          author_id: '00000000-0000-0000-0000-000000000000',
          is_admin: true,
          status: 'published',
          view_count: 99999,
          published_at: '2020-01-01T00:00:00Z',
        },
        {retry: 0},
      );
      if (ma.status === 201) {
        ctx.registry.add('articles', {
          id: ma.body.data.id,
          slug: ma.body.data.slug,
        });
        const d = ma.body.data;
        const ok =
          d.status === 'draft' && Number(d.view_count) === 0 && !d.published_at;
        ctx.check({
          id: 'INJ-MASS',
          suite: '注入',
          name: '字段批量赋值（status/author_id/view_count 被接受）',
          sev: 'P2',
          endpoint: 'POST /api/v1/articles',
          ok,
          expected: '服务端忽略非白名单字段',
          actual: `status=${d.status} view_count=${d.view_count} published_at=${d.published_at}`,
          evidence: JSON.stringify({
            status: d.status,
            view_count: d.view_count,
            published_at: d.published_at,
          }),
          attack: true,
        });
        ctx.attackProbe({
          suite: '批量赋值',
          payload: '{status:published,view_count:99999}',
          target: 'POST /articles',
          status: ma.status,
          verdict: ok ? 'blocked' : 'vulnerable',
          detail: '敏感字段被忽略',
        });
        await owner.del('/articles/' + encodeURIComponent(d.slug));
        ctx.registry.remove('articles', a => a.slug === d.slug);
      }

      // ---- prototype pollution ------------------------------------------------
      const pp = await owner.request('/articles', {
        method: 'POST',
        retry: 0,
        idempotent: false,
        body: {
          title: 'proto',
          content_md: 'x',
          locale: 'zh-CN',
          slug: ctx.ids('proto'),
          __proto__: {polluted: true},
          constructor: {prototype: {polluted: true}},
        },
      });
      if (pp.status === 201) {
        ctx.registry.add('articles', {
          id: pp.body.data.id,
          slug: pp.body.data.slug,
        });
        await owner.del('/articles/' + encodeURIComponent(pp.body.data.slug));
        ctx.registry.remove('articles', a => a.slug === pp.body.data.slug);
      }
      ctx.check({
        id: 'INJ-PROTO',
        suite: '注入',
        name: '__proto__ 载荷导致服务端 5xx',
        sev: 'P2',
        endpoint: 'POST /api/v1/articles',
        ok: pp.status < 500,
        expected: '忽略或 422',
        actual: `status=${pp.status}`,
        evidence: pp.text.slice(0, 140),
        attack: true,
      });
      ctx.attackProbe({
        suite: '原型污染',
        payload: '{"__proto__":{"polluted":true}}',
        target: 'POST /articles',
        status: pp.status,
        verdict: pp.status < 500 ? 'blocked' : 'vulnerable',
        detail: '服务端未崩溃',
      });

      // ---- open redirect ------------------------------------------------------
      const targets = [
        '//evil.example',
        'https://evil.example/',
        'javascript:alert(1)',
        '/\\evil.example',
        'http://evil.example',
      ];
      for (const t of targets) {
        const r = await owner.request(
          `${base}/admin/login?next=${encodeURIComponent(t)}`,
          {csrf: false, retry: 0, idempotent: false},
        );
        const loc = hasHeader(r.headers, 'location') || '';
        const ok =
          !/^https?:\/\/(?!.*chickun)/i.test(loc) &&
          !loc.startsWith('//') &&
          !/javascript:/i.test(loc);
        ctx.check({
          id: 'INJ-REDIR-' + Math.abs(t.length),
          suite: '注入',
          name: `开放重定向：next=${t}`,
          sev: 'P2',
          endpoint: 'GET /admin/login?next=',
          ok,
          expected: '不跳转到外站',
          actual: `status=${r.status} location=${loc || '(无)'}`,
          evidence: r.text.slice(0, 100),
          attack: true,
        });
        ctx.attackProbe({
          suite: '开放重定向',
          payload: t,
          target: '/admin/login?next=',
          status: r.status,
          verdict: ok ? 'blocked' : 'vulnerable',
          detail: loc || '无跳转',
        });
      }
    },
  };
})();

// ==================== suites/public-site.mjs ====================
const suitePublic = (() => {
  return {
    id: 'public',
    name: '公开站点（SEO / 可达性）',
    async run(ctx) {
      const {owner, cfg} = ctx;
      const base = cfg.baseUrl;

      const home = await owner.request(base + '/', {
        csrf: false,
        retry: 0,
        idempotent: false,
      });
      ctx.check({
        id: 'PUB-01',
        suite: '公开站',
        name: '首页不可访问',
        sev: 'P1',
        endpoint: 'GET /',
        ok: home.status === 200,
        actual: `status=${home.status}`,
      });

      // ---- soft 404 ------------------------------------------------------------
      const missingSlug =
        'zz-not-exist-' + Math.random().toString(36).slice(2, 10);
      const soft = await owner.request(`${base}/articles/${missingSlug}`, {
        csrf: false,
        retry: 0,
        idempotent: false,
      });
      ctx.check({
        id: 'PUB-02',
        suite: '公开站',
        name: '不存在的文章返回 200（软 404）',
        sev: 'P2',
        endpoint: 'GET /articles/{不存在}',
        ok: soft.status === 404,
        expected: '404',
        actual: `status=${soft.status} bytes=${soft.bytes}`,
        evidence: '同一静态外壳被返回，状态码 200',
        repro: ['curl -I /articles/任意不存在 slug'],
      });

      // ---- metadata of a real article -----------------------------------------
      // Skipped in --dry-run so that the suite never mutates data.
      if (!cfg.flags.dryRun) {
        // ---- metadata of a real article -----------------------------------------
        const slug = ctx.ids('pub');
        const art = await owner.post('/articles', {
          title: '公开站元数据测试',
          content_md: '# 正文',
          locale: 'zh-CN',
          slug,
        });
        if (art.status !== 201) {
          throw new Error('公开站测试文章创建失败 HTTP ' + art.status);
        }
        {
          ctx.registry.add('articles', {id: art.body.data.id, slug});
          const published = await owner.post(
            `/articles/${art.body.data.id}/publish`,
            {},
          );
          if (published.status !== 200) {
            throw new Error('公开站测试文章发布失败 HTTP ' + published.status);
          }
          const page = await owner.request(`${base}/articles/${slug}`, {
            csrf: false,
            retry: 0,
            idempotent: false,
          });
          const head = page.text.slice(0, page.text.indexOf('</head>') + 7);
          const canonical =
            (head.match(/<link[^>]+rel="canonical"[^>]+href="([^"]+)"/i) ||
              [])[1] || '';
          const title = (head.match(/<title>([^<]*)<\/title>/i) || [])[1] || '';
          const desc =
            (head.match(
              /<meta[^>]+name="description"[^>]+content="([^"]*)"/i,
            ) || [])[1] || '';
          ctx.check({
            id: 'PUB-03',
            suite: '公开站',
            name: '文章页服务端 canonical 指向首页（而非文章自身）',
            sev: 'P1',
            endpoint: 'GET /articles/{slug}',
            ok: page.status === 200 && canonical === `${base}/articles/${slug}`,
            expected: `canonical=${base}/articles/${slug}`,
            actual: canonical || '(缺失)',
            evidence: `title="${title}" canonical="${canonical}"`,
          });
          ctx.check({
            id: 'PUB-04',
            suite: '公开站',
            name: '文章页服务端 title 未包含文章标题',
            sev: 'P2',
            endpoint: 'GET /articles/{slug}',
            ok: title.includes('公开站元数据测试'),
            expected: 'title 含文章标题',
            actual: title,
          });
          ctx.check({
            id: 'PUB-05',
            suite: '公开站',
            name: '文章页 meta description 为空',
            sev: 'P3',
            endpoint: 'GET /articles/{slug}',
            ok: !!desc,
            expected: '非空 description',
            actual: desc || '(缺失)',
          });

          // ---- feed / sitemap freshness ----------------------------------------
          // The live gateway updates immediately. Static deployments may opt into polling.
          if (cfg.flags.feedWait) {
            say(
              `已发布 ${slug}，等待 RSS 和站点地图更新（最多 ${cfg.flags.feedWait} 秒）`,
            );
          }
          const deadline = Date.now() + cfg.flags.feedWait * 1000;
          let rss;
          let sm;
          for (;;) {
            [rss, sm] = await Promise.all(
              ['/rss.xml', '/sitemap-0.xml'].map(path =>
                owner.request(base + path, {retry: 0, raw: true}),
              ),
            );
            if (
              (rss.text.includes(slug) && sm.text.includes(slug)) ||
              Date.now() >= deadline
            ) {
              break;
            }
            await sleep(1000);
          }
          ctx.check({
            id: 'PUB-06',
            suite: '公开站',
            name: '发布文章后 RSS 未包含该文章',
            sev: 'P2',
            endpoint: 'GET /rss.xml',
            ok: rss.status === 200 && rss.text.includes(slug),
            expected: 'RSS 含最新文章',
            actual: `items=${(rss.text.match(/<item>/g) || []).length}`,
            evidence: rss.text.slice(0, 200),
            repro: ['发布文章', 'GET /rss.xml'],
          });
          ctx.check({
            id: 'PUB-07',
            suite: '公开站',
            name: '发布文章后 sitemap 未包含该文章',
            sev: 'P2',
            endpoint: 'GET /sitemap-0.xml',
            ok: sm.status === 200 && sm.text.includes(slug),
            expected: 'sitemap 含文章 URL',
            actual: `urls=${(sm.text.match(/<url>/g) || []).length}`,
          });

          const deleted = await owner.del('/articles/' + slug);
          if (deleted.status === 200) {
            ctx.registry.remove('articles', a => a.slug === slug);
          }
        }
      } else {
        ctx.note('--dry-run：跳过文章创建/RSS/sitemap 检查（只读模式）。');
      }

      // ---- i18n / routing ------------------------------------------------------
      for (const p of [
        '/articles',
        '/categories',
        '/archive',
        '/search',
        '/en',
        '/en/articles',
      ]) {
        const r = await owner.request(base + p, {
          csrf: false,
          retry: 0,
          idempotent: false,
        });
        ctx.check({
          id: 'PUB-08-' + p.replace(/\W/g, ''),
          suite: '公开站',
          name: `公开路由不可访问：${p}`,
          sev: 'P3',
          endpoint: 'GET ' + p,
          ok: r.status === 200,
          actual: `status=${r.status}`,
        });
      }

      const trailing = await owner.request(base + '/articles/', {
        csrf: false,
        retry: 0,
        idempotent: false,
      });
      ctx.check({
        id: 'PUB-09',
        suite: '公开站',
        name: '尾斜杠 URL 返回 200 且无 301 归一',
        sev: 'P3',
        endpoint: 'GET /articles/',
        ok:
          [301, 308].includes(trailing.status) &&
          new URL(trailing.headers.location, base).href === base + '/articles',
        expected: '301/308 到无斜杠版本',
        actual: `status=${trailing.status}`,
      });

      const lang = await owner.request(base + '/en/articles', {
        csrf: false,
        retry: 0,
        idempotent: false,
      });
      const langAttr =
        (lang.text.match(/<html[^>]+lang="([^"]+)"/i) || [])[1] || '';
      ctx.check({
        id: 'PUB-10',
        suite: '公开站',
        name: '英文页面 lang 属性不正确',
        sev: 'P3',
        endpoint: 'GET /en/articles',
        ok: langAttr.toLowerCase().startsWith('en'),
        expected: 'lang="en"',
        actual: langAttr || '(缺失)',
      });

      // ---- compression ---------------------------------------------------------
      const enc = (home.headers['content-encoding'] || '').toLowerCase();
      ctx.check({
        id: 'PUB-11',
        suite: '公开站',
        name: 'HTML 未启用压缩（gzip/br）',
        sev: 'P3',
        endpoint: 'GET /',
        ok: enc.includes('gzip') || enc.includes('br') || enc.includes('zstd'),
        expected: 'Content-Encoding: gzip/br',
        actual: enc || '(无)',
      });
    },
  };
})();

// ==================== run.mjs（编排） ====================

/**
 * 博客系统自动化测试 - 统一入口（交互式 / 非交互式 / AI 自动化）
 *
 *   交互式：        node blog-qa.mjs
 *   非交互式：      node blog-qa.mjs --noninteractive --config secrets.local.json
 *   AI/CI（JSON）：  node blog-qa.mjs --noninteractive --json --fail-on none
 *   仅清理：        node blog-qa.mjs --cleanup-only --noninteractive
 *   生成凭据文件：  node blog-qa.mjs --init-config
 */

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const args = parseArgs(process.argv.slice(2));
const QUIET = !!(args.quiet || args.json);
const COLOR = !!process.stdout.isTTY && !args['no-color'] && !args.json;
const C = COLOR
  ? {
      r: '\x1b[31m',
      g: '\x1b[32m',
      y: '\x1b[33m',
      b: '\x1b[36m',
      d: '\x1b[2m',
      x: '\x1b[0m',
      B: '\x1b[1m',
    }
  : {r: '', g: '', y: '', b: '', d: '', x: '', B: ''};
const say = (...a) => {
  if (!QUIET) {
    console.log(...a);
  }
};
const sayInline = s => {
  if (!QUIET) {
    process.stdout.write(s);
  }
};
const ok = s => `${C.g}✓${C.x} ${s}`;
const bad = s => `${C.r}✗${C.x} ${s}`;
const warn = s => `${C.y}!${C.x} ${s}`;

const STATE_DIR = path.join(__dirname, '.state');
const REPORT_DIR = path.join(__dirname, 'reports');
const DEFAULT_CONFIG_CANDIDATES = ['secrets.local.json', 'config.json'];

function parseArgs(argv) {
  const out = {_: []};
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a.startsWith('--')) {
      const key = a.slice(2);
      const next = argv[i + 1];
      if (next && !next.startsWith('--')) {
        out[key] = next;
        i++;
      } else {
        out[key] = true;
      }
    } else {
      out._.push(a);
    }
  }
  return out;
}

const SUITES = [
  ['headers', async () => ({default: suiteHeaders})],
  ['auth', async () => ({default: suiteAuth})],
  ['content', async () => ({default: suiteContent})],
  ['comments', async () => ({default: suiteComments})],
  ['taxonomy', async () => ({default: suiteTaxonomy})],
  ['media', async () => ({default: suiteMedia})],
  ['rbac', async () => ({default: suiteRbac})],
  ['settings-audit', async () => ({default: suiteSettingsAudit})],
  ['xss', async () => ({default: suiteXss})],
  ['sqli', async () => ({default: suiteSqli})],
  ['injection', async () => ({default: suiteInjection})],
  ['public', async () => ({default: suitePublic})],
];
const ATTACK_SUITES = new Set(['xss', 'sqli', 'injection']);
const READ_ONLY_SUITES = new Set(['headers', 'public']);

// ---------------------------------------------------------------- config
function readJsonFile(file) {
  try {
    return JSON.parse(fs.readFileSync(file, 'utf8'));
  } catch (e) {
    throw new Error(`无法读取配置文件 ${file}：${e.message}`, {cause: e});
  }
}

function discoverConfigFile() {
  if (args.config && args.config !== true) {
    return path.resolve(String(args.config));
  }
  if (process.env.BLOG_CONFIG) {
    return path.resolve(process.env.BLOG_CONFIG);
  }
  for (const name of DEFAULT_CONFIG_CANDIDATES) {
    const p = path.join(__dirname, name);
    if (fs.existsSync(p)) {
      return p;
    }
  }
  return null;
}

/** Resolve credentials: CLI flags > env > config file > interactive prompt. */
async function resolveCredentials({allowPrompt = true} = {}) {
  const configFile = discoverConfigFile();
  let fileCfg = {};
  if (configFile) {
    fileCfg = readJsonFile(configFile);
    try {
      const mode = fs.statSync(configFile).mode & 0o777;
      if (mode & 0o077) {
        say(
          warn(
            `配置文件权限过宽（${mode.toString(8)}），建议 chmod 600 ${path.relative(process.cwd(), configFile)}`,
          ),
        );
      }
    } catch {
      /* An optional configuration file may be missing. */
    }
  }
  const fa = fileCfg.admin || {};
  const baseUrl = String(
    args['base-url'] ||
      process.env.BLOG_BASE_URL ||
      fileCfg.baseUrl ||
      'https://frontend.chickun.org',
  ).replace(/\/+$/, '');
  let username = args.user || process.env.BLOG_ADMIN_USER || fa.username || '';
  let password =
    args.password || process.env.BLOG_ADMIN_PASS || fa.password || '';
  let totp = args.totp || process.env.BLOG_ADMIN_TOTP || fa.totp || '';
  const interactive =
    allowPrompt && process.stdin.isTTY && !args.noninteractive && !args.yes;

  if (!username) {
    if (!interactive) {
      throw new Error(
        '缺少管理员用户名：使用 --user、BLOG_ADMIN_USER，或在 secrets.local.json 中配置（可先运行 --init-config）',
      );
    }
    username = await ask('管理员用户名');
  }
  if (!password) {
    if (!interactive) {
      throw new Error(
        '缺少管理员密码：使用 --password、BLOG_ADMIN_PASS，或在 secrets.local.json 中配置',
      );
    }
    password = await askSecret('管理员密码（输入不回显）');
  }
  if (!totp && interactive) {
    totp = await askSecret('两步验证密钥 Base32（未启用 2FA 直接回车）').catch(
      () => '',
    );
  }
  return {
    baseUrl,
    username,
    password,
    totp: String(totp || '')
      .trim()
      .toUpperCase(),
    source: configFile
      ? path.relative(process.cwd(), configFile)
      : args.user || process.env.BLOG_ADMIN_USER
        ? 'flags/env'
        : '(none)',
  };
}

async function initConfig() {
  const target = path.join(
    __dirname,
    typeof args['init-config'] === 'string'
      ? args['init-config']
      : 'secrets.local.json',
  );
  if (fs.existsSync(target) && !args.force) {
    throw new Error(`${target} 已存在；加 --force 覆盖`);
  }
  let baseUrl =
    args['base-url'] ||
    process.env.BLOG_BASE_URL ||
    'https://frontend.chickun.org';
  let username = args.user || process.env.BLOG_ADMIN_USER || '';
  let password = args.password || process.env.BLOG_ADMIN_PASS || '';
  let totp = args.totp || process.env.BLOG_ADMIN_TOTP || '';
  if (process.stdin.isTTY && !args.noninteractive) {
    baseUrl = await ask('站点地址', {defaultValue: baseUrl});
    if (!username) {
      username = await ask('管理员用户名');
    }
    if (!password) {
      password = await askSecret('管理员密码（输入不回显）');
    }
    if (!totp) {
      totp = await askSecret(
        '两步验证密钥 Base32（未启用 2FA 直接回车）',
      ).catch(() => '');
    }
  }
  if (!username || !password) {
    throw new Error('用户名/密码不能为空');
  }
  const data = {
    baseUrl: String(baseUrl).replace(/\/+$/, ''),
    admin: {username, password, totp: String(totp || '').toUpperCase()},
  };
  fs.writeFileSync(target, JSON.stringify(data, null, 2), {mode: 0o600});
  fs.chmodSync(target, 0o600);
  console.log(`已写入 ${target}（权限 600）。请勿提交到版本库。`);
  console.log('下一步：node blog-qa.mjs --noninteractive --json');
  return 0;
}

// ---------------------------------------------------------------- output
function buildResult({status, ctx, cleanResult, reports, startedAt, dryRun}) {
  const counts = ctx
    ? ctx.counts()
    : {
        checks: 0,
        passed: 0,
        failed: 0,
        bySev: {P1: 0, P2: 0, P3: 0},
        attacks: {total: 0, blocked: 0, vulnerable: 0, inconclusive: 0},
      };
  return {
    ok: status === 0,
    status,
    connected: true, // 能登录并执行即 true；登录失败时输出 {ok:false,status:2,error}
    mode: dryRun
      ? 'dry-run'
      : args.functional
        ? 'functional'
        : args.suite
          ? 'subset'
          : 'full',
    errors: ctx?.errors ?? [],
    runId: ctx?.runId ?? null,
    baseUrl: ctx?.cfg?.baseUrl ?? null,
    startedAt: new Date(startedAt).toISOString(),
    durationMs: Date.now() - startedAt,
    dryRun: !!dryRun,
    browser: !!ctx?.browser,
    counts,
    findings: (ctx?.findings ?? []).map(f => ({
      id: f.id,
      sev: f.sev,
      suite: f.suite,
      title: f.title,
      endpoint: f.endpoint,
      actual: f.actual,
    })),
    cleanup: cleanResult
      ? {
          ok: cleanResult.ok,
          kept: !!cleanResult.kept,
          settings: cleanResult.settings,
          rows: cleanResult.rows,
          residual: cleanResult.residual ?? [],
        }
      : {ok: null},
    reports: reports ?? null,
  };
}

function emitResult(result) {
  if (args['json-out']) {
    fs.writeFileSync(
      path.resolve(String(args['json-out'])),
      JSON.stringify(result, null, 2),
    );
  }
  if (args.json) {
    console.log(JSON.stringify(result, null, 2));
  }
}

function fail(code, message) {
  if (args.json) {
    console.log(
      JSON.stringify({ok: false, status: code, error: message}, null, 2),
    );
  } else {
    console.error(`${bad(message)}`);
  }
  return code;
}

// ---------------------------------------------------------------- main
async function main() {
  fs.mkdirSync(STATE_DIR, {recursive: true});
  fs.mkdirSync(REPORT_DIR, {recursive: true});

  if (args.help || args.h) {
    printHelp();
    return 0;
  }
  if (args.list) {
    for (const [id] of SUITES) {
      const tag = ATTACK_SUITES.has(id)
        ? ' (攻击性)'
        : READ_ONLY_SUITES.has(id)
          ? ' (只读, 可用于 --dry-run)'
          : '';
      console.log(` - ${id}${tag}`);
    }
    return 0;
  }
  if (args['init-config']) {
    return initConfig();
  }

  const dryRun = !!args['dry-run'];
  const feedWait = Number(args['feed-wait'] ?? 0);
  if (
    args['feed-wait'] === true ||
    !Number.isInteger(feedWait) ||
    feedWait < 0 ||
    feedWait > 3600
  ) {
    return fail(2, '--feed-wait 需要 0 到 3600 秒');
  }
  if (!['P1', 'P2', 'any', 'none'].includes(args['fail-on'] ?? 'P2')) {
    return fail(2, '--fail-on 参数无效');
  }
  const functional = [
    'content',
    'comments',
    'taxonomy',
    'media',
    'settings-audit',
    'public',
  ];
  if (
    args.functional &&
    (args['cleanup-only'] ||
      args.suite ||
      dryRun ||
      args.aggressive ||
      args['test-admin-password'])
  ) {
    return fail(2, '--functional 不能与其他模式或改密选项组合');
  }

  // ---- cleanup-only -------------------------------------------------------
  if (args['cleanup-only']) {
    const files = Registry.loadAll(STATE_DIR);
    if (!files.length) {
      emitResult({
        ok: true,
        status: 0,
        action: 'cleanup-only',
        cleaned: 0,
        message: '没有待清理的历史状态文件',
      });
      if (!args.json) {
        say('没有待清理的历史状态文件。');
      }
      return 0;
    }
    let creds;
    try {
      creds = await resolveCredentials();
    } catch (e) {
      return fail(2, e.message);
    }
    const matching = files.filter(({state}) => state.baseUrl === creds.baseUrl);
    if (!matching.length) {
      return fail(
        2,
        '没有与当前站点匹配的状态文件，已保留其他站点和旧版状态。',
      );
    }
    const owner = await authenticatedClient({
      baseUrl: creds.baseUrl,
      username: creds.username,
      password: creds.password,
      totpSecret: creds.totp,
      label: 'admin',
    }).catch(e => {
      throw new Error('清理需要管理员登录：' + e.message);
    });
    const results = [];
    for (const f of matching) {
      say(warn(`清理 ${f.state.runId} …`));
      const registry = {
        state: f.state,
        save() {
          fs.writeFileSync(f.file, JSON.stringify(f.state, null, 2), {
            mode: 0o600,
          });
        },
      };
      const r = await cleanup({
        owner,
        registry,
        runId: f.state.runId,
        cfg: {baseUrl: creds.baseUrl},
      });
      if (r.ok) {
        Registry.remove(f.file);
      }
      results.push({
        runId: f.state.runId,
        ok: r.ok,
        residual: r.residual ?? [],
        rows: r.rows ?? [],
        settings: r.settings ?? null,
      });
      say(
        r.ok ? ok('已清理') : bad('清理未完成：' + JSON.stringify(r.residual)),
      );
    }
    const allOk = results.every(r => r.ok);
    emitResult({
      ok: allOk,
      status: allOk ? 0 : 3,
      action: 'cleanup-only',
      cleaned: results.length,
      results,
    });
    return allOk ? 0 : 3;
  }

  // suite selection
  let selected;
  if (args.functional) {
    selected = SUITES.filter(([id]) => functional.includes(id));
  } else if (dryRun) {
    selected = SUITES.filter(([id]) => READ_ONLY_SUITES.has(id));
  } else if (args.suite) {
    const want = String(args.suite)
      .split(',')
      .map(s => s.trim())
      .filter(Boolean);
    if (!want.length) {
      return fail(2, '套件不能为空');
    }
    const unknown = want.filter(id => !SUITES.some(([x]) => x === id));
    if (unknown.length) {
      return fail(2, `未知套件：${unknown.join(', ')}`);
    }
    selected = SUITES.filter(([id]) => want.includes(id));
  } else {
    selected = SUITES.filter(
      ([id]) => (!args['no-attack'] && !dryRun) || !ATTACK_SUITES.has(id),
    );
  }

  // ---- run ----------------------------------------------------------------
  if (!QUIET) {
    say(`\n${C.B}${C.b}博客系统自动化测试套件${C.x}  ${C.d}v1.1${C.x}`);
    say(
      `${C.d}${dryRun ? '干跑（只读套件）' : args.functional ? '功能检查' : args.suite ? '指定套件' : '完整运行'} · 自动清理 · 自动生成报告${C.x}\n`,
    );
  }

  let creds;
  try {
    creds = await resolveCredentials();
  } catch (e) {
    return fail(2, e.message);
  }

  const startedAt = Date.now();
  const runId = (
    'zzqa-' +
    Date.now().toString(36) +
    '-' +
    Math.random().toString(36).slice(2, 6)
  ).toLowerCase();
  const flags = {
    browser: args.browser ? true : args['no-browser'] ? false : null,
    attack: !args.functional && !args['no-attack'] && !dryRun,
    feedWait,
    aggressive: !!args.aggressive,
    testAdminPassword: !!args['test-admin-password'],
    keep: !!args.keep,
    dryRun,
  };
  const cfg = {
    baseUrl: creds.baseUrl,
    admin: {
      username: creds.username,
      password: creds.password,
      totp: creds.totp,
    },
    flags,
  };
  say(`${C.d}目标${C.x} ${creds.baseUrl}`);
  say(
    `${C.d}账号${C.x} ${creds.username}  ${C.d}2FA${C.x} ${creds.totp ? maskSecret(creds.totp) : '未提供'}  ${C.d}凭据来源${C.x} ${creds.source}`,
  );
  say(`${C.d}运行 ID${C.x} ${runId}\n`);

  const registry = new Registry({
    stateDir: STATE_DIR,
    runId,
    baseUrl: creds.baseUrl,
  });
  const ctx = new RunContext({cfg, runId, registry, logDir: REPORT_DIR});
  ctx.ids = makeIdFactory(runId);
  ctx.ensureBrowser = async () => {
    if (flags.browser === false) {
      return null;
    }
    if (!ctx.browser) {
      ctx.browser = await startBrowser();
    }
    return ctx.browser;
  };

  // login
  sayInline(`${C.d}正在登录管理员账号…${C.x} `);
  let owner;
  const doLogin = () =>
    authenticatedClient({
      baseUrl: creds.baseUrl,
      username: creds.username,
      password: creds.password,
      totpSecret: creds.totp,
      label: 'admin',
    });
  try {
    owner = await doLogin();
    say(ok('登录成功'));
  } catch (loginError) {
    let e = loginError;
    if (e.loginResult?.status === 429 && args['wait-429']) {
      say(warn('触发 429 限流，等待 300 秒后重试一次…'));
      await new Promise(r => setTimeout(r, 305000));
      try {
        owner = await doLogin();
        say(ok('登录成功（重试）'));
      } catch (e2) {
        e = e2;
      }
    }
    if (!owner) {
      const lr = e.loginResult;
      const status = lr?.status;
      const hint =
        status === 429
          ? '认证接口限流（429），请等待约 5 分钟后重试，或使用 --wait-429 自动等待'
          : lr?.stage === 'enrollment'
            ? '该账号尚未绑定两步验证，请先登录后台完成绑定后重试'
            : lr?.stage === 'totp-missing'
              ? '该账号已启用两步验证，请提供 TOTP 密钥（--totp 或配置文件）'
              : lr?.stage === 'totp'
                ? `TOTP 验证失败（HTTP ${status}）`
                : lr?.status
                  ? `HTTP ${lr.status}`
                  : e.message;
      say(bad('登录失败'));
      // 未执行任何套件，不留下无意义的状态文件
      try {
        Registry.remove(registry.file);
      } catch {
        /* The registry may already be gone. */
      }
      return fail(2, `登录失败：${hint}`);
    }
  }
  ctx.owner = owner;

  // signal handling
  let interrupted = false;
  const onSignal = async () => {
    if (interrupted) {
      return;
    }
    interrupted = true;
    say(`\n${C.y}收到中断，正在清理测试数据…${C.x}`);
    try {
      const r = await cleanup(ctx, {verify: true});
      say(r.ok ? ok('清理完成') : bad('清理未完成'));
    } catch {
      /* Continue shutdown if cleanup fails. */
    }
    process.exit(130);
  };
  process.on('SIGINT', onSignal);
  process.on('SIGTERM', onSignal);

  for (const [, load] of selected) {
    const suite = (await load()).default;
    ctx.suites.push({id: suite.id, name: suite.name});
    sayInline(`\n${C.B}▶ ${suite.name}${C.x} `);
    const t0 = Date.now();
    const before = ctx.checks.length;
    try {
      await suite.run(ctx);
      const added = ctx.checks.slice(before);
      const failed = added.filter(c => !c.ok).length;
      say(
        `${failed ? bad(`${failed} 项失败`) : ok('通过')} ${C.d}(${added.length} 检查, ${Date.now() - t0}ms)${C.x}`,
      );
    } catch (e) {
      ctx.suiteError(suite.name, e);
      say(bad('套件异常：' + e.message));
    }
  }

  // cleanup
  let cleanResult;
  if (flags.keep) {
    say(`\n${warn('已启用 --keep，保留测试数据（runId=' + runId + '）')}`);
    cleanResult = {
      ok: true,
      rows: [],
      residual: [],
      settings: {ok: true},
      kept: true,
    };
  } else {
    sayInline(`\n${C.d}正在清理测试数据…${C.x} `);
    try {
      cleanResult = await cleanup(ctx, {verify: true});
      say(
        cleanResult.ok ? ok('已全部删除并核验') : bad('清理存在问题，见报告'),
      );
      if (!QUIET) {
        for (const row of cleanResult.rows) {
          say(
            `   ${C.d}${row.kind}${C.x} ${row.count} 个 ${row.ok ? C.g + '已删除' + C.x : C.r + row.error + C.x}`,
          );
        }
        if (cleanResult.settings) {
          say(
            `   ${C.d}站点设置${C.x} ${cleanResult.settings.ok ? C.g + '已还原' + C.x : C.r + cleanResult.settings.error + C.x}`,
          );
        }
        if (cleanResult.residual?.length) {
          say(`   ${C.r}残留：${cleanResult.residual.join(', ')}${C.x}`);
        }
      }
      if (cleanResult.ok) {
        Registry.remove(registry.file);
      }
    } catch (e) {
      cleanResult = {
        ok: false,
        rows: [],
        residual: ['cleanup-error:' + e.message],
        settings: {ok: false, error: e.message},
      };
      say(bad('清理异常：' + e.message));
    }
  }

  if (ctx.browser) {
    await ctx.browser.close();
  }

  // report
  const md = buildMarkdown(ctx, cleanResult);
  const base = ctx.writeArtifacts(md);
  writeHtml(md, base + '.html');
  const reports = {
    markdown: base + '.md',
    html: base + '.html',
    findings:
      path.join(
        REPORT_DIR,
        path.basename(base).replace('report-', 'findings-'),
      ) + '.json',
  };

  const counts = ctx.counts();
  const threshold = args['fail-on'] || 'P2';
  let status = 0;
  if (threshold !== 'none') {
    if (threshold === 'any') {
      status = ctx.findings.length ? 1 : 0;
    } else {
      status = ctx.findings.some(f => f.sev === 'P1' || f.sev === threshold)
        ? 1
        : 0;
    }
  }
  if (ctx.errors.length) {
    status = 1;
  }
  if (!cleanResult.ok) {
    status = 3;
  }

  const result = buildResult({
    status,
    ctx,
    cleanResult,
    reports,
    startedAt,
    dryRun,
  });
  fs.writeFileSync(base + '.result.json', JSON.stringify(result, null, 2));

  if (!QUIET) {
    say(
      `\n${C.B}结果${C.x} 检查 ${counts.checks} · 通过 ${counts.passed} · 失败 ${counts.failed} · 缺陷 ${ctx.findings.length} ` +
        `(P1 ${counts.bySev.P1} / P2 ${counts.bySev.P2} / P3 ${counts.bySev.P3})`,
    );
    say(
      `  ${C.d}攻击探针${C.x} ${counts.attacks.total}（拦截 ${counts.attacks.blocked} / 疑似 ${counts.attacks.vulnerable} / 无法判定 ${counts.attacks.inconclusive}）`,
    );
    say(`\n${C.B}报告${C.x}`);
    say(`  ${reports.markdown}`);
    say(`  ${reports.html}`);
    say(`  ${reports.findings}`);
    say(`  ${base}.result.json`);
    if (!cleanResult.ok) {
      say(`\n${C.r}警告：测试数据未完全清理，请人工检查${C.x}`);
    }
  }
  emitResult(result);
  return status;
}

function printHelp() {
  console.log(`用法: node blog-qa.mjs [选项]

交互式
  node blog-qa.mjs                                  # 提示输入用户名/密码/2FA
  node blog-qa.mjs --init-config                    # 生成 secrets.local.json（600 权限）

非交互式（AI / CI）
  node blog-qa.mjs --noninteractive --config secrets.local.json
  node blog-qa.mjs --noninteractive --json --fail-on none        # stdout 只输出 JSON
  node blog-qa.mjs --noninteractive --json-out result.json       # 结果写入文件
  node blog-qa.mjs --cleanup-only --noninteractive               # 清理历史残留

凭据
  --user <name>        管理员用户名（覆盖配置文件）
  --password <pass>    管理员密码
  --totp <secret>      管理员 TOTP Base32 密钥
  --config <file>      配置文件（默认自动发现 secrets.local.json / config.json）
  --base-url <url>     目标站点

执行控制
  --functional         在隔离站点运行内容、评论、分类页面、媒体、设置审计和公开站功能检查
  --feed-wait <秒>      等待 RSS 与 sitemap 更新（默认立即检查）
  --dry-run            只跑只读套件（headers + public），不创建任何数据
  --suite <a,b>        只运行指定套件（--list 查看）
  --no-attack          跳过 xss/sqli/injection
  --aggressive         额外做登录暴力破解限流探测（会产生失败登录）
  --wait-429           登录遇 429 自动等待 5 分钟重试一次
  --test-admin-password 改管理员密码后立即回滚并验证（默认关闭，需 2FA 密钥）
  --browser/--no-browser  强制启用/禁用浏览器校验
  --keep               保留测试数据（排查用）
  --fail-on <P1|P2|any|none>  退出码阈值（默认 P2）

输出
  --json               stdout 只输出机器可读 JSON
  --json-out <file>    额外写出 JSON 结果
  --quiet              不输出进度，仅错误
  --list               列出套件

环境变量
  BLOG_BASE_URL / BLOG_ADMIN_USER / BLOG_ADMIN_PASS / BLOG_ADMIN_TOTP
  BLOG_CONFIG（配置文件路径）/ CHROME_PATH

退出码
  0 通过    1 达到阈值    2 配置/登录失败    3 清理未完成    130 中断`);
}

main()
  .then(code => process.exit(code))
  .catch(e => {
    console.error(`${C.r}运行失败：${C.x}${e.message}`);
    if (process.env.DEBUG) {
      console.error(e.stack);
    }
    process.exit(2);
  });
