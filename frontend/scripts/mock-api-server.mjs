#!/usr/bin/env node
/**
 * mock-api-server.mjs —— 本地开发与 Playwright E2E 用的 **mock 后端**。
 *
 * ⚠️ 纯 Node 实现，**不引入任何 npm 依赖**（只用 node: 内置模块）。
 * ⚠️ 只为开发/测试服务，绝不部署到生产：数据全部来自仓库内的 `fixtures/*.json`，
 *    启动时深拷贝进内存，写操作只改内存，进程退出即还原。
 *
 * 实现的契约以 `API.md` 为准：
 *   - 统一信封 `{ data, meta }`；列表 meta = `{ page_size, next_cursor, has_more }`；
 *   - 错误为 RFC 9457 problem+json（`application/problem+json`），422 带 `errors[]`；
 *   - Cookie 三件套：access(HttpOnly,Path=/)、refresh(HttpOnly,Path=/api/v1/auth)、
 *     csrf(非 HttpOnly,Path=/)。默认与生产一致：带 `Secure`，名字带 `__Host-` / `__Secure-`
 *     前缀（`__Host-access_token` 等）；`--insecure-cookies` 切到 dev 模式的不带前缀名字；
 *   - 所有写请求（POST/PATCH/PUT/DELETE）做 CSRF 双提交校验
 *     （`X-CSRF-Token` 必须等于 csrf cookie），登录/注册/setup/2FA challenge 除外；
 *   - `POST` 支持 `Idempotency-Key`（24h 内重放第一次结果，内存 Map）；
 *   - 真游标分页（base64url 的 `{k,id}`）+ `page_size`(默认 20/上限 100/越界 422)
 *     + `sort` 白名单（非法 422）；
 *   - `X-Timezone` 影响 `*_local` 与 `timezone`，非法时区 → 422（不静默回退）；
 *   - 匿名只能看到 `status=published && published_at <= now`，草稿/定时详情 404。
 *
 * ── 两种运行模式 ───────────────────────────────────────────────────────────
 *  1) 只提供 API（给 `astro dev` 的 `/api` 代理用，见 astro.config.mjs devProxy 默认 8787）：
 *       node scripts/mock-api-server.mjs --api-only --port 8787
 *  2) 同一个 origin 上同时提供 `dist/` 静态产物与 `/api/**`（模拟真实网关同源部署）：
 *       node scripts/mock-api-server.mjs --static dist --port 4321
 *     正确处理目录索引 index.html、404.html（带 404 状态码）、
 *     `/_astro/*` 的 `Cache-Control: public, max-age=31536000, immutable`。
 *
 * ── 测试账号（`--test-credentials`，默认启用；`--no-test-credentials` 关闭）────
 *   admin  / admin-password   group=root  ，无 2FA，permissions=["*"]
 *   twofa  / twofa-password   group=admin ，需要 2FA（TOTP 固定 123456，另支持 email/recovery_code）
 *   reader / reader-password  group=reader，权限仅 ["*:read"]（用于验证 403 与菜单隐藏）
 *   enroll / enroll-password  group=admin ，强制 2FA 但未绑定 → 返回 2fa_enrollment_required
 *   启动时会把这些账号打印到 stdout。
 *
 * `--port 0` 时打印实际监听端口，并始终输出一行 `MOCK_API_READY <url>`（E2E 会等这一行）。
 *
 * ── 相对 API.md 的简化（详见文末注释与交付说明）─────────────────────────────
 *   - 速率限制、审计写失败回滚、图片解码重编码、HMAC 防盗链等未实现（mock 无意义）；
 *   - 2FA 验证码固定为 123456；recovery_code 接受任意 `XXXX-XXXX` 形状的码；
 *   - DST 只做当前时刻的偏移计算（不处理历史/未来夏令时切换）；
 *   - PATCH /users/me 仍要求 `user:update:own` 权限，因此只有 `*:read` 的 reader 会得到 403。
 */

import http from 'node:http';
import {randomBytes, randomUUID} from 'node:crypto';
import {existsSync, readFileSync, statSync} from 'node:fs';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {readingMinutes} from '../src/lib/format/reading-time.mjs';

// 0. 路径与常量

const here = path.dirname(fileURLToPath(import.meta.url));
const PROJECT_ROOT = path.resolve(here, '..');
const FIXTURES_DIR = path.join(PROJECT_ROOT, 'fixtures');
const STARTED_AT = Date.now();

const DEFAULT_PAGE_SIZE = 20;
const MAX_PAGE_SIZE = 100;
const PROBLEM_BASE = 'https://blog-backend.local/problems';
const API_PREFIX = '/api/v1';
const OPERATIONAL_PATHS = new Set([
  '/healthz',
  '/readyz',
  '/metrics',
  '/openapi.json',
]);

/** 写请求需要 CSRF 双提交，这些路径豁免（没有会话）。 */
const CSRF_EXEMPT = new Set([
  '/auth/sessions',
  '/users',
  '/auth/2fa/challenges',
  '/auth/2fa/email-codes',
  '/setup',
]);

/** 组名 → 是否强制 2FA（root 不强制，以便 admin 测试账号按需求无 2FA）。 */
const TWO_FACTOR_MANDATED_GROUPS = new Set(['admin', 'superadmin']);

/** 组基线权限（简化：只覆盖测试需要的粒度，真实后端是完整的权限引擎）。 */
/**
 * 新权限模型：每用户一个 JSONB 矩阵，own/other 各一个十六进制掩码。
 * 位：1 读、2 增、4 改（含发布）、8 删。管理员（is_admin）无视矩阵。
 */
const READONLY_MATRIX = {
  post: {own: '1', other: '1'},
  comment: {own: '1', other: '1'},
};

const FULL_MATRIX = {
  post: {own: 'F', other: 'F'},
  comment: {own: 'F', other: 'F'},
};

/** 按组给新用户一个默认矩阵（组只是标签，这里仅用于 mock 的初始值）。 */
const GROUP_DEFAULT_MATRIX = {
  root: FULL_MATRIX,
  superadmin: FULL_MATRIX,
  admin: FULL_MATRIX,
  author: {post: {own: 'F', other: '1'}, comment: {own: 'F', other: '1'}},
  member: {post: {own: '1', other: '1'}, comment: {own: '3', other: '1'}},
  reader: READONLY_MATRIX,
};

const IS_ADMIN_GROUPS = new Set(['root', 'superadmin', 'admin']);

function maskBit(mask, bit) {
  const value = Number.parseInt(String(mask ?? '0'), 16);
  return Number.isFinite(value) && (value & bit) !== 0;
}

/**
 * 把矩阵翻译成旧字符串权限集合，供 mock 内部的 50+ 处 hasPermission 断言复用。
 * 这是 mock 的兼容层，真实后端直接按位判定。
 */
function permissionsFromMatrix(user) {
  if (!user) {
    return [];
  }
  if (user.is_admin) {
    return ['*'];
  }
  const matrix = user.permissions ?? READONLY_MATRIX;
  const out = new Set();
  const post = matrix.post ?? {own: '1', other: '1'};
  const comment = matrix.comment ?? {own: '1', other: '1'};

  if (maskBit(post.own, 1)) {
    out.add('article:read');
  }
  if (maskBit(post.own, 2)) {
    out.add('article:create');
  }
  if (maskBit(post.own, 4)) {
    out.add('article:update:own');
    out.add('article:publish');
  }
  if (maskBit(post.own, 8)) {
    out.add('article:delete:own');
  }
  if (maskBit(post.other, 1)) {
    out.add('article:read');
  }
  if (maskBit(post.other, 4)) {
    out.add('article:update:any');
    out.add('article:publish');
  }
  if (maskBit(post.other, 8)) {
    out.add('article:delete:any');
    out.add('article:moderate');
  }
  if (maskBit(comment.own, 1)) {
    out.add('comment:read');
  }
  if (maskBit(comment.own, 2)) {
    out.add('comment:create');
  }
  if (maskBit(comment.own, 4)) {
    out.add('comment:update:own');
  }
  if (maskBit(comment.own, 8)) {
    out.add('comment:delete:own');
  }
  if (maskBit(comment.other, 1)) {
    out.add('comment:read');
  }
  if (maskBit(comment.other, 8)) {
    out.add('comment:delete:any');
  }
  if (maskBit(comment.other, 4)) {
    out.add('article:moderate');
  }

  // 所有人管理自己的资料、点赞、收藏。
  out.add('user:update:own');
  out.add('like:create');
  out.add('bookmark:create');
  return [...out].sort();
}

/** 站点设置的公开子集（匿名 GET /settings 返回这些键）。 */
const PUBLIC_SETTING_KEYS = [
  'site.title',
  'site.description',
  'site.base_url',
  'site.default_timezone',
  'registration.enabled',
  'registration.default_group',
  'registration.require_email_verification',
  'comment.moderation_enabled',
  'content.default_page_size',
  'content.max_page_size',
  'content.post_requires_approval',
  'csp.extra_directives',
];

/** PATCH /settings 允许的键（API.md §15）。 */
const MUTABLE_SETTING_KEYS = new Set(PUBLIC_SETTING_KEYS);

/** 只读键前缀/键名：通过 API 修改 → 422。 */
const READONLY_SETTING_KEYS = new Set([
  'eol.safe_mode_strict',
  'security.session_access_token_minutes',
]);
const READONLY_SETTING_PREFIXES = ['security.'];

/** RFC 3339，必须带显式偏移（API.md §1.1）。 */
const RFC3339_OFFSET =
  /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})$/;

const MIME_WHITELIST = new Set([
  'image/jpeg',
  'image/png',
  'image/webp',
  'image/gif',
  'image/avif',
]);

/** 1x1 透明 PNG（内联 Buffer，GET /media/{id} 用）。 */
const ONE_PIXEL_PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64',
);

// 1. 基础设施：ProblemError / fixture 读取 / JSON 序列化

class ProblemError extends Error {
  constructor(status, suffix, detail, extra = {}, instance = undefined) {
    super(detail);
    this.status = status;
    this.suffix = suffix;
    this.detail = detail;
    this.extra = extra;
    this.instance = instance;
  }
}

function readFixture(name) {
  const file = path.join(FIXTURES_DIR, name);
  try {
    return JSON.parse(readFileSync(file, 'utf8')).data;
  } catch (error) {
    throw new Error(
      `[mock-api] 读取 fixtures/${name} 失败：${error instanceof Error ? error.message : String(error)}`,
      {cause: error},
    );
  }
}

/**
 * 序列化 JSON，并按 API.md §1.3 把 `<` `>` `&` U+2028 U+2029 转义成 \uXXXX，
 * 这样响应体嵌入 HTML `<script>` 时无法逃逸。用户可控内容（评论/标题）因此安全。
 */
function serializeJson(value) {
  return JSON.stringify(value)
    .replace(/</g, '\\u003c')
    .replace(/>/g, '\\u003e')
    .replace(/&/g, '\\u0026')
    .replace(/\u2028/g, '\\u2028')
    .replace(/\u2029/g, '\\u2029');
}

const TITLES = {
  400: 'Bad Request',
  401: 'Unauthorized',
  403: 'Forbidden',
  404: 'Not Found',
  405: 'Method Not Allowed',
  409: 'Conflict',
  410: 'Gone',
  413: 'Payload Too Large',
  415: 'Unsupported Media Type',
  422: 'Unprocessable Entity',
  429: 'Too Many Requests',
  500: 'Internal Server Error',
  503: 'Service Unavailable',
};

/** 校验失败：统一 422 + errors[]。 */
function validationError(
  errors,
  detail = 'The request contains invalid fields; see `errors` for details',
) {
  return new ProblemError(422, 'validation-failed', detail, {errors});
}

function forbidden(
  detail = 'You do not have permission to perform this action',
) {
  return new ProblemError(403, 'forbidden', detail);
}

function notFound(detail = 'Resource not found') {
  return new ProblemError(404, 'not-found', detail);
}

function unauthorized(detail = 'Authentication required') {
  return new ProblemError(401, 'unauthorized', detail);
}

function conflict(detail = 'Resource already exists') {
  return new ProblemError(409, 'conflict', detail);
}

// 2. 内存数据库（深拷贝 fixtures）

const clone = value => structuredClone(value);

const db = {
  settings: clone(readFixture('settings.json')),
  articles: clone(readFixture('articles.json')),
  categories: clone(readFixture('categories.json')),
  pages: clone(readFixture('pages.json')),
  comments: clone(readFixture('comments.json')),
  users: clone(readFixture('users.json')),
  groups: clone(readFixture('groups.json')),
  alerts: clone(readFixture('alerts.json')),
  auditLogs: clone(readFixture('audit-logs.json')),
  media: clone(readFixture('media.json')),
};

/** 测试账号：username → { userId, password, twofa }。 */
const accounts = new Map();

/** 当前会话的 refresh 一次性轮换状态。 */
const sessions = new Map(); // accessToken → { userId, csrfToken, refreshToken }
const refreshTokens = new Map(); // refreshToken → { userId, accessToken, used }
const sessionsByUser = new Map(); // userId → Set<accessToken>
const challenges = new Map(); // challengeId → { userId, expiresAt }
const pendingTotpSecrets = new Map(); // userId → secret
const recoveryCodes = new Map(); // userId → string[]
const slugHistory = new Map(); // `${kind}:${oldSlug}` → newSlug

function addUser(user) {
  const normalized = {
    is_admin: IS_ADMIN_GROUPS.has(user.group),
    permissions: GROUP_DEFAULT_MATRIX[user.group] ?? READONLY_MATRIX,
    ban: null,
    ...user,
  };
  const existing = db.users.find(u => u.id === normalized.id);
  if (existing) {
    Object.assign(existing, normalized);
  } else {
    db.users.push(normalized);
  }
  return db.users.find(u => u.id === normalized.id);
}

function findUser(id) {
  return db.users.find(u => u.id === id) ?? null;
}

/** 到期的封禁按正常账号处理（惰性解封）。 */
function refreshBan(user) {
  if (!user || user.status !== 'banned') {
    return;
  }
  const until = user.ban?.banned_until;
  if (until && Date.parse(until) <= Date.now()) {
    user.status = 'active';
    user.ban = null;
  }
}

/** 403 account-banned：携带原因与解封时间，供前端封禁页展示。 */
function bannedError(user) {
  const extra = {};
  if (user.ban?.banned_until) {
    extra.banned_until = user.ban.banned_until;
  }
  if (user.ban?.reason) {
    extra.ban_reason = user.ban.reason;
  }
  return new ProblemError(
    403,
    'account-banned',
    'This account has been banned',
    extra,
  );
}

