<script setup lang="ts">
/**
 * 后台 SPA 根组件。
 *
 * 设计文档 §4.2：每个后台入口都是构建期预渲染的 HTML 壳，客户端挂载同一个 SPA 岛，
 * 由这里根据当前路径决定渲染哪个视图（见 lib/admin/routes.ts 的说明）。
 *
 * 状态处理：
 * - 未登录 → 登录视图；
 * - 账号被封禁 → 封禁提示页；
 * - 403 two-factor-enrollment-required → 除绑定与登出外不发请求；
 * - 403 email-verification-required → 顶部横幅；
 * - 503 → 站点尚未初始化说明页；
 * - 401 → apiFetch 内部已经做了单飞刷新，刷新失败则回到登录页。
 */
import {computed, onMounted, ref, watchEffect} from 'vue';
import {adminTitle} from '@/lib/admin/routes';

import {
  adminHref,
  finishLogin,
  navigate,
  refreshRoute,
  route,
  startRouteListener,
} from './router';
import {
  canAny,
  clearSession,
  isAdmin,
  loadSession,
  session,
  setExpiredHandler,
} from './session';
import {dismiss, errorMessage, notices, notify} from './feedback';
import {ADMIN_NAV} from './nav';
import {t} from './i18n';
import {apiFetch} from '@/lib/api/client';

import LoginView from './views/LoginView.vue';
import BanView from './views/BanView.vue';
import DashboardView from './views/DashboardView.vue';
import ArticlesView from './views/ArticlesView.vue';
import ArticleEditorView from './views/ArticleEditorView.vue';
import CommentsView from './views/CommentsView.vue';
import MediaView from './views/MediaView.vue';
import CategoriesView from './views/CategoriesView.vue';
import PagesView from './views/PagesView.vue';
import UsersView from './views/UsersView.vue';
import UserEditView from './views/UserEditView.vue';
import ProfileView from './views/ProfileView.vue';
import SettingsView from './views/SettingsView.vue';
import AlertsView from './views/AlertsView.vue';
import AuditView from './views/AuditView.vue';

const loggingOut = ref(false);

watchEffect(() => {
  if (typeof document !== 'undefined') {
    document.title = adminTitle(route.view, t);
  }
});

/** 菜单可见性（隐藏只是体验，服务端 403 才是权威）。 */
const visibleNav = computed(() =>
  ADMIN_NAV.map(group => ({
    labelKey: group.labelKey,
    items: group.items.filter(item => {
      if (item.permissions.includes('__admin__')) {
        return isAdmin.value;
      }
      return canAny(item.permissions);
    }),
  })).filter(group => group.items.length > 0),
);

const views = {
  login: LoginView,
  dashboard: DashboardView,
  articles: ArticlesView,
  'article-new': ArticleEditorView,
  'article-edit': ArticleEditorView,
  comments: CommentsView,
  media: MediaView,
  categories: CategoriesView,
  pages: PagesView,
  users: UsersView,
  'user-edit': UserEditView,
  settings: SettingsView,
  alerts: AlertsView,
  audit: AuditView,
  profile: ProfileView,
  'not-found': null,
};
const viewComponent = computed(() => views[route.view]);

const isNavActive = (section: string): boolean => route.section === section;

async function logout(): Promise<void> {
  loggingOut.value = true;
  try {
    await apiFetch('/auth/sessions/current', {method: 'DELETE'});
    clearSession();
    notify(t('admin.login.loggedOut'), 'success');
    navigate(adminHref('login'), {replace: true});
  } catch (error) {
    notify(errorMessage(error, t), 'error');
  } finally {
    loggingOut.value = false;
  }
}

onMounted(async () => {
  startRouteListener();
  // 会话彻底失效时跳登录页，并把当前路径作为 next 带回。
  setExpiredHandler(() => {
    if (route.view === 'login') {
      return;
    }
    const next = encodeURIComponent(
      window.location.pathname + window.location.search,
    );
    navigate(`${adminHref('login')}?next=${next}`, {replace: true});
    notify(t('admin.login.sessionExpired'), 'error');
  });

  await loadSession();

  // 已登录的访客可直接返回登录链接指定的页面。
  if (session.status === 'authenticated' && route.view === 'login') {
    finishLogin();
  } else {
    refreshRoute();
  }
});
</script>

