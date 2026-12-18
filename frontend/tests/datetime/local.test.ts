/**
 * §7 用例 5（不可跳过）：**`*_local` 优先渲染**。
 *
 * 这是最容易出的显示 bug：后端已经给出 `+08:00` 的本地时间，
 * 如果前端再用 `Intl` 按本机时区换算一次，就会**双重偏移**。
 *
 * 测试策略：把运行时 TZ 固定成一个与 `+08:00` 不同的时区（UTC 与 America/New_York），
 * 断言界面上的数字**始终**是 `*_local` 里的墙上时间。
 */
import {describe, expect, it} from 'vitest';

import {
  datetimeLocalToRfc3339,
  ensureRfc3339,
  formatFromWallClock,
  formatOffset,
  formatTimeField,
  isRfc3339,
  parseWallClock,
  relativeTime,
} from '@/lib/datetime';

/** 与 API.md §7 示例一致：UTC 07:42 = 北京时间 15:42。 */
const ARTICLE = {
  published_at: '2026-10-11T07:42:00Z',
  published_at_local: '2026-10-11T15:42:00+08:00',
  timezone: 'Asia/Shanghai',
};

describe('时间显示：*_local 优先', () => {
  it('使用 +08:00 的墙上时间，不再二次换算', () => {
    const rendered = formatTimeField(ARTICLE, 'published_at', 'zh-CN');
    expect(rendered).toBeTruthy();
    // 15:42 是北京时间；如果被二次偏移，会出现 07:42（UTC）或 23:42（再 +8）
    expect(rendered).toContain('15:42');
    expect(rendered).not.toContain('07:42');
    expect(rendered).not.toContain('23:42');
  });

  it('英文界面同样显示 15:42（界面语言不改变时区语义）', () => {
    const rendered = formatTimeField(ARTICLE, 'published_at', 'en');
    expect(rendered).toContain('15:42');
  });

  it('`*_local` 缺失时才回退到绝对时刻 + Intl', () => {
    const withoutLocal = {published_at: '2026-10-11T07:42:00Z'};
    const rendered = formatTimeField(withoutLocal, 'published_at', 'zh-CN');
    expect(rendered).toBeTruthy();
    // 回退分支会按运行环境时区渲染，只要不抛错且带日期即可；具体小时数取决于 TZ。
    expect(rendered).toMatch(/2026/);
  });

  it('两个字段都缺失时返回 null（由调用方决定显示什么）', () => {
    expect(formatTimeField({}, 'published_at', 'zh-CN')).toBeNull();
  });

  it('墙上时间解析：偏移量不会改变显示的数字', () => {
    const withOffset = parseWallClock('2026-10-11T15:42:00+08:00');
    const asUtc = parseWallClock('2026-10-11T15:42:00Z');
    expect(withOffset).toEqual(asUtc);
    expect(formatFromWallClock(withOffset!, 'zh-CN')).toContain('15:42');
  });

  it('日期样式可切换（归档页用不带时间的样式）', () => {
    const rendered = formatTimeField(ARTICLE, 'published_at', 'zh-CN', {
      dateStyle: 'medium',
      withTime: false,
    });
    expect(rendered).toBeTruthy();
    expect(rendered).not.toContain('15:42');
  });

  it('相对时间以 published_at（绝对时刻）为基准，与时区无关', () => {
    const now = new Date('2026-10-11T10:42:00Z'); // 距 07:42Z 恰好 3 小时
    const relative = relativeTime(ARTICLE.published_at, now);
    expect(relative?.key).toBe('common.date.hoursAgo');
    expect(relative?.params).toEqual({count: 3});
  });

  it('相对时间对未来时间显示「刚刚」，不出现负数', () => {
    const now = new Date('2026-10-11T06:00:00Z'); // 早于 published_at
    expect(relativeTime(ARTICLE.published_at, now)?.key).toBe(
      'common.date.justNow',
    );
  });
});

describe('表单时间：必须带偏移量', () => {
  it('裸时间被识别为非法，带偏移量才合法', () => {
    expect(isRfc3339('2026-11-01T08:00')).toBe(false);
    expect(isRfc3339('2026-11-01T08:00:00+08:00')).toBe(true);
    expect(isRfc3339('2026-11-01T08:00:00Z')).toBe(true);
  });

  it('datetime-local 的值补上本机偏移量（后端拒绝裸时间 → 422）', () => {
    // 运行环境 TZ 固定为 UTC（见 vitest.config.ts），因此偏移应为 +00:00。
    const result = datetimeLocalToRfc3339('2026-11-01T08:00');
    expect(result).toBe('2026-11-01T08:00:00+00:00');
    expect(isRfc3339(result)).toBe(true);
  });

  it('已经是带偏移量的值则原样保留', () => {
    expect(ensureRfc3339('2026-11-01T08:00:00+08:00')).toBe(
      '2026-11-01T08:00:00+08:00',
    );
    expect(ensureRfc3339('2026-11-01T08:00')).toBe('2026-11-01T08:00:00+00:00');
  });

  it('非法输入抛错而不是静默提交错误值', () => {
    expect(() => datetimeLocalToRfc3339('not-a-date')).toThrow();
  });

  it('偏移量格式化覆盖正负与半小时时区', () => {
    expect(formatOffset(480)).toBe('+08:00');
    expect(formatOffset(-330)).toBe('-05:30');
    expect(formatOffset(0)).toBe('+00:00');
  });
});
