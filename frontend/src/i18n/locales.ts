/**
 * 语言常量（**不引入任何语言包 JSON**）。
 *
 * 为什么要单独一个文件：
 * 浏览器端的小脚本（如 search.ts）只需要 `<html lang>`、URL 前缀与 Locale 类型，
 * 如果从 `@/i18n` 导入，就会把 8 个语言包 JSON 全部打进客户端产物（几十 KB）。
 * 这个模块只包含纯常量与类型，被客户端与服务端共用都安全。
 */

export const LOCALES = ['zh-CN', 'en'] as const;
export type Locale = (typeof LOCALES)[number];

export const DEFAULT_LOCALE: Locale = 'zh-CN';

/** Old content without a recorded language uses the site's primary language. */
export function contentLocale(value: string | null | undefined): Locale {
  return value === 'en' ? 'en' : DEFAULT_LOCALE;
}

/** 英文用的 URL 前缀（默认语言不带前缀）。 */
export const LOCALE_PREFIX: Record<Locale, string> = {
  'zh-CN': '',
  en: '/en',
};

/** `<html lang>` 用的值。 */
export const HTML_LANG: Record<Locale, string> = {
  'zh-CN': 'zh-CN',
  en: 'en',
};

/** 语言选择器上的显示名的 i18n key（有意使用各语言自己的写法，不翻译）。 */
export const LOCALE_LABEL_KEY: Record<Locale, string> = {
  'zh-CN': 'common.lang.zhCN',
  en: 'common.lang.en',
};

/** 判断路径属于哪个语言。 */
export function localeFromPath(pathname: string): Locale {
  return pathname === '/en' || pathname.startsWith('/en/')
    ? 'en'
    : DEFAULT_LOCALE;
}

/** 把一条「默认语言路径」转换成目标语言的路径。 */
export function localePath(path: string, locale: Locale): string {
  const normalized = path.startsWith('/') ? path : `/${path}`;
  const prefix = LOCALE_PREFIX[locale];
  if (!prefix) {
    // 反过来：默认语言路径要去掉可能存在的 /en 前缀。
    return normalized === '/en'
      ? '/'
      : normalized.replace(/^\/en(?=\/|$)/, '') || '/';
  }
  if (normalized === '/') {
    return prefix;
  }
  return `${prefix}${normalized}`;
}

/** 生成 hreflang 备用链接（SEO 用）。 */
export function alternateLinks(
  path: string,
  site: string,
): Array<{hreflang: string; href: string}> {
  const base = site.replace(/\/+$/, '');
  return LOCALES.map(locale => ({
    hreflang: HTML_LANG[locale],
    href: `${base}${localePath(path, locale)}`,
  }));
}