function findUserByUsername(username) {
  const needle = String(username ?? '').toLowerCase();
  return db.users.find(u => u.username.toLowerCase() === needle) ?? null;
}

function userRef(user) {
  if (!user) {
    return null;
  }
  return {
    id: user.id,
    username: user.username,
    display_name: user.display_name ?? null,
  };
}

function registerTestAccounts() {
  accounts.set('alice', {
    userId: 'usr-0000-0000-0000-000000000002',
    password: 'alice-password',
    twofa: 'none',
  });

  // admin 复用 fixtures 里的 root 用户（usr-...001），但按需求关闭 2FA。
  const admin = findUser('usr-0000-0000-0000-000000000001');
  admin.group = 'root';
  admin.status = 'active';
  admin.two_factor = {totp_enabled: false, email_enabled: false};
  accounts.set('admin', {
    userId: admin.id,
    password: 'admin-password',
    twofa: 'none',
  });

  const reader = addUser({
    id: 'usr-0000-0000-0000-0000000000a1',
    username: 'reader',
    email: 'reader@example.com',
    display_name: 'Reader',
    avatar_url: null,
    bio: null,
    group: 'reader',
    status: 'active',
    timezone: 'Asia/Shanghai',
    email_verified_at: '2026-01-01T00:00:00Z',
    two_factor: {totp_enabled: false, email_enabled: false},
    last_login_at: null,
    created_at: '2026-01-01T00:00:00Z',
  });
  accounts.set('reader', {
    userId: reader.id,
    password: 'reader-password',
    twofa: 'none',
  });

  const twofa = addUser({
    id: 'usr-0000-0000-0000-0000000000a2',
    username: 'twofa',
    email: 'twofa@example.com',
    display_name: 'Two Factor',
    avatar_url: null,
    bio: null,
    group: 'admin',
    status: 'active',
    timezone: 'Asia/Shanghai',
    email_verified_at: '2026-01-01T00:00:00Z',
    two_factor: {totp_enabled: true, email_enabled: true},
    last_login_at: null,
    created_at: '2026-01-01T00:00:00Z',
  });
  accounts.set('twofa', {
    userId: twofa.id,
    password: 'twofa-password',
    twofa: 'totp',
  });

  const enroll = addUser({
    id: 'usr-0000-0000-0000-0000000000a3',
    username: 'enroll',
    email: 'enroll@example.com',
    display_name: 'Enroll',
    avatar_url: null,
    bio: null,
    group: 'admin',
    status: 'active',
    timezone: 'Asia/Shanghai',
    email_verified_at: '2026-01-01T00:00:00Z',
    two_factor: {totp_enabled: false, email_enabled: false},
    last_login_at: null,
    created_at: '2026-01-01T00:00:00Z',
  });
  accounts.set('enroll', {
    userId: enroll.id,
    password: 'enroll-password',
    twofa: 'none',
  });
}

let testCredentialsEnabled = true;
registerTestAccounts();

// 3. 权限引擎（简化版）

/**
 * `reader` 的权限被刻意收敛为单个 `*:read`（需求要求），但它只应覆盖**内容读取**，
 * 不能顺带授予 `user:read` / `role:read` / `setting:read` / `audit:read` 这些后台读取权，
 * 否则「reader 访问 /users 得到 403」这条 E2E 断言会失效。
 */
const CONTENT_READ_PERMISSIONS = new Set([
  'page:read',
  'category:read',
  'article:read',
  'comment:read',
]);

function hasPermission(perms, needed) {
  if (!Array.isArray(perms) || perms.length === 0) {
    return false;
  }
  for (const perm of perms) {
    if (perm === '*' || perm === needed) {
      return true;
    }
    if (perm === '*:read' && CONTENT_READ_PERMISSIONS.has(needed)) {
      return true;
    }
    if (perm.endsWith(':*') && needed.startsWith(perm.slice(0, -1))) {
      return true;
    }
  }
  return false;
}

function computePermissions(user) {
  return permissionsFromMatrix(user);
}

function requireAuth(ctx) {
  if (!ctx.user) {
    throw unauthorized();
  }
}

function requirePermission(ctx, permission) {
  requireAuth(ctx);
  if (!hasPermission(ctx.permissions, permission)) {
    recordAudit(ctx, 'permission.denied', 'permission', permission, null, {
      required: permission,
    });
    throw notFound();
  }
}

function requireAnyPermission(ctx, permissions) {
  requireAuth(ctx);
  if (!permissions.some(p => hasPermission(ctx.permissions, p))) {
    throw notFound();
  }
}

// 4. 时间与时区

/** `*_local` 与 `timezone` 只加在 fixtures 里本就带这两个字段的资源上（articles/pages/comments）。 */
function isValidTimeZone(tz) {
  if (typeof tz !== 'string' || tz.trim() === '') {
    return false;
  }
  try {
    new Intl.DateTimeFormat('en-US', {timeZone: tz});
    return true;
  } catch {
    return false;
  }
}

function zoneOffset(date, tz) {
  try {
    const parts = new Intl.DateTimeFormat('en-US', {
      timeZone: tz,
      timeZoneName: 'longOffset',
      hour: '2-digit',
    }).formatToParts(date);
    const name = parts.find(p => p.type === 'timeZoneName')?.value ?? 'GMT';
    if (name === 'GMT' || name === 'UTC') {
      return '+00:00';
    }
    const match = /^GMT([+-])(\d{1,2})(?::(\d{2}))?$/.exec(name);
    if (!match) {
      return '+00:00';
    }
    return `${match[1]}${match[2].padStart(2, '0')}:${match[3] ?? '00'}`;
  } catch {
    return '+00:00';
  }
}

/** 把 UTC 时间戳渲染成 `<tz>` 下的带偏移本地时间串（简化：不处理 DST 历史）。 */
function formatInZone(value, tz) {
  if (typeof value !== 'string' || value.length === 0) {
    return null;
  }
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) {
    return null;
  }
  const parts = new Intl.DateTimeFormat('en-US', {
    timeZone: tz,
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    hourCycle: 'h23',
  }).formatToParts(date);
  const get = type => parts.find(p => p.type === type)?.value ?? '00';
  return (
    `${get('year')}-${get('month')}-${get('day')}` +
    `T${get('hour')}:${get('minute')}:${get('second')}${zoneOffset(date, tz)}`
  );
}

const LOCALISED_TIME_FIELDS = [
  'published_at',
  'publish_at',
  'created_at',
  'updated_at',
  'last_login_at',
  'acknowledged_at',
];

/** 给实体补 `*_local` 与 `timezone`（仅 articles/pages/comments 使用）。 */
function localize(entity, tz) {
  if (!entity || typeof entity !== 'object') {
    return entity;
  }
  const out = {...entity};
  for (const field of LOCALISED_TIME_FIELDS) {
    if (!(field in out)) {
      continue;
    }
    if (typeof out[field] === 'string') {
      out[`${field}_local`] = formatInZone(out[field], tz);
    } else if (out[field] === null) {
      out[`${field}_local`] = null;
    }
  }
  out.timezone = tz;
  return out;
}

function nowIso() {
  return new Date().toISOString().replace(/\.\d{3}Z$/, 'Z');
}

function toUtcIso(value) {
  return new Date(value).toISOString().replace(/\.\d{3}Z$/, 'Z');
}

// 5. Cookie / 会话 / CSRF

function parseCookies(header) {
  const map = new Map();
  if (!header || typeof header !== 'string') {
    return map;
  }
  for (const part of header.split(';')) {
    const index = part.indexOf('=');
    if (index < 0) {
      continue;
    }
    const key = part.slice(0, index).trim();
    if (!key) {
      continue;
    }
    const raw = part.slice(index + 1).trim();
    try {
      map.set(key, decodeURIComponent(raw));
    } catch {
      map.set(key, raw);
    }
  }
  return map;
}

function serializeCookie(name, value, opts = {}) {
  const {
    path: cookiePath = '/',
    httpOnly = false,
    sameSite = 'Strict',
    secure = false,
    maxAge,
  } = opts;
  let out = `${name}=${encodeURIComponent(value)}; Path=${cookiePath}`;
  if (maxAge !== undefined) {
    out += `; Max-Age=${maxAge}`;
  }
  if (httpOnly) {
    out += '; HttpOnly';
  }
  if (sameSite) {
    out += `; SameSite=${sameSite}`;
  }
  if (secure) {
    out += '; Secure';
  }
  return out;
}

/**
 * Cookie 名：与后端 `api/cookies.rs` 的 `CookieKind::name` 一致。
 * 带 `Secure` 时 Path=/ 的用 `__Host-`，其余用 `__Secure-`（API.md §1.4）。
 */
const COOKIE_NAMES = {
  secure: {
    access: '__Host-access_token',
    refresh: '__Secure-refresh_token',
    csrf: '__Host-csrf_token',
    challenge: '__Secure-2fa_challenge',
  },
  insecure: {
    access: 'access_token',
    refresh: 'refresh_token',
    csrf: 'csrf_token',
    challenge: '2fa_challenge',
  },
};

/** 是否模拟 `Secure` Cookie（生产）。`--insecure-cookies` 切到 dev 模式的名字。 */
let cookieSecure = true;
const cookieName = kind =>
  (cookieSecure ? COOKIE_NAMES.secure : COOKIE_NAMES.insecure)[kind];

function createSession(userId) {
  const accessToken = `at-${randomBytes(24).toString('hex')}`;
  const refreshToken = `rt-${randomBytes(24).toString('hex')}`;
  const csrfToken = `csrf-${randomBytes(24).toString('hex')}`;

  sessions.set(accessToken, {userId, csrfToken, refreshToken});
  refreshTokens.set(refreshToken, {userId, accessToken, used: false});
  if (!sessionsByUser.has(userId)) {
    sessionsByUser.set(userId, new Set());
  }
  sessionsByUser.get(userId).add(accessToken);

  return {accessToken, refreshToken, csrfToken};
}

function sessionCookies(session) {
  return [
    serializeCookie(cookieName('access'), session.accessToken, {
      httpOnly: true,
      path: '/',
      secure: cookieSecure,
    }),
    serializeCookie(cookieName('refresh'), session.refreshToken, {
      httpOnly: true,
      path: `${API_PREFIX}/auth`,
      secure: cookieSecure,
    }),
    serializeCookie(cookieName('csrf'), session.csrfToken, {
      httpOnly: false,
      path: '/',
      secure: cookieSecure,
    }),
  ];
}

function clearedCookies() {
  const out = [];
  for (const kind of ['access', 'refresh', 'csrf']) {
    const opts = {
      httpOnly: kind !== 'csrf',
      path: kind === 'refresh' ? `${API_PREFIX}/auth` : '/',
      maxAge: 0,
      secure: cookieSecure,
    };
    out.push(serializeCookie(cookieName(kind), '', opts));
    if (cookieSecure) {
      // 与后端 `clear_cookies` 一致：顺手过期改名之前的旧名字。
      out.push(serializeCookie(COOKIE_NAMES.insecure[kind], '', opts));
    }
  }
  return out;
}

function revokeSession(accessToken) {
  const session = sessions.get(accessToken);
  if (!session) {
    return;
  }
  sessions.delete(accessToken);
  sessionsByUser.get(session.userId)?.delete(accessToken);
  if (session.refreshToken) {
    refreshTokens.delete(session.refreshToken);
  }
}

function revokeAllSessions(userId) {
  const tokens = sessionsByUser.get(userId);
  if (tokens) {
    for (const token of [...tokens]) {
      sessions.delete(token);
    }
    tokens.clear();
  }
  for (const [token, record] of [...refreshTokens]) {
    if (record.userId === userId) {
      refreshTokens.delete(token);
    }
  }
}

function revokeOtherSessions(userId, keepAccessToken) {
  const tokens = sessionsByUser.get(userId);
  if (!tokens) {
    return;
  }
  for (const token of [...tokens]) {
    if (token === keepAccessToken) {
      continue;
    }
    revokeSession(token);
  }
}

function authenticate(req) {
  const cookies = parseCookies(req.headers.cookie);
  const token = cookies.get(cookieName('access'));
  if (!token) {
    return {cookies, user: null, session: null, token: null};
  }
  const session = sessions.get(token);
  if (!session) {
    return {cookies, user: null, session: null, token: null};
  }
  const user = findUser(session.userId);
  if (user) {
    refreshBan(user);
  }
  if (!user || user.status !== 'active') {
    return {cookies, user: null, session: null, token: null};
  }
  return {cookies, user, session, token};
}

function checkCsrf(req, cookies, routePath) {
  const method = req.method ?? 'GET';
  if (!['POST', 'PATCH', 'PUT', 'DELETE'].includes(method)) {
    return;
  }
  if (
    (method === 'POST' && CSRF_EXEMPT.has(routePath)) ||
    (method === 'PUT' && routePath === '/auth/sessions/current') ||
    /^\/articles\/[^/]+\/views$/.test(routePath)
  ) {
    return;
  }
  const header = req.headers['x-csrf-token'];
  const cookie = cookies.get(cookieName('csrf'));
  if (typeof header !== 'string' || !cookie || header !== cookie) {
    throw unauthorized('Missing or invalid CSRF token');
  }
}

// 6. 游标分页

function encodeCursor(key, id) {
  return Buffer.from(JSON.stringify({k: key, id}), 'utf8').toString(
    'base64url',
  );
}

function decodeCursor(raw) {
  if (!raw) {
    return null;
  }
  let parsed;
  try {
    parsed = JSON.parse(Buffer.from(String(raw), 'base64url').toString('utf8'));
  } catch {
    throw new ProblemError(
      400,
      'bad-request',
      'The `cursor` parameter is not a valid cursor',
    );
  }
  if (
    !parsed ||
    typeof parsed !== 'object' ||
    !('id' in parsed) ||
    !('k' in parsed)
  ) {
    throw new ProblemError(
      400,
      'bad-request',
      'The `cursor` parameter is not a valid cursor',
    );
  }
  return parsed;
}

function parsePageSize(query) {
  const raw = query.page_size;
  if (raw === undefined || raw === '') {
    return DEFAULT_PAGE_SIZE;
  }
  const value = Number(raw);
  if (!Number.isInteger(value) || value < 1 || value > MAX_PAGE_SIZE) {
    throw validationError([
      {
        field: 'page_size',
        message: `must be an integer between 1 and ${MAX_PAGE_SIZE}`,
      },
    ]);
  }
  return value;
}

function parseSort(query, allowed, fallback) {
  const raw = query.sort;
  const effective = raw === undefined || raw === '' ? fallback : String(raw);
  if (!allowed.includes(effective)) {
    throw validationError([
      {
        field: 'sort',
        message: `must be one of: ${allowed.join(', ')}`,
      },
    ]);
  }
  const [field, direction] = effective.split(':');
  return {
    raw: effective,
    field,
    direction: direction === 'asc' ? 'asc' : 'desc',
  };
}

