// 通过真实浏览器驱动**动态**前端界面的自测脚本。
// 公共页面 HTML 只含外壳，内容全部由浏览器在运行时向 /api/v1 请求后渲染。
import {chromium} from '@playwright/test';
import {mkdirSync} from 'node:fs';

const BASE = process.env.SELFTEST_BASE ?? 'http://127.0.0.1:8088';
const SHOTS = '/tmp/shots';
mkdirSync(SHOTS, {recursive: true});

const results = [];
const consoleErrors = [];
const failedRequests = [];
const apiRequests = [];
// 后台用例需要真实管理员口令；未提供时自动跳过（避免把凭据写进仓库）。
const ADMIN_PASSWORD = process.env.SELFTEST_ADMIN_PASSWORD;
const runId = Date.now().toString(36);
const newTitle = `浏览器自测新增文章-${runId}`;

async function check(name, fn) {
  try {
    await fn();
    results.push({name, ok: true});
    console.log(`  PASS  ${name}`);
  } catch (error) {
    results.push({
      name,
      ok: false,
      error: String(error.message).split('\n')[0],
    });
    console.log(
      `  FAIL  ${name}\n        ${String(error.message).split('\n')[0]}`,
    );
  }
}
function assert(condition, message) {
  if (!condition) {
    throw new Error(message);
  }
}
const body = page => page.locator('body');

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
page.on('request', req => {
  const url = new URL(req.url());
  if (url.pathname.startsWith('/api/v1')) {
    apiRequests.push(url.pathname);
  }
});

// ─────────────────────────────────────────────── 前端运行时约束
console.log('\n[0] 运行时约束');

await check('首屏 HTML 不含博客内容（内容必须运行时获取）', async () => {
  const shell = await (await fetch(`${BASE}/articles/self-test-1/`)).text();
  assert(
    !shell.includes('自测文章 1'),
    '服务端返回的 HTML 里直接含有文章标题，说明仍在构建期烘焙',
  );
  assert(shell.includes('id="app-root"'), '缺少客户端挂载容器');
});

await check('页面内容由浏览器向 /api/v1 请求后渲染', async () => {
  apiRequests.length = 0;
  await page.goto(`${BASE}/`, {waitUntil: 'domcontentloaded'});
  await page
    .locator('article.butterfly-post')
    .first()
    .waitFor({timeout: 15000});
  assert(
    apiRequests.some(p => p.startsWith('/api/v1/articles')),
    `未观察到 /api/v1/articles 请求：${apiRequests.join(',')}`,
  );
  assert(
    apiRequests.some(p => p.startsWith('/api/v1/settings')),
    '未观察到 /api/v1/settings 请求',
  );
});

// ─────────────────────────────────────────────── 公共站点（中文）
console.log('\n[1] 公共站点');

await check('首页渲染 3 篇文章卡片', async () => {
  const count = await page.locator('article.butterfly-post').count();
  assert(count >= 3, `卡片数=${count}`);
  const text = await body(page).innerText();
  assert(text.includes('自测文章 1'), '缺少《自测文章 1》');
});
await page.screenshot({path: `${SHOTS}/01-home.png`});

await check('点击卡片进入详情（客户端路由，无整页刷新）', async () => {
  await page.evaluate(() => {
    window.__spaMarker = 'kept';
  });
  await page.locator('article.butterfly-post a').first().click();
  await page
    .locator('.butterfly-reading__article .prose')
    .waitFor({timeout: 15000});
  assert(/\/articles\/self-test-\d+\/?$/.test(page.url()), `url=${page.url()}`);
  const marker = await page.evaluate(() => window.__spaMarker);
  assert(marker === 'kept', '页面发生了整页刷新（客户端路由未接管）');
});

await check('文章标题唯一（h1 只有 1 个）', async () => {
  const h1 = await page.locator('h1').count();
  assert(h1 === 1, `h1 数量=${h1}`);
});

await check('Markdown 客户端渲染：代码高亮 / 表格 / 目录锚点', async () => {
  assert(
    (await page.locator('.prose pre code span[class]').count()) >= 1,
    '代码未高亮',
  );
  assert((await page.locator('.prose table').count()) >= 1, '表格未渲染');
  assert(
    (await page.locator('a[href^="#user-content-"]').count()) >= 1,
    '缺少目录锚点',
  );
  const inline = await page.locator('.prose [style]').count();
  assert(inline === 0, `正文出现 ${inline} 个内联 style（违反 CSP）`);
});
await page.screenshot({path: `${SHOTS}/02-article.png`});

