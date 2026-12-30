/**
 * 管理后台 E2E：登录、两步验证、发文与定时发布、评论审批、权限受限行为。
 *
 * 说明：这里打的是 `scripts/mock-api-server.mjs` —— 它严格按 `API.md` 的契约实现
 * （信封、problem+json、Cookie/CSRF、游标分页、一次性 refresh 轮换）。
 * 真实后端和网关的回归另见后端 permission_writes 的 browser::real_site 用例。
 *
 * 测试账号（由 mock 提供）：admin / admin-password（无 2FA）、
 * twofa / twofa-password（2FA，验证码 123456）、reader / reader-password（权限受限）。
 */
import {type Page, expect, test} from '@playwright/test';

/** 登录（无 2FA）。 */
async function login(page: Page): Promise<void> {
  await page.goto('/admin/login');
  await page.getByTestId('login-username').fill('admin');
  await page.getByTestId('login-password').fill('admin-password');
  await page.getByTestId('login-submit').click();
  await expect(
    page.getByRole('navigation', {name: /后台导航|Admin navigation/}),
  ).toBeVisible();
}

test.describe('登录', () => {
  test('账号密码登录成功后进入仪表盘', async ({page}) => {
    await login(page);
    await expect(page.getByRole('heading', {level: 1})).toContainText(
      /仪表盘|Dashboard/,
    );
  });

  test('空站点的最近文章说明当前没有文章', async ({page}) => {
    await page.route('**/api/v1/articles?*', route =>
      route.fulfill({json: {data: [], meta: {has_more: false}}}),
    );
    await login(page);
    await expect(
      page.locator('[aria-labelledby="dash-articles"]'),
    ).toContainText(/还没有文章|No articles yet/);
  });

  test('仪表盘不再展示或轮询生命周期告警', async ({page}) => {
    const requested: string[] = [];
    page.on('request', request =>
      requested.push(new URL(request.url()).pathname),
    );
    await login(page);
    await expect(page.locator('#dash-articles')).toBeVisible();
    await expect(page.locator('a[href*="/admin/alerts"]')).toHaveCount(0);
    await expect(page.locator('#dash-alerts')).toHaveCount(0);
    expect(requested).not.toContain('/api/v1/alerts');
    expect((await page.request.get('/admin/alerts/')).status()).toBe(404);
  });

  test('密码错误时给出可读提示，且不显示后端英文 detail', async ({page}) => {
    await page.goto('/admin/login');
    await page.getByTestId('login-username').fill('admin');
    await page.getByTestId('login-password').fill('wrong-password');
    await page.getByTestId('login-submit').click();

    const error = page.getByTestId('login-error');
    await expect(error).toBeVisible();
    // 后端 detail 是英文 "Invalid username or password"，界面必须显示本地化文案
    await expect(error).not.toContainText('Invalid username or password');
  });

  test('需要 2FA 的账号走第二阶段验证', async ({page}) => {
    await page.goto('/admin/login');
    await page.getByTestId('login-username').fill('twofa');
    await page.getByTestId('login-password').fill('twofa-password');
    await page.getByTestId('login-submit').click();

    await expect(page.getByTestId('login-code')).toBeVisible();
    await expect(
      page.getByRole('switch', {name: /信任|Trust this device/}),
    ).toHaveCount(0);
    const challenge = page.waitForRequest('**/api/v1/auth/2fa/challenges');
    await page.getByTestId('login-code').fill('123456');
    await page.getByTestId('login-verify').click();
    expect((await challenge).postDataJSON()).not.toHaveProperty('trust_device');

    await expect(page.getByRole('heading', {level: 1})).toContainText(
      /仪表盘|Dashboard/,
    );
  });

  test('2FA 验证码错误时停留在验证阶段', async ({page}) => {
    await page.goto('/admin/login');
    await page.getByTestId('login-username').fill('twofa');
    await page.getByTestId('login-password').fill('twofa-password');
    await page.getByTestId('login-submit').click();

    await page.getByTestId('login-code').fill('000000');
    await page.getByTestId('login-verify').click();

    await expect(page.getByTestId('login-error')).toBeVisible();
    await expect(page.getByTestId('login-code')).toBeVisible();
  });
});

test.describe('文章', () => {
  test('创建草稿 → 出现在列表 → 发布', async ({page}) => {
    await login(page);

    await page.goto('/admin/articles/new');
    const title = `E2E 新建文章 ${Date.now()}`;
    await page.getByTestId('editor-title').fill(title);
    await page.getByTestId('editor-slug').fill(`e2e-${Date.now()}`);
    await page.getByTestId('editor-content').fill('# 小标题\n\n正文内容。');
    await page.getByTestId('editor-save').click();

    // 保存成功后进入编辑模式（URL 带 slug）
    await expect(page).toHaveURL(/\/admin\/articles\/edit\?slug=/);

    // 回到列表应能看到它
    await page.goto('/admin/articles');
    await expect(page.getByRole('link', {name: title})).toBeVisible();
  });

  test('编辑器预览渲染正文且不执行脚本', async ({page}) => {
    await login(page);
    await page.goto('/admin/articles/new');

    await page.getByTestId('editor-title').fill('预览测试');
    await page.getByTestId('editor-slug').fill(`preview-${Date.now()}`);
    await page
      .getByTestId('editor-content')
      .fill('# 标题\n\n<script>window.__xss = 1</script>\n\n正文');
    await page.getByRole('tab', {name: /预览|Preview/}).click();

    await expect(page.locator('.prose h1')).toContainText('标题');
    // 脚本被转义成文本，绝不执行
    const executed = await page.evaluate(
      () => (window as unknown as {__xss?: number}).__xss,
    );
    expect(executed).toBeUndefined();
  });

  test('定时发布需要带偏移量的时间，提交后状态变为 scheduled', async ({
    page,
  }) => {
    await login(page);

    // 先建一篇文章
    await page.goto('/admin/articles/new');
    const slug = `scheduled-${Date.now()}`;
    await page.getByTestId('editor-title').fill('定时发布测试');
    await page.getByTestId('editor-slug').fill(slug);
    await page.getByTestId('editor-content').fill('内容');
    await page.getByTestId('editor-save').click();
    await expect(page).toHaveURL(/\/admin\/articles\/edit\?slug=/);

    // 设置未来的发布时间并提交定时
    await page.getByTestId('editor-publish-at').fill('2027-01-01T08:00');
    await page.getByTestId('editor-schedule').click();

    await expect(page.getByText(/scheduled/).first()).toBeVisible();
  });

  test('列表可按状态过滤', async ({page}) => {
    await login(page);
    await page.goto('/admin/articles');
    await page.getByTestId('articles-filter-status').selectOption('published');
    await page.getByRole('button', {name: /应用|Apply/}).click();
    // 过滤后列表里不应出现 draft 徽标
    await expect(page.locator('.badge', {hasText: /草稿|Draft/})).toHaveCount(
      0,
    );
  });
});

