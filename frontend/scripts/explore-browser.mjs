/**
 * 浏览器端探索式测试：接管真实 Chromium，按用户路径走一遍站点。
 *
 * 覆盖：
 *  1. 全站爬取（含 SPA 深链接回退）—— 状态码、渲染结果、控制台错误、失败请求
 *  2. 移动端布局 —— 390x844 下是否横向溢出
 *  3. 无障碍 —— axe-core（WCAG 2 A/AA），拦截 serious/critical
 *  4. 内容一致性 —— 后端 /api/v1 与页面渲染结果对照
 *  5. 客户端 Markdown 的 XSS 安全性 —— 注入 script/onerror/javascript: 后验证不执行
 *  6. 后台各栏目冒烟 + 分类/页面/媒体/资料的增删改
 *  7. 鉴权边界 —— 错误口令、登出后访问受保护路由
 *
 * 用法：
 *   SELFTEST_ADMIN_PASSWORD=... PLAYWRIGHT_BROWSERS_PATH=$PWD/.playwright-browsers \
 *     node scripts/explore-browser.mjs
 */
import {chromium} from '@playwright/test';
import AxeBuilder from '@axe-core/playwright';
import {mkdirSync, writeFileSync} from 'node:fs';

const BASE = process.env.SELFTEST_BASE ?? 'http://127.0.0.1:8088';
const PASSWORD = process.env.SELFTEST_ADMIN_PASSWORD ?? '';
const SHOTS = '/tmp/shots/explore';
mkdirSync(SHOTS, {recursive: true});

const results = [];
const consoleErrors = [];
const failedRequests = [];

function record(name, ok, detail = '') {
  results.push({name, ok, detail});
  console.log(
    `${ok ? '  PASS' : '  FAIL'}  ${name}${detail && !ok ? `\n        ${detail}` : ''}`,
  );
}
async function check(name, fn) {
  try {
    await fn();
    record(name, true);
  } catch (error) {
    record(name, false, String(error.message).split('\n')[0]);
  }
}
function assert(condition, message) {
  if (!condition) {
    throw new Error(message);
  }
}

const browser = await chromium.launch();
const context = await browser.newContext({
  viewport: {width: 1440, height: 960},
  locale: 'zh-CN',
});
const page = await context.newPage();

page.on('console', msg => {
  if (msg.type() === 'error') {
    consoleErrors.push(`${msg.text()} @ ${page.url()}`);
  }
});
page.on('requestfailed', req => {
  failedRequests.push(
    `${req.method()} ${req.url()} :: ${req.failure()?.errorText}`,
  );
});
const pageErrors = [];
page.on('pageerror', error =>
  pageErrors.push(`${error.message} @ ${page.url()}`),
);

const api = (path, init = {}) =>
  page.request.fetch(`${BASE}/api/v1${path}`, init);
const bodyText = () => page.locator('body').innerText();

// ─────────────────────────────────────────── 1. 全站爬取
console.log('\n[1] 全站爬取（SPA 深链接）');

await page.goto(`${BASE}/`, {waitUntil: 'domcontentloaded'});
await page.locator('h1').first().waitFor({timeout: 15000});

const discovered = new Set([
  '/',
  '/articles/',
  '/categories/',
  '/archive/',
  '/search/',
  '/pages/about/',
]);
for (const href of await page
  .locator('a[href^="/"]')
  .evaluateAll(links => links.map(a => new URL(a.href).pathname))) {
  if (/^\/(api|_astro|admin|out|rss)/.test(href)) {
    continue;
  }
  if (/\.(png|jpe?g|webp|svg|css|js|xml|txt|woff2?)$/i.test(href)) {
    continue;
  }
  discovered.add(href.endsWith('/') ? href : `${href}/`);
}
console.log(`  发现 ${discovered.size} 个站内路径`);

