<script setup lang="ts">
/**
 * 仪表盘：站点概况 + 未处理告警 + 待审评论 + 未映射的后端错误类型。
 *
 * 设计文档 §5.1 第 4 条要求：未知 `problem.type` 在生产模式下计入本地计数器，
 * 并在 /admin 显示 —— 这样后端新增了错误类型而前端没跟上时能被发现。
 *
 * 权限：告警需要 `setting:read`；评论数需要 `comment:delete:any`；
 * 文章列表需要任意 article 权限。缺少权限的区块不请求（后端会 403）。
 */
import {onMounted} from 'vue';

import {useAsync} from '../feedback';
import {t} from '../i18n';
import {adminHref} from '../router';
import {can, canAny, session} from '../session';
import {getUnknownProblemTypes} from '@/lib/problem';
import {apiFetch, apiFetchWithMeta} from '@/lib/api/client';
import type {Alert, ArticleSummary, PageMeta} from '@/lib/api/types';

const alerts = useAsync<Alert[]>(async () => {
  const result = await apiFetch<Alert[]>('/alerts', {
    query: {resolved: 'false', page_size: 5},
  });
  return result ?? [];
}, t);

const recentArticles = useAsync<ArticleSummary[]>(async () => {
  const result = await apiFetch<ArticleSummary[]>('/articles', {
    query: {page_size: 5, sort: 'updated_at:desc'},
  });
  return result ?? [];
}, t);

const pendingComments = useAsync<{count: number; hasMore: boolean}>(
  async () => {
    const result = await apiFetchWithMeta<unknown[]>('/comments', {
      query: {status: 'pending', page_size: 1},
    });
    const meta = result.meta as unknown as PageMeta;
    return {
      count: Array.isArray(result.data) ? result.data.length : 0,
      hasMore: meta.has_more === true,
    };
  },
  t,
);

// 本地登记的未映射 problem.type（开发期 console.warn，这里也能看到）
const unknownProblems = getUnknownProblemTypes();

onMounted(async () => {
  const tasks: Array<Promise<void>> = [recentArticles.reload()];
  if (can('setting:read')) {
    tasks.push(alerts.reload());
  }
  if (canAny(['comment:delete:any', 'article:moderate'])) {
    tasks.push(pendingComments.reload());
  }
  await Promise.all(tasks);
});
</script>

<template>
  <section>
    <h1 class="mt-0 text-2xl font-bold">{{ t('admin.dashboard.title') }}</h1>
    <p class="text-fg-muted">
      {{
        t('admin.dashboard.welcome', {
          name: session.user?.display_name || session.user?.username || '',
        })
      }}
      · {{ t('admin.dashboard.subtitle') }}
    </p>

    <!-- 快捷操作（按权限显示） -->
    <h2 class="mt-6 text-lg font-semibold">
      {{ t('admin.dashboard.quickActions') }}
    </h2>
    <p class="flex flex-wrap gap-2">
      <a
        v-if="canAny(['article:create'])"
        class="btn btn-primary"
        :href="adminHref('articles/new')"
        data-testid="dashboard-new-article"
      >
        {{ t('admin.dashboard.newArticle') }}
      </a>
      <a
        v-if="canAny(['comment:delete:any', 'article:moderate'])"
        class="btn"
        :href="adminHref('comments')"
      >
        {{ t('admin.dashboard.reviewComments') }}
      </a>
      <a v-if="can('setting:read')" class="btn" :href="adminHref('alerts')">
        {{ t('admin.dashboard.viewAllAlerts') }}
      </a>
    </p>

    <div class="mt-6 grid gap-4 lg:grid-cols-2">
      <!-- 未处理告警 -->
      <section
        v-if="can('setting:read')"
        class="card p-4"
        aria-labelledby="dash-alerts"
      >
        <h2 id="dash-alerts" class="mt-0 text-lg font-semibold">
          {{ t('admin.dashboard.unresolvedAlerts') }}
        </h2>
        <p v-if="alerts.loading.value" class="text-fg-muted">
          {{ t('common.state.loading') }}
        </p>
        <p v-else-if="alerts.error.value" class="text-danger" role="alert">
          {{ alerts.error.value }}
        </p>
        <p
          v-else-if="(alerts.data.value ?? []).length === 0"
          class="text-fg-muted"
        >
          {{ t('admin.dashboard.noAlerts') }}
        </p>
        <ul v-else class="m-0 list-none space-y-2 p-0">
          <li v-for="alert in alerts.data.value ?? []" :key="alert.id">
            <span class="badge" :data-severity="alert.severity">
              {{
                alert.severity === 'critical'
                  ? t('admin.alerts.severityCritical')
                  : alert.severity === 'warning'
                    ? t('admin.alerts.severityWarning')
                    : t('admin.alerts.severityInfo')
              }}
            </span>
            <span class="ms-2">{{ alert.subject }}</span>
          </li>
        </ul>
      </section>

      <!-- 待审评论 -->
      <section
        v-if="canAny(['comment:delete:any', 'article:moderate'])"
        class="card p-4"
        aria-labelledby="dash-comments"
      >
        <h2 id="dash-comments" class="mt-0 text-lg font-semibold">
          {{ t('admin.dashboard.statsPending') }}
        </h2>
        <p v-if="pendingComments.loading.value" class="text-fg-muted">
          {{ t('common.state.loading') }}
        </p>
        <p
          v-else-if="pendingComments.error.value"
          class="text-danger"
          role="alert"
        >
          {{ pendingComments.error.value }}
        </p>
        <p v-else class="text-2xl font-semibold">
          {{ pendingComments.data.value?.count ?? 0 }}
          <span
            v-if="pendingComments.data.value?.hasMore"
            class="text-sm text-fg-muted"
            >+</span
          >
        </p>
      </section>

      <!-- 最近文章 -->
      <section class="card p-4" aria-labelledby="dash-articles">
        <h2 id="dash-articles" class="mt-0 text-lg font-semibold">
          {{ t('admin.dashboard.recentArticles') }}
        </h2>
        <p v-if="recentArticles.loading.value" class="text-fg-muted">
          {{ t('common.state.loading') }}
        </p>
        <p
          v-else-if="recentArticles.error.value"
          class="text-danger"
          role="alert"
        >
          {{ recentArticles.error.value }}
        </p>
        <ul v-else class="m-0 list-none space-y-1 p-0">
          <li
            v-for="article in recentArticles.data.value ?? []"
            :key="article.id"
          >
            <a :href="adminHref('articles/edit', {slug: article.slug})">{{
              article.title
            }}</a>
            <span class="badge ms-2">{{ article.status }}</span>
          </li>
        </ul>
      </section>

      <!-- 未映射的后端错误类型 -->
      <section class="card p-4" aria-labelledby="dash-problems">
        <h2 id="dash-problems" class="mt-0 text-lg font-semibold">
          {{ t('admin.dashboard.unknownProblemsTitle') }}
        </h2>
        <p class="text-fg-muted">
          {{ t('admin.dashboard.unknownProblemsDescription') }}
        </p>
        <p v-if="unknownProblems.length === 0" class="text-fg-muted">
          {{ t('admin.dashboard.unknownProblemsEmpty') }}
        </p>
        <ul v-else class="m-0 list-none space-y-1 p-0">
          <li v-for="problem in unknownProblems" :key="problem.type">
            <code>{{ problem.type }}</code> × {{ problem.count }}
          </li>
        </ul>
      </section>
    </div>
  </section>
</template>