test.describe('评论审批', () => {
  test('待审列表可以批准一条评论', async ({page}) => {
    await login(page);
    await page.goto('/admin/comments');

    const firstComment = page.locator('[data-testid^="comment-"]').first();
    await expect(firstComment).toBeVisible();

    // 二次确认对话框
    page.once('dialog', dialog => dialog.accept());
    await firstComment.getByRole('button', {name: /通过|Approve/}).click();

    await expect(
      page.locator('.admin-notice[data-kind="success"]'),
    ).toBeVisible();
  });
});

test.describe('权限感知', () => {
  test('权限受限的账号看不到用户管理菜单', async ({page}) => {
    await page.goto('/admin/login');
    await page.getByTestId('login-username').fill('reader');
    await page.getByTestId('login-password').fill('reader-password');
    await page.getByTestId('login-submit').click();

    await expect(
      page.getByRole('navigation', {name: /后台导航|Admin navigation/}),
    ).toBeVisible();
    await expect(page.getByRole('link', {name: /用户|Users/})).toHaveCount(0);
  });

  test('直接访问受限页面时后端 404 被转成可读提示', async ({page}) => {
    await page.goto('/admin/login');
    await page.getByTestId('login-username').fill('reader');
    await page.getByTestId('login-password').fill('reader-password');
    await page.getByTestId('login-submit').click();

    await page.goto('/admin/users');
    // 界面必须给出可读文案，而不是空白或后端英文 detail
    await expect(page.locator('body')).toContainText(
      /不存在.*权限|没有.*权限|not exist|not allowed/i,
    );
  });
});

test.describe('退出登录', () => {
  test('退出后回到登录页且无法再访问后台数据', async ({page}) => {
    await login(page);
    await page.getByRole('button', {name: /退出登录|Sign out/}).click();
    await expect(page.getByTestId('login-submit')).toBeVisible();

    // 会话已失效：再次访问后台接口应当未认证
    const response = await page.request.get('/api/v1/users/me');
    expect(response.status()).toBe(401);
  });
});

test('后台页签标题跟随导航和历史记录更新', async ({page}) => {
  await login(page);
  await expect(page).toHaveTitle(/仪表盘|Dashboard/);
  const nav = page.getByRole('navigation', {name: /后台导航|Admin navigation/});
  await nav.getByRole('link', {name: /^(文章|Articles)$/}).click();
  await expect(page).toHaveTitle(/文章|Articles/);
  await page.goBack();
  await expect(page).toHaveTitle(/仪表盘|Dashboard/);
});

test('绑定两步验证用带 CSRF 的 POST 生成密钥', async ({page}) => {
  await login(page);
  await page.goto('/admin/profile');
  const pending = page.waitForRequest('**/api/v1/auth/2fa/totp');
  await page.getByTestId('profile-2fa-enable').click();
  const request = await pending;
  expect(request.method()).toBe('POST');
  expect(request.headers()['x-csrf-token']).toBeTruthy();
  await expect(page.locator('#twofa-secret')).not.toHaveValue('');
});

test('改名成功后继续保存和从旧链接进入都用当前短链接', async ({page}) => {
  await login(page);
  await page.goto('/admin/articles/new');
  const slug = 'rename-' + Date.now();
  const current = slug + '-new';
  const title = page.getByTestId('editor-title');
  const field = page.getByTestId('editor-slug');
  const save = page.getByTestId('editor-save');
  await title.fill('Rename regression');
  await field.fill(slug);
  await page.getByTestId('editor-content').fill('正文');
  await save.click();
  await expect(page).toHaveURL(new RegExp('slug=' + slug + '$'));
  await expect(save).toBeEnabled();
  await field.fill(current);
  await save.click();
  await expect(page).toHaveURL(new RegExp('slug=' + current + '$'));
  await title.fill('Saved after rename');
  const response = page.waitForResponse(r => r.request().method() === 'PATCH');
  await save.click();
  const result = await response;
  expect(result.url()).toMatch(new RegExp('/articles/' + current + '$'));
  expect(result.status()).toBe(200);
  await page.goto('/admin/articles/edit?slug=' + slug);
  await expect(title).toHaveValue('Saved after rename');
  await expect(page).toHaveURL(new RegExp('slug=' + current + '$'));
});
