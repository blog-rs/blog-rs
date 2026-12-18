import {createHash} from 'node:crypto';
import {expect, test} from '@playwright/test';

test('外链先确认，取消返回原页面，非法目标无法继续', async ({page}) => {
  await page.goto('/pages/links');
  await page.getByRole('link', {name: 'Rust 官方文档'}).click();
  await expect(page).toHaveURL(/\/out\/?\?url=/);
  await expect(page.getByRole('heading', {name: '确认外部链接'})).toBeVisible();
  await expect(page.getByRole('link', {name: '继续访问'})).toHaveAttribute(
    'href',
    'https://doc.rust-lang.org/',
  );
  await page.getByRole('link', {name: '返回本站'}).click();
  await expect(page).toHaveURL(/\/pages\/links\/?$/);
  await page.goto('/out?url=javascript%3Aexample');
  await expect(page.getByRole('link', {name: '继续访问'})).toBeHidden();
});

test('仅有当前文章修改权限的登录用户能进入编辑器', async ({page, browser}) => {
  const article = '/articles/async-rust-without-the-magic';
  await page.goto(article);
  await expect(page.getByRole('link', {name: '修改文章'})).toBeHidden();

  const baseURL = new URL(page.url()).origin;
  for (const username of ['reader', 'admin']) {
    const context = await browser.newContext({baseURL});
    try {
      const login = await context.request.post('/api/v1/auth/sessions', {
        data: {username, password: `${username}-password`},
      });
      expect(login.ok()).toBe(true);
      const page = await context.newPage();
      const details = page.waitForResponse(response =>
        /\/api\/v1\/articles\/[^/]+$/.test(response.url()),
      );
      await page.goto(article);
      expect((await (await details).json()).data.can_edit).toBe(
        username === 'admin',
      );
      const edit = page.getByRole('link', {name: '修改文章'});
      if (username === 'admin') {
        await expect(edit).toBeVisible();
        await edit.click();
        await expect(page).toHaveURL(
          /\/admin\/articles\/edit\?slug=async-rust-without-the-magic$/,
        );
        await expect(page.getByTestId('editor-title')).toHaveValue(
          '把 Rust 异步还原成状态机',
        );
      } else {
        await expect(edit).toBeHidden();
      }
    } finally {
      await context.close();
    }
  }
});

test.describe('禁用 JavaScript', () => {
  test.use({javaScriptEnabled: false});

  test('站外链接确认页有可用的继续按钮', async ({page}) => {
    const key = createHash('sha256')
      .update('https://doc.rust-lang.org/')
      .digest('hex')
      .slice(0, 32);
    await page.goto(`/out/${key}`);
    await expect(
      page.getByRole('heading', {name: '确认外部链接'}),
    ).toBeVisible();
    await expect(page.getByRole('link', {name: '继续访问'})).toHaveAttribute(
      'href',
      'https://doc.rust-lang.org/',
    );
  });
});

test.describe('动态文章', () => {
  test('英文界面保留中文原文的语言标签、标题锚点及规范链接', async ({page}) => {
    await page.goto('/en/articles/markdown-showcase');
    await expect(page.locator('html')).toHaveAttribute('lang', 'en');
    await expect(page.locator('h1')).toHaveCount(1);
    await expect(page.locator('h1')).toHaveAttribute('lang', 'zh-CN');
    await expect(page.locator('.prose')).toHaveAttribute('lang', 'zh-CN');
    await expect(page.locator('link[rel=canonical]')).toHaveAttribute(
      'href',
      /\/articles\/markdown-showcase$/,
    );
    await expect(page.locator('head link[hreflang]')).toHaveCount(0);
    await expect(
      page.locator('.prose [id^=user-content-]').first(),
    ).toBeVisible();
  });

  test('文章代码块仍可展开和收起', async ({page}) => {
    await page.goto('/articles/async-rust-without-the-magic');
    const block = page
      .locator('article .code-window')
      .filter({has: page.locator('.code-window__fold')})
      .first();
    const pre = block.locator('pre');
    const extra = pre.locator('.code-window__extra');
    await expect(pre).toHaveCount(1);
    await expect(pre.locator('[data-code-line="7"]')).toBeVisible();
    await expect(extra).toBeHidden();
    await block.getByText('展开代码', {exact: true}).click();
    await expect(extra).toBeVisible();
    await expect(extra.locator('[data-code-line="8"]')).toBeVisible();
    const footer = block.getByText('收起代码', {exact: true});
    const codeBounds = await pre.boundingBox();
    const footerBounds = await footer.boundingBox();
    expect(footerBounds!.y).toBeGreaterThanOrEqual(
      codeBounds!.y + codeBounds!.height,
    );
    await footer.click();
    await expect(extra).toBeHidden();
  });
});
