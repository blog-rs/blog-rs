import {expect, test} from '@playwright/test';

test('慢文章不能覆盖后点击的标题、正文、canonical 或增加浏览量', async ({
  page,
}) => {
  const first = '/api/v1/articles/first';
  const views: string[] = [];
  const release = Promise.withResolvers<void>();
  const started = Promise.withResolvers<void>();
  const finished = Promise.withResolvers<void>();
  await page.route('**/api/v1/articles?*', route =>
    route.fulfill({
      json: {
        data: ['first', 'second'].map(slug => ({slug, title: slug, id: slug})),
        meta: {has_more: false},
      },
    }),
  );
  await page.route('**/api/v1/articles/*', async route => {
    const path = new URL(route.request().url()).pathname;
    const slug = path.split('/').at(-1);
    if (path === first) {
      started.resolve();
      await release.promise;
    }
    await route.fulfill({
      json: {
        data: {
          slug,
          id: slug,
          title: slug,
          content_md: 'Body ' + slug,
          locale: 'zh-CN',
          reading_minutes: 1,
          view_count: 0,
          allow_comment: false,
        },
        meta: {},
      },
    });
    if (path === first) {
      finished.resolve();
    }
  });
  page.on('request', request => {
    if (request.url().endsWith('/views')) {
      views.push(new URL(request.url()).pathname);
    }
  });
  await page.goto('/articles');
  const links = page.locator('.butterfly-post__title a');
  await links.first().click();
  await started.promise;
  await links.last().click();
  const body = page.locator('[data-article-body]');
  await expect(body).toHaveText('Body second');
  release.resolve();
  await finished.promise;
  await page.waitForLoadState('networkidle');
  await expect(page).toHaveURL(/\/articles\/second$/);
  await expect(page).toHaveTitle(/second/);
  await expect(page.locator('link[rel=canonical]')).toHaveAttribute(
    'href',
    /\/articles\/second$/,
  );
  await expect(body).toHaveText('Body second');
  await expect(page.locator('#app-root')).toHaveAttribute('aria-busy', 'false');
  expect(views).toEqual(['/api/v1/articles/second/views']);
});

for (const path of ['/categories/rust', '/search?q=Match', '/archive']) {
  test('连续翻页且没有重复项 ' + path, async ({page}) => {
    const archive = path === '/archive';
    const seen: string[] = [];
    let categories = 0;
    await page.route('**/api/v1/categories?*', route => {
      categories++;
      return route.fulfill({
        json: {
          data: [{slug: 'rust', name: 'Rust', id: 'cat', parent_id: null}],
          meta: {},
        },
      });
    });
    await page.route('**/api/v1/articles?*', route => {
      const params = new URL(route.request().url()).searchParams;
      seen.push(params.get('cursor') ?? '');
      if (path.includes('rust')) {
        expect(params.get('category_id')).toBe('cat');
      }
      if (path.includes('search')) {
        expect(params.get('q')).toBe('Match');
      }
      const ids = params.get('cursor') ? ['2', '3'] : ['1', '2'];
      return route.fulfill({
        json: {
          data: ids.map(id => ({
            id,
            title: 'Match ' + id,
            slug: 'story-' + id,
            published_at: '2026-10-05T12:34:00Z',
          })),
          meta: {
            page_size: 2,
            has_more: ids[0] === '1',
            next_cursor: ids[0] === '1' ? 'more+&' : null,
          },
        },
      });
    });
    await page.goto(path);
    const links = page.locator(
      archive ? '.butterfly-timeline li a' : '.butterfly-post__title a',
    );
    const more = page.locator('[data-load-more]');
    await expect(links).toHaveCount(2);
    await expect(more).toBeVisible({timeout: 2200});
    await more.click();
    await expect(links).toHaveText(['Match 1', 'Match 2', 'Match 3']);
    await expect(more).toBeHidden();
    if (archive) {
      await expect(page.locator('.butterfly-timeline h2')).toHaveCount(1);
    }
    if (path.includes('rust')) {
      expect(categories).toBe(1);
    }
    expect(seen).toEqual(['', 'more+&']);
  });
}