function compareValues(a, b, direction, numeric) {
  let result;
  if (numeric) {
    result = Number(a ?? 0) - Number(b ?? 0);
  } else {
    const left = String(a ?? '');
    const right = String(b ?? '');
    result = left < right ? -1 : left > right ? 1 : 0;
  }
  if (result === 0) {
    return 0;
  }
  return direction === 'desc' ? -result : result;
}

/**
 * 通用游标分页：真游标（`{k,id}`），按 `(sortKey, id)` 全序切页，
 * 而不是 offset —— 即使中途删行也不会重复/丢行。
 */
function paginateList(items, query, opts) {
  const pageSize = parsePageSize(query);
  const sort = parseSort(query, opts.sorts, opts.defaultSort);
  const keyOf = opts.keyOf ?? ((item, field) => item[field]);
  const idOf = opts.idOf ?? (item => String(item.id));
  const numeric = (opts.numericFields ?? []).includes(sort.field);

  const sorted = [...items].sort((a, b) => {
    const cmp = compareValues(
      keyOf(a, sort.field),
      keyOf(b, sort.field),
      sort.direction,
      numeric,
    );
    if (cmp !== 0) {
      return cmp;
    }
    const left = idOf(a);
    const right = idOf(b);
    if (left === right) {
      return 0;
    }
    const idCmp = left < right ? -1 : 1;
    return sort.direction === 'desc' ? -idCmp : idCmp;
  });

  let list = sorted;
  const cursor = decodeCursor(query.cursor);
  if (cursor) {
    list = sorted.filter(item => {
      const cmp = compareValues(
        keyOf(item, sort.field),
        cursor.k,
        sort.direction,
        numeric,
      );
      if (cmp < 0) {
        return false;
      }
      if (cmp > 0) {
        return true;
      }
      const id = idOf(item);
      const cursorId = String(cursor.id);
      if (id === cursorId) {
        return false;
      }
      const idCmp = id < cursorId ? -1 : 1;
      return sort.direction === 'desc' ? idCmp < 0 : idCmp > 0;
    });
  }

  const slice = list.slice(0, pageSize);
  const hasMore = list.length > pageSize;
  const last = slice[slice.length - 1];
  return {
    items: slice,
    meta: {
      page_size: pageSize,
      next_cursor:
        hasMore && last
          ? encodeCursor(keyOf(last, sort.field), idOf(last))
          : null,
      has_more: hasMore,
    },
  };
}

// 7. 响应

function envelope(data, meta = {}) {
  return {status: 200, data, meta};
}

function created(data, meta = {}) {
  return {status: 201, data, meta};
}

function localizedEnvelope(items, meta, tz) {
  const data = Array.isArray(items)
    ? items.map(item => localize(item, tz))
    : localize(items, tz);
  return {status: 200, data, meta, headers: {Vary: 'Cookie, X-Timezone'}};
}

function sendRedirect(res, status, location) {
  res.writeHead(status, {Location: location});
  res.end();
}

function sendProblem(
  res,
  status,
  suffix,
  detail,
  extra = {},
  instance = undefined,
  headers = {},
) {
  const body = {
    type: `${PROBLEM_BASE}/${suffix}`,
    title: TITLES[status] ?? 'Error',
    status,
    detail,
    ...(instance ? {instance} : {}),
    ...extra,
  };
  res.writeHead(status, {
    'Content-Type': 'application/problem+json; charset=utf-8',
    ...headers,
  });
  res.end(serializeJson(body));
}

function sendResult(res, result) {
  if (result.redirect) {
    sendRedirect(res, result.status ?? 301, result.redirect);
    return;
  }
  const headers = {...(result.headers ?? {})};
  if (result.cookies) {
    headers['Set-Cookie'] = result.cookies;
  }

  if (result.raw !== undefined) {
    const buffer = Buffer.isBuffer(result.raw)
      ? result.raw
      : Buffer.from(String(result.raw));
    headers['Content-Type'] = result.contentType ?? 'application/octet-stream';
    headers['Content-Length'] = String(buffer.length);
    res.writeHead(result.status, headers);
    if (result.status === 204) {
      res.end();
    } else {
      res.end(buffer);
    }
    return;
  }

  if (result.status === 204 || result.status === 304) {
    res.writeHead(result.status, headers);
    res.end();
    return;
  }

  headers['Content-Type'] = 'application/json; charset=utf-8';
  res.writeHead(result.status, headers);
  res.end(
    serializeJson({
      data: result.data === undefined ? null : result.data,
      meta: result.meta ?? {},
    }),
  );
}

// 8. 路由注册

const routes = [];
const metrics = {requests: 0, byMethod: new Map(), problems: 0};

function route(method, pattern, handler) {
  routes.push({method, segments: pattern.split('/').filter(Boolean), handler});
}

function matchRoute(method, pathname) {
  const segments = pathname.split('/').filter(Boolean);
  const allow = new Set();
  for (const candidate of routes) {
    if (candidate.segments.length !== segments.length) {
      continue;
    }
    const params = {};
    let matched = true;
    for (let i = 0; i < segments.length; i += 1) {
      const expected = candidate.segments[i];
      if (expected.startsWith(':')) {
        params[expected.slice(1)] = segments[i];
      } else if (expected !== segments[i]) {
        matched = false;
        break;
      }
    }
    if (!matched) {
      continue;
    }
    allow.add(candidate.method);
    if (candidate.method === method) {
      return {handler: candidate.handler, params, allow};
    }
  }
  return {handler: null, params: null, allow};
}

// 9. 审计

function recordAudit(ctx, action, targetType, targetId, before, after) {
  db.auditLogs.unshift({
    id: `aud-${randomUUID()}`,
    actor_id: ctx?.user?.id ?? null,
    action,
    target_type: targetType ?? null,
    target_id: targetId ?? null,
    before: before ?? null,
    after: after ?? null,
    ip: ctx?.ip ?? null,
    request_id: `req-${randomBytes(4).toString('hex')}`,
    created_at: nowIso(),
  });
}

// 10. 操作端点

route('GET', '/healthz', () => envelope({status: 'ok'}));

route('GET', '/readyz', () =>
  envelope({
    status: 'ready',
    dependencies: {postgresql: 'up', valkey: 'up'},
    uptime_secs: Math.floor((Date.now() - STARTED_AT) / 1000),
  }),
);

route('GET', '/metrics', () => {
  const lines = [
    '# HELP blog_http_requests_total Total HTTP requests handled by the mock server',
    '# TYPE blog_http_requests_total counter',
  ];
  for (const [method, count] of metrics.byMethod) {
    lines.push(`blog_http_requests_total{method="${method}"} ${count}`);
  }
  lines.push(
    '# HELP blog_dependency_up Dependency probe result (1 = up)',
    '# TYPE blog_dependency_up gauge',
    'blog_dependency_up{dependency="postgresql"} 1',
    'blog_dependency_up{dependency="valkey"} 1',
    '# HELP blog_permission_denials_total Permission denials observed',
    '# TYPE blog_permission_denials_total counter',
    `blog_permission_denials_total ${metrics.problems}`,
    '',
  );
  return {
    status: 200,
    raw: lines.join('\n'),
    contentType: 'text/plain; version=0.0.4; charset=utf-8',
  };
});

route('GET', '/openapi.json', () =>
  envelope({
    openapi: '3.1.0',
    info: {title: 'Personal Blog Backend (mock)', version: '0.1.0-mock'},
    paths: {},
  }),
);

// 11. Bootstrap / 注册

route('GET', '/setup', () =>
  envelope({setup_completed: true, setup_available: false}),
);

route('POST', '/setup', () => {
  throw new ProblemError(410, 'gone', 'The site has already been bootstrapped');
});

route('POST', '/users', ctx => {
  if (db.settings['registration.enabled'] !== true) {
    throw forbidden('Registration is disabled');
  }
  const body = ctx.body ?? {};
  const errors = [];
  const username = String(body.username ?? '').trim();
  if (!/^[a-z0-9_-]{3,32}$/.test(username)) {
    errors.push({field: 'username', message: 'must match ^[a-z0-9_-]{3,32}$'});
  }
  if (typeof body.password !== 'string' || body.password.length < 12) {
    errors.push({field: 'password', message: 'must be at least 12 characters'});
  }
  if (errors.length) {
    throw validationError(errors);
  }
  if (findUserByUsername(username)) {
    throw conflict('That username is already taken');
  }
  const user = addUser({
    id: `usr-${randomUUID()}`,
    username,
    email: String(body.email ?? ''),
    display_name: username,
    avatar_url: null,
    bio: null,
    group: String(db.settings['registration.default_group'] ?? 'reader'),
    status: 'active',
    timezone: 'UTC',
    email_verified_at: null,
    two_factor: {totp_enabled: false, email_enabled: false},
    last_login_at: null,
    created_at: nowIso(),
  });
  accounts.set(username, {
    userId: user.id,
    password: body.password,
    twofa: 'none',
  });
  recordAudit(ctx, 'auth.register', 'user', user.id, null, {username});
  return created({
    user_id: user.id,
    group: user.group,
    email_verification_required:
      db.settings['registration.require_email_verification'] === true,
  });
});

// 12. 认证

route('POST', '/auth/sessions', ctx => {
  const body = ctx.body ?? {};
  const username = String(body.username ?? '');
  const password = String(body.password ?? '');
  const account = accounts.get(username.toLowerCase());
  const user = account ? findUser(account.userId) : null;

  const credentialsOk =
    testCredentialsEnabled && account && user && account.password === password;
  if (!credentialsOk) {
    throw unauthorized('Invalid username or password');
  }
  refreshBan(user);
  if (user.status === 'banned') {
    throw bannedError(user);
  }

  if (user.two_factor?.totp_enabled || account.twofa === 'totp') {
    const challengeId = `chal-${randomBytes(12).toString('hex')}`;
    const methods = ['totp', 'email', 'recovery_code'];
    challenges.set(challengeId, {
      userId: user.id,
      expiresAt: Date.now() + 5 * 60 * 1000,
    });
    return {
      status: 200,
      data: {status: '2fa_required', challenge_id: challengeId, methods},
      meta: {},
      cookies: [
        serializeCookie(cookieName('challenge'), challengeId, {
          httpOnly: true,
          path: `${API_PREFIX}/auth`,
          maxAge: 300,
          secure: cookieSecure,
        }),
      ],
    };
  }

  if (
    TWO_FACTOR_MANDATED_GROUPS.has(user.group) &&
    !user.two_factor?.totp_enabled
  ) {
    const session = createSession(user.id);
    user.last_login_at = nowIso();
    return {
      status: 200,
      data: {status: '2fa_enrollment_required', user: {id: user.id}},
      meta: {},
      cookies: sessionCookies(session),
    };
  }

  const session = createSession(user.id);
  user.last_login_at = nowIso();
  recordAudit({...ctx, user}, 'auth.login', 'user', user.id, null, null);
  return {
    status: 200,
    data: {
      status: 'authenticated',
      user: {
        id: user.id,
        username: user.username,
        display_name: user.display_name,
        group: user.group,
      },
      csrf_token: session.csrfToken,
    },
    meta: {},
    cookies: sessionCookies(session),
  };
});

route('PUT', '/auth/sessions/current', ctx => {
  const token = ctx.cookies.get(cookieName('refresh'));
  if (!token) {
    throw unauthorized('Missing refresh token');
  }

  const record = refreshTokens.get(token);
  if (!record) {
    throw unauthorized('Invalid refresh token');
  }

  if (record.used) {
    // 已轮换过的 token 再次出现 = 泄露信号：吊销该用户全部会话。
    revokeAllSessions(record.userId);
    recordAudit(
      ctx,
      'auth.refresh.reuse_detected',
      'user',
      record.userId,
      null,
      {token},
    );
    throw unauthorized(
      'Refresh token has already been used; all sessions revoked',
    );
  }

  const user = findUser(record.userId);
  if (user) {
    refreshBan(user);
  }
  if (!user) {
    throw unauthorized('Invalid refresh token');
  }
  if (user.status === 'banned') {
    revokeAllSessions(user.id);
    throw bannedError(user);
  }

  record.used = true;
  if (record.accessToken) {
    sessions.delete(record.accessToken);
    sessionsByUser.get(record.userId)?.delete(record.accessToken);
  }
  const session = createSession(user.id);
  return {
    status: 200,
    data: {
      status: 'authenticated',
      user: {id: user.id, username: user.username, group: user.group},
      csrf_token: session.csrfToken,
    },
    meta: {},
    cookies: sessionCookies(session),
  };
});

route('DELETE', '/auth/sessions/current', ctx => {
  requireAuth(ctx);
  revokeSession(ctx.token);
  return {status: 204, cookies: clearedCookies()};
});

route('DELETE', '/auth/sessions', ctx => {
  requireAuth(ctx);
  revokeAllSessions(ctx.user.id);
  return {status: 204, cookies: clearedCookies()};
});

// 13. 两步验证

const BASE32_ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567';

function randomBase32(length = 32) {
  const bytes = randomBytes(length);
  let out = '';
  for (let i = 0; i < length; i += 1) {
    out += BASE32_ALPHABET[bytes[i] % 32];
  }
  return out;
}

route('POST', '/auth/2fa/totp', ctx => {
  requireAuth(ctx);
  const secret = randomBase32(32);
  pendingTotpSecrets.set(ctx.user.id, secret);
  const issuer = String(db.settings['site.title'] ?? 'MyBlog');
  const account = ctx.user.username;
  return envelope({
    secret,
    otpauth_uri:
      `otpauth://totp/${encodeURIComponent(issuer)}:${encodeURIComponent(account)}` +
      `?secret=${secret}&issuer=${encodeURIComponent(issuer)}&algorithm=SHA1&digits=6&period=30`,
    issuer,
    account,
  });
});

route('PUT', '/auth/2fa/totp', ctx => {
  requireAuth(ctx);
  const code = String(ctx.body?.code ?? '');
  if (code !== '123456') {
    throw unauthorized('Invalid 2FA code');
  }

  const user = findUser(ctx.user.id);
  user.two_factor = {...(user.two_factor ?? {}), totp_enabled: true};
  const account = accounts.get(user.username.toLowerCase());
  if (account) {
    account.twofa = 'totp';
  }

  const codes = Array.from({length: 10}, () => {
    const raw = randomBytes(3).toString('hex').toUpperCase();
    return `${raw.slice(0, 4)}-${raw.slice(4, 8)}-${randomBytes(2).toString('hex').toUpperCase()}`;
  });
  recoveryCodes.set(user.id, codes);
  pendingTotpSecrets.delete(user.id);
  recordAudit(ctx, 'auth.2fa.enable', 'user', user.id, null, null);
  return envelope({enabled: true, recovery_codes: codes});
});

