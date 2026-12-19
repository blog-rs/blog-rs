/**
 * 游标分页的边界测试（设计文档 §13 附表）。
 *
 * 后端不支持 offset，因此「上一页」只能靠前端记住走过的游标；
 * 边界处理错了会导致重复行或跳到不存在的页。
 */
import {describe, expect, it} from 'vitest';

import {
  CursorStack,
  DEFAULT_PAGE_SIZE,
  MAX_PAGE_SIZE,
  buildListQuery,
  clampPageSize,
} from '@/lib/api/cursor';

describe('page_size 夹紧', () => {
  it('默认 20、上限 100、下限 1', () => {
    expect(clampPageSize(undefined)).toBe(DEFAULT_PAGE_SIZE);
    expect(clampPageSize(0)).toBe(DEFAULT_PAGE_SIZE);
    expect(clampPageSize(-5)).toBe(DEFAULT_PAGE_SIZE);
    expect(clampPageSize(1)).toBe(1);
    expect(clampPageSize(500)).toBe(MAX_PAGE_SIZE);
    expect(clampPageSize('37')).toBe(37);
    expect(clampPageSize('abc')).toBe(DEFAULT_PAGE_SIZE);
  });
});

describe('CursorStack', () => {
  it('初始在第一页，游标为 null，不能上一页', () => {
    const stack = new CursorStack();
    expect(stack.cursor).toBeNull();
    expect(stack.pageIndex).toBe(1);
    expect(stack.canGoPrevious).toBe(false);
    expect(stack.previous()).toBeNull();
  });

  it('按 meta 前进与后退，游标栈保持正确', () => {
    const stack = new CursorStack();

    stack.applyMeta('cursor-2', true);
    expect(stack.hasMore).toBe(true);
    stack.next('cursor-2');
    expect(stack.cursor).toBe('cursor-2');
    expect(stack.pageIndex).toBe(2);

    stack.applyMeta('cursor-3', true);
    stack.next('cursor-3');
    expect(stack.cursor).toBe('cursor-3');
    expect(stack.pageIndex).toBe(3);
    expect(stack.canGoPrevious).toBe(true);

    expect(stack.previous()).toBe('cursor-2');
    expect(stack.previous()).toBeNull();
    expect(stack.canGoPrevious).toBe(false);
    expect(stack.pageIndex).toBe(1);
  });

  it('没有下一页时 next() 抛错，避免静默错页', () => {
    const stack = new CursorStack();
    stack.applyMeta(null, false);
    expect(() => stack.next(null)).toThrow(RangeError);
    expect(() => stack.next('cursor-x')).toThrow(RangeError);
  });

  it('has_more=true 但 next_cursor 为空串时视为非法', () => {
    const stack = new CursorStack();
    stack.applyMeta('', true);
    expect(() => stack.next('')).toThrow(RangeError);
  });

  it('has_more 缺省时用 next_cursor 推断', () => {
    const withCursor = new CursorStack();
    withCursor.applyMeta('c', undefined);
    expect(withCursor.hasMore).toBe(true);

    const withoutCursor = new CursorStack();
    withoutCursor.applyMeta(null, undefined);
    expect(withoutCursor.hasMore).toBe(false);
  });

  it('reset 回到初始状态', () => {
    const stack = new CursorStack();
    stack.applyMeta('c2', true);
    stack.next('c2');
    stack.reset();
    expect(stack.cursor).toBeNull();
    expect(stack.pageIndex).toBe(1);
    expect(stack.hasMore).toBe(false);
  });

  it('从 URL 恢复时，历史被重置为两层（深链接无法知道更早的游标）', () => {
    const stack = CursorStack.fromCursor('from-url');
    expect(stack.cursor).toBe('from-url');
    expect(stack.pageIndex).toBe(2);
    expect(stack.previous()).toBeNull();
  });

  it('snapshot 不泄漏内部数组', () => {
    const stack = new CursorStack();
    const snapshot = stack.snapshot();
    snapshot.history.push('injected');
    expect(stack.snapshot().history).toEqual([null]);
  });
});

describe('buildListQuery', () => {
  it('去掉空值，保留有效过滤条件', () => {
    const query = buildListQuery({
      pageSize: 40,
      cursor: 'abc',
      status: 'published',
      q: '',
      categoryId: undefined,
      sort: 'published_at:desc',
    });
    expect(query).toEqual({
      page_size: 40,
      cursor: 'abc',
      status: 'published',
      sort: 'published_at:desc',
    });
    expect('q' in query).toBe(false);
    expect('category_id' in query).toBe(false);
  });

  it('未指定 page_size 时使用默认值', () => {
    expect(buildListQuery({}).page_size).toBe(DEFAULT_PAGE_SIZE);
  });
});
