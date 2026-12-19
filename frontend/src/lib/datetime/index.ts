/**
 * 日期时间渲染（frontend-design.md §7）。
 *
 * 这是最容易出显示 bug 的地方，规则必须固化：
 * 1. **优先直接用后端返回的 `*_local`**，不要再做一次时区换算，否则双重偏移；
 * 2. `*_local` 缺失时才用 `published_at` + `Intl.DateTimeFormat` 按用户本地时区渲染；
 * 3. 相对时间（「3 小时前」）以 `published_at`（绝对 UTC 时刻）为基准，与时区无关；
 * 4. 表单里 `datetime-local` 的值提交前**必须补上本地偏移量**，
 *    否则后端拒绝裸时间并返回 422。
 *
 * 实现技巧（第 1 条）：把 `2026-09-28T09:30:00+08:00` 的「墙上时间」当成 UTC 来格式化，
 * 并且强制 `timeZone: 'UTC'`，这样输出的数字与字符串完全一致 —— 不会有任何偏移。
 */

// 只从 locales 导入常量：从 '@/i18n' 导入会把语言包 JSON 打进客户端产物。
import {DEFAULT_LOCALE, type Locale} from '../../i18n/locales';

/** 形如 `published_at` / `published_at_local` 的成对字段。 */
export interface LocalPair {
  published_at?: string | null | undefined;
  published_at_local?: string | null | undefined;
  created_at?: string | null | undefined;
  created_at_local?: string | null | undefined;
  updated_at?: string | null | undefined;
  updated_at_local?: string | null | undefined;
  publish_at?: string | null | undefined;
  publish_at_local?: string | null | undefined;
  acknowledged_at?: string | null | undefined;
  acknowledged_at_local?: string | null | undefined;
  last_login_at?: string | null | undefined;
  last_login_at_local?: string | null | undefined;
  timezone?: string | null | undefined;
}

/** 支持的字段名。 */
export type TimeField = keyof typeof LOCAL_FIELD;

const LOCAL_FIELD = {
  published_at: 'published_at_local',
  created_at: 'created_at_local',
  updated_at: 'updated_at_local',
  publish_at: 'publish_at_local',
  acknowledged_at: 'acknowledged_at_local',
  last_login_at: 'last_login_at_local',
} as const satisfies Record<string, keyof LocalPair>;

const LOCAL_PATTERN =
  /^(\d{4})-(\d{2})-(\d{2})[T ](\d{2}):(\d{2})(?::(\d{2}))?(?:\.\d+)?(Z|[+-]\d{2}:?\d{2})?$/;

interface WallClock {
  year: number;
  month: number;
  day: number;
  hour: number;
  minute: number;
  second: number;
}

/** 从带偏移量的字符串里取出「墙上时间」的数字部分。 */
export function parseWallClock(value: string): WallClock | null {
  const match = LOCAL_PATTERN.exec(value.trim());
  if (!match) {
    return null;
  }
  const [, year, month, day, hour, minute, second] = match;
  if (!year || !month || !day || !hour || !minute) {
    return null;
  }
  return {
    year: Number(year),
    month: Number(month),
    day: Number(day),
    hour: Number(hour),
    minute: Number(minute),
    second: second ? Number(second) : 0,
  };
}

/** 把墙上时间当成 UTC 构造 Date，配合 `timeZone: 'UTC'` 格式化即可「原样显示」。 */
function wallClockAsUtcDate(clock: WallClock): Date {
  return new Date(
    Date.UTC(
      clock.year,
      clock.month - 1,
      clock.day,
      clock.hour,
      clock.minute,
      clock.second,
    ),
  );
}

const formatterCache = new Map<string, Intl.DateTimeFormat>();

function getFormatter(
  locale: Locale,
  options: Intl.DateTimeFormatOptions,
): Intl.DateTimeFormat {
  const key = `${locale}|${JSON.stringify(options)}`;
  const cached = formatterCache.get(key);
  if (cached) {
    return cached;
  }
  const created = new Intl.DateTimeFormat(intlLocale(locale), options);
  formatterCache.set(key, created);
  return created;
}

function intlLocale(locale: Locale): string {
  return locale === 'en' ? 'en-US' : 'zh-CN';
}

export interface FormatOptions {
  /** 日期样式，默认 `medium`。 */
  dateStyle?: Intl.DateTimeFormatOptions['dateStyle'];
  /** 是否带上时间，默认 true。 */
  withTime?: boolean;
  /** 是否带上时区名（回退分支才有意义）。 */
  withTimeZone?: boolean;
}