route('DELETE', '/auth/2fa/totp', ctx => {
  requireAuth(ctx);
  const user = findUser(ctx.user.id);
  if (TWO_FACTOR_MANDATED_GROUPS.has(user.group)) {
    throw forbidden('Two-factor authentication is mandated for your group');
  }
  const account = accounts.get(user.username.toLowerCase());
  const password = String(ctx.body?.password ?? '');
  if (!account || account.password !== password) {
    throw unauthorized('Invalid password');
  }
  if (String(ctx.body?.code ?? '') !== '123456') {
    throw unauthorized('Invalid 2FA code');
  }
  user.two_factor = {...(user.two_factor ?? {}), totp_enabled: false};
  if (account) {
    account.twofa = 'none';
  }
  recoveryCodes.delete(user.id);
  recordAudit(ctx, 'auth.2fa.disable', 'user', user.id, null, null);
  return envelope({enabled: false});
});

route('POST', '/auth/2fa/email-codes', ctx => {
  const challengeId = ctx.cookies.get(cookieName('challenge'));
  const challenge = challengeId ? challenges.get(challengeId) : null;
  if (!challenge) {
    throw unauthorized('Missing or expired 2FA challenge');
  }
  return envelope({sent: true, method: 'email', expires_in: 300});
});

route('POST', '/auth/2fa/challenges', ctx => {
  const challengeId = ctx.cookies.get(cookieName('challenge'));
  const challenge = challengeId ? challenges.get(challengeId) : null;
  if (!challenge || challenge.expiresAt < Date.now()) {
    throw unauthorized('Missing or expired 2FA challenge');
  }

  const method = String(ctx.body?.method ?? 'totp');
  if (!['totp', 'email', 'recovery_code'].includes(method)) {
    throw validationError([
      {field: 'method', message: 'must be one of: totp, email, recovery_code'},
    ]);
  }
  const code = String(ctx.body?.code ?? '');
  const valid =
    method === 'recovery_code'
      ? /^[A-Z0-9]{4}(-[A-Z0-9]{4})+$/i.test(code) || code === '123456'
      : code === '123456';
  if (!valid) {
    throw unauthorized('Invalid 2FA code');
  }

  const user = findUser(challenge.userId);
  if (user) {
    refreshBan(user);
  }
  if (!user) {
    throw unauthorized('Invalid 2FA challenge');
  }
  if (user.status === 'banned') {
    throw bannedError(user);
  }
  challenges.delete(challengeId);
  const session = createSession(user.id);
  user.last_login_at = nowIso();
  recordAudit(ctx, 'auth.2fa.challenge', 'user', user.id, null, {method});

  return {
    status: 200,
    data: {
      status: 'authenticated',
      user: {id: user.id, username: user.username, group: user.group},
      csrf_token: session.csrfToken,
    },
    meta: {},
    cookies: [
      ...sessionCookies(session),
      serializeCookie(cookieName('challenge'), '', {
        httpOnly: true,
        path: `${API_PREFIX}/auth`,
        maxAge: 0,
        secure: cookieSecure,
      }),
    ],
  };
});

// 14. 内容可见性工具

function isPubliclyDue(entity, now = Date.now()) {
  if (entity.status !== 'published') {
    return false;
  }
  if (!entity.published_at) {
    return false;
  }
  const published = Date.parse(entity.published_at);
  return Number.isFinite(published) && published <= now;
}

function canSeeArticle(ctx, canSeeAll, article, now) {
  if (isPubliclyDue(article, now)) {
    return true;
  }
  if (canSeeAll) {
    return true;
  }
  if (ctx.user && article.author?.id === ctx.user.id) {
    return true;
  }
  return false;
}

function categoryRef(category) {
  if (!category) {
    return null;
  }
  return {id: category.id, slug: category.slug, name: category.name};
}

function computeArticleCount(categoryId) {
  return db.articles.filter(a => a.category?.id === categoryId).length;
}

function categoryView(category) {
  return {...category, article_count: computeArticleCount(category.id)};
}

function findArticle(key) {
  const byId = db.articles.find(a => a.id === key);
  if (byId) {
    return {article: byId};
  }
  const bySlug = db.articles.find(a => a.slug === key);
  if (bySlug) {
    return {article: bySlug};
  }
  const redirect = slugHistory.get(`article:${key}`);
  if (redirect) {
    return {redirect};
  }
  return {};
}

function findPage(key) {
  const byId = db.pages.find(p => p.id === key);
  if (byId) {
    return {page: byId};
  }
  const bySlug = db.pages.find(p => p.slug === key);
  if (bySlug) {
    return {page: bySlug};
  }
  const redirect = slugHistory.get(`page:${key}`);
  if (redirect) {
    return {redirect};
  }
  return {};
}

function findCategory(key) {
  return db.categories.find(c => c.id === key || c.slug === key) ?? null;
}

function slugify(title) {
  const base = String(title ?? '')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 96);
  return base || `post-${Date.now().toString(36)}`;
}

function uuidSlug(slug) {
  return /^(?:[a-f0-9]{32}|[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12})$/i.test(
    slug,
  );
}

function validSlug(slug) {
  return (
    typeof slug === 'string' &&
    slug.length >= 1 &&
    slug.length <= 128 &&
    /^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(slug)
  );
}

function assertRfc3339(value, field, errors) {
  if (
    typeof value !== 'string' ||
    !RFC3339_OFFSET.test(value) ||
    Number.isNaN(Date.parse(value))
  ) {
    errors.push({
      field,
      message: 'must be an RFC 3339 timestamp with an explicit offset',
    });
    return false;
  }
  return true;
}

// 15. 文章

const ARTICLE_SORTS = [
  'published_at:desc',
  'created_at:desc',
  'updated_at:desc',
  'view_count:desc',
];

function articleSortKey(article, field) {
  if (field === 'created_at') {
    return article.created_at ?? '';
  }
  if (field === 'updated_at') {
    return article.updated_at ?? '';
  }
  if (field === 'view_count') {
    return article.view_count ?? 0;
  }
  return article.published_at ?? '';
}

function articleDetail(article) {
  return {
    ...article,
    locale: article.locale ?? 'zh-CN',
    reading_minutes: readingMinutes(article.content_md),
  };
}

function articleSummary(article) {
  const {content_md: _, ...summary} = articleDetail(article);
  return summary;
}

route('GET', '/articles', ctx => {
  const canSeeAll = Boolean(
    ctx.user && hasPermission(ctx.permissions, 'article:update:any'),
  );
  const status = ctx.query.status ? String(ctx.query.status) : undefined;

  const now = Date.now();
  const items = db.articles.filter(article => {
    if (!canSeeArticle(ctx, canSeeAll, article, now)) {
      return false;
    }
    if (status) {
      if (article.status !== status) {
        return false;
      }
      if (status === 'published' && !isPubliclyDue(article, now)) {
        return false;
      }
    }
    if (
      ctx.query.category_id &&
      article.category?.id !== String(ctx.query.category_id)
    ) {
      return false;
    }
    if (
      ctx.query.author_id &&
      article.author?.id !== String(ctx.query.author_id)
    ) {
      return false;
    }
    if (ctx.query.q) {
      const needle = String(ctx.query.q).toLowerCase();
      const haystack =
        `${article.title}\n${article.summary ?? ''}\n${article.content_md}`.toLowerCase();
      if (!haystack.includes(needle)) {
        return false;
      }
    }
    return true;
  });

  const {items: page, meta} = paginateList(items, ctx.query, {
    sorts: ARTICLE_SORTS,
    defaultSort: 'published_at:desc',
    keyOf: articleSortKey,
    numericFields: ['view_count'],
  });
  return localizedEnvelope(page.map(articleSummary), meta, ctx.tz);
});

route('GET', '/articles/:key', ctx => {
  const found = findArticle(ctx.params.key);
  const target = found.redirect
    ? findArticle(found.redirect).article
    : found.article;
  const canSeeAll = Boolean(
    ctx.user && hasPermission(ctx.permissions, 'article:update:any'),
  );
  if (!target || !canSeeArticle(ctx, canSeeAll, target, Date.now())) {
    throw notFound();
  }
  if (found.redirect) {
    return {status: 301, redirect: `${API_PREFIX}/articles/${found.redirect}`};
  }
  const canEdit =
    canSeeAll ||
    Boolean(
      ctx.user &&
      found.article.author?.id === ctx.user.id &&
      hasPermission(ctx.permissions, 'article:update:own'),
    );
  return {
    ...localizedEnvelope(
      {...articleDetail(found.article), can_edit: canEdit},
      {},
      ctx.tz,
    ),
    headers: {'Cache-Control': 'private, no-store'},
  };
});

route('POST', '/articles/:key/views', ctx => {
  const {article} = findArticle(ctx.params.key);
  if (!article || !isPubliclyDue(article, Date.now())) {
    throw notFound();
  }
  article.view_count += 1;
  return envelope({view_count: article.view_count});
});

route('POST', '/articles', ctx => {
  requirePermission(ctx, 'article:create');
  const body = ctx.body ?? {};
  const errors = [];

  if (typeof body.title !== 'string' || body.title.trim() === '') {
    errors.push({field: 'title', message: 'must not be empty'});
  }
  const derived = slugify(body.title);
  const slug =
    body.slug == null
      ? uuidSlug(derived)
        ? `post-${derived}`
        : derived
      : String(body.slug);
  if (!validSlug(slug) || uuidSlug(slug)) {
    errors.push({
      field: 'slug',
      message:
        'must contain only lowercase letters, digits and hyphens (length 1-128)',
    });
  }
  const status = body.status === undefined ? 'draft' : String(body.status);
  if (!['draft', 'scheduled', 'published', 'archived'].includes(status)) {
    errors.push({
      field: 'status',
      message: 'must be one of: draft, scheduled, published, archived',
    });
  }

  const locale = body.locale ?? 'zh-CN';
  if (!['zh-CN', 'en'].includes(locale)) {
    errors.push({field: 'locale', message: 'unsupported locale'});
  }

  let category = null;
  if (body.category_id !== undefined && body.category_id !== null) {
    category =
      db.categories.find(c => c.id === String(body.category_id)) ?? null;
    if (!category) {
      errors.push({
        field: 'category_id',
        message: 'must reference an existing category',
      });
    }
  }

  let publishAt = null;
  if (body.publish_at !== undefined && body.publish_at !== null) {
    if (assertRfc3339(body.publish_at, 'publish_at', errors)) {
      publishAt = toUtcIso(body.publish_at);
    }
  }
  if (status === 'scheduled' && !publishAt) {
    errors.push({
      field: 'publish_at',
      message: 'is required when status is scheduled',
    });
  }

  if (errors.length) {
    throw validationError(errors);
  }
  if (db.articles.some(a => a.slug === slug)) {
    throw conflict('That slug is already in use');
  }

  const timestamp = nowIso();
  const article = {
    id: `art-${randomUUID()}`,
    slug,
    title: body.title,
    locale,
    summary: typeof body.summary === 'string' ? body.summary : null,
    content_md: typeof body.content_md === 'string' ? body.content_md : '',
    status,
    category: categoryRef(category),
    author: userRef(ctx.user),
    published_at: status === 'published' ? timestamp : null,
    publish_at: publishAt,
    timezone: String(db.settings['site.default_timezone'] ?? 'UTC'),
    view_count: 0,
    allow_comment: body.allow_comment !== false,
    require_comment_approval: ['inherit', 'required', 'not_required'].includes(
      body.require_comment_approval,
    )
      ? body.require_comment_approval
      : 'inherit',
    created_at: timestamp,
    updated_at: timestamp,
  };
  db.articles.unshift(article);
  recordAudit(ctx, 'article.create', 'article', article.id, null, {
    slug,
    status,
  });
  return {
    ...created(localize(articleDetail(article), ctx.tz)),
    headers: {Vary: 'Cookie, X-Timezone'},
  };
});

route('PATCH', '/articles/:key', ctx => {
  requireAuth(ctx);
  const found = findArticle(ctx.params.key);
  if (!found.article || found.article.slug !== ctx.params.key) {
    throw notFound();
  }
  const article = found.article;

  const isOwner = article.author?.id === ctx.user.id;
  if (
    !hasPermission(ctx.permissions, 'article:update:any') &&
    !(isOwner && hasPermission(ctx.permissions, 'article:update:own'))
  ) {
    throw notFound();
  }

  const body = ctx.body ?? {};
  const errors = [];
  const before = {slug: article.slug, status: article.status};

  if (body.slug !== undefined && String(body.slug) !== article.slug) {
    const nextSlug = String(body.slug);
    if (!validSlug(nextSlug) || uuidSlug(nextSlug)) {
      errors.push({
        field: 'slug',
        message:
          'must contain only lowercase letters, digits and hyphens (length 1-128)',
      });
    } else if (db.articles.some(a => a.slug === nextSlug)) {
      errors.push({field: 'slug', message: 'is already in use'});
    } else {
      slugHistory.set(`article:${article.slug}`, nextSlug);
      article.slug = nextSlug;
    }
  }
  if (body.title !== undefined) {
    if (typeof body.title !== 'string' || body.title.trim() === '') {
      errors.push({field: 'title', message: 'must not be empty'});
    } else {
      article.title = body.title;
    }
  }
  if (body.locale !== undefined) {
    if (['zh-CN', 'en'].includes(body.locale)) {
      article.locale = body.locale;
    } else {
      errors.push({field: 'locale', message: 'unsupported locale'});
    }
  }
  if (body.summary !== undefined) {
    article.summary = body.summary === null ? null : String(body.summary);
  }
  if (body.content_md !== undefined) {
    article.content_md = String(body.content_md);
  }
  if (body.allow_comment !== undefined) {
    article.allow_comment = body.allow_comment !== false;
  }
  if (body.require_comment_approval !== undefined) {
    if (
      !['inherit', 'required', 'not_required'].includes(
        body.require_comment_approval,
      )
    ) {
      errors.push({
        field: 'require_comment_approval',
        message: 'must be one of: inherit, required, not_required',
      });
    } else {
      article.require_comment_approval = body.require_comment_approval;
    }
  }
  if (body.category_id !== undefined) {
    if (body.category_id === null) {
      article.category = null;
    } else {
      const category = db.categories.find(
        c => c.id === String(body.category_id),
      );
      if (!category) {
        errors.push({
          field: 'category_id',
          message: 'must reference an existing category',
        });
      } else {
        article.category = categoryRef(category);
      }
    }
  }
  if (body.publish_at !== undefined) {
    if (body.publish_at === null) {
      article.publish_at = null;
    } else if (assertRfc3339(body.publish_at, 'publish_at', errors)) {
      article.publish_at = toUtcIso(body.publish_at);
    }
  }
  if (body.status !== undefined) {
    const status = String(body.status);
    if (!['draft', 'scheduled', 'published', 'archived'].includes(status)) {
      errors.push({
        field: 'status',
        message: 'must be one of: draft, scheduled, published, archived',
      });
    } else {
      article.status = status;
      if (status === 'published') {
        article.published_at = article.published_at ?? nowIso();
      }
      if (status === 'scheduled' && !article.publish_at) {
        errors.push({
          field: 'publish_at',
          message: 'is required when status is scheduled',
        });
      }
    }
  }

  if (errors.length) {
    throw validationError(errors);
  }
  article.updated_at = nowIso();
  recordAudit(ctx, 'article.update', 'article', article.id, before, {
    slug: article.slug,
    status: article.status,
  });
  return {
    ...envelope(localize(articleDetail(article), ctx.tz)),
    headers: {Vary: 'Cookie, X-Timezone'},
  };
});