await check('浏览器返回键可回到列表（history 生效）', async () => {
  await page.goBack();
  await page
    .locator('article.butterfly-post')
    .first()
    .waitFor({timeout: 15000});
  assert(
    page.url().replace(/\/$/, '').endsWith('8088') || page.url() === `${BASE}/`,
    `url=${page.url()}`,
  );
});

await check('搜索由后端完成并渲染结果', async () => {
  await page.goto(`${BASE}/search/?q=自测`, {waitUntil: 'domcontentloaded'});
  await page
    .locator('article.butterfly-post')
    .first()
    .waitFor({timeout: 15000});
  const links = await page.locator('a[href*="/articles/self-test-"]').count();
  assert(links >= 1, `搜索结果=${links}`);
});
await page.screenshot({path: `${SHOTS}/03-search.png`});

await check('归档页按年月分组', async () => {
  await page.goto(`${BASE}/archive/`, {waitUntil: 'domcontentloaded'});
  await page.locator('h1').first().waitFor({timeout: 15000});
  const text = await body(page).innerText();
  assert(/年|月/.test(text), '归档未按月分组');
  for (const n of [1, 2, 3]) {
    assert(text.includes(`自测文章 ${n}`), `归档缺少自测文章 ${n}`);
  }
});

await check('分类总览与分类详情来自后端', async () => {
  await page.goto(`${BASE}/categories/`, {waitUntil: 'domcontentloaded'});
  await page.getByText('工程实践').first().waitFor({timeout: 15000});
  await page.goto(`${BASE}/categories/engineering/`, {
    waitUntil: 'domcontentloaded',
  });
  await page
    .locator('article.butterfly-post')
    .first()
    .waitFor({timeout: 15000});
  assert(
    (await page.locator('article.butterfly-post').count()) >= 3,
    '分类下文章数不符',
  );
});

await check('独立页面由后端渲染', async () => {
  await page.goto(`${BASE}/pages/about/`, {waitUntil: 'domcontentloaded'});
  await page.locator('.prose').waitFor({timeout: 15000});
  const text = await page.locator('.prose').innerText();
  assert(text.includes('关于本站'), '独立页面内容缺失');
});

await check('主题切换在刷新后保持', async () => {
  await page.goto(`${BASE}/`, {waitUntil: 'domcontentloaded'});
  await page.locator('[data-theme-option="dark"]').click();
  await page.waitForFunction(
    () => document.documentElement.dataset.theme === 'dark',
    undefined,
    {
      timeout: 5000,
    },
  );
  await page.reload({waitUntil: 'domcontentloaded'});
  const theme = await page.evaluate(
    () => document.documentElement.dataset.theme,
  );
  assert(theme === 'dark', `刷新后主题=${theme}`);
});

await check('未知路径渲染 404 视图', async () => {
  await page.goto(`${BASE}/this-does-not-exist-xyz/`, {
    waitUntil: 'domcontentloaded',
  });
  await page.getByText('404', {exact: false}).first().waitFor({timeout: 15000});
  const text = await body(page).innerText();
  assert(/404/.test(text), '404 视图未渲染');
});

// ─────────────────────────────────────────────── 英文路由
console.log('\n[2] 英文路由');

await check('/en/ 文档语言为 en', async () => {
  await page.goto(`${BASE}/en/`, {waitUntil: 'domcontentloaded'});
  await page.locator('h1').first().waitFor({timeout: 15000});
  const lang = await page.evaluate(() => document.documentElement.lang);
  assert(lang === 'en', `lang=${lang}`);
});

await check('/en/ 下中文文章声明 zh-CN 并给界面标 en', async () => {
  await page.goto(`${BASE}/en/articles/self-test-1/`, {
    waitUntil: 'domcontentloaded',
  });
  await page
    .locator('.butterfly-reading__article .prose')
    .waitFor({timeout: 15000});
  const lang = await page.evaluate(() => document.documentElement.lang);
  const navLang = await page.evaluate(
    () =>
      document.querySelector('.butterfly-nav')?.getAttribute('lang') ?? null,
  );
  assert(lang === 'zh-CN', `html lang=${lang}`);
  assert(navLang === 'en', `导航 lang=${navLang}`);
});

