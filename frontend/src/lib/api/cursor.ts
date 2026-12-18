/**
 * 游标分页状态。
 *
 * 后端**只支持游标分页**（API.md §1.5），没有 offset，因此：
 * - 不做页码跳转；
 * - 「上一页」只能靠前端记住走过的游标（游标是不透明字符串，禁止解析或改写）；
 * - `page_size` 默认 20、上限 100，越界后端会返回 422，所以前端先夹紧。
 */

export const DEFAULT_PAGE_SIZE = 20;
export const MAX_PAGE_SIZE = 100;

/** 把任意输入夹到 [1, 100]，非法值回落到默认值。 */
export function clampPageSize(value: unknown): number {
  const parsed =
    typeof value === 'number'
      ? value
      : Number.parseInt(String(value ?? ''), 10);
  if (!Number.isFinite(parsed) || parsed <= 0) {
    return DEFAULT_PAGE_SIZE;
  }
  return Math.min(Math.floor(parsed), MAX_PAGE_SIZE);
}

export interface CursorState {
  /** 当前页使用的游标；null 表示第一页。 */
  cursor: string | null;
  hasMore: boolean;
  /** 已经走过的游标栈（最后一个元素是当前游标）。 */
  history: Array<string | null>;
}

/**
 * 游标栈。
 *
 * 不变量：
 * - `history[0]` 永远是 `null`（第一页）；
 * - `history[history.length - 1]` 等于当前游标；
 * - 栈深度 = 已访问页数，因此「上一页」不需要额外状态。
 */
export class CursorStack {
  #history: Array<string | null> = [null];
  #hasMore = false;

  /** 当前游标。 */
  get cursor(): string | null {
    return this.#history[this.#history.length - 1] ?? null;
  }

  /** 是否还有下一页（由后端 meta.has_more 决定）。 */
  get hasMore(): boolean {
    return this.#hasMore;
  }

  /** 是否可以回到上一页。 */
  get canGoPrevious(): boolean {
    return this.#history.length > 1;
  }

  /** 已访问过的页数（用于展示「第 N 页」，仅计数，不用于跳转）。 */
  get pageIndex(): number {
    return this.#history.length;
  }

  /** 快照（用于持久化到 URL 或测试断言）。 */
  snapshot(): CursorState {
    return {
      cursor: this.cursor,
      hasMore: this.#hasMore,
      history: [...this.#history],
    };
  }

  /**
   * 应用一次列表响应。
   * @param nextCursor 后端返回的 `meta.next_cursor`（null 表示到底了）
   * @param hasMore    后端返回的 `meta.has_more`
   */
  applyMeta(
    nextCursor: string | null | undefined,
    hasMore: boolean | undefined,
  ): void {
    this.#hasMore = hasMore ?? Boolean(nextCursor);
  }

  /** 进入下一页（把 next_cursor 压栈）。越界时抛错，避免静默错页。 */
  next(nextCursor: string | null | undefined): void {
    if (!this.#hasMore || !nextCursor) {
      throw new RangeError('[cursor] 已经没有下一页了');
    }
    // 防御：后端如果返回空串，视为非法游标。
    if (typeof nextCursor !== 'string' || nextCursor.length === 0) {
      throw new RangeError('[cursor] next_cursor 非法');
    }
    this.#history.push(nextCursor);
  }

  /** 回到上一页；已经在第一页时返回 null 并保持状态不变。 */
  previous(): string | null {
    if (!this.canGoPrevious) {
      return null;
    }
    this.#history.pop();
    return this.cursor;
  }

  /** 回到第一页。 */
  reset(): void {
    this.#history = [null];
    this.#hasMore = false;
  }

  /** 从 URL 恢复（只支持单层：深链接带上 cursor 时无法知道历史，因此历史重置）。 */
  static fromCursor(cursor: string | null): CursorStack {
    const stack = new CursorStack();
    if (cursor) {
      stack.#history = [null, cursor];
    }
    return stack;
  }
}

/** 把查询参数归一化成后端能接受的形状（去掉空值）。 */
export function buildListQuery(params: {
  pageSize?: number;
  cursor?: string | null;
  sort?: string | undefined;
  status?: string | undefined;
  categoryId?: string | undefined;
  authorId?: string | undefined;
  q?: string | undefined;
}): Record<string, string | number> {
  const query: Record<string, string | number> = {
    page_size: clampPageSize(params.pageSize ?? DEFAULT_PAGE_SIZE),
  };
  if (params.cursor) {
    query.cursor = params.cursor;
  }
  if (params.sort) {
    query.sort = params.sort;
  }
  if (params.status) {
    query.status = params.status;
  }
  if (params.categoryId) {
    query.category_id = params.categoryId;
  }
  if (params.authorId) {
    query.author_id = params.authorId;
  }
  if (params.q) {
    query.q = params.q;
  }
  return query;
}
