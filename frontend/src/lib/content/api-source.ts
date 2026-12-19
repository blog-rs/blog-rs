/**
 * 真实后端内容源（构建期抓取）。
 *
 * 关键行为：**任何失败都直接抛错**，让 `astro build` 失败。
 * 设计文档 §3.2 第 3 条把「构建期抓取失败却产出空站点」列为最容易出的生产事故，
 * 所以这里没有 try/catch 兜底，也没有 fixtures 降级。
 *
 * 与浏览器端的 `apiFetch` 刻意分开：
 * - 构建期没有 Cookie / CSRF / 同源概念，只需要一个绝对地址；
 * - 构建期不需要 401 单飞刷新（匿名读取不应返回 401）。
 */

import {
  resolveApiBasePath,
  resolveApiOrigin,
  resolveSiteUrl,
} from '../config/build-env.mjs';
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
import type {ArticleListResult, ContentSource} from './index';
import {DEFAULT_PAGE_SIZE, clampPageSize} from '../api/cursor';

/** 构建期抓取单页的最大页数，防御后端游标死循环。 */
const MAX_PAGES = 500;

const EMPTY_META: PageMeta = {
  page_size: DEFAULT_PAGE_SIZE,
  next_cursor: null,
  has_more: false,
};

function buildQuery(
  query: Record<string, string | number | boolean | null | undefined>,
): string {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(query)) {
    if (value === undefined || value === null || value === '') {
      continue;
    }
    params.set(key, String(value));
  }
  const serialized = params.toString();
  return serialized ? `?${serialized}` : '';
}

function readMeta(meta: Record<string, unknown>): PageMeta {
  return {
    page_size:
      typeof meta['page_size'] === 'number'
        ? meta['page_size']
        : DEFAULT_PAGE_SIZE,
    next_cursor:
      typeof meta['next_cursor'] === 'string' ? meta['next_cursor'] : null,
    has_more: meta['has_more'] === true,
  };
}

