/**
 * 游标分页列表的组合式函数（后台所有列表共用）。
 *
 * 后端只支持游标分页（API.md §1.5）：没有 offset、没有页码跳转，
 * 「上一页」只能靠前端记住走过的游标（CursorStack）。
 */

import {type Ref, ref} from 'vue';

import {apiFetchWithMeta} from '@/lib/api/client';
import {CursorStack, DEFAULT_PAGE_SIZE, clampPageSize} from '@/lib/api/cursor';
import type {PageMeta} from '@/lib/api/types';
import {errorMessage} from './feedback';
import {t} from './i18n';

export interface PagedList<T> {
  items: Ref<T[]>;
  loading: Ref<boolean>;
  error: Ref<string | null>;
  hasMore: Ref<boolean>;
  pageIndex: Ref<number>;
  canGoPrevious: Ref<boolean>;
  /** 从第一页重新加载（筛选条件变化时调用）。 */
  reload: () => Promise<void>;
  /** 下一页。 */
  next: () => Promise<void>;
  /** 上一页。 */
  previous: () => Promise<void>;
}

export interface PagedListOptions {
  /** API 路径，例如 `/articles`。 */
  path: string;
  /** 查询参数（不含 cursor / page_size），每次请求都会重新求值。 */
  query?: () => Record<string, string | number | boolean | null | undefined>;
  pageSize?: number;
}

/** 创建一个游标分页列表。 */
export function usePagedList<T>(options: PagedListOptions): PagedList<T> {
  const items = ref<T[]>([]) as Ref<T[]>;
  const loading = ref(false);
  const error = ref<string | null>(null);
  const hasMore = ref(false);
  const pageIndex = ref(1);
  const canGoPrevious = ref(false);

  const stack = new CursorStack();
  const pageSize = clampPageSize(options.pageSize ?? DEFAULT_PAGE_SIZE);

  /** 后端最近一次给出的 next_cursor（栈负责历史，这里只记“下一页往哪走”）。 */
  let nextCursor: string | null = null;

  function syncFromStack(): void {
    hasMore.value = stack.hasMore;
    pageIndex.value = stack.pageIndex;
    canGoPrevious.value = stack.canGoPrevious;
  }

  async function load(cursor: string | null, replace: boolean): Promise<void> {
    loading.value = true;
    error.value = null;
    try {
      const result = await apiFetchWithMeta<T[]>(options.path, {
        query: {...(options.query?.() ?? {}), page_size: pageSize, cursor},
      });
      const batch = Array.isArray(result.data) ? result.data : [];
      items.value = replace ? batch : [...items.value, ...batch];

      const meta = result.meta as unknown as PageMeta;
      nextCursor =
        typeof meta.next_cursor === 'string' ? meta.next_cursor : null;
      stack.applyMeta(nextCursor, meta.has_more);
    } catch (err) {
      error.value = errorMessage(err, t);
      nextCursor = null;
      if (replace) {
        items.value = [];
      }
    } finally {
      loading.value = false;
      syncFromStack();
    }
  }

  async function reload(): Promise<void> {
    stack.reset();
    nextCursor = null;
    syncFromStack();
    await load(null, true);
  }

  async function next(): Promise<void> {
    if (!stack.hasMore || !nextCursor) {
      return;
    }
    stack.next(nextCursor);
    await load(nextCursor, true);
  }

  async function previous(): Promise<void> {
    if (!stack.canGoPrevious) {
      return;
    }
    const cursor = stack.previous();
    await load(cursor, true);
  }

  return {
    items,
    loading,
    error,
    hasMore,
    pageIndex,
    canGoPrevious,
    reload,
    next,
    previous,
  };
}
