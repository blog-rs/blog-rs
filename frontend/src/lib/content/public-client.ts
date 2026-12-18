/**
 * 浏览器端内容源。
 *
 * 本文件是公共站点**唯一**的数据入口：所有文章、分类、页面、评论都在运行时
 * 通过 `/api/v1/**` 向后端读取，构建期不再抓取任何内容。
 *
 * 约束（重要）：
 * - 只使用 `fetch` 与标准 Web API，**不引入任何 Node 内置模块**
 *   （无 `node:*`、无 `process`、无 `jsdom`），因此该模块可以安全地打进浏览器 bundle；
 * - 同源部署：`credentials: 'same-origin'`，相对路径，不跨域；
 * - 失败必须抛出，由调用方渲染错误态，绝不静默显示空内容。
 */

import {DEFAULT_PAGE_SIZE, clampPageSize} from '../api/cursor';
import type {
  Article,
  ArticleSummary,
  Category,
  Comment,
  Envelope,
  Page,
  PageMeta,
  PublicSiteInfo,
  SiteSettings,
} from '../api/types';

/** API 前缀（同源相对路径）。 */
const BASE = '/api/v1';

/** 内容请求失败。 */
export class ContentError extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message);
    this.name = 'ContentError';
  }
}

type QueryValue = string | number | boolean | null | undefined;

function buildQuery(params: Record<string, QueryValue>): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value === undefined || value === null || value === '') {
      continue;
    }
    search.set(key, String(value));
  }
  const serialized = search.toString();
  return serialized ? `?${serialized}` : '';
}

function readMeta(meta: Record<string, unknown> | undefined): PageMeta {
  const pageSize =
    typeof meta?.['page_size'] === 'number'
      ? meta['page_size']
      : DEFAULT_PAGE_SIZE;
  const nextCursor =
    typeof meta?.['next_cursor'] === 'string' ? meta['next_cursor'] : null;
  return {
    page_size: pageSize,
    next_cursor: nextCursor,
    has_more: meta?.['has_more'] === true,
  };
}

async function request<T>(
  path: string,
  params: Record<string, QueryValue> = {},
): Promise<{data: T; meta: PageMeta}> {
  const url = `${BASE}${path}${buildQuery(params)}`;
  let response: Response;
  try {
    response = await fetch(url, {
      headers: {accept: 'application/json'},
      credentials: 'same-origin',
    });
  } catch (error) {
    throw new ContentError(
      `无法连接后端：${error instanceof Error ? error.message : String(error)}`,
      0,
    );
  }
  if (!response.ok) {
    const text = await response.text().catch(() => '');
    throw new ContentError(
      `后端返回 ${response.status}：${text.slice(0, 200)}`,
      response.status,
    );
  }
  const payload = (await response.json()) as Envelope<T>;
  return {data: payload.data, meta: readMeta(payload.meta)};
}

function isNotFound(error: unknown): boolean {
  return error instanceof ContentError && error.status === 404;
}

/** 站点名称/描述等设置（匿名可读）。 */
export async function fetchSiteInfo(): Promise<PublicSiteInfo> {
  const {data} = await request<SiteSettings>('/settings');
  const readText = (key: string, fallback: string): string => {
    const value = data[key];
    return typeof value === 'string' && value.length > 0 ? value : fallback;
  };
  const readNumber = (key: string, fallback: number): number => {
    const value = data[key];
    return typeof value === 'number' ? value : fallback;
  };
  return {
    title: readText('site.title', 'Blog'),
    description: readText('site.description', ''),
    baseUrl: readText('site.base_url', ''),
    timezone: readText('site.default_timezone', 'UTC'),
    defaultPageSize: readNumber('content.default_page_size', DEFAULT_PAGE_SIZE),
    maxPageSize: readNumber('content.max_page_size', 100),
    moderationEnabled: data['comment.moderation_enabled'] === true,
  };
}

export interface ArticleQuery {
  page_size?: number;
  cursor?: string | null;
  sort?: string;
  q?: string;
  category_id?: string;
  author_id?: string;
}

/** 文章列表（游标分页）。 */
export async function fetchArticles(
  query: ArticleQuery = {},
): Promise<{items: ArticleSummary[]; meta: PageMeta}> {
  const {data, meta} = await request<ArticleSummary[]>('/articles', {
    page_size: clampPageSize(query.page_size ?? DEFAULT_PAGE_SIZE),
    cursor: query.cursor ?? null,
    sort: query.sort ?? 'published_at:desc',
    q: query.q,
    category_id: query.category_id,
    author_id: query.author_id,
  });
  return {items: Array.isArray(data) ? data : [], meta};
}