<template>
  <div class="admin-shell">
    <!-- 全局消息：role=status 让屏幕阅读器也能播报 -->
    <div class="admin-notices" role="status" aria-live="polite">
      <p
        v-for="notice in notices"
        :key="notice.id"
        class="admin-notice"
        :data-kind="notice.kind"
      >
        <span>{{ notice.message }}</span>
        <button
          type="button"
          class="admin-notice__close"
          @click="dismiss(notice.id)"
        >
          {{ t('common.action.close') }}
        </button>
      </p>
    </div>

    <p
      v-if="session.status === 'unknown' || session.loading"
      class="p-8 text-fg-muted"
    >
      {{ t('admin.app.loading') }}
    </p>

    <!-- 站点未初始化（503）：全局拦截，展示说明页 -->
    <section v-else-if="session.siteNotInitialized" class="p-8">
      <h1 class="text-2xl font-bold">
        {{ t('admin.app.notInitialized.title') }}
      </h1>
      <p class="mt-2 text-fg-muted">
        {{ t('admin.app.notInitialized.description') }}
      </p>
      <button class="btn btn-primary mt-4" type="button" @click="loadSession()">
        {{ t('admin.app.notInitialized.retry') }}
      </button>
    </section>

    <!-- 账号被封禁：展示原因与解封时间 -->
    <BanView v-else-if="session.status === 'banned'" />

    <!-- 未登录（或会话失效） -->
    <LoginView
      v-else-if="session.status === 'anonymous' || route.view === 'login'"
    />

    <!-- 强制 2FA 但尚未绑定 -->
    <section v-else-if="session.status === 'enrolled-required'" class="p-8">
      <h1 class="text-2xl font-bold">{{ t('admin.login.enrollmentTitle') }}</h1>
      <p class="mt-2 text-fg-muted">
        {{ t('admin.login.enrollmentDescription') }}
      </p>
      <a class="btn btn-primary mt-4" :href="adminHref('profile')">
        {{ t('admin.login.enrollmentCta') }}
      </a>
    </section>

    <template v-else>
      <header class="admin-header">
        <a class="admin-header__brand" :href="adminHref('')">{{
          t('admin.app.title')
        }}</a>
        <div class="admin-header__right">
          <span class="text-sm text-fg-muted">
            {{ session.user?.display_name || session.user?.username }}
            <span class="badge ms-1">{{ session.user?.group }}</span>
          </span>
          <a class="btn" href="/">{{ t('admin.app.backToSite') }}</a>
          <button
            class="btn"
            type="button"
            :disabled="loggingOut"
            @click="logout"
          >
            {{ t('admin.nav.logout') }}
          </button>
        </div>
      </header>

      <div class="admin-body">
        <nav class="admin-nav" :aria-label="t('admin.nav.label')">
          <template v-for="group in visibleNav" :key="group.labelKey">
            <h2 class="admin-nav__title">{{ t(group.labelKey) }}</h2>
            <ul class="admin-nav__list">
              <li v-for="item in group.items" :key="item.section">
                <a
                  class="admin-nav__link"
                  :href="adminHref(item.section)"
                  :aria-current="isNavActive(item.section) ? 'page' : undefined"
                  :data-active="isNavActive(item.section) ? 'true' : undefined"
                >
                  {{ t(item.labelKey) }}
                </a>
              </li>
            </ul>
          </template>
        </nav>

        <main id="admin-main" class="admin-main">
          <!-- 邮箱未验证：横幅 + 受限操作由服务端 403 兜底 -->
          <p
            v-if="session.emailVerificationRequired"
            class="admin-banner"
            role="alert"
          >
            {{ t('admin.banner.emailVerificationRequired') }}
            <a :href="adminHref('profile')">{{ t('admin.banner.goEnroll') }}</a>
          </p>

          <component :is="viewComponent" v-if="viewComponent" />
          <section v-else>
            <h1>{{ t('common.notFound.title') }}</h1>
            <p>{{ t('common.notFound.description') }}</p>
            <a class="btn" :href="adminHref('')">{{
              t('admin.nav.dashboard')
            }}</a>
          </section>
        </main>
      </div>
    </template>
  </div>
</template>

<style scoped>
.admin-shell {
  min-height: 100dvh;
  display: flex;
  flex-direction: column;
}

.admin-notices {
  position: fixed;
  inset-block-start: 0.75rem;
  inset-inline-end: 0.75rem;
  z-index: 50;
  display: flex;
  flex-direction: column;
  gap: 0.5rem;
  max-width: 26rem;
}

.admin-notice {
  margin: 0;
  padding: 0.5rem 0.75rem;
  border-radius: var(--radius);
  border: 1px solid var(--border);
  background-color: var(--surface);
  box-shadow: var(--shadow);
  display: flex;
  gap: 0.75rem;
  align-items: flex-start;
  font-size: 0.9rem;
}

.admin-notice[data-kind='success'] {
  border-color: var(--success);
}

.admin-notice[data-kind='error'] {
  border-color: var(--danger);
}

.admin-notice__close {
  margin-inline-start: auto;
  border: none;
  background: transparent;
  color: var(--fg-muted);
  cursor: pointer;
  font: inherit;
  font-size: 0.8rem;
}

.admin-header {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.75rem;
  padding: 0.75rem 1rem;
  border-block-end: 1px solid var(--border);
  background-color: var(--surface);
}

.admin-header__brand {
  font-weight: 600;
  text-decoration: none;
  color: var(--fg);
}

.admin-header__right {
  margin-inline-start: auto;
  display: flex;
  align-items: center;
  gap: 0.5rem;
}

.admin-body {
  display: flex;
  flex: 1;
  flex-wrap: wrap;
  align-items: flex-start;
}

.admin-nav {
  flex: 0 0 14rem;
  padding: 1rem;
  border-inline-end: 1px solid var(--border);
  align-self: stretch;
}

.admin-nav__title {
  margin: 1rem 0 0.35rem;
  font-size: 0.75rem;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--fg-muted);
}

.admin-nav__title:first-child {
  margin-block-start: 0;
}

.admin-nav__list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 0.15rem;
}

.admin-nav__link {
  display: block;
  padding: 0.35rem 0.5rem;
  border-radius: var(--radius-sm);
  text-decoration: none;
  color: var(--fg);
  font-size: 0.925rem;
}

.admin-nav__link:hover {
  background-color: var(--surface-muted);
}

.admin-nav__link[data-active='true'] {
  background-color: var(--accent);
  color: var(--accent-fg);
}

.admin-main {
  flex: 1 1 30rem;
  padding: 1.25rem;
  min-width: 0;
}

.admin-banner {
  margin: 0 0 1rem;
  padding: 0.6rem 0.8rem;
  border: 1px solid var(--warning);
  border-radius: var(--radius);
  background-color: var(--surface-muted);
}
</style>