route('DELETE', '/articles/:key', ctx => {
  requireAuth(ctx);
  const found = findArticle(ctx.params.key);
  if (!found.article || found.article.slug !== ctx.params.key) {
    throw notFound();
  }
  const article = found.article;
  const isOwner = article.author?.id === ctx.user.id;
  if (
    !hasPermission(ctx.permissions, 'article:delete:any') &&
    !(isOwner && hasPermission(ctx.permissions, 'article:delete:own'))
  ) {
    throw notFound();
  }
  db.articles = db.articles.filter(a => a.id !== article.id);
  db.comments = db.comments.filter(c => c.article_id !== article.id);
  recordAudit(
    ctx,
    'article.delete',
    'article',
    article.id,
    {slug: article.slug},
    null,
  );
  return {status: 204};
});

function articleTransition(ctx, nextStatus) {
  const found = findArticle(ctx.params.key);
  if (found.redirect) {
    return {status: 301, redirect: `${API_PREFIX}/articles/${found.redirect}`};
  }
  if (!found.article) {
    throw notFound();
  }
  const article = found.article;
  const before = {status: article.status};
  article.status = nextStatus;
  if (nextStatus === 'published') {
    article.published_at = article.published_at ?? nowIso();
    article.publish_at = null;
  }
  article.updated_at = nowIso();
  recordAudit(
    ctx,
    `article.${nextStatus === 'published' ? 'publish' : nextStatus}`,
    'article',
    article.id,
    before,
    {
      status: nextStatus,
    },
  );
  return {
    ...envelope({status: article.status}),
    headers: {Vary: 'Cookie, X-Timezone'},
  };
}

route('PUT', '/articles/:key/status', ctx => {
  const target = String(ctx.body?.status ?? '');
  const current = findArticle(ctx.params.key).article;
  if (
    ['approved', 'rejected'].includes(target) &&
    ctx.body?.expected_status &&
    current &&
    ctx.body.expected_status !== current.status
  ) {
    requireAdmin(ctx);
    throw conflict('Review state changed');
  }
  if (target === 'rejected') {
    requireAdmin(ctx);
    if (!current) {
      throw notFound();
    }
    if (current.status !== 'pending') {
      throw conflict('Invalid state');
    }
    return articleTransition(ctx, 'draft');
  }
  if (target === 'approved') {
    requireAdmin(ctx);
    if (!current) {
      throw notFound();
    }
    if (current.author?.id === ctx.user.id) {
      throw validationError([
        {
          field: 'author_id',
          message: 'authors cannot approve their own article',
        },
      ]);
    }
    if (!['pending', 'draft'].includes(current.status)) {
      throw conflict('Invalid state');
    }
    return articleTransition(ctx, 'published');
  }
  if (current?.status === 'pending') {
    throw conflict('Article requires approval');
  }
  if (target === 'published') {
    requirePermission(ctx, 'article:publish');
    return articleTransition(ctx, 'published');
  }
  if (target === 'archived') {
    requirePermission(ctx, 'article:publish');
    if (current && !['published', 'archived'].includes(current.status)) {
      throw conflict('Invalid state');
    }
    return articleTransition(ctx, 'archived');
  }
  if (target === 'scheduled') {
    requireAuth(ctx);
    const found = findArticle(ctx.params.key);
    if (!found.article) {
      throw notFound();
    }
    const article = found.article;
    const isOwner = article.author?.id === ctx.user.id;
    if (
      !hasPermission(ctx.permissions, 'article:update:any') &&
      !(isOwner && hasPermission(ctx.permissions, 'article:update:own'))
    ) {
      throw notFound();
    }
    const errors = [];
    if (!assertRfc3339(ctx.body?.publish_at, 'publish_at', errors)) {
      throw validationError(errors);
    }
    const before = {status: article.status, publish_at: article.publish_at};
    article.status = 'scheduled';
    article.publish_at = toUtcIso(ctx.body.publish_at);
    article.updated_at = nowIso();
    recordAudit(ctx, 'article.schedule', 'article', article.id, before, {
      publish_at: article.publish_at,
    });
    return {
      ...envelope(localize(articleDetail(article), ctx.tz)),
      headers: {Vary: 'Cookie, X-Timezone'},
    };
  }
  throw validationError([
    {
      field: 'status',
      message: 'must be one of: published, archived, scheduled',
    },
  ]);
});

// 16. 评论

const COMMENT_SORTS = ['created_at:asc', 'created_at:desc'];

function canModerateComments(ctx, article) {
  return Boolean(
    ctx.user &&
    (hasPermission(ctx.permissions, 'comment:delete:any') ||
      hasPermission(ctx.permissions, 'article:moderate') ||
      article?.author?.id === ctx.user.id),
  );
}

function visibleComments(ctx, article) {
  const canModerate = canModerateComments(ctx);
  let items = db.comments.filter(c => c.article_id === article.id);
  items = items.filter(c => {
    if (c.status === 'visible') {
      return true;
    }
    if (canModerate) {
      return true;
    }
    if (c.status === 'pending' && ctx.user && c.author?.id === ctx.user.id) {
      return true;
    }
    return false;
  });
  const visibleIds = new Set(
    items.filter(c => c.status === 'visible').map(c => c.id),
  );
  // 待审父评论下的回复永远不可见。
  return items.filter(c => !c.parent_id || visibleIds.has(c.parent_id));
}

route('GET', '/articles/:key/comments', ctx => {
  const found = findArticle(ctx.params.key);
  if (!found.article) {
    throw notFound();
  }
  const now = Date.now();
  const canSeeAll = Boolean(
    ctx.user && hasPermission(ctx.permissions, 'article:update:any'),
  );
  if (!canSeeArticle(ctx, canSeeAll, found.article, now)) {
    throw notFound();
  }

  const {items, meta} = paginateList(
    visibleComments(ctx, found.article),
    ctx.query,
    {
      sorts: COMMENT_SORTS,
      defaultSort: 'created_at:asc',
      keyOf: (comment, field) =>
        field === 'created_at' ? (comment.created_at ?? '') : comment[field],
    },
  );
  return {
    ...localizedEnvelope(items, meta, ctx.tz),
    headers: {'Cache-Control': 'private, no-store'},
  };
});

route('GET', '/articles/:key/comments/pending', ctx => {
  const found = findArticle(ctx.params.key);
  if (!found.article) {
    throw notFound();
  }
  if (!canModerateComments(ctx, found.article)) {
    throw notFound();
  }
  const items = db.comments.filter(
    c => c.article_id === found.article.id && c.status === 'pending',
  );
  const {items: page, meta} = paginateList(items, ctx.query, {
    sorts: COMMENT_SORTS,
    defaultSort: 'created_at:desc',
    keyOf: comment => comment.created_at ?? '',
  });
  return localizedEnvelope(page, meta, ctx.tz);
});

route('POST', '/articles/:key/comments', ctx => {
  requirePermission(ctx, 'comment:create');
  const found = findArticle(ctx.params.key);
  const article = found.article;
  const canSeeAll = Boolean(
    ctx.user && hasPermission(ctx.permissions, 'article:update:any'),
  );
  if (!article || !canSeeArticle(ctx, canSeeAll, article, Date.now())) {
    throw notFound();
  }
  if (article.allow_comment === false) {
    throw forbidden('Comments are disabled for this article');
  }

  const body = ctx.body ?? {};
  const errors = [];
  const content =
    typeof body.content_md === 'string' ? body.content_md.trim() : '';
  if (content === '' || [...content].length > 10_000) {
    errors.push({
      field: 'content_md',
      message: 'must contain between 1 and 10000 characters',
    });
  }

  let parentId = null;
  let depth = 0;
  if (body.parent_id !== undefined && body.parent_id !== null) {
    const parent = db.comments.find(c => c.id === String(body.parent_id));
    if (
      !parent ||
      parent.article_id !== article.id ||
      parent.status !== 'visible'
    ) {
      errors.push({
        field: 'parent_id',
        message: 'must reference a top-level comment on the same article',
      });
    } else if (parent.parent_id) {
      errors.push({
        field: 'parent_id',
        message: 'maximum reply depth is 1 (2 levels total)',
      });
    } else {
      parentId = parent.id;
      depth = 1;
    }
  }
  if (errors.length) {
    throw validationError(errors);
  }

  const moderationOn = db.settings['comment.moderation_enabled'] === true;
  const policy = article.require_comment_approval ?? 'inherit';
  const needsApproval =
    policy === 'required' || (policy === 'inherit' && moderationOn);
  const status =
    needsApproval && !canModerateComments(ctx, article) ? 'pending' : 'visible';

  const comment = {
    id: `cmt-${randomUUID()}`,
    article_id: article.id,
    parent_id: parentId,
    depth,
    content_md: content,
    status,
    author: userRef(ctx.user),
    created_at: nowIso(),
    timezone: String(db.settings['site.default_timezone'] ?? 'UTC'),
  };
  db.comments.push(comment);
  recordAudit(ctx, 'comment.create', 'comment', comment.id, null, {status});
  return {
    ...created(localize(comment, ctx.tz)),
    headers: {Vary: 'Cookie, X-Timezone'},
  };
});

route('GET', '/comments', ctx => {
  requireAuth(ctx);
  if (!canModerateComments(ctx)) {
    throw notFound();
  }
  const status = ctx.query.status ? String(ctx.query.status) : 'pending';
  const items = db.comments.filter(c => c.status === status);
  const {items: page, meta} = paginateList(items, ctx.query, {
    sorts: COMMENT_SORTS,
    defaultSort: 'created_at:desc',
    keyOf: comment => comment.created_at ?? '',
  });
  return localizedEnvelope(page, meta, ctx.tz);
});

function moderateComment(ctx, status) {
  requireAuth(ctx);
  const comment = db.comments.find(c => c.id === ctx.params.id);
  if (!comment) {
    throw notFound();
  }
  const article = db.articles.find(a => a.id === comment.article_id);
  if (!canModerateComments(ctx, article)) {
    throw notFound();
  }
  const before = {status: comment.status};
  comment.status = status;
  recordAudit(ctx, `comment.${status}`, 'comment', comment.id, before, {
    status,
  });
  return {
    ...envelope(localize(comment, ctx.tz)),
    headers: {Vary: 'Cookie, X-Timezone'},
  };
}

route('PATCH', '/comments/:id', ctx => {
  if (ctx.body?.status === 'visible' || ctx.body?.status === 'approved') {
    return moderateComment(ctx, 'visible');
  }
  if (ctx.body?.status === 'rejected' || ctx.body?.status === 'hidden') {
    return moderateComment(ctx, 'rejected');
  }
  requireAuth(ctx);
  const comment = db.comments.find(c => c.id === ctx.params.id);
  if (!comment) {
    throw notFound();
  }
  const isOwner = comment.author?.id === ctx.user.id;
  if (!hasPermission(ctx.permissions, 'comment:update:own') || !isOwner) {
    throw notFound();
  }
  const content =
    typeof ctx.body?.content_md === 'string' ? ctx.body.content_md.trim() : '';
  if (content === '') {
    throw validationError([
      {field: 'content_md', message: 'must not be empty'},
    ]);
  }
  comment.content_md = content;
  return {
    ...envelope(localize(comment, ctx.tz)),
    headers: {Vary: 'Cookie, X-Timezone'},
  };
});

route('DELETE', '/comments/:id', ctx => {
  requireAuth(ctx);
  const comment = db.comments.find(c => c.id === ctx.params.id);
  if (!comment) {
    throw notFound();
  }
  const isOwner = comment.author?.id === ctx.user.id;
  if (
    !hasPermission(ctx.permissions, 'comment:delete:any') &&
    !(isOwner && hasPermission(ctx.permissions, 'comment:delete:own'))
  ) {
    throw notFound();
  }
  db.comments = db.comments.filter(c => c.id !== comment.id);
  recordAudit(
    ctx,
    'comment.delete',
    'comment',
    comment.id,
    {status: comment.status},
    null,
  );
  return {status: 204};
});

// 17. 分类

const CATEGORY_SORTS = ['name:asc', 'created_at:desc', 'created_at:asc'];

route('GET', '/categories', ctx => {
  const {items, meta} = paginateList(db.categories, ctx.query, {
    sorts: CATEGORY_SORTS,
    defaultSort: 'name:asc',
    keyOf: (category, field) =>
      field === 'name' ? category.name : (category.created_at ?? ''),
  });
  return envelope(items.map(categoryView), meta);
});

route('GET', '/categories/:key', ctx => {
  const category = findCategory(ctx.params.key);
  if (!category) {
    throw notFound();
  }
  return envelope(categoryView(category));
});