const crawlProblems = [];
for (const path of discovered) {
  const errorsBefore = consoleErrors.length;
  const failedBefore = failedRequests.length;
  const response = await page.goto(`${BASE}${path}`, {
    waitUntil: 'domcontentloaded',
  });
  try {
    await page.locator('h1, article, form').first().waitFor({timeout: 10000});
  } catch {
    crawlProblems.push(`${path} 未渲染出主要内容`);
  }
  const status = response?.status() ?? 0;
  if (status !== 200) {
    crawlProblems.push(`${path} 状态码 ${status}`);
  }
  const text = await bodyText();
  if (/内容加载失败|Cannot read|undefined/.test(text)) {
    crawlProblems.push(`${path} 出现错误态`);
  }
  if (consoleErrors.length > errorsBefore) {
    crawlProblems.push(`${path} 有新控制台错误`);
  }
  if (failedRequests.length > failedBefore) {
    crawlProblems.push(`${path} 有失败请求`);
  }
}
await check('所有站内路径均能打开并渲染', () =>
  assert(crawlProblems.length === 0, crawlProblems.join('; ')),
);

// 直接深链接（模拟用户刷新文章页）
await check('文章 URL 直接深链接可用（服务端 SPA 回退）', async () => {
  const list = await (await api('/articles?page_size=1')).json();
  const slug = list.data[0].slug;
  const response = await page.goto(`${BASE}/articles/${slug}/`, {
    waitUntil: 'domcontentloaded',
  });
  assert(response?.status() === 200, `status=${response?.status()}`);
  await page.locator('.prose[data-article-body]').waitFor({timeout: 15000});
  assert((await page.locator('.prose p').count()) > 0, '正文没有渲染出段落');
});

// ─────────────────────────────────────────── 2. 移动端布局
console.log('\n[2] 移动端布局');

const mobile = await context.newPage();
await mobile.setViewportSize({width: 390, height: 844});
await mobile.goto(`${BASE}/`, {waitUntil: 'domcontentloaded'});
await mobile
  .locator('article.butterfly-post')
  .first()
  .waitFor({timeout: 15000});

for (const path of ['/', '/articles/', '/search/?q=自测', '/categories/']) {
  await mobile.goto(`${BASE}${path}`, {waitUntil: 'domcontentloaded'});
  await mobile.waitForTimeout(600);
  const overflow = await mobile.evaluate(
    () =>
      document.documentElement.scrollWidth -
      document.documentElement.clientWidth,
  );
  await check(`移动端无横向溢出：${path}`, () =>
    assert(overflow <= 1, `溢出 ${overflow}px`),
  );
}
await mobile.screenshot({path: `${SHOTS}/mobile-home.png`, fullPage: false});
await mobile.close();

// ─────────────────────────────────────────── 3. 无障碍
console.log('\n[3] 无障碍（axe-core, WCAG2 A/AA）');

for (const [label, path] of [
  ['首页', '/'],
  ['文章列表', '/articles/'],
  ['搜索页', '/search/'],
  ['后台登录', '/admin/login/'],
]) {
  await page.goto(`${BASE}${path}`, {waitUntil: 'domcontentloaded'});
  await page.waitForTimeout(800);
  const {violations} = await new AxeBuilder({page})
    .withTags(['wcag2a', 'wcag2aa'])
    .analyze();
  const blocking = violations.filter(
    v => v.impact === 'serious' || v.impact === 'critical',
  );
  await check(`axe 无 serious/critical 违规：${label}`, () =>
    assert(
      blocking.length === 0,
      blocking.map(v => `${v.id}(${v.nodes.length})`).join(', '),
    ),
  );
}

// ─────────────────────────────────────────── 4. 内容一致性
console.log('\n[4] 后端数据与页面渲染一致性');

await check('首页卡片与 /api/v1/articles 一致', async () => {
  const payload = await (await api('/articles?page_size=6')).json();
  const expected = payload.data.map(a => a.title).sort();
  await page.goto(`${BASE}/`, {waitUntil: 'domcontentloaded'});
  await page
    .locator('article.butterfly-post')
    .first()
    .waitFor({timeout: 15000});
  const rendered = (
    await page.locator('.butterfly-post__title').allInnerTexts()
  )
    .map(t => t.trim())
    .sort();
  assert(
    JSON.stringify(expected) === JSON.stringify(rendered),
    `期望 ${expected} 实际 ${rendered}`,
  );
});

