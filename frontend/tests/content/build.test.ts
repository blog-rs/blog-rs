import {afterEach, beforeEach, expect, test, vi} from 'vitest';
import {createApiContentSource} from '@/lib/content/api-source';

const origin = 'https://build.example.test';
const token = 'a'.repeat(64);
const ok = (data: unknown = []) =>
  Response.json({
    data,
    meta: {has_more: false, next_cursor: null, page_size: 100},
  });
const limited = (delay: string) =>
  new Response('', {status: 429, headers: {'Retry-After': delay}});

beforeEach(() => {
  vi.stubEnv('BLOG_ENV', 'prod');
  vi.stubEnv('BLOG_DATA_SOURCE', 'api');
  vi.stubEnv('BLOG_API_ORIGIN', origin);
  vi.stubEnv('BLOG_SITE_URL', 'https://blog.example.test');
  vi.stubEnv('BLOG_CI_TOKEN', token);
  vi.stubEnv('BLOG_ALLOW_EMPTY_SITE', 'false');
  vi.resetModules();
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
});

test('only server-side public reads use the CI credential and redirects cannot forward it', async () => {
  const request = vi.fn<typeof fetch>().mockResolvedValueOnce(ok());
  vi.stubGlobal('fetch', request);
  await createApiContentSource().listPages();
  const init = request.mock.calls[0]?.[1];
  expect(new Headers(init?.headers).get('x-blog-ci-token')).toBe(token);
  expect(init?.redirect).toBe('error');
  vi.stubEnv('BLOG_API_ORIGIN', 'http://not-local.test');
  await expect(async () =>
    createApiContentSource().listPages(),
  ).rejects.toThrow(/HTTPS/);
  vi.stubEnv('BLOG_API_ORIGIN', '');
  await expect(async () =>
    createApiContentSource().listPages(),
  ).rejects.toThrow(/BLOG_API_ORIGIN/);
  expect(request).toHaveBeenCalledTimes(1);
});

test('build follows a 429 delay, shares paginated reads and stops on excessive waits', async () => {
  vi.useFakeTimers();
  const request = vi
    .fn<typeof fetch>()
    .mockResolvedValueOnce(limited('60'))
    .mockResolvedValueOnce(ok())
    .mockResolvedValueOnce(limited('600'));
  vi.stubGlobal('fetch', request);
  const source = createApiContentSource();
  const reads = Promise.all([
    source.listAllArticles({status: 'published'}),
    source.listAllArticles({status: 'published', sort: 'published_at:desc'}),
  ]);
  const outcome = expect(reads).resolves.toEqual([[], []]);
  await vi.advanceTimersByTimeAsync(59_999);
  expect(request).toHaveBeenCalledTimes(1);
  await vi.advanceTimersByTimeAsync(1001);
  await outcome;
  await expect(source.listPages()).rejects.toThrow(/429/);
  expect(request).toHaveBeenCalledTimes(3);
});

test('persistent throttling is bounded and missing credentials keep anonymous access', async () => {
  vi.stubEnv('BLOG_CI_TOKEN', '');
  vi.useFakeTimers();
  const request = vi
    .fn<typeof fetch>()
    .mockImplementation(async () => limited('1'));
  vi.stubGlobal('fetch', request);
  const rejected = expect(createApiContentSource().listPages()).rejects.toThrow(
    /429/,
  );
  await vi.advanceTimersByTimeAsync(5000);
  await rejected;
  expect(request).toHaveBeenCalledTimes(3);
  expect(
    new Headers(request.mock.calls[0]?.[1]?.headers).has('x-blog-ci-token'),
  ).toBe(false);
});

test('direct production builds reject an empty API unless explicitly allowed', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => ok()),
  );
  const {getContentSource, resetContentSource} = await import('@/lib/content');
  await expect(getContentSource()).rejects.toThrow(/BLOG_ALLOW_EMPTY_SITE/);
  resetContentSource();
  vi.stubEnv('BLOG_ALLOW_EMPTY_SITE', 'true');
  await expect(getContentSource()).resolves.toMatchObject({kind: 'api'});
});

test('a production site cannot mix the configured URL with a different API canonical origin', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => ok({'site.base_url': 'https://wrong.test'})),
  );
  await expect(createApiContentSource().getSiteInfo()).rejects.toThrow(
    /site.base_url/,
  );
});

test('outbound links use article bodies and list page bodies, never comments', async () => {
  const paths: string[] = [];
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string) => {
      const path = new URL(url).pathname.replace('/api/v1', '');
      paths.push(path);
      switch (path) {
        case '/settings':
          return ok({'site.base_url': 'https://blog.example.test'});
        case '/articles':
          return ok([{id: '42', slug: 'one'}]);
        case '/articles/one':
          return ok({
            id: '42',
            slug: 'one',
            content_md: '[first](https://other.test/start)',
          });
        case '/pages':
          return ok([
            {
              slug: 'info',
              content_md:
                '[same](https://other.test/start) [second](https://other.test/page)',
            },
          ]);
        default:
          throw new Error('unexpected ' + path);
      }
    }),
  );
  const {loadOutboundDestinations} = await import('@/lib/pages/loaders');
  const links = await loadOutboundDestinations();
  expect(links.filter(s => s.startsWith('https://other.test/'))).toEqual([
    'https://other.test/start',
    'https://other.test/page',
  ]);
  expect(paths.sort()).toEqual([
    '/articles',
    '/articles/one',
    '/pages',
    '/settings',
  ]);
});

test('deployment origins cannot include credentials, a path or control characters', async () => {
  const {resolveSiteUrl, resolveApiOrigin} =
    await import('@/lib/config/build-env.mjs');
  for (const value of [
    'ftp://image.test',
    'https://reader@blog.test',
    'https://blog.test/path',
    'https://blog.test/?v=1',
    'https://blog.test/#title',
    'https://blog.test\nSECOND=bad',
    'https://blog.test\\static',
  ]) {
    vi.stubEnv('BLOG_SITE_URL', value);
    vi.stubEnv('BLOG_API_ORIGIN', value);
    expect(() => resolveSiteUrl()).toThrow(/BLOG_SITE_URL/);
    expect(() => resolveApiOrigin()).toThrow(/BLOG_API_ORIGIN/);
  }
  vi.stubEnv('BLOG_SITE_URL', 'https://blog.test/');
  vi.stubEnv('BLOG_API_ORIGIN', 'http://[::1]:8080/');
  expect(resolveSiteUrl()).toBe('https://blog.test');
  expect(resolveApiOrigin()).toBe('http://[::1]:8080');
});
