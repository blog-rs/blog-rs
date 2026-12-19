/**
 * 构建期游标分页枚举。
 *
 * 为什么不能直接用 `?cursor=`：
 * 产物是纯静态目录，`/articles?cursor=xxx` 永远只会命中同一份 HTML，
 * query string 无法在静态托管上改变页面内容。
 *
 * 因此：**构建期**沿游标链把所有页抓一遍，把它预渲染成真实路径
 * `/articles/page/2/`、`/articles/page/3/`……这样：
 * - 禁用 JS 也能翻页（普通链接）；
 * - 不需要网关做 SPA fallback；
 * - 仍然遵守后端的游标语义（不做 offset 跳页）。
 */

import type {ArticleSummary, PageMeta} from '../api/types';
import {getContentSource} from './index';

/** 单次构建最多预渲染的页数，避免内容异常增长时构建失控。 */
export const MAX_PAGINATED_PAGES = 50;

export interface PaginatedPage<T> {
  /** 从 1 开始的页码。 */
  pageNumber: number;
  items: T[];
  /** 该页使用的游标（第 1 页为 null）。 */
  cursor: string | null;
  hasMore: boolean;
  nextCursor: string | null;
}

export interface PaginatedList<T> {
  pages: Array<PaginatedPage<T>>;
  totalItems: number;
  /** 是否因为 MAX_PAGINATED_PAGES 而截断（构建日志会告警）。 */
  truncated: boolean;
}

type Fetcher<T> = (
  cursor: string | null,
) => Promise<{items: T[]; meta: PageMeta}>;

/** 同一份查询在多个路由文件之间共享结果，避免重复抓取后端。 */
const cache = new Map<string, Promise<PaginatedList<unknown>>>();

/**
 * 沿游标链枚举所有页。
 *
 * @param cacheKey 缓存键（应当包含所有影响结果的条件）
 * @param fetcher  单页抓取函数
 */
export function collectPaginated<T>(
  cacheKey: string,
  fetcher: Fetcher<T>,
  options: {maxPages?: number} = {},
): Promise<PaginatedList<T>> {
  const cached = cache.get(cacheKey);
  if (cached) {
    return cached as Promise<PaginatedList<T>>;
  }

  const maxPages = options.maxPages ?? MAX_PAGINATED_PAGES;
  const task = (async (): Promise<PaginatedList<T>> => {
    const pages: Array<PaginatedPage<T>> = [];
    let cursor: string | null = null;
    let totalItems = 0;
    let truncated = false;

    for (let pageNumber = 1; pageNumber <= maxPages; pageNumber += 1) {
      const result = await fetcher(cursor);
      pages.push({
        pageNumber,
        items: result.items,
        cursor,
        hasMore: result.meta.has_more,
        nextCursor: result.meta.next_cursor,
      });
      totalItems += result.items.length;

      if (!result.meta.has_more || !result.meta.next_cursor) {
        break;
      }
      // 没有下一页了却还在循环：说明页数超限。
      if (pageNumber === maxPages) {
        truncated = true;
        console.warn(
          `[content] 分页达到上限 ${maxPages} 页仍有下一页（cacheKey=${cacheKey}）。` +
            '后续内容不会出现在静态产物里，请调整 MAX_PAGINATED_PAGES 或改用客户端分页。',
        );
        break;
      }
      cursor = result.meta.next_cursor;
    }

    // 永远至少有一页，这样空列表页也能渲染出来。
    if (pages.length === 0) {
      pages.push({
        pageNumber: 1,
        items: [],
        cursor: null,
        hasMore: false,
        nextCursor: null,
      });
    }
    return {pages, totalItems, truncated};
  })();

  cache.set(cacheKey, task as Promise<PaginatedList<unknown>>);
  return task;
}

/** 文章列表的分页枚举（最常用的一种）。 */
export function collectArticlePages(
  cacheKey: string,
  query: Record<string, string | number | boolean | null | undefined>,
): Promise<PaginatedList<ArticleSummary>> {
  return collectPaginated<ArticleSummary>(cacheKey, async cursor => {
    const source = await getContentSource();
    return source.listArticles({...query, cursor});
  });
}

/** 清空缓存（单测用）。 */
export function resetPaginatedCache(): void {
  cache.clear();
}
