/**
 * fixtures 数据源（本地开发 / CI 冒烟用）。
 *
 * 为什么需要它：不启动后端与网关就能验证静态渲染。
 *
 * 但它**绝不能**成为生产的静默降级路径：
 * - `BLOG_DATA_SOURCE=fixtures` 必须显式开启；
 * - 在 `BLOG_ENV=prod`（或超过 `BLOG_FIXTURES_MAX_ENV`）时，创建会直接抛错。
 *
 * 行为上尽量与真实后端一致：同样的信封、同样的游标语义、同样的可见性规则
 * （只暴露 published 且 `published_at <= now` 的内容）。
 */

import {readFileSync} from 'node:fs';
import {fileURLToPath} from 'node:url';
import {contentLocale} from '@/i18n/locales';
import {readingMinutes} from '../format/reading-time.mjs';

import type {
  Article,
  ArticleSummary,
  Category,
  Comment,
  Envelope,
  ListQuery,
  Page,
  PageMeta,
  PublicSiteInfo,
  SiteSettings,
} from '../api/types';
import {DEFAULT_PAGE_SIZE, clampPageSize} from '../api/cursor';
import type {ArticleListResult, ContentSource} from './index';

const FIXTURES_DIR = new URL('../../../fixtures/', import.meta.url);

function readFixture<T>(name: string): Envelope<T> {
  const path = fileURLToPath(new URL(name, FIXTURES_DIR));
  try {
    return JSON.parse(readFileSync(path, 'utf8')) as Envelope<T>;
  } catch (error) {
    throw new Error(
      `[content] 读取 fixtures/${name} 失败：${error instanceof Error ? error.message : String(error)}`,
      {cause: error},
    );
  }
}

/** fixtures 用的游标：base64url 的「下一页起始下标」。对调用方依旧是不透明字符串。 */
function encodeCursor(nextIndex: number): string {
  return Buffer.from(JSON.stringify({n: nextIndex}), 'utf8').toString(
    'base64url',
  );
}

function decodeCursor(cursor: string | null | undefined): number {
  if (!cursor) {
    return 0;
  }
  try {
    const parsed = JSON.parse(
      Buffer.from(cursor, 'base64url').toString('utf8'),
    ) as {n?: number};
    return typeof parsed.n === 'number' && parsed.n >= 0 ? parsed.n : 0;
  } catch {
    // 游标无法解析时按第一页处理（真实后端会返回 400，这里保持宽容以便调试）。
    return 0;
  }
}

function isPubliclyVisible(article: Article, now: Date): boolean {
  if (article.status !== 'published') {
    return false;
  }
  if (!article.published_at) {
    return false;
  }
  return new Date(article.published_at).getTime() <= now.getTime();
}

// 匿名只读：未显式要求草稿时，只暴露已发布且到点的文章。
function matchesStatus(
  article: Article,
  status: ListQuery['status'],
  now: Date,
): boolean {
  if (!status) {
    return isPubliclyVisible(article, now);
  }
  if (article.status !== status) {
    return false;
  }
  return status !== 'published' || isPubliclyVisible(article, now);
}

function sortArticles(
  articles: Article[],
  sort: string | undefined,
): Article[] {
  const key = sort ?? 'published_at:desc';
  const [field, direction] = key.split(':');
  const sign = direction === 'asc' ? 1 : -1;
  return [...articles].sort((left, right) => {
    const a = readSortValue(left, field);
    const b = readSortValue(right, field);
    if (a === b) {
      return left.id.localeCompare(right.id) * sign;
    }
    return a < b ? -sign : sign;
  });
}

function readSortValue(
  article: Article,
  field: string | undefined,
): string | number {
  switch (field) {
    case 'created_at':
      return article.created_at ?? '';
    case 'updated_at':
      return article.updated_at ?? '';
    case 'view_count':
      return article.view_count ?? 0;
    case 'published_at':
    default:
      return article.published_at ?? '';
  }
}

function matchesQuery(article: Article, q: string | undefined): boolean {
  if (!q) {
    return true;
  }
  const needle = q.toLowerCase();
  return (
    article.title.toLowerCase().includes(needle) ||
    (article.summary ?? '').toLowerCase().includes(needle) ||
    article.content_md.toLowerCase().includes(needle)
  );
}

