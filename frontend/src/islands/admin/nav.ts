/**
 * 后台菜单定义。
 *
 * 权限感知（设计文档 §4.2）：菜单按 `permissions` 渲染，
 * 但**前端隐藏 ≠ 授权**，每个写操作的 403 都必须被正确处理。
 * 权限字符串来自 `GET /users/me` 的 `permissions`。
 */

export interface AdminNavItem {
  /** 相对 /admin 的区段（空串表示仪表盘）。 */
  section: string;
  labelKey: string;
  /** 满足其中任意一个权限即可见；空数组表示所有登录用户可见。 */
  permissions: string[];
}

export interface AdminNavGroup {
  labelKey: string;
  items: AdminNavItem[];
}

export const ADMIN_NAV: AdminNavGroup[] = [
  {
    labelKey: 'admin.nav.sectionContent',
    items: [
      {section: '', labelKey: 'admin.nav.dashboard', permissions: []},
      {
        section: 'articles',
        labelKey: 'admin.nav.articles',
        permissions: [
          'article:create',
          'article:update:own',
          'article:update:any',
        ],
      },
      {
        // 评论审核只有管理员能用，用 is_admin 守门；这里放一个不会被普通用户满足的串
        section: 'comments',
        labelKey: 'admin.nav.comments',
        permissions: ['__admin__'],
      },
      {
        section: 'media',
        labelKey: 'admin.nav.media',
        permissions: ['article:create'],
      },
      {
        // 分类管理只有管理员（is_admin）才能访问
        section: 'categories',
        labelKey: 'admin.nav.categories',
        permissions: ['__admin__'],
      },
      {
        section: 'pages',
        labelKey: 'admin.nav.pages',
        permissions: ['__admin__'],
      },
    ],
  },
  {
    labelKey: 'admin.nav.sectionPeople',
    items: [
      {
        section: 'users',
        labelKey: 'admin.nav.users',
        permissions: ['__admin__'],
      },
    ],
  },
  {
    labelKey: 'admin.nav.sectionSystem',
    items: [
      {
        section: 'settings',
        labelKey: 'admin.nav.settings',
        permissions: ['__admin__'],
      },
      {
        section: 'alerts',
        labelKey: 'admin.nav.alerts',
        permissions: ['__admin__'],
      },
      {
        section: 'audit',
        labelKey: 'admin.nav.audit',
        permissions: ['__admin__'],
      },
      {section: 'profile', labelKey: 'admin.nav.profile', permissions: []},
    ],
  },
];
