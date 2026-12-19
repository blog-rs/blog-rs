/**
 * 文案解析（纯函数，便于单测）。
 *
 * 回退顺序：请求语言 → 默认语言（zh-CN）→ 缺失。
 * 把这段逻辑独立出来，是为了能用**合成字典**直接测「缺 key 回退」这条规则，
 * 而不必真的在语言包里挖一个洞（那样会破坏「语言包必须完整」的另一条测试）。
 */

import type {Locale} from './locales';

export type MessageDict = Record<string, string>;

export interface LookupResult {
  /** 命中的文案；完全缺失时为 null。 */
  value: string | null;
  /** 命中的语言（可能不是请求语言，表示发生了回退）。 */
  resolvedLocale: Locale | null;
  /** 是否发生了「回退到默认语言」。 */
  fellBack: boolean;
  /** 两个语言都没有这个 key。 */
  missing: boolean;
}

/**
 * 在字典集合里查 key。
 *
 * @param dicts          语言 → 扁平 key 字典
 * @param key            形如 `common.nav.home`
 * @param locale         请求语言
 * @param defaultLocale  默认语言
 */
export function lookupWithFallback(
  dicts: Partial<Record<Locale, MessageDict>>,
  key: string,
  locale: Locale,
  defaultLocale: Locale,
): LookupResult {
  const primary = dicts[locale]?.[key];
  if (typeof primary === 'string') {
    return {
      value: primary,
      resolvedLocale: locale,
      fellBack: false,
      missing: false,
    };
  }

  if (locale !== defaultLocale) {
    const fallback = dicts[defaultLocale]?.[key];
    if (typeof fallback === 'string') {
      return {
        value: fallback,
        resolvedLocale: defaultLocale,
        fellBack: true,
        missing: false,
      };
    }
  }

  return {value: null, resolvedLocale: null, fellBack: false, missing: true};
}
