/**
 * 后台的 i18n 绑定。
 *
 * 界面语言来自 `<html lang>`（由 AdminLayout 依据路由设置），这样中英文两套
 * 后台入口共用同一份组件代码，不需要在组件里传 locale。
 */

import {
  DEFAULT_LOCALE,
  type Locale,
  type TranslateParams,
  createTranslator,
} from '@/i18n';

function detectLocale(): Locale {
  if (typeof document === 'undefined') {
    return DEFAULT_LOCALE;
  }
  const fromHtml = document.documentElement.lang;
  if (fromHtml === 'en') {
    return 'en';
  }
  const root = document.getElementById('admin-root');
  const fromData = root?.dataset['locale'];
  return fromData === 'en' ? 'en' : DEFAULT_LOCALE;
}

export const adminLocale: Locale = detectLocale();

const translator = createTranslator(adminLocale);

/** 后台文案函数（组件里统一用它，禁止硬编码文案）。 */
export function t(key: string, params?: TranslateParams): string {
  return translator.t(key, params);
}
