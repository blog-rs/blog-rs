import {createHash} from 'node:crypto';
import {type Locale, localePath} from '@/i18n/locales';

export const THEME_CREDIT_URL =
  'https://github.com/jerryc127/hexo-theme-butterfly';

export function outboundKey(destination: string): string {
  return createHash('sha256').update(destination).digest('hex').slice(0, 32);
}

export function outboundConfirmationPath(
  destination: string,
  locale: Locale,
): string {
  return localePath(`/out/${outboundKey(destination)}`, locale);
}
