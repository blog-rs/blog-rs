/**
 * i18n 运行时（零依赖，构建期与浏览器通用）。
 *
 * 规则（frontend-design.md §8）：
 * - 语言：`zh-CN`（默认，不带前缀）与 `en`（`/en/*` 前缀）；
 * - 语言包是纯 JSON，按命名空间拆分（common / blog / admin / errors）；
 * - **组件里禁止硬编码界面文案**；
 * - 缺 key 时回退到默认语言，并在开发模式告警 —— 这条有专门的单测（§7 用例 4）。
 *
 * 内容语言 ≠ 界面语言：文章正文由作者决定，前端不翻译。
 */

import adminEn from './en/admin.json';
import blogEn from './en/blog.json';
import commonEn from './en/common.json';
import errorsEn from './en/errors.json';
import {DEFAULT_LOCALE, type Locale} from './locales';
import {lookupWithFallback} from './resolve';
import adminZh from './zh-CN/admin.json';
import blogZh from './zh-CN/blog.json';
import commonZh from './zh-CN/common.json';
import errorsZh from './zh-CN/errors.json';

// 语言常量放在 ./locales（不含 JSON），供客户端小脚本单独引用；
// 这里统一再导出，服务端代码只用 `@/i18n` 就够了。
export * from './locales';
export {DEFAULT_LOCALE, LOCALES, type Locale} from './locales';

type Messages = Record<string, string>;

/** 把嵌套 JSON 拍平成 `a.b.c` → string。 */
function flatten(input: unknown, prefix = '', out: Messages = {}): Messages {
  if (input === null || typeof input !== 'object') {
    return out;
  }
  for (const [key, value] of Object.entries(input as Record<string, unknown>)) {
    const path = prefix ? `${prefix}.${key}` : key;
    if (value !== null && typeof value === 'object') {
      flatten(value, path, out);
    } else if (typeof value === 'string') {
      out[path] = value;
    }
  }
  return out;
}

/** 四个命名空间合并成一张扁平的 key → 文案表。 */
const MESSAGES: Record<Locale, Messages> = {
  'zh-CN': {
    ...flatten(commonZh, 'common'),
    ...flatten(blogZh, 'blog'),
    ...flatten(adminZh, 'admin'),
    ...flatten(errorsZh, 'errors'),
  },
  en: {
    ...flatten(commonEn, 'common'),
    ...flatten(blogEn, 'blog'),
    ...flatten(adminEn, 'admin'),
    ...flatten(errorsEn, 'errors'),
  },
};

// 缺 key 记录（开发模式告警 + 单测断言 + /admin 仪表盘可见）

const missingKeys = new Map<
  string,
  {locale: Locale; key: string; count: number}
>();

/** 记录一次缺 key，并在开发模式告警。 */
function reportMissingKey(locale: Locale, key: string): void {
  const id = `${locale}:${key}`;
  const existing = missingKeys.get(id);
  if (existing) {
    existing.count += 1;
  } else {
    missingKeys.set(id, {locale, key, count: 1});
  }

  if (isDev()) {
    console.warn(
      `[i18n] 缺少文案 key '${key}'（语言 ${locale}），已回退到默认语言 ${DEFAULT_LOCALE}。` +
        '请补齐 src/i18n/<locale>/*.json，不要在组件里硬编码文案。',
    );
  }
}

/** 读取缺 key 快照（测试与后台告警用）。 */
export function getMissingKeys(): Array<{
  locale: Locale;
  key: string;
  count: number;
}> {
  return [...missingKeys.values()].map(info => ({...info}));
}

/** 清空缺 key 记录（单测用）。 */
export function clearMissingKeys(): void {
  missingKeys.clear();
}

/** 某个语言是否有这个 key（语言包一致性测试用）。 */
export function hasKey(locale: Locale, key: string): boolean {
  return key in MESSAGES[locale];
}

/** 某个语言的全部 key（语言包一致性测试用）。 */
export function keysOf(locale: Locale): string[] {
  return Object.keys(MESSAGES[locale]).sort();
}

// 翻译

export type TranslateParams = Record<string, string | number>;

/** 用 `{name}` 占位符插值。 */
function interpolate(template: string, params?: TranslateParams): string {
  if (!params) {
    return template;
  }
  return template.replace(/\{(\w+)\}/g, (match, name: string) => {
    const value = params[name];
    return value === undefined ? match : String(value);
  });
}

/**
 * 翻译。
 *
 * 回退顺序：请求语言 → 默认语言（zh-CN）→ key 本身。
 * 回退到默认语言时会计入缺 key 记录（开发模式 console.warn）。
 */
export function t(
  key: string,
  params?: TranslateParams,
  locale: Locale = DEFAULT_LOCALE,
): string {
  const resolved = lookupWithFallback(MESSAGES, key, locale, DEFAULT_LOCALE);

  if (resolved.value !== null) {
    // 命中的不是请求语言 → 说明这个语言漏翻了，记录并告警。
    if (resolved.fellBack || resolved.missing) {
      reportMissingKey(locale, key);
    }
    return interpolate(resolved.value, params);
  }

  // 两个语言都没有：记录下来并回显 key，便于一眼看出漏翻。
  reportMissingKey(locale, key);
  return key;
}

/** 生成绑定到某个语言的翻译函数（组件与页面里用它，避免到处传 locale）。 */
export function createTranslator(locale: Locale): {
  t: (key: string, params?: TranslateParams) => string;
  locale: Locale;
} {
  return {
    locale,
    t: (key, params) => t(key, params, locale),
  };
}

function isDev(): boolean {
  try {
    return import.meta.env?.DEV ?? process.env['NODE_ENV'] !== 'production';
  } catch {
    return true;
  }
}
