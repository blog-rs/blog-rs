<script setup lang="ts">
/**
 * 独立页面（关于我、友链等）：列表 + 内联 Markdown 编辑器。
 *
 * 契约（API.md §8）：
 * - 列表 `GET /pages`，可按 `status=published|draft` 过滤（游标分页）；
 * - 新建 `POST /pages`，编辑 `PATCH /pages/{slug}`（用 slug 定位，改 slug 后旧地址 301）；
 * - 删除 `DELETE /pages/{slug}`；
 * - 正文以 Markdown 原文保存，读者打开页面时由浏览器渲染。
 *
 * 预览：复用 `@/lib/markdown/preview`。该模块**先整体 HTML 转义**，
 * 再只输出它自己拼装的固定标签，因此 v-html 里不可能出现不可信 HTML
 * （详见 src/lib/markdown/preview.ts 的头部说明）。
 */
import {computed, onMounted, ref} from 'vue';

import {apiFetch} from '@/lib/api/client';
import type {Page} from '@/lib/api/types';
import {renderPreviewMarkdown} from '@/lib/markdown/preview';
import {errorMessage, notify} from '../feedback';
import {t} from '../i18n';
import {usePagedList} from '../usePagedList';

type PageStatus = 'draft' | 'published';

interface PageForm {
  title: string;
  slug: string;
  contentMd: string;
  status: PageStatus;
}

const {
  items,
  loading,
  error,
  hasMore,
  pageIndex,
  canGoPrevious,
  reload,
  next,
  previous,
} = usePagedList<Page>({
  path: '/pages',
  query: () => ({
    status: statusFilter.value === 'all' ? undefined : statusFilter.value,
  }),
});

const statusFilter = ref<'all' | PageStatus>('all');
const activeTab = ref<'write' | 'preview'>('write');
const saving = ref(false);
const busySlug = ref<string | null>(null);

function emptyForm(): PageForm {
  return {title: '', slug: '', contentMd: '', status: 'draft'};
}

const form = ref<PageForm>(emptyForm());
/** 正在编辑的页面原始 slug；null 表示新建。 */
const editingSlug = ref<string | null>(null);

const previewHtml = computed(() => renderPreviewMarkdown(form.value.contentMd));

function startCreate(): void {
  form.value = emptyForm();
  editingSlug.value = null;
  activeTab.value = 'write';
}

function startEdit(page: Page): void {
  form.value = {
    title: page.title,
    slug: page.slug,
    contentMd: page.content_md,
    status: page.status,
  };
  editingSlug.value = page.slug;
  activeTab.value = 'write';
}

async function applyFilter(): Promise<void> {
  startCreate();
  await reload();
}

async function save(): Promise<void> {
  if (saving.value) {
    return;
  }
  saving.value = true;

  const body: Record<string, unknown> = {
    title: form.value.title.trim(),
    content_md: form.value.contentMd,
    status: form.value.status,
  };
  const slug = form.value.slug.trim();
  if (slug.length > 0) {
    body['slug'] = slug;
  }

  try {
    if (editingSlug.value === null) {
      await apiFetch('/pages', {method: 'POST', body});
      notify(t('admin.pages.created'), 'success');
    } else {
      await apiFetch(`/pages/${encodeURIComponent(editingSlug.value)}`, {
        method: 'PATCH',
        body,
      });
      notify(t('admin.pages.saved'), 'success');
    }
    startCreate();
    await reload();
  } catch (err) {
    notify(errorMessage(err, t), 'error');
  } finally {
    saving.value = false;
  }
}

async function remove(page: Page): Promise<void> {
  if (!window.confirm(t('admin.pages.deleteConfirm', {title: page.title}))) {
    return;
  }
  busySlug.value = page.slug;
  try {
    await apiFetch(`/pages/${encodeURIComponent(page.slug)}`, {
      method: 'DELETE',
    });
    notify(t('admin.pages.deleted'), 'success');
    if (editingSlug.value === page.slug) {
      startCreate();
    }
    await reload();
  } catch (err) {
    notify(errorMessage(err, t), 'error');
  } finally {
    busySlug.value = null;
  }
}

onMounted(() => {
  void reload();
});
</script>