/** 构建期抓取器。 */
export function createApiContentSource(): ContentSource {
  const origin = resolveApiOrigin();
  const basePath = resolveApiBasePath();

  if (!origin) {
    throw new Error(
      '[content] 数据源为 api，但没有可用的后端地址。\n' +
        '  请设置 BLOG_API_ORIGIN（例如 http://127.0.0.1:8080），或设置 BLOG_SITE_URL 让抓取走站点地址。\n' +
        '  如果你只是想在没有后端的情况下预览界面，请显式设置 BLOG_DATA_SOURCE=fixtures。',
    );
  }

  const base = `${origin.replace(/\/+$/, '')}${basePath}`;

  async function request<T>(
    path: string,
    query?: Record<string, string | number | boolean | null | undefined>,
  ): Promise<{data: T; meta: PageMeta}> {
    const url = `${base}${path}${buildQuery(query ?? {})}`;
    let response: Response;
    try {
      response = await fetch(url, {
        headers: {Accept: 'application/json'},
        signal: AbortSignal.timeout(30_000),
      });
    } catch (error) {
      throw new Error(
        `[content] 构建期抓取后端失败：${url}\n` +
          `  原因：${error instanceof Error ? error.message : String(error)}\n` +
          '  按设计文档 §3.2，构建必须失败，不允许产出空站点。',
        {cause: error},
      );
    }

    if (!response.ok) {
      const body = await response.text().catch(() => '');
      throw new Error(
        `[content] 构建期抓取后端返回 ${response.status}：${url}\n` +
          `  响应片段：${body.slice(0, 400)}\n` +
          (response.status === 401 || response.status === 403
            ? '  提示：这很可能就是设计文档 §3.4 的「匿名读取未定义」阻塞项 —— 后端需要允许匿名读取已发布内容。\n'
            : ''),
      );
    }

    const payload = (await response.json()) as Envelope<T>;
    return {data: payload.data, meta: readMeta(payload.meta ?? {})};
  }

  /** 按游标翻完所有页。 */
  async function listEveryPage<T>(
    path: string,
    query: Record<string, string | number | boolean | null | undefined>,
  ): Promise<T[]> {
    const items: T[] = [];
    let cursor: string | null = null;
    for (let page = 0; page < MAX_PAGES; page += 1) {
      const result: {data: T[]; meta: PageMeta} = await request<T[]>(path, {
        ...query,
        cursor,
      });
      const batch = Array.isArray(result.data) ? result.data : [];
      items.push(...batch);
      if (!result.meta.has_more || !result.meta.next_cursor) {
        return items;
      }
      cursor = result.meta.next_cursor;
    }
    throw new Error(
      `[content] 抓取 ${path} 超过 ${MAX_PAGES} 页仍未结束，疑似游标不收敛，已中止构建。`,
    );
  }

  return {
    kind: 'api',

    async getSiteInfo(): Promise<PublicSiteInfo> {
      const settings = await request<SiteSettings>('/settings');
      const read = (key: string, fallback: string): string => {
        const value = settings.data[key];
        return typeof value === 'string' && value.length > 0 ? value : fallback;
      };
      const readNumber = (key: string, fallback: number): number => {
        const value = settings.data[key];
        return typeof value === 'number' ? value : fallback;
      };
      return {
        title: read('site.title', 'Blog'),
        description: read('site.description', ''),
        baseUrl: read('site.base_url', resolveSiteUrl()),
        timezone: read('site.default_timezone', 'UTC'),
        defaultPageSize: readNumber(
          'content.default_page_size',
          DEFAULT_PAGE_SIZE,
        ),
        maxPageSize: readNumber('content.max_page_size', 100),
        moderationEnabled: settings.data['comment.moderation_enabled'] === true,
      };
    },

    async listArticles(query: ListQuery = {}): Promise<ArticleListResult> {
      const result = await request<ArticleSummary[]>('/articles', {
        page_size: clampPageSize(query.page_size ?? DEFAULT_PAGE_SIZE),
        cursor: query.cursor ?? null,
        sort: query.sort ?? 'published_at:desc',
        status: query.status,
        category_id: query.category_id,
        author_id: query.author_id,
        q: query.q,
      });
      return {
        items: Array.isArray(result.data) ? result.data : [],
        meta: result.meta,
      };
    },

    async listAllArticles(query = {}): Promise<ArticleSummary[]> {
      return listEveryPage<ArticleSummary>('/articles', {
        page_size: 100,
        sort: query.sort ?? 'published_at:desc',
        status: query.status,
        category_id: query.category_id,
        author_id: query.author_id,
        q: query.q,
      });
    },

    async getArticle(slug: string): Promise<Article | null> {
      try {
        const result = await request<Article>(
          `/articles/${encodeURIComponent(slug)}`,
        );
        return result.data ?? null;
      } catch (error) {
        // 404 是正常情况（草稿对非作者不可见），只有 404 才返回 null。
        if (isNotFound(error)) {
          return null;
        }
        throw error;
      }
    },

    async listCategories(): Promise<Category[]> {
      return listEveryPage<Category>('/categories', {
        page_size: 100,
        sort: 'name:asc',
      });
    },

    async getCategoryBySlug(slug: string): Promise<Category | null> {
      const all = await this.listCategories();
      return all.find(item => item.slug === slug) ?? null;
    },

    async listPages(): Promise<Page[]> {
      return listEveryPage<Page>('/pages', {
        page_size: 100,
        status: 'published',
      });
    },

    async getPage(slug: string): Promise<Page | null> {
      try {
        const result = await request<Page>(
          `/pages/${encodeURIComponent(slug)}`,
        );
        return result.data ?? null;
      } catch (error) {
        if (isNotFound(error)) {
          return null;
        }
        throw error;
      }
    },

    async listComments(articleId: string): Promise<Comment[]> {
      return listEveryPage<Comment>(
        `/articles/${encodeURIComponent(articleId)}/comments`,
        {
          page_size: 100,
        },
      );
    },
  };
}

/** 构建期抓取的错误里带的是文本消息，用状态码匹配。 */
function isNotFound(error: unknown): boolean {
  return error instanceof Error && /返回 404/.test(error.message);
}

export {EMPTY_META};