route('POST', '/categories', ctx => {
  requirePermission(ctx, 'category:create');
  const body = ctx.body ?? {};
  const errors = [];
  if (typeof body.name !== 'string' || body.name.trim() === '') {
    errors.push({field: 'name', message: 'must not be empty'});
  }
  const slug =
    body.slug === undefined || body.slug === null
      ? slugify(body.name)
      : String(body.slug);
  if (!validSlug(slug)) {
    errors.push({
      field: 'slug',
      message:
        'must contain only lowercase letters, digits and hyphens (length 1-128)',
    });
  }
  let parent = null;
  if (body.parent_id !== undefined && body.parent_id !== null) {
    parent = db.categories.find(c => c.id === String(body.parent_id));
    if (!parent) {
      errors.push({
        field: 'parent_id',
        message: 'must reference an existing category',
      });
    } else if (parent.parent_id) {
      errors.push({
        field: 'parent_id',
        message: 'nesting deeper than two levels is not allowed',
      });
    }
  }
  if (errors.length) {
    throw validationError(errors);
  }
  if (db.categories.some(c => c.slug === slug)) {
    throw conflict('That slug is already in use');
  }

  const timestamp = nowIso();
  const category = {
    id: `cat-${randomUUID()}`,
    slug,
    name: body.name,
    description: typeof body.description === 'string' ? body.description : null,
    owner: userRef(ctx.user),
    parent_id: parent ? parent.id : null,
    article_count: 0,
    created_at: timestamp,
    updated_at: timestamp,
  };
  db.categories.push(category);
  recordAudit(ctx, 'category.create', 'category', category.id, null, {slug});
  return created(categoryView(category));
});

route('PATCH', '/categories/:key', ctx => {
  requireAuth(ctx);
  const category = findCategory(ctx.params.key);
  if (!category) {
    throw notFound();
  }
  const isOwner = category.owner?.id === ctx.user.id;
  if (
    !hasPermission(ctx.permissions, 'category:update:any') &&
    !(isOwner && hasPermission(ctx.permissions, 'category:update:own'))
  ) {
    throw notFound();
  }
  const body = ctx.body ?? {};
  const errors = [];
  if (body.name !== undefined) {
    if (typeof body.name !== 'string' || body.name.trim() === '') {
      errors.push({field: 'name', message: 'must not be empty'});
    } else {
      category.name = body.name;
    }
  }
  if (body.slug !== undefined && String(body.slug) !== category.slug) {
    const slug = String(body.slug);
    if (!validSlug(slug)) {
      errors.push({field: 'slug', message: 'invalid slug'});
    } else if (db.categories.some(c => c.slug === slug)) {
      errors.push({field: 'slug', message: 'is already in use'});
    } else {
      category.slug = slug;
    }
  }
  if (body.description !== undefined) {
    category.description =
      body.description === null ? null : String(body.description);
  }
  if (body.parent_id !== undefined) {
    if (body.parent_id === null) {
      category.parent_id = null;
    } else {
      const parent = db.categories.find(c => c.id === String(body.parent_id));
      if (!parent) {
        errors.push({
          field: 'parent_id',
          message: 'must reference an existing category',
        });
      } else if (parent.id === category.id) {
        errors.push({
          field: 'parent_id',
          message: 'a category cannot be its own parent',
        });
      } else if (parent.parent_id) {
        errors.push({
          field: 'parent_id',
          message: 'nesting deeper than two levels is not allowed',
        });
      } else {
        category.parent_id = parent.id;
      }
    }
  }
  if (errors.length) {
    throw validationError(errors);
  }
  category.updated_at = nowIso();
  recordAudit(ctx, 'category.update', 'category', category.id, null, {
    slug: category.slug,
  });
  return envelope(categoryView(category));
});

route('DELETE', '/categories/:key', ctx => {
  requireAuth(ctx);
  const category = findCategory(ctx.params.key);
  if (!category) {
    throw notFound();
  }
  const isOwner = category.owner?.id === ctx.user.id;
  if (
    !hasPermission(ctx.permissions, 'category:delete:any') &&
    !(isOwner && hasPermission(ctx.permissions, 'category:delete:own'))
  ) {
    throw notFound();
  }
  db.categories = db.categories.filter(c => c.id !== category.id);
  // 删分类不删文章：文章的 category 置空。
  for (const article of db.articles) {
    if (article.category?.id === category.id) {
      article.category = null;
    }
  }
  for (const child of db.categories) {
    if (child.parent_id === category.id) {
      child.parent_id = null;
    }
  }
  recordAudit(
    ctx,
    'category.delete',
    'category',
    category.id,
    {slug: category.slug},
    null,
  );
  return {status: 204};
});

// 18. 页面

const PAGE_SORTS = ['published_at:desc', 'created_at:desc', 'title:asc'];

function pageSortKey(page, field) {
  if (field === 'created_at') {
    return page.created_at ?? '';
  }
  if (field === 'title') {
    return page.title ?? '';
  }
  return page.published_at ?? '';
}

route('GET', '/pages', ctx => {
  const canSeeAll = Boolean(
    ctx.user && hasPermission(ctx.permissions, 'page:update:any'),
  );
  const status = ctx.query.status ? String(ctx.query.status) : undefined;
  if (status && status !== 'published' && !canSeeAll) {
    throw notFound();
  }
  const now = Date.now();
  const items = db.pages.filter(page => {
    if (status) {
      if (page.status !== status) {
        return false;
      }
      if (status === 'published' && !isPubliclyDue(page, now)) {
        return false;
      }
      return true;
    }
    return canSeeAll || isPubliclyDue(page, now);
  });
  const {items: page, meta} = paginateList(items, ctx.query, {
    sorts: PAGE_SORTS,
    defaultSort: 'published_at:desc',
    keyOf: pageSortKey,
  });
  return localizedEnvelope(page, meta, ctx.tz);
});

route('GET', '/pages/:key', ctx => {
  const found = findPage(ctx.params.key);
  if (found.redirect) {
    return {status: 301, redirect: `${API_PREFIX}/pages/${found.redirect}`};
  }
  if (!found.page) {
    throw notFound();
  }
  const canSeeAll = Boolean(
    ctx.user && hasPermission(ctx.permissions, 'page:update:any'),
  );
  if (!canSeeAll && !isPubliclyDue(found.page)) {
    throw notFound();
  }
  return localizedEnvelope(found.page, {}, ctx.tz);
});

route('POST', '/pages', ctx => {
  requirePermission(ctx, 'page:create');
  const body = ctx.body ?? {};
  const errors = [];
  if (typeof body.title !== 'string' || body.title.trim() === '') {
    errors.push({field: 'title', message: 'must not be empty'});
  }
  const slug =
    body.slug === undefined || body.slug === null
      ? slugify(body.title)
      : String(body.slug);
  if (!validSlug(slug)) {
    errors.push({
      field: 'slug',
      message:
        'must contain only lowercase letters, digits and hyphens (length 1-128)',
    });
  }
  const status = body.status === undefined ? 'draft' : String(body.status);
  if (!['draft', 'published'].includes(status)) {
    errors.push({field: 'status', message: 'must be one of: draft, published'});
  }
  if (errors.length) {
    throw validationError(errors);
  }
  if (db.pages.some(p => p.slug === slug)) {
    throw conflict('That slug is already in use');
  }
  const timestamp = nowIso();
  const page = {
    id: `pg-${randomUUID()}`,
    slug,
    title: body.title,
    content_md: typeof body.content_md === 'string' ? body.content_md : '',
    status,
    published_at: status === 'published' ? timestamp : null,
    timezone: String(db.settings['site.default_timezone'] ?? 'UTC'),
    author: userRef(ctx.user),
    created_at: timestamp,
    updated_at: timestamp,
  };
  db.pages.unshift(page);
  recordAudit(ctx, 'page.create', 'page', page.id, null, {slug});
  return {
    ...created(localize(page, ctx.tz)),
    headers: {Vary: 'Cookie, X-Timezone'},
  };
});

route('PATCH', '/pages/:key', ctx => {
  requireAuth(ctx);
  const found = findPage(ctx.params.key);
  if (found.redirect) {
    return {status: 301, redirect: `${API_PREFIX}/pages/${found.redirect}`};
  }
  if (!found.page) {
    throw notFound();
  }
  const page = found.page;
  const isOwner = page.author?.id === ctx.user.id;
  if (
    !hasPermission(ctx.permissions, 'page:update:any') &&
    !(isOwner && hasPermission(ctx.permissions, 'page:update:own'))
  ) {
    throw notFound();
  }
  const body = ctx.body ?? {};
  const errors = [];
  if (body.slug !== undefined && String(body.slug) !== page.slug) {
    const nextSlug = String(body.slug);
    if (!validSlug(nextSlug)) {
      errors.push({field: 'slug', message: 'invalid slug'});
    } else if (db.pages.some(p => p.slug === nextSlug)) {
      errors.push({field: 'slug', message: 'is already in use'});
    } else {
      slugHistory.set(`page:${page.slug}`, nextSlug);
      page.slug = nextSlug;
    }
  }
  if (body.title !== undefined) {
    if (typeof body.title !== 'string' || body.title.trim() === '') {
      errors.push({field: 'title', message: 'must not be empty'});
    } else {
      page.title = body.title;
    }
  }
  if (body.content_md !== undefined) {
    page.content_md = String(body.content_md);
  }
  if (body.status !== undefined) {
    if (!['draft', 'published'].includes(body.status)) {
      errors.push({
        field: 'status',
        message: 'must be one of: draft, published',
      });
    } else {
      page.status = body.status;
      if (body.status === 'published') {
        page.published_at = page.published_at ?? nowIso();
      }
    }
  }
  if (errors.length) {
    throw validationError(errors);
  }
  page.updated_at = nowIso();
  recordAudit(ctx, 'page.update', 'page', page.id, null, {slug: page.slug});
  return {
    ...envelope(localize(page, ctx.tz)),
    headers: {Vary: 'Cookie, X-Timezone'},
  };
});

route('DELETE', '/pages/:key', ctx => {
  requirePermission(ctx, 'page:delete:any');
  const found = findPage(ctx.params.key);
  if (found.redirect) {
    return {status: 301, redirect: `${API_PREFIX}/pages/${found.redirect}`};
  }
  if (!found.page) {
    throw notFound();
  }
  db.pages = db.pages.filter(p => p.id !== found.page.id);
  recordAudit(
    ctx,
    'page.delete',
    'page',
    found.page.id,
    {slug: found.page.slug},
    null,
  );
  return {status: 204};
});

// 19. 站点设置

route('GET', '/settings', ctx => {
  const isAdmin = Boolean(
    ctx.user && hasPermission(ctx.permissions, 'setting:read'),
  );
  if (isAdmin) {
    return envelope({...db.settings});
  }
  const pub = {};
  for (const key of PUBLIC_SETTING_KEYS) {
    if (key in db.settings) {
      pub[key] = db.settings[key];
    }
  }
  return envelope(pub);
});

route('PATCH', '/settings', ctx => {
  requirePermission(ctx, 'setting:update');
  const body = ctx.body;
  if (!body || typeof body !== 'object' || Array.isArray(body)) {
    throw validationError([
      {field: 'body', message: 'must be a JSON object of setting keys'},
    ]);
  }
  const errors = [];
  const updates = {};
  for (const [key, value] of Object.entries(body)) {
    const readOnly =
      READONLY_SETTING_KEYS.has(key) ||
      READONLY_SETTING_PREFIXES.some(prefix => key.startsWith(prefix));
    if (!MUTABLE_SETTING_KEYS.has(key)) {
      errors.push({
        field: key,
        message: readOnly ? 'is read-only' : 'is not a known setting key',
      });
      continue;
    }
    const current = db.settings[key];
    if (typeof current !== typeof value) {
      errors.push({field: key, message: `must be of type ${typeof current}`});
      continue;
    }
    if (key === 'site.default_timezone' && !isValidTimeZone(value)) {
      errors.push({field: key, message: 'must be a valid IANA time zone'});
      continue;
    }
    if (
      key === 'site.base_url' &&
      typeof value === 'string' &&
      !/^https?:\/\//.test(value)
    ) {
      errors.push({field: key, message: 'must be an http(s) URL'});
      continue;
    }
    if (
      key === 'registration.default_group' &&
      !db.groups.some(g => g.key === value)
    ) {
      errors.push({
        field: key,
        message: 'must be one of the built-in group keys',
      });
      continue;
    }
    if (
      key.startsWith('content.') &&
      (!Number.isInteger(value) || value < 1 || value > 1000)
    ) {
      errors.push({field: key, message: 'must be a positive integer'});
      continue;
    }
    updates[key] = value;
  }
  if (errors.length) {
    throw validationError(errors);
  }
  const before = {...updates};
  Object.assign(db.settings, updates);
  recordAudit(ctx, 'setting.update', 'setting', null, before, updates);
  return envelope({...db.settings});
});

// 20. 告警与审计

route('GET', '/alerts', ctx => {
  requirePermission(ctx, 'setting:read');
  let items = [...db.alerts];
  if (ctx.query.severity) {
    items = items.filter(a => a.severity === String(ctx.query.severity));
  }
  if (ctx.query.kind) {
    items = items.filter(a => a.kind === String(ctx.query.kind));
  }
  const resolved = ctx.query.resolved ?? ctx.query.acknowledged;
  if (resolved !== undefined && resolved !== '') {
    const want = String(resolved) === 'true';
    items = items.filter(a => (a.acknowledged_at !== null) === want);
  }
  const {items: page, meta} = paginateList(items, ctx.query, {
    sorts: ['created_at:desc', 'created_at:asc', 'id:desc'],
    defaultSort: 'created_at:desc',
    keyOf: (alert, field) =>
      field === 'id' ? alert.id : (alert.created_at ?? ''),
    numericFields: ['id'],
    idOf: alert => String(alert.id),
  });
  return localizedEnvelope(page, meta, ctx.tz);
});

route('PATCH', '/alerts/:id', ctx => {
  requirePermission(ctx, 'setting:update');
  const alert = db.alerts.find(a => String(a.id) === String(ctx.params.id));
  if (!alert) {
    throw notFound();
  }
  alert.acknowledged_at = nowIso();
  alert.acknowledged_by = ctx.user.id;
  recordAudit(ctx, 'alert.ack', 'alert', alert.id, null, {
    acknowledged_at: alert.acknowledged_at,
  });
  return envelope(alert);
});

route('GET', '/audit-logs', ctx => {
  requirePermission(ctx, 'audit:read');
  let items = [...db.auditLogs];
  if (ctx.query.actor_id) {
    items = items.filter(l => l.actor_id === String(ctx.query.actor_id));
  }
  if (ctx.query.action) {
    items = items.filter(l => l.action === String(ctx.query.action));
  }
  if (ctx.query.target_type) {
    items = items.filter(l => l.target_type === String(ctx.query.target_type));
  }
  if (ctx.query.from) {
    items = items.filter(l => (l.created_at ?? '') >= String(ctx.query.from));
  }
  if (ctx.query.to) {
    items = items.filter(l => (l.created_at ?? '') <= String(ctx.query.to));
  }
  const {items: page, meta} = paginateList(items, ctx.query, {
    sorts: ['created_at:desc', 'created_at:asc'],
    defaultSort: 'created_at:desc',
    keyOf: (log, field) =>
      field === 'created_at' ? (log.created_at ?? '') : log[field],
  });
  return localizedEnvelope(page, meta, ctx.tz);
});