/** 文章详情（含 Markdown 原文）。404 返回 null，其余错误抛出。 */
export async function fetchArticle(slug: string): Promise<Article | null> {
  try {
    const {data} = await request<Article>(
      `/articles/${encodeURIComponent(slug)}`,
    );
    return data ?? null;
  } catch (error) {
    if (isNotFound(error)) {
      return null;
    }
    throw error;
  }
}

/** 全部分类。 */
export async function fetchCategories(): Promise<Category[]> {
  const items: Category[] = [];
  let cursor: string | null = null;
  for (let page = 0; page < 50; page += 1) {
    const result: {data: Category[]; meta: PageMeta} = await request<
      Category[]
    >('/categories', {
      page_size: 100,
      sort: 'name:asc',
      cursor,
    });
    if (Array.isArray(result.data)) {
      items.push(...result.data);
    }
    if (!result.meta.has_more || !result.meta.next_cursor) {
      break;
    }
    cursor = result.meta.next_cursor;
  }
  return items;
}

/** 按 slug 找分类。 */
export async function fetchCategory(slug: string): Promise<Category | null> {
  const categories = await fetchCategories();
  return categories.find(category => category.slug === slug) ?? null;
}

/** 独立页面。 */
export async function fetchPage(slug: string): Promise<Page | null> {
  try {
    const {data} = await request<Page>(`/pages/${encodeURIComponent(slug)}`);
    return data ?? null;
  } catch (error) {
    if (isNotFound(error)) {
      return null;
    }
    throw error;
  }
}

/** 文章评论。 */
export async function fetchComments(articleId: string): Promise<Comment[]> {
  const {data} = await request<Comment[]>(
    `/articles/${encodeURIComponent(articleId)}/comments`,
    {
      page_size: 100,
    },
  );
  return Array.isArray(data) ? data : [];
}

/** 当前登录用户（未登录返回 null）。 */
export interface Viewer {
  id: string;
  username: string;
  display_name: string | null;
}

export async function fetchViewer(): Promise<Viewer | null> {
  try {
    const {data} = await request<Viewer>('/users/me');
    return data ?? null;
  } catch (error) {
    if (
      error instanceof ContentError &&
      (error.status === 401 || error.status === 403)
    ) {
      return null;
    }
    throw error;
  }
}

/** 读取 JS 可读的 CSRF Cookie（双提交）。 */
function csrfToken(): string | null {
  if (typeof document === 'undefined') {
    return null;
  }
  for (const part of document.cookie.split(';')) {
    const trimmed = part.trim();
    if (trimmed.startsWith('csrf_token=')) {
      return decodeURIComponent(trimmed.slice('csrf_token='.length));
    }
  }
  return null;
}

/**
 * 是否可能存在登录会话。
 *
 * `access_token` / `refresh_token` 都是 HttpOnly，JS 读不到；`csrf_token` 非 HttpOnly
 * 且与它们同时签发、同时清除，因此用它作为「可能已登录」的判据：
 * 没有它就没必要再打一次必然 401 的 `/users/me`。
 */
export function hasSessionCookie(): boolean {
  return csrfToken() !== null;
}

/** 发表评论。要求已登录（Cookie）且带 CSRF 双提交。 */
export async function postComment(
  articleId: string,
  contentMd: string,
  parentId?: string,
): Promise<Comment> {
  const token = csrfToken();
  if (!token) {
    throw new ContentError('缺少 CSRF 令牌，请重新登录后再试。', 401);
  }
  const response = await fetch(
    `${BASE}/articles/${encodeURIComponent(articleId)}/comments`,
    {
      method: 'POST',
      credentials: 'same-origin',
      headers: {
        'content-type': 'application/json',
        accept: 'application/json',
        'x-csrf-token': token,
        'idempotency-key': `comment-${crypto.randomUUID()}`,
      },
      body: JSON.stringify({
        content_md: contentMd,
        parent_id: parentId ?? null,
      }),
    },
  );
  if (!response.ok) {
    const text = await response.text().catch(() => '');
    throw new ContentError(
      `发表失败（${response.status}）：${text.slice(0, 160)}`,
      response.status,
    );
  }
  const payload = (await response.json()) as Envelope<Comment>;
  return payload.data;
}
