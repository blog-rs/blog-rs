/**
 * 公共站点的客户端应用：路由 + 视图渲染（运行时全部走 REST）。
 *
 * 运行时约束：
 * - 所有博客内容都来自 `/api/v1/**`（见 `lib/content/public-client`），页面 HTML 只含外壳；
 * - 只使用浏览器 API，不引用任何 Node 内置模块；
 * - 视图结构对齐 `components/**` 的 Astro 版本，复用 Butterfly 主题样式。
 */

import {localeFromPath} from '@/i18n';
import {
  HOME,
  container,
  failure,
  locale,
  root,
  setBusy,
  updateCanonical,
  viewNotFound,
} from './public-shell';
import {
  viewArchive,
  viewArticleList,
  viewCategories,
  viewCategory,
  viewHome,
  viewSearch,
} from './public-lists';
import {runWhenIdle} from './idle';

/** 站内路径（去掉 /en 前缀）。 */
function stripLocale(pathname: string): string {
  const prefix = locale === 'en' ? '/en' : '';
  const withoutPrefix =
    prefix && pathname.startsWith(prefix)
      ? pathname.slice(prefix.length)
      : pathname;
  const normalized = withoutPrefix.replace(/\/+$/, '');
  return normalized === '' ? '/' : normalized;
}

function syncNav(path: string): void {
  for (const link of document.querySelectorAll<HTMLAnchorElement>(
    '.butterfly-nav a[href]',
  )) {
    const target =
      new URL(link.href, window.location.href).pathname.replace(/\/+$/, '') ||
      '/';
    const current = path.replace(/\/+$/, '') || '/';
    const active =
      target === current ||
      (target !== HOME && current.startsWith(`${target}/`));
    if (active) {
      link.setAttribute('aria-current', 'page');
    } else {
      link.removeAttribute('aria-current');
    }
  }
}

/**
 * 导航图标字体（FontAwesome / NerdFonts）同样是后台加载：
 * 空闲时才注入 `icons.css`，加载完成前图标保持隐藏，避免出现豆腐块。
 */
function scheduleNavIconFonts(): void {
  runWhenIdle(() => {
    if (document.querySelector('link[data-nav-icons]')) {
      return;
    }
    const link = document.createElement('link');
    link.rel = 'stylesheet';
    link.href = '/fonts/navigation/icons.css';
    link.dataset['navIcons'] = 'true';
    const ready = () =>
      document.documentElement.classList.add('nav-icons-ready');
    link.addEventListener('load', ready);
    link.addEventListener('error', ready);
    document.head.append(link);
  }, 2000);
}

function routeSearch(signal: AbortSignal): Promise<void> {
  const params = new URLSearchParams(window.location.search);
  return viewSearch(params.get('q') ?? '', signal);
}

function validRoute([section, slug, extra]: string[]): boolean {
  return (
    !extra &&
    (!slug || ['articles', 'categories', 'pages'].includes(section ?? ''))
  );
}

async function renderRoute(
  [section, slug]: string[],
  signal: AbortSignal,
): Promise<void> {
  switch (section) {
    case undefined:
      return viewHome(signal);
    case 'articles':
      return slug
        ? (await import('./public-reading')).viewArticle(
            decodeURIComponent(slug),
            signal,
          )
        : viewArticleList(signal);
    case 'categories':
      return slug
        ? viewCategory(decodeURIComponent(slug), signal)
        : viewCategories(signal);
    case 'pages':
      return slug
        ? (await import('./public-reading')).viewPage(
            decodeURIComponent(slug),
            signal,
          )
        : viewNotFound();
    case 'archive':
      return viewArchive(signal);
    case 'search':
      return routeSearch(signal);
    default:
      return viewNotFound();
  }
}

let active: AbortController | undefined;

async function route(): Promise<void> {
  active?.abort();
  active = new AbortController();
  const {signal} = active;
  const path = stripLocale(window.location.pathname);
  const segments = path.split('/').filter(Boolean);
  setBusy(true);
  updateCanonical(path);
  try {
    if (!validRoute(segments)) {
      return viewNotFound();
    }
    await renderRoute(segments, signal);
  } catch (error) {
    if (!signal.aborted) {
      container().innerHTML = failure(error);
    }
  } finally {
    if (!signal.aborted) {
      setBusy(false);
      syncNav(path);
    }
  }
}

/**
 * 只有「已知的公共路由」才交给前端路由。
 * 后台（/admin）、外链中转（/out）、RSS/站点地图/静态资源必须走浏览器原生导航，
 * 否则点「管理后台」会被前端路由渲染成 404。
 */
const CLIENT_ROUTES = ['articles', 'categories', 'pages', 'archive', 'search'];
function isClientRoute(url: URL): boolean {
  const path = stripLocale(url.pathname);
  const segments = path.split('/').filter(Boolean);
  if (segments.length === 0) {
    return true;
  }
  return CLIENT_ROUTES.includes(segments[0] ?? '');
}

function shouldIntercept(url: URL): boolean {
  if (url.origin !== window.location.origin) {
    return false;
  }
  if (
    url.hash &&
    url.pathname === location.pathname &&
    url.search === location.search
  ) {
    return false;
  }
  if (localeFromPath(url.pathname) !== locale) {
    return false;
  }
  if (url.pathname.startsWith('/api/') || url.pathname.startsWith('/_astro/')) {
    return false;
  }
  if (!isClientRoute(url)) {
    return false;
  }
  if (/\.(png|jpe?g|webp|svg|css|js|xml|txt|woff2?)$/i.test(url.pathname)) {
    return false;
  }
  return true;
}

document.addEventListener('click', event => {
  const anchor = (event.target as HTMLElement | null)?.closest('a');
  if (
    !anchor ||
    anchor.target === '_blank' ||
    anchor.hasAttribute('download')
  ) {
    return;
  }
  if (event.metaKey || event.ctrlKey || event.shiftKey || event.button !== 0) {
    return;
  }
  const url = new URL(anchor.href, window.location.href);
  if (!shouldIntercept(url)) {
    return;
  }
  event.preventDefault();
  window.history.pushState({}, '', url);
  void route();
  window.scrollTo({top: 0});
});

window.addEventListener('popstate', () => void route());
document.addEventListener('submit', event => {
  const form = event.target;
  if (
    !(form instanceof HTMLFormElement) ||
    !form.matches('[data-search-form]')
  ) {
    return;
  }
  event.preventDefault();
  const value = String(new FormData(form).get('q') ?? '').trim();
  const url = new URL(form.action || location.href);
  if (value) {
    url.searchParams.set('q', value);
  } else {
    url.searchParams.delete('q');
  }
  history.pushState({}, '', url);
  void route();
});
document.addEventListener('click', event => {
  if ((event.target as HTMLElement | null)?.closest('[data-retry]')) {
    void route();
  }
});

root?.querySelector('[data-script-required]')?.remove();
scheduleNavIconFonts();
void route();
