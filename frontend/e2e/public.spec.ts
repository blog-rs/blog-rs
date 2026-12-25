/**
 * 公共站点 E2E：匿名浏览、无脚本提示、无障碍扫描。
 *
 * 运行前提（playwright.config.ts）：
 *   1. `pnpm build` 已产出 dist/；
 *   2. mock 服务器在同源上同时提供静态页与 /api。
 */
import AxeBuilder from '@axe-core/playwright';
import {expect, test} from '@playwright/test';
import {JSDOM} from 'jsdom';

test('robots.txt 对 Anthropic 爬虫逐一声明全站禁抓', async ({request}) => {
  const robots = await request.get('/robots.txt');
  expect(robots.ok()).toBe(true);
  const groups = (await robots.text()).trim().split(/\n\n+/);
  for (const bot of [
    'ClaudeBot',
    'Claude-User',
    'Claude-SearchBot',
    'Claude-Web',
    'anthropic-ai',
  ]) {
    expect(groups).toContain(`User-agent: ${bot}\nDisallow: /`);
  }
});

test('爬虫从 robots.txt 发现公开内容的 sitemap', async ({request}) => {
  const robots = await request.get('/robots.txt');
  expect(robots.ok()).toBe(true);
  const indexUrl = new URL(
    (await robots.text()).match(/^Sitemap: (https?:\/\/\S+)$/m)?.[1] ?? '',
  );
  const {DOMParser} = new JSDOM().window;
  const readLocations = async (url: URL, root: string) => {
    expect(url.origin).toBe(indexUrl.origin);
    const response = await request.get(url.pathname);
    expect(response.ok()).toBe(true);
    expect(response.headers()['content-type']).toContain('xml');
    const document = new DOMParser().parseFromString(
      await response.text(),
      'application/xml',
    );
    expect(document.documentElement.localName).toBe(root);
    return Array.from(
      document.getElementsByTagNameNS(
        'http://www.sitemaps.org/schemas/sitemap/0.9',
        'loc',
      ),
      loc => loc.textContent ?? '',
    );
  };
  const files = await readLocations(indexUrl, 'sitemapindex');
  expect(files.length).toBeGreaterThan(0);
  const urls = (
    await Promise.all(files.map(file => readLocations(new URL(file), 'urlset')))
  ).flat();
  expect(urls).toEqual(
    expect.arrayContaining([
      new URL('/', indexUrl).href,
      new URL('/en/articles', indexUrl).href,
      new URL('/articles/markdown-showcase', indexUrl).href,
      new URL('/pages/about', indexUrl).href,
      new URL('/categories/rust', indexUrl).href,
    ]),
  );
  expect(new Set(urls).size).toBe(urls.length);
  for (const url of urls.map(entry => new URL(entry))) {
    expect(url.origin).toBe(indexUrl.origin);
    expect(url.pathname).not.toMatch(
      /^\/(?:en\/)?(?:admin|app|api|out|search)(?:\/|$)/,
    );
    expect(url.pathname).not.toMatch(
      /draft-about-pin-projections|scheduled-post-demo|\/en\/articles\/markdown-showcase/,
    );
  }
});