await check('文章正文渲染自 content_md（不是原始 Markdown）', async () => {
  const payload = await (await api('/articles?page_size=1')).json();
  const article = payload.data[0];
  await page.goto(`${BASE}/articles/${article.slug}/`, {
    waitUntil: 'domcontentloaded',
  });
  await page.locator('.prose[data-article-body]').waitFor({timeout: 15000});
  const prose = await page.locator('.prose[data-article-body]').innerText();
  assert(!prose.includes('```'), '正文里出现未渲染的代码栅栏');
  assert(!/^#{1,6} /m.test(prose), '正文里出现未渲染的标题标记');
  assert(
    (await page.locator('.prose[data-article-body] h1').count()) === 0,
    '正文不应再有 h1（应整体降级）',
  );
});

// ─────────────────────────────────────────── 5. 客户端渲染的 XSS 安全性
console.log('\n[5] 客户端 Markdown XSS');

// 需要登录态：root 可以读取自己的草稿
await page.goto(`${BASE}/admin/login/`, {waitUntil: 'domcontentloaded'});
await page.getByText('使用站点账号登录管理后台。').waitFor({timeout: 15000});
await page
  .locator(
    '[data-testid="login-username"], input[type="text"], input:not([type])',
  )
  .first()
  .fill('root');
await page
  .locator('[data-testid="login-password"], input[type="password"]')
  .first()
  .fill(PASSWORD);
await page.getByRole('button', {name: '登录', exact: true}).click();
await page.getByText('仪表盘').first().waitFor({timeout: 15000});

const xssSlug = `xss-probe-${Date.now().toString(36)}`;
const csrf = decodeURIComponent(
  (await context.cookies()).find(c => c.name === 'csrf_token')?.value ?? '',
);
const xssBody = [
  '# XSS 探针',
  '',
  '<script>window.__xss = 1</script>',
  '',
  '<img src=x onerror="window.__xss = 2">',
  '',
  '[点我](javascript:window.__xss=3)',
  '',
  '正文结束。',
].join('\n');

const createResponse = await page.request.post(`${BASE}/api/v1/articles`, {
  headers: {'x-csrf-token': csrf, 'idempotency-key': `xss-${xssSlug}`},
  data: {
    title: '<script>window.__xss=4</script>XSS 标题',
    slug: xssSlug,
    summary: '<img src=x onerror="window.__xss=5">',
    content_md: xssBody,
    locale: 'zh-CN',
  },
});
await check('可创建含恶意载荷的草稿', () =>
  assert(createResponse.ok(), `status=${createResponse.status()}`),
);

await check('恶意 HTML 不被执行（无 script/onerror/javascript:）', async () => {
  await page.goto(`${BASE}/articles/${xssSlug}/`, {
    waitUntil: 'domcontentloaded',
  });
  await page.locator('.prose[data-article-body]').waitFor({timeout: 15000});
  await page.waitForTimeout(500);
  const executed = await page.evaluate(() => window.__xss);
  assert(executed === undefined, `注入代码被执行了：__xss=${executed}`);
  assert(
    (await page.locator('.prose[data-article-body] script').count()) === 0,
    '正文出现了 <script> 元素',
  );
  assert(
    (await page.locator('.prose[data-article-body] img').count()) === 0,
    '正文出现了 <img> 元素',
  );
  assert(
    (await page.locator('.prose a[href^="javascript:"]').count()) === 0,
    '出现了 javascript: 链接',
  );
  const text = await page.locator('.prose[data-article-body]').innerText();
  assert(
    text.includes('<script>') || text.includes('window.__xss'),
    '原文没有被当作纯文本展示',
  );
});
await page.screenshot({path: `${SHOTS}/xss-article.png`});

await check('清理 XSS 探针草稿', async () => {
  const del = await page.request.delete(`${BASE}/api/v1/articles/${xssSlug}`, {
    headers: {'x-csrf-token': csrf},
  });
  assert(del.ok() || del.status() === 204, `status=${del.status()}`);
});

// ─────────────────────────────────────────── 6. 后台栏目与 CRUD
console.log('\n[6] 后台栏目与增删改');

page.on('dialog', dialog => void dialog.accept());

const sections = [
  ['仪表盘', '/admin/'],
  ['文章', '/admin/articles/'],
  ['评论', '/admin/comments/'],
  ['媒体库', '/admin/media/'],
  ['分类', '/admin/categories/'],
  ['独立页面', '/admin/pages/'],
  ['用户', '/admin/users/'],
  ['角色', '/admin/roles/'],
  ['站点设置', '/admin/settings/'],
  ['告警', '/admin/alerts/'],
  ['审计日志', '/admin/audit/'],
  ['个人资料', '/admin/profile/'],
];

for (const [label, path] of sections) {
  await check(`后台栏目可打开：${label}`, async () => {
    const errorsBefore = consoleErrors.length;
    await page.goto(`${BASE}${path}`, {waitUntil: 'domcontentloaded'});
    await page.locator('main h1').first().waitFor({timeout: 15000});
    await page.waitForTimeout(500);
    const text = await bodyText();
    assert(!/没有权限|加载失败|无权访问/.test(text), '出现权限或加载错误');
    assert(consoleErrors.length === errorsBefore, '出现新的控制台错误');
  });
}

const stamp = Date.now().toString(36);

await check('分类可创建并删除', async () => {
  await page.goto(`${BASE}/admin/categories/`, {waitUntil: 'domcontentloaded'});
  await page.locator('[data-testid="category-name"]').waitFor({timeout: 15000});
  await page
    .locator('[data-testid="category-name"]')
    .fill(`探索测试分类 ${stamp}`);
  await page.locator('[data-testid="category-slug"]').fill(`explore-${stamp}`);
  await page.locator('[data-testid="category-save"]').click();
  await page
    .getByText(`探索测试分类 ${stamp}`)
    .first()
    .waitFor({timeout: 15000});
  const row = page.locator('li', {hasText: `探索测试分类 ${stamp}`}).first();
  await row.getByRole('button', {name: '删除'}).click();
  await page.waitForFunction(
    name => !document.body.innerText.includes(name),
    `探索测试分类 ${stamp}`,
    {timeout: 15000},
  );
});

await check('独立页面可创建并删除', async () => {
  await page.goto(`${BASE}/admin/pages/`, {waitUntil: 'domcontentloaded'});
  await page.locator('[data-testid="page-title"]').waitFor({timeout: 15000});
  await page
    .locator('[data-testid="page-title"]')
    .fill(`探索测试页面 ${stamp}`);
  await page.locator('[data-testid="page-slug"]').fill(`explore-page-${stamp}`);
  await page.locator('[data-testid="page-content"]').fill('# 探索\n\n内容。\n');
  await page.locator('[data-testid="page-save"]').click();
  await page
    .getByText(`探索测试页面 ${stamp}`)
    .first()
    .waitFor({timeout: 15000});
  const row = page.locator('li', {hasText: `探索测试页面 ${stamp}`}).first();
  await row.getByRole('button', {name: '删除'}).click();
  await page.waitForFunction(
    name => !document.body.innerText.includes(name),
    `探索测试页面 ${stamp}`,
    {timeout: 15000},
  );
});

await check('媒体库可上传并删除 1x1 PNG', async () => {
  const png = Buffer.from(
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
    'base64',
  );
  const file = '/tmp/tiny-probe.png';
  writeFileSync(file, png);
  await page.goto(`${BASE}/admin/media/`, {waitUntil: 'domcontentloaded'});
  await page.locator('[data-testid="media-file"]').setInputFiles(file);
  await page.locator('[data-testid="media-upload"]').click();
  await page
    .locator('[data-testid="media-delete"]')
    .first()
    .waitFor({timeout: 20000});
  const before = await page.locator('[data-testid="media-delete"]').count();
  await page.locator('[data-testid="media-delete"]').first().click();
  await page.waitForFunction(
    count =>
      document.querySelectorAll('[data-testid="media-delete"]').length < count,
    before,
    {timeout: 15000},
  );
});

await check('个人资料显示名可保存', async () => {
  await page.goto(`${BASE}/admin/profile/`, {waitUntil: 'domcontentloaded'});
  const input = page.locator('[data-testid="profile-display-name"]').first();
  await input.waitFor({timeout: 15000});
  const original = await input.inputValue();
  const next = `root-${stamp}`;
  await input.fill(next);
  await page.locator('[data-testid="profile-save"]').first().click();
  await page.waitForTimeout(1200);
  const me = await (await api('/users/me')).json();
  assert(me.data.display_name === next, `后端显示名为 ${me.data.display_name}`);
  // 还原
  await input.fill(original);
  await page.locator('[data-testid="profile-save"]').first().click();
  await page.waitForTimeout(800);
});

// ─────────────────────────────────────────── 7. 鉴权边界
console.log('\n[7] 鉴权边界');
// 先清 Cookie：已登录状态下访问 /admin/login 会被重定向，测不到登录表单
await context.clearCookies();

await check('错误口令登录被拒绝并提示', async () => {
  await page.goto(`${BASE}/admin/login/`, {waitUntil: 'domcontentloaded'});
  await page.getByText('使用站点账号登录管理后台。').waitFor({timeout: 15000});
  await page
    .locator(
      '[data-testid="login-username"], input[type="text"], input:not([type])',
    )
    .first()
    .fill('root');
  await page
    .locator('[data-testid="login-password"], input[type="password"]')
    .first()
    .fill('definitely-wrong-password');
  await page.getByRole('button', {name: '登录', exact: true}).click();
  await page.locator('[data-testid="login-error"]').waitFor({timeout: 15000});
  assert(
    page.url().includes('/admin/login'),
    `仍停留在登录页失败，当前 ${page.url()}`,
  );
});

await check('登出后访问受保护路由会回到登录页', async () => {
  await page.goto(`${BASE}/admin/login/`, {waitUntil: 'domcontentloaded'});
  await page
    .locator(
      '[data-testid="login-username"], input[type="text"], input:not([type])',
    )
    .first()
    .fill('root');
  await page
    .locator('[data-testid="login-password"], input[type="password"]')
    .first()
    .fill(PASSWORD);
  await page.getByRole('button', {name: '登录', exact: true}).click();
  await page.getByText('仪表盘').first().waitFor({timeout: 15000});
  await page.getByRole('button', {name: '退出登录'}).click();
  await page.getByText('使用站点账号登录管理后台。').waitFor({timeout: 15000});
  await page.goto(`${BASE}/admin/users/`, {waitUntil: 'domcontentloaded'});
  await page.getByText('使用站点账号登录管理后台。').waitFor({timeout: 15000});
});

// ─────────────────────────────────────────── 汇总
const failures = results.filter(r => !r.ok);
console.log('\n════════ 探索测试结果 ════════');
console.log(
  `检查项: ${results.length}  通过: ${results.length - failures.length}  失败: ${failures.length}`,
);
for (const f of failures) {
  console.log(`  FAIL ${f.name} :: ${f.detail}`);
}
// 401/422 是刻意触发的用例；xss-probe 的 404 是「删除后才返回的 /view 请求」竞态，与产品无关
const unexpected = consoleErrors.filter(
  e =>
    !/401 \(Unauthorized\)|422 \(Unprocessable/.test(e) && !/xss-probe/.test(e),
);
console.log(`控制台错误（去噪后）: ${unexpected.length}`);
unexpected.slice(0, 8).forEach(e => console.log('  ', e));
console.log(`pageerror: ${pageErrors.length}`);
pageErrors.slice(0, 5).forEach(e => console.log('  ', e));
console.log(`失败请求: ${failedRequests.length}`);
failedRequests.slice(0, 5).forEach(e => console.log('  ', e));
console.log(`截图: ${SHOTS}`);

await browser.close();
process.exit(failures.length === 0 ? 0 : 1);
