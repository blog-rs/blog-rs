/**
 * 极简客户端路由。
 *
 * 为什么不用 vue-router：
 * - 后台入口在构建期已经预渲染成独立 HTML，路由只需要在**已存在的路径**之间跳转；
 * - 不引入额外依赖（体积预算 250 KB gzip 虽然够，但没必要）；
 * - 只需要三件事：读当前路径、pushState 跳转、响应浏览器前进/后退。
 */

import {reactive, readonly} from 'vue';

import {
  ADMIN_BASE,
  ADMIN_SECTIONS,
  type AdminViewName,
  sectionFromPath,
  viewFromSection,
} from '@/lib/admin/routes';

interface RouteState {
  /** 去掉 /admin 前缀的区段。 */
  section: string;
  /** 对应的视图名。 */
  view: AdminViewName;
  /** 完整 pathname。 */
  path: string;
  /** 查询串参数。 */
  query: URLSearchParams;
}

function readRoute(): RouteState {
  if (typeof window === 'undefined') {
    return {
      section: '',
      view: 'dashboard',
      path: ADMIN_BASE,
      query: new URLSearchParams(),
    };
  }
  const section = sectionFromPath(window.location.pathname);
  return {
    section,
    view: viewFromSection(section),
    path: window.location.pathname,
    query: new URLSearchParams(window.location.search),
  };
}

const state = reactive<RouteState>(readRoute());

/** 响应式路由状态（只读）。 */
export const route = readonly(state);

/** 是否已经初始化了 popstate 监听。 */
let listening = false;

/** 跳转到后台内部路径（会 pushState，不整页刷新）。 */
export function navigate(to: string, options: {replace?: boolean} = {}): void {
  const target = to.startsWith('/') ? to : `${ADMIN_BASE}/${to}`;
  if (options.replace) {
    window.history.replaceState({}, '', target);
  } else {
    window.history.pushState({}, '', target);
  }
  refreshRoute();
}

/** 重新读取当前路径（pushState 之后或 popstate 时调用）。 */
export function refreshRoute(): void {
  const next = readRoute();
  state.section = next.section;
  state.view = next.view;
  state.path = next.path;
  state.query = next.query;
}

/** 挂载浏览器前进/后退监听。 */
export function startRouteListener(): void {
  if (listening || typeof window === 'undefined') {
    return;
  }
  listening = true;
  window.addEventListener('popstate', refreshRoute);
}

/** 生成后台链接（模板里用 :href）。 */
export function adminHref(
  section: string,
  params?: Record<string, string>,
): string {
  const base = section ? `${ADMIN_BASE}/${section}` : ADMIN_BASE;
  if (!params) {
    return base;
  }
  const search = new URLSearchParams(params).toString();
  return search ? `${base}?${search}` : base;
}

/** Return to an existing admin section or the public article that requested sign-in. */
export function finishLogin(): void {
  const next = route.query.get('next');
  if (next && /^\/(?:admin(?:[/?#]|$)|(?:en\/)?articles\/)/.test(next)) {
    const url = new URL(next, window.location.origin);
    if (url.origin === window.location.origin) {
      if (/^\/(?:en\/)?articles\/[^/]+\/?$/.test(url.pathname)) {
        window.location.replace(url.href);
        return;
      }
      const pathname = url.pathname.replace(/\/$/, '');
      if (
        ADMIN_SECTIONS.some(
          section => section !== 'login' && adminHref(section) === pathname,
        )
      ) {
        navigate(`${url.pathname}${url.search}${url.hash}`, {replace: true});
        return;
      }
    }
  }
  navigate(adminHref(''), {replace: true});
}