/**
 * 按「`*_local` 优先」的规则格式化一个时间字段。
 *
 * @returns 格式化后的字符串；两个字段都没有时返回 null（调用方决定显示什么）。
 */
export function formatTimeField(
  item: LocalPair,
  field: TimeField = 'published_at',
  locale: Locale = DEFAULT_LOCALE,
  options: FormatOptions = {},
): string | null {
  // 只有确实存在 *_local 变体的字段才走「按字面渲染」这条路径；
  // 否则会把 UTC 字符串当成墙上时间显示出来（同样是错误的时间）。
  const localValue = item[LOCAL_FIELD[field]];
  if (typeof localValue === 'string' && localValue.length > 0) {
    const clock = parseWallClock(localValue);
    if (clock) {
      return formatFromWallClock(clock, locale, options);
    }
    // 解析不了就退回绝对时间分支，绝不做二次换算。
  }

  const utcValue = item[field];
  if (typeof utcValue === 'string' && utcValue.length > 0) {
    return formatFromInstant(utcValue, locale, options);
  }
  return null;
}

/**
 * 时间部分格式：统一 24 小时制。
 *
 * 注意：`dateStyle` / `timeStyle` **不能**与 `hour` / `minute` 这类组件同时使用
 * （Intl 会抛 `Invalid option`），所以这里自己展开成组件选项。
 */
const TIME_PARTS: Intl.DateTimeFormatOptions = {
  hour: '2-digit',
  minute: '2-digit',
  hour12: false,
};

/** 把 dateStyle 语义展开成显式组件。 */
function dateParts(
  dateStyle: FormatOptions['dateStyle'],
): Intl.DateTimeFormatOptions {
  switch (dateStyle) {
    case 'full':
      return {year: 'numeric', month: 'long', day: 'numeric', weekday: 'long'};
    case 'long':
      return {year: 'numeric', month: 'long', day: 'numeric'};
    case 'short':
      return {year: '2-digit', month: 'numeric', day: 'numeric'};
    case 'medium':
    default:
      return {year: 'numeric', month: 'short', day: 'numeric'};
  }
}

/** 用「墙上时间」格式化（不产生任何偏移）。 */
export function formatFromWallClock(
  clock: WallClock,
  locale: Locale = DEFAULT_LOCALE,
  options: FormatOptions = {},
): string {
  const date = wallClockAsUtcDate(clock);
  const parts: Intl.DateTimeFormatOptions = {
    ...dateParts(options.dateStyle ?? 'medium'),
    ...(options.withTime === false ? {} : TIME_PARTS),
  };
  return getFormatter(locale, {...parts, timeZone: 'UTC'}).format(date);
}

/** 用绝对时刻（UTC `Z`）格式化 —— 只用于 `*_local` 缺失的回退分支。 */
export function formatFromInstant(
  instant: string,
  locale: Locale = DEFAULT_LOCALE,
  options: FormatOptions = {},
): string | null {
  const date = new Date(instant);
  if (Number.isNaN(date.getTime())) {
    return null;
  }
  const parts: Intl.DateTimeFormatOptions = {
    ...dateParts(options.dateStyle ?? 'medium'),
    ...(options.withTime === false ? {} : TIME_PARTS),
  };
  if (options.withTimeZone === true) {
    parts.timeZoneName = 'short';
  }
  return getFormatter(locale, parts).format(date);
}

// 相对时间：以 published_at（绝对 UTC）为准

export interface RelativeTime {
  /** i18n key（common 命名空间）。 */
  key: string;
  params: Record<string, string | number>;
}

/** 计算相对时间的 i18n key 与参数，渲染交给调用方。 */
export function relativeTime(
  instant: string,
  now: Date = new Date(),
): RelativeTime | null {
  const date = new Date(instant);
  if (Number.isNaN(date.getTime())) {
    return null;
  }

  const diffSeconds = Math.round((now.getTime() - date.getTime()) / 1000);
  // 未来时间（定时发布的边界情况）显示成「刚刚」，不要显示负数。
  if (diffSeconds < 60) {
    return {key: 'common.date.justNow', params: {}};
  }

  const minutes = Math.floor(diffSeconds / 60);
  if (minutes < 60) {
    return {key: 'common.date.minutesAgo', params: {count: minutes}};
  }

  const hours = Math.floor(minutes / 60);
  if (hours < 24) {
    return {key: 'common.date.hoursAgo', params: {count: hours}};
  }

  const days = Math.floor(hours / 24);
  if (days < 30) {
    return {key: 'common.date.daysAgo', params: {count: days}};
  }

  const months = Math.floor(days / 30);
  if (months < 12) {
    return {key: 'common.date.monthsAgo', params: {count: months}};
  }

  return {
    key: 'common.date.yearsAgo',
    params: {count: Math.floor(months / 12)},
  };
}

