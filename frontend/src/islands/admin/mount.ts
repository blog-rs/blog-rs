/**
 * 后台 SPA 的挂载入口。
 *
 * 由 AdminLayout.astro 里的 `<script>`（Astro 会打包成外部文件）调用，
 * **不使用 `client:*` 岛屿指令**：那会把 Astro 的注水运行时内联进 HTML，
 * 而网关注入的 CSP 是 `script-src 'self'`（不允许内联脚本）。
 */
import {createApp} from 'vue';

import AdminApp from './AdminApp.vue';
import {adminLocale} from './i18n';

/** 挂载后台应用。重复调用是安全的（幂等）。 */
export function mountAdminApp(): void {
  const root = document.getElementById('admin-root');
  if (!root || root.dataset['mounted'] === 'true') {
    return;
  }
  root.dataset['mounted'] = 'true';
  root.dataset['locale'] = adminLocale;

  createApp(AdminApp).mount(root);
}

if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', mountAdminApp, {once: true});
} else {
  mountAdminApp();
}
