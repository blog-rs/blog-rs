/**
 * 后台路由表（构建期与客户端共用的唯一来源）。
 *
 * 设计文档 §4.2 要求「每个后台入口都预渲染成独立 HTML 入口」，好处是不需要
 * 网关配置 SPA fallback（静态托管最怕的深链接 404 被绕开）。
 *
 * ⚠ 与设计文档的一处**必须说明的偏离**：
 * 设计里写的是 `/admin/articles/{id}`，但产物是纯静态目录，
 * 文章的 id 是运行期才存在的（构建时无法枚举所有 id），静态构建**不可能**
 * 为任意 id 预渲染 HTML。因此这里改为：
 *   - 按「区段」预渲染入口（/admin/articles、/admin/articles/edit …）；
 *   - 具体资源用查询串指向同一入口（/admin/articles/edit?id=xxx）。
 * 好处是深链接依然是「已存在的静态页 + query」，任何静态服务器都能直接服务，
 * 不需要 SPA fallback；代价只是 URL 形状与设计稿略有差别。
 */

/** 所有会被预渲染成 HTML 壳的后台路径（相对 /admin）。 */
export const ADMIN_SECTIONS = [
  '', // /admin
  'login',
  'articles',
  'articles/new',
  'articles/edit',
  'comments',
  'media',
  'categories',
  'pages',
  'users',
  'users/edit',
  'settings',
  'alerts',
  'audit',
  'profile',
] as const;

export type AdminSection = (typeof ADMIN_SECTIONS)[number] | string;

/** 后台默认基路径。 */
export const ADMIN_BASE = '/admin';

/** 从 pathname 取出区段（去掉 /admin 前缀与尾斜杠）。 */
export function sectionFromPath(pathname: string): string {
  let path = pathname;
  // 支持站点部署在子路径下（例如 /blog/admin/...）。
  const index = path.lastIndexOf(ADMIN_BASE);
  if (index >= 0) {
    path = path.slice(index + ADMIN_BASE.length);
  }
  path = path.replace(/^\/+/, '').replace(/\/+$/, '');
  return path;
}

/** 区段 → 视图名（客户端路由用）。 */
export type AdminViewName =
  | 'dashboard'
  | 'login'
  | 'articles'
  | 'article-new'
  | 'article-edit'
  | 'comments'
  | 'media'
  | 'categories'
  | 'pages'
  | 'users'
  | 'user-edit'
  | 'settings'
  | 'alerts'
  | 'audit'
  | 'profile'
  | 'not-found';

const SECTION_TO_VIEW: Record<string, AdminViewName> = {
  '': 'dashboard',
  login: 'login',
  articles: 'articles',
  'articles/new': 'article-new',
  'articles/edit': 'article-edit',
  comments: 'comments',
  media: 'media',
  categories: 'categories',
  pages: 'pages',
  users: 'users',
  'users/edit': 'user-edit',
  settings: 'settings',
  alerts: 'alerts',
  audit: 'audit',
  profile: 'profile',
};

/** 区段 → 视图。未知区段回退到 not-found（界面自己的 404）。 */
export function viewFromSection(section: string): AdminViewName {
  return Object.hasOwn(SECTION_TO_VIEW, section)
    ? SECTION_TO_VIEW[section]!
    : 'not-found';
}

/** Keep pre-rendered titles and SPA navigation in sync. */
export function adminTitle(
  view: AdminViewName,
  t: (key: string) => string,
): string {
  const overrides: Partial<Record<AdminViewName, string>> = {
    'article-new': 'admin.editor.newTitle',
    'article-edit': 'admin.editor.editTitle',
    'user-edit': 'admin.users.title',
    'not-found': 'admin.state.notFoundTitle',
  };
  const label = t(overrides[view] ?? `admin.${view}.title`);
  return `${label}${t('common.site.titleSeparator')}${t('admin.app.title')}`;
}