// 表单：datetime-local ↔ RFC 3339（带偏移量）

/** 取某个时刻在指定时区里的墙上时间（用于给 <input type="datetime-local"> 赋值）。 */
export function toDatetimeLocalValue(
  instant: string,
  timeZone?: string,
): string {
  const date = new Date(instant);
  if (Number.isNaN(date.getTime())) {
    return '';
  }

  const options: Intl.DateTimeFormatOptions = {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  };
  if (timeZone) {
    options.timeZone = timeZone;
  }

  const parts = new Intl.DateTimeFormat('en-CA', options).formatToParts(date);
  const get = (type: Intl.DateTimeFormatPartTypes): string =>
    parts.find(part => part.type === type)?.value ?? '';

  // en-CA 的 hour 在 24 小时制下可能是 "24"，归一化成 "00"。
  const hour = get('hour') === '24' ? '00' : get('hour');
  return `${get('year')}-${get('month')}-${get('day')}T${hour}:${get('minute')}`;
}

/** 当前时区相对 UTC 的偏移分钟数（东八区为 +480）。 */
export function currentOffsetMinutes(at: Date = new Date()): number {
  return -at.getTimezoneOffset();
}

/** 把 offset 分钟数格式化成 `+08:00` / `-05:30`。 */
export function formatOffset(offsetMinutes: number): string {
  const sign = offsetMinutes >= 0 ? '+' : '-';
  const absolute = Math.abs(offsetMinutes);
  const hours = String(Math.floor(absolute / 60)).padStart(2, '0');
  const minutes = String(absolute % 60).padStart(2, '0');
  return `${sign}${hours}:${minutes}`;
}

/**
 * 把 `datetime-local` 的值（`2026-11-01T08:00`）转成后端要求的 RFC 3339 + 偏移量。
 *
 * 裸时间会被后端以 422 拒绝，所以这一步是必需的。
 * 偏移量按**该日期在用户本机时区**的实际偏移计算，夏令时切换日也正确。
 */
export function datetimeLocalToRfc3339(value: string): string {
  const clock = parseWallClock(value);
  if (!clock) {
    throw new RangeError(`[datetime] 无法解析 datetime-local 值：'${value}'`);
  }
  // 用本地时区解释这个墙上时间，从而得到该时刻的真实偏移（含夏令时）。
  const interpreted = new Date(
    clock.year,
    clock.month - 1,
    clock.day,
    clock.hour,
    clock.minute,
    clock.second,
  );
  const offset = formatOffset(-interpreted.getTimezoneOffset());
  const seconds = String(clock.second).padStart(2, '0');
  return (
    `${clock.year}-${String(clock.month).padStart(2, '0')}-${String(clock.day).padStart(2, '0')}` +
    `T${String(clock.hour).padStart(2, '0')}:${String(clock.minute).padStart(2, '0')}:${seconds}${offset}`
  );
}

/** `datetime-local` 的值是否已经是带偏移量的形式（部分浏览器会直接给出 Z）。 */
export function isRfc3339(value: string): boolean {
  return /(?:Z|[+-]\d{2}:\d{2})$/.test(value.trim());
}

/** 把值规范化成 RFC 3339：已经是带偏移量的就原样返回，裸时间补本地偏移。 */
export function ensureRfc3339(value: string): string {
  return isRfc3339(value) ? value : datetimeLocalToRfc3339(value);
}

/** 归档页用的「YYYY 年 M 月」key 与参数。 */
export function monthKey(
  instant: string,
): {year: number; month: number} | null {
  const clock = parseWallClock(instant) ?? parseWallClock(`${instant}`);
  if (!clock) {
    const date = new Date(instant);
    if (Number.isNaN(date.getTime())) {
      return null;
    }
    return {year: date.getUTCFullYear(), month: date.getUTCMonth() + 1};
  }
  return {year: clock.year, month: clock.month};
}