/** 创建 fixtures 内容源。 */
export async function createFixtureContentSource(): Promise<ContentSource> {
  const settings = readFixture<SiteSettings>('settings.json').data;
  const allArticles = readFixture<Article[]>('articles.json').data.map(
    article => ({
      ...article,
      locale: contentLocale(article.locale),
      reading_minutes: readingMinutes(article.content_md),
    }),
  );
  const allCategories = readFixture<Category[]>('categories.json').data;
  const allPages = readFixture<Page[]>('pages.json').data;
  const allComments = readFixture<Comment[]>('comments.json').data;

  const paginate = <T>(
    items: T[],
    query: ListQuery,
  ): {items: T[]; meta: PageMeta} => {
    const pageSize = clampPageSize(query.page_size ?? DEFAULT_PAGE_SIZE);
    const start = decodeCursor(query.cursor);
    const slice = items.slice(start, start + pageSize);
    const nextIndex = start + pageSize;
    const hasMore = nextIndex < items.length;
    return {
      items: slice,
      meta: {
        page_size: pageSize,
        next_cursor: hasMore ? encodeCursor(nextIndex) : null,
        has_more: hasMore,
      },
    };
  };

  // 用具名常量而不是 `this`：对象字面量里的 `this` 在类型上会退化成
  // `ContentSource | PromiseLike<ContentSource>`（因为方法都是 async），访问方法会报错。
  const source: ContentSource = {
    kind: 'fixtures',

    async getSiteInfo(): Promise<PublicSiteInfo> {
      const read = (key: string, fallback: string): string => {
        const value = settings[key];
        return typeof value === 'string' && value.length > 0 ? value : fallback;
      };
      const readNumber = (key: string, fallback: number): number => {
        const value = settings[key];
        return typeof value === 'number' ? value : fallback;
      };
      return {
        title: read('site.title', 'Blog'),
        description: read('site.description', ''),
        baseUrl: read('site.base_url', 'http://localhost:4321'),
        timezone: read('site.default_timezone', 'UTC'),
        defaultPageSize: readNumber(
          'content.default_page_size',
          DEFAULT_PAGE_SIZE,
        ),
        maxPageSize: readNumber('content.max_page_size', 100),
        moderationEnabled: settings['comment.moderation_enabled'] === true,
      };
    },

    async listArticles(query: ListQuery = {}): Promise<ArticleListResult> {
      const now = new Date();
      const status = query.status;

      let items = allArticles.filter(article => {
        if (!matchesStatus(article, status, now)) {
          return false;
        }
        if (query.category_id && article.category?.id !== query.category_id) {
          return false;
        }
        if (query.author_id && article.author?.id !== query.author_id) {
          return false;
        }
        return matchesQuery(article, query.q);
      });

      items = sortArticles(items, query.sort);
      return paginate(
        items.map(({content_md: _, ...article}) => article),
        query,
      );
    },

    async listAllArticles(query = {}): Promise<ArticleSummary[]> {
      const result = await source.listArticles({...query, page_size: 100});
      const collected = [...result.items];
      let meta = result.meta;
      let guard = 0;
      while (meta.has_more && meta.next_cursor && guard < 500) {
        const next = await source.listArticles({
          ...query,
          page_size: 100,
          cursor: meta.next_cursor,
        });
        collected.push(...next.items);
        meta = next.meta;
        guard += 1;
      }
      return collected;
    },

    async getArticle(slug: string): Promise<Article | null> {
      const now = new Date();
      const found = allArticles.find(article => article.slug === slug);
      if (!found) {
        return null;
      }
      // 草稿/定时：对匿名调用方等同于不存在（真实后端返回 404）。
      return isPubliclyVisible(found, now) ? found : null;
    },

    async listCategories(): Promise<Category[]> {
      return [...allCategories].sort((a, b) => a.name.localeCompare(b.name));
    },

    async getCategoryBySlug(slug: string): Promise<Category | null> {
      return allCategories.find(item => item.slug === slug) ?? null;
    },

    async listPages(): Promise<Page[]> {
      return allPages.filter(page => page.status === 'published');
    },

    async getPage(slug: string): Promise<Page | null> {
      const found = allPages.find(page => page.slug === slug);
      if (!found || found.status !== 'published') {
        return null;
      }
      return found;
    },

    async listComments(articleId: string): Promise<Comment[]> {
      return allComments
        .filter(
          comment =>
            comment.article_id === articleId && comment.status === 'visible',
        )
        .sort((a, b) => (a.created_at ?? '').localeCompare(b.created_at ?? ''));
    },
  };

  return source;
}