<template>
  <section>
    <h1 class="mt-0 text-2xl font-bold">{{ t('admin.pages.title') }}</h1>
    <p class="text-fg-muted">{{ t('admin.pages.subtitle') }}</p>

    <div class="mt-4 grid gap-4 lg:grid-cols-2">
      <!-- 列表 -->
      <div class="card p-4">
        <div class="flex flex-wrap items-end gap-2">
          <label class="admin-field mb-0" for="pages-status-filter">
            <span>{{ t('admin.pages.status') }}</span>
            <select
              id="pages-status-filter"
              v-model="statusFilter"
              class="field"
              data-testid="pages-status-filter"
              @change="applyFilter()"
            >
              <option value="all">{{ t('common.all') }}</option>
              <option value="published">
                {{ t('admin.pages.statusPublished') }}
              </option>
              <option value="draft">{{ t('admin.pages.statusDraft') }}</option>
            </select>
          </label>
          <button
            class="btn"
            type="button"
            :disabled="loading"
            @click="reload()"
          >
            {{ t('common.action.refresh') }}
          </button>
        </div>

        <p v-if="loading" class="mt-3 text-fg-muted">
          {{ t('common.state.loading') }}
        </p>
        <p v-else-if="error" class="admin-error mt-3" role="alert">
          {{ error }}
        </p>
        <p v-else-if="items.length === 0" class="mt-3 text-fg-muted">
          {{ t('admin.pages.empty') }}
        </p>

        <ul v-else class="m-0 mt-3 list-none space-y-2 p-0">
          <li v-for="page in items" :key="page.id" class="admin-page-row">
            <span class="font-medium">{{ page.title }}</span>
            <code>{{ page.slug }}</code>
            <span class="badge">
              {{
                page.status === 'published'
                  ? t('admin.pages.statusPublished')
                  : t('admin.pages.statusDraft')
              }}
            </span>
            <span class="ms-auto flex gap-1">
              <button
                class="btn"
                type="button"
                :aria-label="`${t('admin.pages.edit')} ${page.title}`"
                @click="startEdit(page)"
              >
                {{ t('admin.pages.edit') }}
              </button>
              <button
                class="btn btn-danger"
                type="button"
                :disabled="busySlug === page.slug"
                :aria-label="`${t('admin.pages.delete')} ${page.title}`"
                @click="remove(page)"
              >
                {{ t('admin.pages.delete') }}
              </button>
            </span>
          </li>
        </ul>

        <nav
          v-if="items.length > 0"
          class="mt-3 flex items-center gap-2"
          :aria-label="t('common.pagination.label')"
        >
          <button
            class="btn"
            type="button"
            :disabled="!canGoPrevious || loading"
            @click="previous()"
          >
            {{ t('common.pagination.previous') }}
          </button>
          <span class="text-sm text-fg-muted">{{ pageIndex }}</span>
          <button
            class="btn"
            type="button"
            :disabled="!hasMore || loading"
            @click="next()"
          >
            {{ t('common.pagination.next') }}
          </button>
        </nav>
      </div>

      <!-- 编辑器 -->
      <form class="card p-4" @submit.prevent="save">
        <h2 class="mt-0 text-lg font-semibold">
          {{
            editingSlug === null ? t('admin.pages.new') : t('admin.pages.edit')
          }}
        </h2>

        <label class="admin-field" for="page-title">
          <span>{{ t('admin.pages.titleField') }}</span>
          <input
            id="page-title"
            v-model="form.title"
            class="field"
            type="text"
            required
            data-testid="page-title"
          />
        </label>

        <label class="admin-field" for="page-slug">
          <span>{{ t('admin.pages.slug') }}</span>
          <input
            id="page-slug"
            v-model="form.slug"
            class="field"
            type="text"
            data-testid="page-slug"
          />
        </label>

        <label class="admin-field" for="page-status">
          <span>{{ t('admin.pages.status') }}</span>
          <select
            id="page-status"
            v-model="form.status"
            class="field"
            data-testid="page-status"
          >
            <option value="draft">{{ t('admin.pages.statusDraft') }}</option>
            <option value="published">
              {{ t('admin.pages.statusPublished') }}
            </option>
          </select>
        </label>

        <div class="mt-3 flex gap-1">
          <button
            class="btn"
            type="button"
            :aria-pressed="activeTab === 'write'"
            data-testid="page-tab-write"
            @click="activeTab = 'write'"
          >
            {{ t('admin.editor.tabWrite') }}
          </button>
          <button
            class="btn"
            type="button"
            :aria-pressed="activeTab === 'preview'"
            data-testid="page-tab-preview"
            @click="activeTab = 'preview'"
          >
            {{ t('admin.editor.tabPreview') }}
          </button>
        </div>

        <template v-if="activeTab === 'write'">
          <label class="admin-field" for="page-content">
            <span>{{ t('admin.pages.content') }}</span>
            <textarea
              id="page-content"
              v-model="form.contentMd"
              class="field admin-editor"
              rows="14"
              aria-describedby="page-content-hint"
              data-testid="page-content"
            ></textarea>
          </label>
          <p id="page-content-hint" class="text-sm text-fg-muted">
            {{ t('admin.editor.markdownHint') }}
          </p>
        </template>

        <div v-else class="mt-3">
          <p class="text-sm text-fg-muted">
            {{ t('admin.editor.previewHint') }}
          </p>
          <p v-if="form.contentMd.trim().length === 0" class="text-fg-muted">
            {{ t('admin.editor.previewEmpty') }}
          </p>
          <!--
            预览 HTML 来自 renderPreviewMarkdown：它先对整段输入做 HTML 转义，
            再只生成自己拼装的固定标签/属性，链接协议也经过白名单过滤
            （见 src/lib/markdown/preview.ts）。因此这里 v-html 不存在注入路径。
          -->
          <!-- eslint-disable-next-line vue/no-v-html -- 见上方注释：HTML 来自自研白名单渲染器 -->
          <div v-else class="admin-preview" v-html="previewHtml"></div>
        </div>

        <div class="mt-3 flex flex-wrap gap-2">
          <button
            class="btn btn-primary"
            type="submit"
            :disabled="saving || form.title.trim().length === 0"
            data-testid="page-save"
          >
            {{ saving ? t('common.state.saving') : t('admin.pages.save') }}
          </button>
          <button
            v-if="editingSlug !== null"
            class="btn"
            type="button"
            @click="startCreate()"
          >
            {{ t('common.action.cancel') }}
          </button>
        </div>
      </form>
    </div>
  </section>
</template>

<style scoped>
.admin-field {
  display: block;
  margin-block: 0.75rem;
}

.admin-field > span {
  display: block;
  margin-block-end: 0.25rem;
  font-size: 0.9rem;
}

.admin-error {
  color: var(--danger);
  margin-block: 0.5rem;
}

.admin-page-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.5rem;
  font-size: 0.925rem;
}

.admin-editor {
  font-family: var(--font-mono);
  font-size: 0.9rem;
}

.admin-preview {
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 0.75rem;
  background-color: var(--surface-muted);
}
</style>