// 21. 媒体

function parseMultipartFile(buffer, contentType) {
  const match = /boundary=(?:"([^"]+)"|([^;]+))/i.exec(
    String(contentType ?? ''),
  );
  const boundary = match ? (match[1] ?? match[2]).trim() : null;
  if (!boundary) {
    return null;
  }
  const text = buffer.toString('latin1');
  const nameIndex = text.indexOf('name="file"');
  if (nameIndex < 0) {
    return null;
  }
  const headerEnd = text.indexOf('\r\n\r\n', nameIndex);
  if (headerEnd < 0) {
    return null;
  }
  const filenameMatch = /filename="([^"]*)"/.exec(
    text.slice(nameIndex, headerEnd),
  );
  const contentStart = headerEnd + 4;
  const nextBoundary = text.indexOf(`\r\n--${boundary}`, contentStart);
  const size = (nextBoundary < 0 ? buffer.length : nextBoundary) - contentStart;
  return {filename: filenameMatch?.[1] || 'upload.bin', size};
}

route('GET', '/media', ctx => {
  requireAuth(ctx);
  const {items, meta} = paginateList(db.media, ctx.query, {
    sorts: ['created_at:desc', 'created_at:asc'],
    defaultSort: 'created_at:desc',
    keyOf: (item, field) =>
      field === 'created_at' ? (item.created_at ?? '') : item[field],
  });
  return envelope(items, meta);
});

route('POST', '/media', ctx => {
  requireAnyPermission(ctx, ['article:create', 'page:create']);
  const contentType = String(ctx.req.headers['content-type'] ?? '');
  let filename = 'upload.bin';
  let mime = 'application/octet-stream';
  let sizeBytes = ctx.rawBody ? ctx.rawBody.length : 0;
  let width = 0;
  let height = 0;

  if (contentType.includes('multipart/form-data')) {
    const file = parseMultipartFile(
      ctx.rawBody ?? Buffer.alloc(0),
      contentType,
    );
    if (!file) {
      throw validationError([
        {field: 'file', message: 'a multipart part named `file` is required'},
      ]);
    }
    filename = file.filename;
    sizeBytes = file.size;
    mime = /\.png$/i.test(filename)
      ? 'image/png'
      : /\.jpe?g$/i.test(filename)
        ? 'image/jpeg'
        : /\.webp$/i.test(filename)
          ? 'image/webp'
          : /\.gif$/i.test(filename)
            ? 'image/gif'
            : /\.avif$/i.test(filename)
              ? 'image/avif'
              : 'application/octet-stream';
  } else {
    const body = ctx.body ?? {};
    filename = String(body.filename ?? filename);
    mime = String(body.mime ?? mime);
    sizeBytes = Number.isFinite(Number(body.size_bytes))
      ? Number(body.size_bytes)
      : sizeBytes;
    width = Number.isFinite(Number(body.width)) ? Number(body.width) : 0;
    height = Number.isFinite(Number(body.height)) ? Number(body.height) : 0;
  }

  if (sizeBytes > 2 * 1024 * 1024) {
    throw new ProblemError(
      413,
      'payload-too-large',
      'The uploaded file exceeds the 2 MiB limit',
    );
  }
  if (!MIME_WHITELIST.has(mime)) {
    throw new ProblemError(
      415,
      'unsupported-media-type',
      'That file type is not allowed',
    );
  }

  const item = {
    id: `med-${randomUUID()}`,
    url: `/media/med-${randomUUID()}`,
    filename,
    mime,
    size_bytes: sizeBytes,
    width,
    height,
    uploaded_by: ctx.user.id,
    created_at: nowIso(),
  };
  item.url = `/media/${item.id}`;
  db.media.unshift(item);
  recordAudit(ctx, 'media.upload', 'media', item.id, null, {filename, mime});
  return created(item);
});

// 1x1 PNG：不依赖具体 id（未知 id 也返回占位图，方便前端/测试直接引用）。
route('GET', '/media/:id', () => ({
  status: 200,
  raw: ONE_PIXEL_PNG,
  contentType: 'image/png',
  headers: {'Cache-Control': 'public, max-age=86400'},
}));

route('DELETE', '/media/:id', ctx => {
  requireAuth(ctx);
  const item = db.media.find(m => m.id === ctx.params.id);
  if (!item) {
    throw notFound();
  }
  const canModerate = ctx.user.is_admin;
  if (item.uploaded_by !== ctx.user.id && !canModerate) {
    throw notFound();
  }
  db.media = db.media.filter(m => m.id !== item.id);
  recordAudit(
    ctx,
    'media.delete',
    'media',
    item.id,
    {filename: item.filename},
    null,
  );
  return {status: 204};
});

// 22. 用户 / 组 / 角色

function meView(user) {
  return {
    ...user,
    permissions: user.permissions ?? READONLY_MATRIX,
    is_admin: Boolean(user.is_admin),
  };
}

route('GET', '/users/me', ctx => {
  requireAuth(ctx);
  return envelope(meView(ctx.user));
});

route('PATCH', '/users/me', ctx => {
  requirePermission(ctx, 'user:update:own');
  const user = ctx.user;
  const body = ctx.body ?? {};
  const errors = [];
  if (body.display_name !== undefined) {
    if (body.display_name === null) {
      user.display_name = null;
    } else if (
      typeof body.display_name !== 'string' ||
      body.display_name.trim() === ''
    ) {
      errors.push({field: 'display_name', message: 'must not be empty'});
    } else {
      user.display_name = body.display_name;
    }
  }
  if (body.avatar_url !== undefined) {
    if (body.avatar_url === null) {
      user.avatar_url = null;
    } else if (
      typeof body.avatar_url !== 'string' ||
      !/^https?:\/\//.test(body.avatar_url)
    ) {
      errors.push({field: 'avatar_url', message: 'must be an http(s) URL'});
    } else {
      user.avatar_url = body.avatar_url;
    }
  }
  if (body.bio !== undefined) {
    user.bio = body.bio === null ? null : String(body.bio);
  }
  if (body.timezone !== undefined) {
    if (!isValidTimeZone(body.timezone)) {
      errors.push({
        field: 'timezone',
        message: 'must be a valid IANA time zone',
      });
    } else {
      user.timezone = body.timezone;
    }
  }
  if (errors.length) {
    throw validationError(errors);
  }
  recordAudit(ctx, 'user.update', 'user', user.id, null, {self: true});
  return envelope(meView(user));
});

route('PUT', '/users/me/password', ctx => {
  requireAuth(ctx);
  const account = accounts.get(ctx.user.username.toLowerCase());
  const body = ctx.body ?? {};
  if (!account || account.password !== String(body.current_password ?? '')) {
    throw unauthorized('Current password is incorrect');
  }
  if (typeof body.new_password !== 'string' || body.new_password.length < 12) {
    throw validationError([
      {field: 'new_password', message: 'must be at least 12 characters'},
    ]);
  }
  account.password = body.new_password;
  revokeOtherSessions(ctx.user.id, ctx.token);
  recordAudit(ctx, 'user.password.change', 'user', ctx.user.id, null, null);
  return {status: 204};
});

route('GET', '/users', ctx => {
  requirePermission(ctx, 'user:read');
  let items = [...db.users];
  if (ctx.query.q) {
    const needle = String(ctx.query.q).toLowerCase();
    items = items.filter(
      u =>
        u.username.toLowerCase().includes(needle) ||
        String(u.display_name ?? '')
          .toLowerCase()
          .includes(needle) ||
        String(u.email ?? '')
          .toLowerCase()
          .includes(needle),
    );
  }
  if (ctx.query.group) {
    items = items.filter(u => u.group === String(ctx.query.group));
  }
  if (ctx.query.status) {
    items = items.filter(u => u.status === String(ctx.query.status));
  }
  const {items: page, meta} = paginateList(items, ctx.query, {
    sorts: ['created_at:desc', 'created_at:asc', 'username:asc'],
    defaultSort: 'created_at:desc',
    keyOf: (user, field) =>
      field === 'username' ? user.username : (user.created_at ?? ''),
  });
  return envelope(
    page.map(u => ({...u, permissions: undefined})),
    meta,
  );
});

route('GET', '/users/:id', ctx => {
  requireAdmin(ctx);
  const user = findUser(ctx.params.id);
  if (!user) {
    throw notFound();
  }
  return envelope(meView(user));
});

route('PATCH', '/users/:id', ctx => {
  requireAdmin(ctx);
  const user = findUser(ctx.params.id);
  if (!user) {
    throw notFound();
  }
  if (user.group === 'root' && ctx.user.group !== 'root') {
    throw notFound();
  }

  const body = ctx.body ?? {};
  const errors = [];
  if (body.display_name !== undefined) {
    user.display_name =
      body.display_name === null ? null : String(body.display_name);
  }
  if (body.bio !== undefined) {
    user.bio = body.bio === null ? null : String(body.bio);
  }
  if (body.avatar_url !== undefined) {
    if (body.avatar_url === null) {
      user.avatar_url = null;
    } else if (!/^https?:\/\//.test(String(body.avatar_url))) {
      errors.push({field: 'avatar_url', message: 'must be an http(s) URL'});
    } else {
      user.avatar_url = String(body.avatar_url);
    }
  }
  if (body.timezone !== undefined) {
    if (!isValidTimeZone(body.timezone)) {
      errors.push({
        field: 'timezone',
        message: 'must be a valid IANA time zone',
      });
    } else {
      user.timezone = body.timezone;
    }
  }
  if (errors.length) {
    throw validationError(errors);
  }
  recordAudit(ctx, 'user.update', 'user', user.id, null, null);
  return envelope({...user, permissions: undefined});
});

route('DELETE', '/users/:id', ctx => {
  requireAdmin(ctx);
  const user = findUser(ctx.params.id);
  if (!user) {
    throw notFound();
  }
  if (user.id === ctx.user.id) {
    throw forbidden('You cannot delete your own account');
  }
  if (user.group === 'root') {
    throw notFound();
  }
  revokeAllSessions(user.id);
  accounts.delete(user.username.toLowerCase());
  db.users = db.users.filter(u => u.id !== user.id);
  recordAudit(
    ctx,
    'user.delete',
    'user',
    user.id,
    {username: user.username},
    null,
  );
  return {status: 204};
});

route('PUT', '/users/:id/group', ctx => {
  requirePermission(ctx, 'group:assign');
  const user = findUser(ctx.params.id);
  if (!user) {
    throw notFound();
  }
  if (user.group === 'root') {
    throw notFound();
  }
  const group = String(ctx.body?.group ?? '');
  if (!db.groups.some(g => g.key === group)) {
    throw validationError([
      {field: 'group', message: 'must be one of the built-in group keys'},
    ]);
  }
  const before = {group: user.group};
  user.group = group;
  const account = accounts.get(user.username.toLowerCase());
  if (account) {
    account.group = group;
  }
  recordAudit(ctx, 'user.group.update', 'user', user.id, before, {group});
  return envelope({...user, permissions: undefined});
});

/** admin 专属门禁（新模型：后台能力只看 is_admin）。 */
function requireAdmin(ctx) {
  requireAuth(ctx);
  if (!ctx.user.is_admin) {
    throw notFound();
  }
}

route('PUT', '/users/:id/permissions', ctx => {
  requireAdmin(ctx);
  const user = findUser(ctx.params.id);
  if (!user) {
    throw notFound();
  }
  const matrix = ctx.body?.permissions;
  const errors = [];
  const check = (resource, scope, mask) => {
    if (typeof mask !== 'string' || !/^[0-9A-Fa-f]$/.test(mask)) {
      errors.push({
        field: `permissions.${resource}.${scope}`,
        message: 'must be one hex digit 0-9A-F',
      });
    }
  };
  if (matrix === null || typeof matrix !== 'object') {
    throw validationError([
      {field: 'permissions', message: 'must be an object'},
    ]);
  }
  for (const resource of ['post', 'comment']) {
    const scoped = matrix[resource] ?? {};
    check(resource, 'own', scoped.own);
    check(resource, 'other', scoped.other);
  }
  if (errors.length) {
    throw validationError(errors);
  }
  const normalized = {
    post: {
      own: matrix.post.own.toUpperCase(),
      other: matrix.post.other.toUpperCase(),
    },
    comment: {
      own: matrix.comment.own.toUpperCase(),
      other: matrix.comment.other.toUpperCase(),
    },
  };
  const before = {permissions: user.permissions};
  user.permissions = normalized;
  recordAudit(ctx, 'permission.update', 'user', user.id, before, {
    permissions: normalized,
  });
  return envelope(meView(user));
});

route('PUT', '/users/:id/admin', ctx => {
  requireAdmin(ctx);
  const user = findUser(ctx.params.id);
  if (!user) {
    throw notFound();
  }
  if (typeof ctx.body?.is_admin !== 'boolean') {
    throw validationError([{field: 'is_admin', message: 'must be a boolean'}]);
  }
  if (user.id === ctx.user.id && ctx.body.is_admin === false) {
    throw forbidden('You cannot demote yourself');
  }
  const admins = db.users.filter(u => u.is_admin && u.status === 'active');
  if (!ctx.body.is_admin && user.is_admin && admins.length <= 1) {
    throw forbidden('The last active administrator cannot be removed');
  }
  const before = {is_admin: user.is_admin};
  user.is_admin = ctx.body.is_admin;
  recordAudit(ctx, 'user.admin.update', 'user', user.id, before, {
    is_admin: user.is_admin,
  });
  return envelope(meView(user));
});

route('PUT', '/users/:id/ban', ctx => {
  requireAdmin(ctx);
  const user = findUser(ctx.params.id);
  if (!user) {
    throw notFound();
  }
  if (user.id === ctx.user.id) {
    throw forbidden('You cannot ban your own account');
  }
  const reasonRaw = ctx.body?.reason;
  if (
    reasonRaw !== undefined &&
    reasonRaw !== null &&
    typeof reasonRaw !== 'string'
  ) {
    throw validationError([{field: 'reason', message: 'must be a string'}]);
  }
  const reason = typeof reasonRaw === 'string' ? reasonRaw.trim() : '';
  if (reason.length > 500) {
    throw validationError([
      {field: 'reason', message: 'must contain at most 500 characters'},
    ]);
  }
  const untilRaw = ctx.body?.until ?? null;
  let until = null;
  if (untilRaw !== null) {
    const errors = [];
    if (!assertRfc3339(untilRaw, 'until', errors)) {
      throw validationError(errors);
    }
    until = toUtcIso(untilRaw);
    if (Date.parse(until) <= Date.now()) {
      throw validationError([
        {field: 'until', message: 'must be in the future'},
      ]);
    }
  }
  if (user.is_admin && user.status === 'active') {
    const admins = db.users.filter(u => u.is_admin && u.status === 'active');
    if (admins.length <= 1) {
      throw forbidden('The last active administrator cannot be removed');
    }
  }
  const before = user.ban ? {ban: user.ban} : null;
  user.status = 'banned';
  user.ban = {
    id: `ban-${randomUUID()}`,
    reason: reason || null,
    banned_at: user.ban?.banned_at ?? nowIso(),
    banned_until: until,
  };
  revokeAllSessions(user.id);
  recordAudit(ctx, 'user.banned', 'user', user.id, before, {ban: user.ban});
  return envelope(meView(user));
});

