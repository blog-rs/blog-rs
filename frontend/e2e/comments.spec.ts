import {type Page, expect, test} from '@playwright/test';

const article = '/articles/async-rust-without-the-magic';

async function signInFromComments(
  page: Page,
  username: string,
  path = article,
) {
  await page.goto(`${path}#comments`);
  await page.getByRole('link', {name: '去登录'}).click();
  await page.getByTestId('login-username').fill(username);
  await page.getByTestId('login-password').fill(`${username}-password`);
  await page.getByTestId('login-submit').click();
  await expect(page).toHaveURL(new RegExp(`${path}#comments$`));
}

test('评论待审时仅作者能看到，审核通过后访客无需重建即可看到', async ({
  page,
  browser,
}) => {
  const message = `评论试用 ${Date.now()} <strong>保持为文本</strong>`;
  await signInFromComments(page, 'alice');
  await page.getByLabel('评论内容').fill(message);
  const post = page.waitForResponse(
    response =>
      response.request().method() === 'POST' &&
      response.url().endsWith('/comments'),
  );
  await page.getByRole('button', {name: '提交评论'}).click();
  const response = await post;
  expect(response.status()).toBe(201);
  const {data: comment} = await response.json();
  await expect(page.getByText('评论已提交，等待审核后显示。')).toBeVisible();
  await expect(page.getByText(message, {exact: true})).toBeVisible();
  await page.reload();
  await expect(page.getByText(message, {exact: true})).toBeVisible();

  const anonymous = await browser.newContext();
  try {
    const visitor = await anonymous.newPage();
    const guestComments = visitor.waitForResponse(
      response =>
        response.request().method() === 'GET' &&
        new URL(response.url()).pathname.endsWith('/comments'),
    );
    await visitor.goto(page.url());
    const {data} = await (await guestComments).json();
    expect(data).not.toEqual(
      expect.arrayContaining([expect.objectContaining({id: comment.id})]),
    );
    await expect(visitor.getByRole('link', {name: '去登录'})).toBeVisible();
    await expect(visitor.getByText(message, {exact: true})).toHaveCount(0);

    const reviewer = await browser.newContext({
      baseURL: new URL(page.url()).origin,
    });
    const login = await reviewer.request.post('/api/v1/auth/sessions', {
      data: {username: 'admin', password: 'admin-password'},
    });
    expect(login.ok()).toBe(true);
    // Cookie 名在 `Secure` 时带 `__Host-` 前缀（API.md §1.4）。
    const csrf = (await reviewer.cookies()).find(cookie =>
      cookie.name.endsWith('csrf_token'),
    );
    expect(csrf).toBeDefined();
    const approval = await reviewer.request.patch(
      `/api/v1/comments/${comment.id}`,
      {
        headers: {'X-CSRF-Token': csrf!.value},
        data: {status: 'visible'},
      },
    );
    await reviewer.close();
    expect(approval.ok()).toBe(true);
    await visitor.reload();
    await expect(visitor.getByText(message, {exact: true})).toBeVisible();
  } finally {
    await anonymous.close();
  }
});

test('可以回复顶层评论，只有两层', async ({page}) => {
  await signInFromComments(page, 'admin');
  const parent = page
    .getByRole('listitem')
    .filter({hasText: 'waker 那段解释得很清楚'});
  await parent.getByRole('button', {name: '回复 Alice', exact: true}).click();
  await expect(
    page.getByText('回复 Alice', {exact: true}).last(),
  ).toBeVisible();
  const message = `回复试用 ${Date.now()}`;
  await page.getByLabel('评论内容').fill(message);
  await page.getByRole('button', {name: '提交评论'}).click();
  const reply = parent.getByRole('listitem').filter({hasText: message});
  await expect(reply).toBeVisible();
  await expect(reply.getByRole('button')).toHaveCount(0);
});

test('只读账号提交失败时保留输入', async ({page}) => {
  await signInFromComments(page, 'reader');
  const field = page.getByLabel('评论内容');
  await field.fill('未提交的评论');
  await page.getByRole('button', {name: '提交评论'}).click();
  await expect(page.getByText('当前账号没有发表评论的权限。')).toBeVisible();
  await expect(field).toHaveValue('未提交的评论');
});

test('可评论账号遇到文章下线时保留输入且不误报权限问题', async ({page}) => {
  await signInFromComments(page, 'alice');
  const field = page.getByLabel('评论内容');
  await field.fill('文章刚刚下线');
  await page.route('**/articles/*/comments', route =>
    route.request().method() === 'POST'
      ? route.fulfill({status: 404, json: {title: 'Not Found', status: 404}})
      : route.continue(),
  );
  await page.getByRole('button', {name: '提交评论'}).click();
  await expect(page.getByText('评论提交失败，请稍后重试。')).toBeVisible();
  await expect(field).toHaveValue('文章刚刚下线');
});

test('评论代码有主题高亮和行号，折叠后继续从第八行编号', async ({
  page,
  browser,
}) => {
  const requiredArticle = '/articles/sanitising-untrusted-markdown';
  const marker = `公开评论 ${Date.now()}`;
  await signInFromComments(page, 'admin', requiredArticle);
  const lines = Array.from(
    {length: 8},
    (_, i) => `const line${i + 1} = ${i + 1};`,
  );
  const comment = [
    `**${marker}** and \`inline code\` [plain link](https://example.com)`,
    '',
    '```js',
    ...lines,
    '```',
  ].join('\n');
  await page.getByLabel('评论内容').fill(comment);
  const posted = page.waitForResponse(
    response =>
      response.request().method() === 'POST' &&
      response.url().endsWith('/comments'),
  );
  await page.getByRole('button', {name: '提交评论'}).click();
  const response = await posted;
  expect(response.status()).toBe(201);
  expect((await response.json()).data.status).toBe('visible');
  await expect(page.getByText('评论已提交。', {exact: true})).toBeVisible();

  const visitor = await browser.newPage();
  try {
    await visitor.goto(page.url());
    const body = visitor
      .locator('[data-comment-body]')
      .filter({hasText: marker});
    await expect(body.locator('strong, a')).toHaveCount(0);
    await expect(body.locator('p code')).toHaveText('inline code');
    const first = body.locator('[data-code-line="1"]');
    const keyword = first.locator('.comment-syntax-token').first();
    await expect(keyword).toHaveText('const');
    await visitor.locator('[data-theme-option="light"]').click();
    await expect(keyword).toHaveCSS('color', 'rgb(215, 58, 73)');
    await visitor.locator('[data-theme-option="dark"]').click();
    await expect(keyword).toHaveCSS('color', 'rgb(249, 117, 131)');
    expect(
      await first.evaluate(line => getComputedStyle(line, '::before').content),
    ).toBe('"1"');
    const eighth = body.locator('[data-code-line="8"]');
    await expect(eighth).toBeHidden();
    await body.getByText('展开代码', {exact: true}).click();
    await expect(eighth).toHaveText('const line8 = 8;');
    expect(
      await eighth.evaluate(line => getComputedStyle(line, '::before').content),
    ).toBe('"8"');
    expect((await body.locator('pre').textContent())?.trimEnd()).toBe(
      lines.join('\n'),
    );
  } finally {
    await visitor.close();
  }
});
