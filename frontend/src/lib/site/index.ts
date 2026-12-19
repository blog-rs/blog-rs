/**
 * 站点级数据（标题、导航等）。
 *
 * 构建期只抓一次，之后在页面之间复用（Astro 构建是单进程多页面）。
 */

import {getContentSource} from '../content';
import type {PublicSiteInfo} from '../api/types';
import {resolveSiteUrl} from '../config/build-env.mjs';

let cached: Promise<PublicSiteInfo> | null = null;

/** 取站点公开信息（构建期缓存）。 */
export function getSiteInfo(): Promise<PublicSiteInfo> {
  if (!cached) {
    cached = getContentSource()
      .then(source => source.getSiteInfo())
      .then(info => ({...info, baseUrl: resolveSiteUrl()}));
  }
  return cached;
}

/** 导航项（路径都是「默认语言」形式，渲染时再按语言加前缀）。 */
export interface NavItem {
  href: string;
  labelKey: string;
}

export const PRIMARY_NAV: NavItem[] = [
  {href: '/', labelKey: 'common.nav.home'},
  {href: '/articles', labelKey: 'common.nav.articles'},
  {href: '/categories', labelKey: 'common.nav.categories'},
  {href: '/archive', labelKey: 'common.nav.archive'},
  {href: '/search', labelKey: 'common.nav.search'},
];

/** 去掉语言前缀，得到「默认语言路径」，便于在两个语言之间互转。 */
export function normalizePath(pathname: string): string {
  const withoutPrefix = pathname.replace(/^\/en(?=\/|$)/, '');
  const normalized = withoutPrefix.startsWith('/')
    ? withoutPrefix
    : `/${withoutPrefix}`;
  return normalized === '' ? '/' : normalized;
}
