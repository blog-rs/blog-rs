// Invoked by backend/tests/permission_writes/browser.rs with a disposable DB.
// Only this process and the build receive the raw token. Never pass it to Chrome.
import assert from 'node:assert/strict';
import {spawn, spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {
  cpSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import {createServer} from 'node:net';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {adminContract, checked, publicContract} from './real-contract.mjs';
import {chromium, expect} from '@playwright/test';

const stage = process.argv[2];
const site = 'https://blog.test';
const token = process.env.BLOG_CI_TOKEN;
const password = process.env.BLOG_TEST_PASSWORD;
const upstream = process.env.BLOG_TEST_UPSTREAM;
assert.ok(
  token &&
    (password || stage === 'rebuild') &&
    /^127\.0\.0\.1:\d+$/.test(upstream),
);
delete process.env.BLOG_CI_TOKEN;
delete process.env.BLOG_TEST_PASSWORD;

async function freeAddress() {
  const probe = createServer();
  await new Promise(resolve => probe.listen(0, '127.0.0.1', resolve));
  const {port} = probe.address();
  await new Promise(resolve => probe.close(resolve));
  return '127.0.0.1:' + port;
}

async function ready(origin, server) {
  for (let i = 0; i < 100; i++) {
    assert.equal(server.exitCode, null, 'gateway exited');
    try {
      const response = await fetch(origin + '/api/v1/settings', {
        signal: AbortSignal.timeout(2000),
      });
      if (response.ok) {
        return;
      }
    } catch {
      // Pingora has not bound its TCP socket yet.
    }
    await delay(100);
  }
  throw new Error('gateway did not become ready');
}

function build(origin, dist, allowEmpty = false, expectEmpty = false) {
  const result = spawnSync('pnpm', ['build', '--outDir', dist], {
    env: {
      ...process.env,
      ASTRO_TELEMETRY_DISABLED: '1',
      BLOG_DATA_SOURCE: 'api',
      BLOG_ENV: 'prod',
      BLOG_API_ORIGIN: origin,
      BLOG_SITE_URL: site,
      BLOG_CI_TOKEN: stage === 'anonymous' ? '' : token,
      BLOG_ALLOW_EMPTY_SITE: String(allowEmpty),
    },
    encoding: 'utf8',
    timeout: 180000,
  });
  const log = result.stdout + '\n' + result.stderr;
  assert.ok(!log.includes(token), 'build logged the service credential');
  if (expectEmpty) {
    assert.notEqual(result.status, 0);
    assert.match(log, /BLOG_ALLOW_EMPTY_SITE/);
    return;
  }
  assert.equal(result.status, 0, log.slice(-2500));
  for (const file of readdirSync(dist, {
    recursive: true,
    withFileTypes: true,
  })) {
    if (file.isFile()) {
      assert.ok(
        !readFileSync(join(file.parentPath, file.name)).includes(token),
        'credential in output ' + file.name,
      );
    }
  }
}

async function checkLinks(origin) {
  for (const [path, status] of [
    ['/pages/missing', 404],
    ['/en/categories/missing', 404],
    ['/en/pages/info', 200],
    ['/categories/notes', 200],
    ['/articles/missing', 404],
    ['/en/pages/prior-info', 308],
  ]) {
    for (const method of ['GET', 'HEAD']) {
      const response = await fetch(origin + path, {method, redirect: 'manual'});
      assert.equal(response.status, status, method + ' ' + path);
      if (status === 308) {
        assert.equal(response.headers.get('location'), '/en/pages/info');
      }
      if (method === 'HEAD') {
        assert.equal(await response.text(), '');
      }
    }
  }
  for (const path of [
    '/',
    '/robots.txt',
    '/out/',
    '/en',
    '/articles/issue-1',
    '/rss.xml',
    '/sitemap-index.xml',
  ]) {
    const response = await fetch(origin + path);
    assert.equal(response.status, 200, path);
    const body = await response.text();
    assert.ok(
      body.includes(site + '/'),
      path + ' is missing the public origin',
    );
    assert.ok(!body.includes('blog.example.com'));
  }
}

async function pagination(page) {
  for (const path of ['/categories/notes', '/search?q=Match', '/archive']) {
    await page.goto(path);
    const links = page.locator(
      path === '/archive'
        ? '.butterfly-timeline li a'
        : '.butterfly-post__title a',
    );
    await expect(links.first()).toBeVisible();
    const more = page.locator('[data-load-more]');
    for (let n = 0; n < 14 && (await more.isVisible()); n++) {
      const before = await links.count();
      await more.click();
      await expect.poll(() => links.count()).toBeGreaterThan(before);
    }
    await expect(more).toBeHidden();
    await expect(links).toHaveCount(125);
    assert.equal(new Set(await links.allTextContents()).size, 125, path);
  }
}

async function save(page, method) {
  const pending = page.waitForResponse(
    r =>
      r.request().method() === method && r.url().includes('/api/v1/articles'),
  );
  await page.getByTestId('editor-save').click();
  const result = await pending;
  const creating = method === 'POST';
  return (
    await checked(
      result,
      creating ? '/articles' : '/articles/{key}',
      method.toLowerCase(),
      creating ? 201 : 200,
    )
  ).data;
}

async function editor(page, origin) {
  await page.goto('/admin/login');
  await page.getByTestId('login-username').fill('reviewroot');
  await page.getByTestId('login-password').fill(password);
  const login = page.waitForResponse(
    r =>
      r.url().endsWith('/api/v1/auth/sessions') &&
      r.request().method() === 'POST',
  );
  await page.getByTestId('login-submit').click();
  await checked(await login, '/auth/sessions', 'post');
  await expect(
    page.getByRole('navigation', {name: /后台导航|Admin navigation/}),
  ).toBeVisible();
  await adminContract(page.request);
  await page.goto('/admin/articles/new');
  await page.getByTestId('editor-title').fill('Before rename');
  await page.getByTestId('editor-slug').fill('prior-test');
  await page.getByTestId('editor-content').fill('Real API smoke test');
  const {id} = await save(page, 'POST');
  await expect(page.getByTestId('editor-publish')).toBeVisible();
  await page.getByTestId('editor-slug').fill('after-test');
  await save(page, 'PATCH');
  await expect(page).toHaveURL(/slug=after-test$/);
  await page.getByTestId('editor-title').fill('After rename');
  assert.equal((await save(page, 'PATCH')).title, 'After rename');
  page.once('dialog', dialog => dialog.accept());
  const statusUrl = '/api/v1/articles/' + id + '/status';
  const status = page.waitForResponse(r => r.url().endsWith(statusUrl));
  await page.getByTestId('editor-publish').click();
  assert.equal(
    (await checked(await status, '/articles/{id}/status', 'put')).data.status,
    'published',
  );
  const csrf = (await page.context().cookies()).find(
    c => c.name === 'csrf_token',
  );
  const conflict = await page.request.put(statusUrl, {
    headers: {'X-CSRF-Token': csrf.value, Origin: origin},
    data: {status: 'rejected'},
  });
  assert.equal(conflict.status(), 409);
  const prior = await fetch(origin + '/articles/prior-test', {
    redirect: 'manual',
  });
  assert.equal(prior.status, 308);
  assert.equal(prior.headers.get('location'), '/articles/after-test');
  const view = page.waitForResponse(
    r =>
      r.url().endsWith('/after-test/views') && r.request().method() === 'POST',
  );
  const comments = page.waitForResponse(
    r =>
      r.url().includes('/' + id + '/comments') &&
      r.request().method() === 'GET',
  );
  await page.goto('/articles/prior-test');
  await checked(await view, '/articles/{key}/views', 'post');
  await checked(await comments, '/articles/{key}/comments');
  await expect(page.locator('[data-app-title]')).toHaveText('After rename');
  await expect(page.locator('[data-article-body]')).toContainText(
    'Real API smoke test',
  );
}

async function runBrowser(origin) {
  const browser = await chromium.launch({
    channel: process.env.PLAYWRIGHT_CHANNEL || undefined,
  });
  try {
    const page = await browser.newPage({baseURL: origin, locale: 'zh-CN'});
    page.setDefaultTimeout(15000);
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await publicContract(page.request);
    await pagination(page);
    await editor(page, origin);
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
}

function workflowChecks(origin, temp) {
  const file = join(temp, 'workflow.env');
  const env = {
    ...process.env,
    BLOG_API_ORIGIN: origin,
    BLOG_CI_TOKEN: token,
    BLOG_ENV: 'prod',
    BLOG_DATA_SOURCE: 'api',
    BLOG_SITE_URL: '',
    BLOG_ALLOW_EMPTY_SITE: 'false',
    GITHUB_ENV: file,
  };
  for (const name of ['fetch-site-url', 'assert-site']) {
    const result = spawnSync(process.execPath, ['scripts/' + name + '.mjs'], {
      env,
      encoding: 'utf8',
      timeout: 30000,
    });
    assert.ok(
      !(result.stdout + result.stderr).includes(token),
      name + ' printed a credential',
    );
    assert.equal(result.status, 0, name + ' preflight failed');
    assert.equal(readFileSync(file, 'utf8'), 'BLOG_SITE_URL=' + site + '\n');
    env.BLOG_SITE_URL = site;
  }
}

async function checkQuotas(origin) {
  const endpoint = origin + '/api/v1/settings';
  const headers = {'X-Blog-CI-Token': token};
  const read = values => fetch(endpoint, {headers: values});
  assert.equal(
    (await read({...headers, 'User-Agent': 'BlockedTestAgent'})).status,
    403,
  );
  assert.equal((await read({'X-Blog-CI-Token': 'invalid'})).status, 403);
  assert.equal((await read({...headers, Cookie: 'dummy=1'})).status, 403);
  for (let i = 0; i < 2; i++) {
    assert.equal((await read(headers)).status, 200);
  }
  const limited = await read(headers);
  assert.equal(limited.status, 429);
  assert.equal(limited.headers.get('retry-after'), '60');
  // The readiness check, invalid token and session-bound token used the
  // first three visitor slots. CI reads never consumed the fourth slot.
  assert.equal((await read({})).status, 200);
  assert.equal((await read({})).status, 429);
  console.log(
    'Gateway enforced blocked clients and independent visitor and build quotas',
  );
}

async function main() {
  const address = await freeAddress();
  const origin = 'http://' + address;
  const temp = mkdtempSync(join(tmpdir(), 'blog-e2e-'));
  const dist = join(temp, 'dist');
  const server = spawn('gateway/target/debug/blog-gateway', [], {
    stdio: 'inherit',
    env: {
      ...process.env,
      BLOG_GATEWAY_BIND: address,
      BLOG_GATEWAY_UPSTREAM: upstream,
      BLOG_GATEWAY_STATIC_ROOT: dist,
      BLOG_PUBLIC_BASE_URL: site,
      BLOG_GATEWAY_PUBLIC_SCHEME: 'https',
      BLOG_CI_TOKEN_SHA256:
        stage === 'anonymous'
          ? ''
          : createHash('sha256').update(token).digest('hex'),
      BLOG_CI_READS_PER_MINUTE: stage === 'limits' ? '2' : '1200',
      BLOG_GATEWAY_BLOCKED_UA: 'BlockedTestAgent',
      BLOG_GATEWAY_RATE_LIMIT_PER_MIN: stage === 'limits' ? '4' : '300',
    },
  });
  try {
    await ready(origin, server);
    if (stage === 'limits') {
      await checkQuotas(origin);
      return;
    }
    if (stage === 'empty') {
      build(origin, dist, false, true);
      build(origin, dist, true);
      console.log(
        'Empty site rejected by default and allowed on explicit opt-in',
      );
      return;
    }
    if (stage === 'populated' || stage === 'rebuild') {
      workflowChecks(origin, temp);
    }
    build(origin, dist);
    if (stage === 'anonymous') {
      return;
    }
    const key = createHash('sha256')
      .update('https://outside.test/read')
      .digest('hex')
      .slice(0, 32);
    for (const language of ['', 'en']) {
      assert.match(
        readFileSync(join(dist, language, 'out', key, 'index.html'), 'utf8'),
        /outside\.test/,
      );
    }
    console.log(
      '125 published articles built through Pingora, both outbound paths present, credential absent',
    );
    if (stage === 'rebuild') {
      // Keep the production output separate. Never overwrite an existing build.
      const output = new URL('../dist-test-only/', import.meta.url);
      mkdirSync(output);
      cpSync(dist, output, {recursive: true});
      return;
    }
    // Reuse of an image built with a different domain must not change the
    // deployed canonical URLs. Only edit the test's disposable output.
    for (const file of [
      'app/index.html',
      'en/app/index.html',
      'robots.txt',
      'out/index.html',
    ]) {
      const path = join(dist, file);
      writeFileSync(
        path,
        readFileSync(path, 'utf8').replaceAll(site, 'https://blog.example.com'),
      );
    }
    await checkLinks(origin);
    await runBrowser(origin);
    console.log(
      'Real browser pagination, publishing, redirection and review checks passed',
    );
  } finally {
    server.kill('SIGINT');
    rmSync(temp, {recursive: true, force: true});
  }
}
await main();
