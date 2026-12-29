<script setup lang="ts">
/**
 * 文章列表（含草稿/定时/已发布/已归档）。
 *
 * 契约（API.md §10）：
 * - `GET /articles?status=&category_id=&q=&page_size=&cursor=&sort=`；
 * - 状态机：draft → scheduled → published ⇄ archived；
 *   `PUT /articles/{id}/status` 用 **id**，
 *   `PATCH/DELETE` 用 **slug**；
 * - 可见性：草稿与定时只对作者与 `article:update:any` 可见，其他人拿到 404。
 */
import {onMounted, ref} from 'vue';

import {usePagedList} from '../usePagedList';
import {errorMessage, notify} from '../feedback';
import {t} from '../i18n';
import {adminHref} from '../router';
import {can} from '../session';
import {apiFetch, apiFetchAll} from '@/lib/api/client';
import {formatTimeField} from '@/lib/datetime';
import type {ArticleStatus, ArticleSummary, Category} from '@/lib/api/types';

const status = ref<ArticleStatus | ''>('');
const categoryId = ref('');
const query = ref('');
const categories = ref<Category[]>([]);
const busyId = ref<string | null>(null);

const list = usePagedList<ArticleSummary>({
  path: '/articles',
  pageSize: 20,
  query: () => ({
    ...(status.value ? {status: status.value} : {}),
    ...(categoryId.value ? {category_id: categoryId.value} : {}),
    ...(query.value.trim() ? {q: query.value.trim()} : {}),
    sort: 'updated_at:desc',
  }),
});

const STATUS_OPTIONS: Array<{value: ArticleStatus; labelKey: string}> = [
  {value: 'draft', labelKey: 'admin.articles.statusDraft'},
  {value: 'pending', labelKey: 'admin.articles.statusPending'},
  {value: 'scheduled', labelKey: 'admin.articles.statusScheduled'},
  {value: 'published', labelKey: 'admin.articles.statusPublished'},
  {value: 'archived', labelKey: 'admin.articles.statusArchived'},
];

function statusLabel(value: string): string {
  switch (value) {
    case 'draft':
      return t('admin.articles.statusDraft');
    case 'pending':
      return t('admin.articles.statusPending');
    case 'scheduled':
      return t('admin.articles.statusScheduled');
    case 'published':
      return t('admin.articles.statusPublished');
    case 'archived':
      return t('admin.articles.statusArchived');
    default:
      return value;
  }
}

async function loadCategories(): Promise<void> {
  try {
    categories.value = await apiFetchAll<Category>('/categories');
  } catch {
    // 分类只是筛选辅助，失败不阻塞列表。
    categories.value = [];
  }
}

/** 状态流转。只有拿到对应权限才显示按钮，服务端 403 仍是权威。 */
async function runAction(
  article: ArticleSummary,
  action: 'publish' | 'archive',
): Promise<void> {
  const confirmKey =
    action === 'publish'
      ? 'admin.articles.publishConfirm'
      : 'admin.articles.archiveConfirm';
  if (!window.confirm(t(confirmKey, {title: article.title}))) {
    return;
  }

  busyId.value = article.id;
  try {
    await apiFetch(`/articles/${article.id}/status`, {
      method: 'PUT',
      body: {
        expected_status:
          action === 'publish' && article.status === 'pending'
            ? 'pending'
            : undefined,
        status:
          action === 'archive'
            ? 'archived'
            : article.status === 'pending'
              ? 'approved'
              : 'published',
      },
    });
    notify(
      action === 'publish'
        ? t('admin.articles.published')
        : t('admin.articles.archived'),
      'success',
    );
    await list.reload();
  } catch (error) {
    notify(errorMessage(error, t), 'error');
  } finally {
    busyId.value = null;
  }
}

async function remove(article: ArticleSummary): Promise<void> {
  if (
    !window.confirm(t('admin.articles.deleteConfirm', {title: article.title}))
  ) {
    return;
  }
  busyId.value = article.id;
  try {
    await apiFetch(`/articles/${article.slug}`, {method: 'DELETE'});
    notify(t('admin.articles.deleted'), 'success');
    await list.reload();
  } catch (error) {
    notify(errorMessage(error, t), 'error');
  } finally {
    busyId.value = null;
  }
}

async function applyFilters(): Promise<void> {
  await list.reload();
}

onMounted(async () => {
  await Promise.all([list.reload(), loadCategories()]);
});
</script>