route('DELETE', '/users/:id/ban', ctx => {
  requireAdmin(ctx);
  const user = findUser(ctx.params.id);
  if (!user) {
    throw notFound();
  }
  const before = {ban: user.ban};
  user.status = 'active';
  user.ban = null;
  recordAudit(ctx, 'user.unbanned', 'user', user.id, before, null);
  return envelope(meView(user));
});

route('GET', '/groups', ctx => {
  requireAdmin(ctx);
  return envelope(db.groups, {});
});

// 23. 请求处理

const MAX_JSON_BODY = 1024 * 1024;
const MAX_UPLOAD_BODY = 4 * 1024 * 1024;

function readRawBody(req, limit) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    let size = 0;
    req.on('data', chunk => {
      size += chunk.length;
      if (size > limit) {
        reject(
          new ProblemError(
            413,
            'payload-too-large',
            'Request body exceeds the size limit',
          ),
        );
        req.destroy();
        return;
      }
      chunks.push(chunk);
    });
    req.on('end', () => resolve(Buffer.concat(chunks)));
    req.on('error', error => reject(error));
  });
}

function safeDecode(value) {
  try {
    return decodeURIComponent(value);
  } catch {
    return value;
  }
}

function effectiveTimezone(req, user) {
  const header = req.headers['x-timezone'];
  if (typeof header === 'string' && header.trim() !== '') {
    if (!isValidTimeZone(header)) {
      throw new ProblemError(
        422,
        'validation-failed',
        'The request contains invalid fields; see `errors` for details',
        {
          errors: [
            {field: 'X-Timezone', message: `unknown IANA time zone: ${header}`},
          ],
        },
      );
    }
    return header;
  }
  if (user?.timezone && isValidTimeZone(user.timezone)) {
    return user.timezone;
  }
  const site = db.settings['site.default_timezone'];
  if (typeof site === 'string' && isValidTimeZone(site)) {
    return site;
  }
  return 'UTC';
}

const idempotencyStore = new Map();

function idempotencyLookup(req, routePath) {
  if (req.method !== 'POST') {
    return null;
  }
  const key = req.headers['idempotency-key'];
  if (typeof key !== 'string' || key === '') {
    return null;
  }
  const storeKey = `POST ${routePath} ${key}`;
  const entry = idempotencyStore.get(storeKey);
  if (!entry) {
    return null;
  }
  if (entry.expiresAt < Date.now()) {
    idempotencyStore.delete(storeKey);
    return null;
  }
  return entry.result;
}

function idempotencyStoreResult(req, routePath, result) {
  if (req.method !== 'POST') {
    return;
  }
  const key = req.headers['idempotency-key'];
  if (typeof key !== 'string' || key === '') {
    return;
  }
  if (result.raw !== undefined) {
    return;
  }
  if (result.status >= 400) {
    return;
  }
  idempotencyStore.set(`POST ${routePath} ${key}`, {
    expiresAt: Date.now() + 24 * 60 * 60 * 1000,
    result,
  });
}

async function handleApi(req, res, url, pathname) {
  const isOperational = OPERATIONAL_PATHS.has(pathname);
  const routePath = isOperational
    ? pathname
    : pathname.slice(API_PREFIX.length) || '/';
  const method = (req.method ?? 'GET').toUpperCase();

  metrics.requests += 1;
  metrics.byMethod.set(method, (metrics.byMethod.get(method) ?? 0) + 1);

  const cookies = parseCookies(req.headers.cookie);
  const auth = authenticate(req);

  const ctx = {
    req,
    res,
    url,
    query: Object.fromEntries(url.searchParams),
    cookies,
    body: null,
    rawBody: null,
    user: auth.user,
    session: auth.session,
    token: auth.token,
    permissions: auth.user ? computePermissions(auth.user) : [],
    tz: 'UTC',
    ip: req.socket?.remoteAddress ?? null,
  };

  // 时区在路由前校验：未知时区一律 422，绝不静默回退。
  ctx.tz = effectiveTimezone(req, ctx.user);

  // 先做路由匹配：不存在的路径 404、方法不匹配 405 优先于鉴权/CSRF 报错。
  const {handler, params, allow} = matchRoute(method, routePath);
  if (!handler) {
    if (allow.size > 0) {
      sendProblem(
        res,
        405,
        'method-not-allowed',
        'Method not allowed',
        {},
        routePath,
        {
          Allow: [...allow].join(', '),
        },
      );
      return;
    }
    throw notFound('No such API route');
  }

  if (!isOperational) {
    checkCsrf(req, cookies, routePath);

    if (['POST', 'PATCH', 'PUT', 'DELETE'].includes(method)) {
      const limit = routePath === '/media' ? MAX_UPLOAD_BODY : MAX_JSON_BODY;
      ctx.rawBody = await readRawBody(req, limit);
      const contentType = String(req.headers['content-type'] ?? '');
      if (
        ctx.rawBody.length > 0 &&
        !contentType.includes('multipart/form-data')
      ) {
        try {
          ctx.body = JSON.parse(ctx.rawBody.toString('utf8'));
        } catch {
          throw new ProblemError(
            400,
            'bad-request',
            'Request body is not valid JSON',
          );
        }
      }
    }

    const replayed = idempotencyLookup(req, routePath);
    if (replayed) {
      sendResult(res, replayed);
      return;
    }
  }

  const result = await handler({...ctx, params});

  if (!isOperational) {
    idempotencyStoreResult(req, routePath, result);
  }
  sendResult(res, result);
}

const STATIC_CONTENT_TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.gif': 'image/gif',
  '.webp': 'image/webp',
  '.avif': 'image/avif',
  '.ico': 'image/x-icon',
  '.txt': 'text/plain; charset=utf-8',
  '.xml': 'application/xml; charset=utf-8',
  '.woff': 'font/woff',
  '.woff2': 'font/woff2',
  '.map': 'application/json; charset=utf-8',
  '.webmanifest': 'application/manifest+json',
};

function staticRoot() {
  return path.resolve(staticDir);
}

function sendStaticFile(res, filePath, status = 200, extraHeaders = {}) {
  const data = readFileSync(filePath);
  const ext = path.extname(filePath).toLowerCase();
  const headers = {
    'Content-Type': STATIC_CONTENT_TYPES[ext] ?? 'application/octet-stream',
    // /_astro/* 是带内容哈希的构建产物，可长期强缓存。
    'Cache-Control': filePath.includes(`${path.sep}_astro${path.sep}`)
      ? 'public, max-age=31536000, immutable'
      : ext === '.html'
        ? 'no-cache'
        : 'public, max-age=3600',
    'Content-Length': String(data.length),
    ...extraHeaders,
  };
  res.writeHead(status, headers);
  if (res.req?.method === 'HEAD') {
    res.end();
  } else {
    res.end(data);
  }
}

async function serveStatic(req, res, pathname) {
  const method = (req.method ?? 'GET').toUpperCase();
  if (method !== 'GET' && method !== 'HEAD') {
    sendProblem(
      res,
      405,
      'method-not-allowed',
      'Method not allowed',
      {},
      pathname,
      {
        Allow: 'GET, HEAD',
      },
    );
    return;
  }

  const root = staticRoot();
  const relative = method === 'HEAD' ? pathname : pathname;
  const target = path.normalize(path.join(root, relative));

  // 防目录穿越：解析后的绝对路径必须仍在静态根目录内。
  if (target !== root && !target.startsWith(root + path.sep)) {
    sendProblem(res, 404, 'not-found', 'Resource not found', {}, pathname);
    return;
  }

  const candidates = [];
  if (pathname.endsWith('/')) {
    candidates.push(path.join(target, 'index.html'));
  } else {
    candidates.push(target);
    candidates.push(`${target}.html`);
    candidates.push(path.join(target, 'index.html'));
  }

  for (const candidate of candidates) {
    try {
      if (existsSync(candidate) && statSync(candidate).isFile()) {
        sendStaticFile(res, candidate, 200);
        return;
      }
    } catch {
      // 继续尝试下一个候选
    }
  }

  const publicRoute =
    /^\/(en\/)?(?:(?:articles|categories|pages|archive|search)(?:\/.*)?)?$/;
  const match = publicRoute.exec(pathname === '/en' ? '/en/' : pathname);
  if (match) {
    const shell = path.join(root, match[1] ?? '', 'app', 'index.html');
    if (existsSync(shell)) {
      sendStaticFile(res, shell);
      return;
    }
  }

  const fallback = path.join(root, '404.html');
  if (existsSync(fallback)) {
    sendStaticFile(res, fallback, 404);
    return;
  }
  sendProblem(res, 404, 'not-found', 'Resource not found', {}, pathname);
}

async function onRequest(req, res) {
  try {
    const url = new URL(req.url, `http://${req.headers.host ?? '127.0.0.1'}`);
    const pathname = safeDecode(url.pathname);

    if (pathname === API_PREFIX || pathname.startsWith(`${API_PREFIX}/`)) {
      await handleApi(req, res, url, pathname);
      return;
    }
    if (OPERATIONAL_PATHS.has(pathname)) {
      await handleApi(req, res, url, pathname);
      return;
    }
    if (staticDir) {
      await serveStatic(req, res, pathname);
      return;
    }
    // api-only 模式：非 API 路径一律 404 problem json（不是静态站点）。
    sendProblem(res, 404, 'not-found', 'No such API route', {}, pathname);
  } catch (error) {
    if (res.headersSent) {
      try {
        res.end();
      } catch {
        // ignore
      }
      return;
    }
    if (error instanceof ProblemError) {
      metrics.problems += 1;
      sendProblem(
        res,
        error.status,
        error.suffix,
        error.detail,
        error.extra,
        error.instance,
      );
      return;
    }
    // 堆栈只写服务端日志，绝不返回给客户端。
    console.error('[mock-api] unhandled error:', error);
    sendProblem(res, 500, 'internal-error', 'An unexpected error occurred');
  }
}

// 24. CLI

function parseArgs(argv) {
  const options = {
    mode: 'api',
    staticDir: null,
    port: 8787,
    host: '127.0.0.1',
    testCredentials: true,
    cookieSecure: true,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    switch (arg) {
      case '--api-only':
        options.mode = 'api';
        break;
      case '--static':
        options.mode = 'static';
        options.staticDir = argv[i + 1] ?? null;
        i += 1;
        break;
      case '--port':
        options.port = Number(argv[i + 1]);
        i += 1;
        break;
      case '--host':
        options.host = argv[i + 1] ?? '127.0.0.1';
        i += 1;
        break;
      case '--test-credentials':
        options.testCredentials = true;
        break;
      case '--no-test-credentials':
        options.testCredentials = false;
        break;
      case '--insecure-cookies':
        options.cookieSecure = false;
        break;
      case '--help':
      case '-h':
        printHelp();
        process.exit(0);
        break;
      default:
        if (arg.startsWith('--port=')) {
          options.port = Number(arg.slice('--port='.length));
        } else if (arg.startsWith('--static=')) {
          options.mode = 'static';
          options.staticDir = arg.slice('--static='.length);
        } else {
          console.error(`[mock-api] 未知参数：${arg}`);
          printHelp();
          process.exit(2);
        }
    }
  }
  return options;
}

function printHelp() {
  console.log(`用法：
  node scripts/mock-api-server.mjs --api-only --port 8787
  node scripts/mock-api-server.mjs --static dist --port 4321

选项：
  --api-only              只提供 API（默认）
  --static <dir>          同源提供 <dir> 静态文件与 /api/**
  --port <n>              监听端口（0 = 随机端口，会打印实际端口）
  --host <addr>           监听地址（默认 127.0.0.1）
  --test-credentials      启用测试账号（默认启用）
  --no-test-credentials   禁用测试账号
  --insecure-cookies      Cookie 不带 Secure，名字不带前缀（模拟 dev 模式）`);
}

let staticDir = null;

const options = parseArgs(process.argv.slice(2));
if (options.mode === 'static') {
  if (!options.staticDir) {
    console.error('[mock-api] --static 需要一个目录参数');
    process.exit(2);
  }
  staticDir = path.resolve(options.staticDir);
  if (!existsSync(staticDir) || !statSync(staticDir).isDirectory()) {
    console.error(`[mock-api] 静态目录不存在或不是目录：${staticDir}`);
    process.exit(2);
  }
}
testCredentialsEnabled = options.testCredentials;
cookieSecure = options.cookieSecure;
if (!testCredentialsEnabled) {
  accounts.clear();
}

const server = http.createServer((req, res) => {
  onRequest(req, res);
});

server.listen(options.port, options.host, () => {
  const address = server.address();
  const actualPort =
    typeof address === 'object' && address ? address.port : options.port;
  const origin = `http://${options.host}:${actualPort}`;

  console.log(
    '[mock-api] fixtures 已加载：articles=%d categories=%d pages=%d comments=%d users=%d',
    db.articles.length,
    db.categories.length,
    db.pages.length,
    db.comments.length,
    db.users.length,
  );
  console.log(
    `[mock-api] 模式：${staticDir ? `static(${staticDir}) + api` : 'api-only'}`,
  );
  console.log(
    `[mock-api] Cookie：${cookieSecure ? 'Secure + __Host-/__Secure- 前缀（生产）' : '无 Secure、无前缀（dev）'}`,
  );
  if (testCredentialsEnabled) {
    console.log('[mock-api] 测试账号：');
    console.log(
      '  admin  / admin-password   group=root   无 2FA，permissions=["*"]',
    );
    console.log(
      '  twofa  / twofa-password   group=admin  需要 2FA（TOTP 固定 123456）',
    );
    console.log('  reader / reader-password  group=reader 权限仅 ["*:read"]');
    console.log(
      '  enroll / enroll-password  group=admin  强制 2FA 未绑定（2fa_enrollment_required）',
    );
  } else {
    console.log('[mock-api] 测试账号已禁用（--no-test-credentials）');
  }
  // E2E 会等待这一行来拿到实际端口。
  console.log(`MOCK_API_READY ${origin}`);
});