// ─────────────────────────────────────────────── 后台
if (!ADMIN_PASSWORD) {
  console.log('\n[3] 管理后台 —— 跳过（未设置 SELFTEST_ADMIN_PASSWORD）');
} else {
  console.log('\n[3] 管理后台');

  await check('后台登录成功后进入仪表盘', async () => {
    const res = await page.goto(`${BASE}/admin/login/`, {
      waitUntil: 'domcontentloaded',
    });
    assert(res?.status() === 200, `status=${res?.status()}`);
    await page
      .getByText('使用站点账号登录管理后台。')
      .waitFor({timeout: 15000});
    await page
      .locator('input[type="text"], input:not([type])')
      .first()
      .fill('root');
    await page.locator('input[type="password"]').fill(ADMIN_PASSWORD ?? '');
    await page.getByRole('button', {name: '登录', exact: true}).click();
    await page.getByText('仪表盘').first().waitFor({timeout: 15000});
  });
  await page.screenshot({path: `${SHOTS}/04-admin-dashboard.png`});

  await check('文章列表展示 3 篇文章且时间为可读格式', async () => {
    await page.getByRole('link', {name: '文章', exact: true}).click();
    await page
      .getByText('管理草稿、定时发布与已发布文章。')
      .waitFor({timeout: 15000});
    const text = await body(page).innerText();
    for (const n of [1, 2, 3]) {
      assert(text.includes(`自测文章 ${n}`), `缺少自测文章 ${n}`);
    }
    const raw = text.match(/\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}/);
    assert(!raw, `出现裸 ISO 时间：${raw?.[0]}`);
  });
  await page.screenshot({path: `${SHOTS}/05-admin-articles.png`});

  await check(
    '编辑器把后端校验错误提示给用户（纯中文标题无法推导 slug）',
    async () => {
      await page.getByRole('link', {name: '写新文章'}).click();
      await page
        .locator('[data-testid="editor-title"]')
        .fill('纯中文标题无法生成短名');
      await page
        .locator('[data-testid="editor-content"]')
        .fill('# 校验测试\n\n正文。\n');
      await page.getByRole('button', {name: '保存'}).click();
      await page
        .locator('[data-testid="editor-error"]')
        .waitFor({timeout: 15000});
      await page.locator('[data-testid="slug-error"]').waitFor({timeout: 5000});
      const fieldText = await page
        .locator('[data-testid="slug-error"]')
        .innerText();
      assert(fieldText.trim().length > 0, 'slug 字段没有显示字段级错误');
    },
  );

  await check('改用可推导 slug 的标题后成功创建文章', async () => {
    await page.locator('[data-testid="editor-title"]').fill(newTitle);
    await page.getByRole('button', {name: '保存'}).click();
    await page.getByText('文章已创建。').waitFor({timeout: 15000});
  });

  await check('新文章出现在列表', async () => {
    await page.getByRole('link', {name: '文章', exact: true}).click();
    await page.waitForFunction(
      title => document.body.innerText.includes(title),
      newTitle,
      {
        timeout: 15000,
      },
    );
  });

  await check('清理本次新建的测试文章', async () => {
    const cookies = await context.cookies();
    const csrf = decodeURIComponent(
      cookies.find(c => c.name.endsWith('csrf_token'))?.value ?? '',
    );
    const listed = await (
      await page.request.get(`${BASE}/api/v1/articles?page_size=100`)
    ).json();
    const target = listed.data.find(article => article.title === newTitle);
    assert(target, `列表里找不到刚创建的文章 ${newTitle}`);
    const response = await page.request.delete(
      `${BASE}/api/v1/articles/${target.slug}`,
      {
        headers: {'x-csrf-token': csrf},
      },
    );
    assert(response.ok(), `status=${response.status()}`);
  });

  await check('退出登录回到登录页', async () => {
    await page.getByRole('button', {name: '退出登录'}).click();
    await page
      .getByText('使用站点账号登录管理后台。')
      .waitFor({timeout: 15000});
  });
}

// ─────────────────────────────────────────────── 汇总
const failures = results.filter(r => !r.ok);
console.log('\n════════ 结果 ════════');
console.log(
  `用例: ${results.length}  通过: ${results.length - failures.length}  失败: ${failures.length}`,
);
for (const f of failures) {
  console.log(`  FAIL ${f.name} :: ${f.error}`);
}
console.log(`console errors: ${consoleErrors.length}`);
consoleErrors.slice(0, 6).forEach(e => console.log('  ', e));
console.log(`failed requests: ${failedRequests.length}`);
failedRequests.slice(0, 6).forEach(e => console.log('  ', e));
console.log(`page errors: ${pageErrors.length}`);
pageErrors.slice(0, 6).forEach(e => console.log('  ', e));
console.log(
  `api requests observed: ${new Set(apiRequests).size} distinct endpoints`,
);
console.log(`screenshots: ${SHOTS}`);

await browser.close();
process.exit(failures.length === 0 ? 0 : 1);