<template>
  <section>
    <header class="mb-4 flex flex-wrap items-center gap-3">
      <div>
        <h1 class="m-0 text-2xl font-bold">{{ t('admin.articles.title') }}</h1>
        <p class="m-0 text-fg-muted">{{ t('admin.articles.subtitle') }}</p>
      </div>
      <a
        v-if="can('article:create')"
        class="btn btn-primary ms-auto"
        :href="adminHref('articles/new')"
        data-testid="articles-new"
      >
        {{ t('admin.articles.new') }}
      </a>
    </header>

    <form
      class="card mb-4 flex flex-wrap items-end gap-3 p-4"
      @submit.prevent="applyFilters"
    >
      <label class="admin-inline-field">
        <span>{{ t('admin.articles.filterStatus') }}</span>
        <select
          v-model="status"
          class="field"
          data-testid="articles-filter-status"
        >
          <option value="">{{ t('admin.articles.statusAll') }}</option>
          <option
            v-for="option in STATUS_OPTIONS"
            :key="option.value"
            :value="option.value"
          >
            {{ t(option.labelKey) }}
          </option>
        </select>
      </label>

      <label class="admin-inline-field">
        <span>{{ t('admin.articles.filterCategory') }}</span>
        <select
          v-model="categoryId"
          class="field"
          data-testid="articles-filter-category"
        >
          <option value="">{{ t('common.all') }}</option>
          <option
            v-for="category in categories"
            :key="category.id"
            :value="category.id"
          >
            {{ category.name }}
          </option>
        </select>
      </label>

      <label class="admin-inline-field admin-inline-field--wide">
        <span>{{ t('admin.articles.filterQuery') }}</span>
        <input
          v-model="query"
          class="field"
          type="search"
          :placeholder="t('admin.articles.filterQueryPlaceholder')"
          data-testid="articles-filter-query"
        />
      </label>

      <button class="btn btn-primary" type="submit">
        {{ t('common.action.apply') }}
      </button>
    </form>

    <p v-if="list.loading.value" class="text-fg-muted" role="status">
      {{ t('common.state.loading') }}
    </p>
    <p v-else-if="list.error.value" class="card p-4 text-danger" role="alert">
      {{ list.error.value }}
    </p>
    <p v-else-if="list.items.value.length === 0" class="card p-4 text-fg-muted">
      {{ t('admin.articles.empty') }}
    </p>

    <div v-else class="card overflow-x-auto">
      <table class="admin-table">
        <caption class="sr-only">
          {{
            t('admin.articles.title')
          }}
        </caption>
        <thead>
          <tr>
            <th scope="col">{{ t('admin.articles.tableTitle') }}</th>
            <th scope="col">{{ t('admin.articles.tableStatus') }}</th>
            <th scope="col">{{ t('admin.articles.tableCategory') }}</th>
            <th scope="col">{{ t('admin.articles.tableUpdatedAt') }}</th>
            <th scope="col">{{ t('admin.articles.tableActions') }}</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="article in list.items.value" :key="article.id">
            <td>
              <a :href="adminHref('articles/edit', {slug: article.slug})">{{
                article.title
              }}</a>
              <div class="text-sm text-fg-muted">{{ article.slug }}</div>
            </td>
            <td>
              <span class="badge">{{ statusLabel(article.status) }}</span>
            </td>
            <td>{{ article.category?.name ?? t('common.none') }}</td>
            <td>
              <time v-if="article.updated_at" :datetime="article.updated_at">{{
                formatTimeField(article, 'updated_at')
              }}</time>
            </td>
            <td class="whitespace-nowrap">
              <a
                class="btn"
                :href="adminHref('articles/edit', {slug: article.slug})"
              >
                {{ t('admin.articles.edit') }}
              </a>
              <button
                v-if="article.status !== 'published' && can('article:publish')"
                class="btn ms-1"
                type="button"
                :disabled="busyId === article.id"
                :data-testid="`article-publish-${article.slug}`"
                @click="runAction(article, 'publish')"
              >
                {{ t('admin.articles.publish') }}
              </button>
              <button
                v-if="article.status === 'published' && can('article:publish')"
                class="btn ms-1"
                type="button"
                :disabled="busyId === article.id"
                @click="runAction(article, 'archive')"
              >
                {{ t('admin.articles.archive') }}
              </button>
              <button
                v-if="can('article:delete:any') || can('article:delete:own')"
                class="btn btn-danger ms-1"
                type="button"
                :disabled="busyId === article.id"
                :data-testid="`article-delete-${article.slug}`"
                @click="remove(article)"
              >
                {{ t('admin.articles.delete') }}
              </button>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <nav
      class="mt-4 flex items-center gap-3"
      :aria-label="t('common.pagination.label')"
    >
      <button
        class="btn"
        type="button"
        :disabled="!list.canGoPrevious.value || list.loading.value"
        @click="list.previous()"
      >
        ← {{ t('common.pagination.previous') }}
      </button>
      <span class="text-sm text-fg-muted">
        {{
          t('common.of', {
            current: list.pageIndex.value,
            total: list.hasMore.value
              ? list.pageIndex.value + 1
              : list.pageIndex.value,
          })
        }}
      </span>
      <button
        class="btn"
        type="button"
        :disabled="!list.hasMore.value || list.loading.value"
        data-testid="articles-next"
        @click="list.next()"
      >
        {{ t('common.pagination.next') }} →
      </button>
    </nav>
  </section>
</template>

<style scoped>
.admin-inline-field {
  display: flex;
  flex-direction: column;
  gap: 0.25rem;
  font-size: 0.85rem;
}

.admin-inline-field--wide {
  min-width: 14rem;
  flex: 1;
}
</style>