test.describe('公共站点（启用 JS）', () => {
  test('首页展示站点标题与最新文章，并且导航可达', async ({page}) => {
    await page.goto('/');
    await expect(page).toHaveTitle(/鹅卵石笔记/);
    // 至少一篇文章链接
    const articleLinks = page.locator('a[href^="/articles/"]');
    await expect(articleLinks.first()).toBeVisible();
  });

  test('文章详情渲染正文与目录，正文里的危险内容已被清洗', async ({page}) => {
    await page.goto('/articles/sanitising-untrusted-markdown');

    // 标题
    await expect(page.getByRole('heading', {level: 1})).toContainText(
      '不可信 Markdown',
    );

    // 正文渲染成功（有 h2）
    await expect(page.locator('.prose h2').first()).toBeVisible();

    // 目录是锚点，点进去应落到对应标题
    const toc = page.locator('aside:visible');
    await expect(toc.getByRole('heading', {name: '目录'})).toBeVisible();
    await toc.getByRole('link', {name: '必须被清掉的东西'}).click();
    await expect(
      page.locator('.prose').getByRole('heading', {name: '必须被清掉的东西'}),
    ).toBeInViewport();
    await expect(page).toHaveURL(/#/);

    const body = page.locator('.prose');
    await expect(
      body.locator('script, iframe, [onerror], [href^="javascript:"]'),
    ).toHaveCount(0);

    // 代码块保留
    await expect(page.locator('.prose pre').first()).toBeVisible();
  });

  test('独立页面渲染目录，并能跳到对应标题', async ({page}) => {
    await page.goto('/pages/about');
    await expect(page.getByRole('heading', {level: 1})).toContainText('关于我');

    const toc = page.locator('aside:visible');
    await expect(toc.getByRole('heading', {name: '目录'})).toBeVisible();
    await toc.getByRole('link', {name: '在做什么'}).click();
    await expect(
      page.locator('.prose').getByRole('heading', {name: '在做什么'}),
    ).toBeInViewport();
    await expect(page).toHaveURL(/#/);

    await page.goto('/en/pages/about');
    await expect(
      page.locator('aside:visible').getByRole('heading', {name: 'Contents'}),
    ).toBeVisible();
  });

  test('分类与归档页可访问', async ({page}) => {
    await page.goto('/categories');
    await expect(page.getByRole('heading', {level: 1})).toContainText('分类');
    await page.getByRole('link', {name: 'Rust', exact: true}).first().click();
    await expect(page.getByRole('heading', {level: 1})).toContainText('Rust');

    await page.goto('/archive');
    await expect(page.getByRole('heading', {level: 1})).toContainText('归档');
  });

  test('英文版可访问且 lang 正确', async ({page}) => {
    await page.goto('/en/articles');
    await expect(page.locator('html')).toHaveAttribute('lang', 'en');
    await expect(page.getByRole('heading', {level: 1})).toContainText(
      'Articles',
    );
  });

  test('搜索结果页能通过后端模糊匹配返回结果', async ({page}) => {
    await page.goto('/search');
    await page.getByLabel('搜索').fill('Rust');
    await page.getByRole('button', {name: '搜索'}).click();
    await expect(page.locator('main article').first()).toBeVisible();
  });

  test('不存在的文章返回 404 页面', async ({page}) => {
    const response = await page.goto('/articles/definitely-missing-slug');
    // 静态托管下 404 由服务器返回 404.html（状态码取决于服务器实现）
    expect([404, 200]).toContain(response?.status() ?? 0);
    await expect(page.getByText('404')).toBeVisible();
  });

  test('后台链接存在但被标记 noindex', async ({page}) => {
    const response = await page.goto('/admin');
    expect(response?.status()).toBe(200);
    await expect(page.locator('meta[name="robots"]')).toHaveAttribute(
      'content',
      /noindex/,
    );
  });
});

test.describe('公共站点（禁用 JavaScript）', () => {
  test.use({javaScriptEnabled: false});

  test('站点导航和动态内容的提示在无 JS 时可以阅读', async ({page}) => {
    await page.goto('/');
    await expect(page.getByRole('navigation').first()).toBeVisible();
    await expect(
      page.getByText('启用 JavaScript 后即可阅读博客内容。'),
    ).toBeVisible();
  });

  test('语言切换是纯链接，无 JS 也能切到英文', async ({page}) => {
    await page.goto('/');
    await page.getByRole('link', {name: 'English'}).click();
    await expect(page.locator('html')).toHaveAttribute('lang', 'en');
  });
});

test.describe('无障碍（axe）', () => {
  const pages = [
    '/',
    '/articles',
    '/articles/static-first-blogging',
    '/categories',
    '/archive',
    '/search',
  ];

  for (const path of pages) {
    test(`axe 扫描 ${path} 无严重级违规`, async ({page}) => {
      await page.goto(path);
      const results = await new AxeBuilder({page})
        // 只统计严重级（critical/serious），与设计文档 §9.2 一致
        .withTags(['wcag2a', 'wcag2aa'])
        .analyze();

      const serious = results.violations.filter(
        violation =>
          violation.impact === 'critical' || violation.impact === 'serious',
      );

      expect(
        serious.map(
          violation =>
            `${violation.id}: ${violation.help} (${violation.nodes.length})`,
        ),
      ).toEqual([]);
    });
  }

  test('axe 扫描后台登录页', async ({page}) => {
    await page.goto('/admin/login');
    const results = await new AxeBuilder({page})
      .withTags(['wcag2a', 'wcag2aa'])
      .analyze();
    const serious = results.violations.filter(
      violation =>
        violation.impact === 'critical' || violation.impact === 'serious',
    );
    expect(serious.map(violation => violation.id)).toEqual([]);
  });
});
