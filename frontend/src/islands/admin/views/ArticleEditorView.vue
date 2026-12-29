<script setup lang="ts">
/**
 * 文章编辑器：草稿 / 定时发布 / 发布 / 归档。
 *
 * 契约（API.md §10、§1.7）：
 * - 新建 `POST /articles`，修改 `PATCH /articles/{slug}`（**用 slug**）；
 * - 状态流转 `PUT /articles/{id}/status`（**用 id**）；
 * - `publish_at` 必须带偏移量，裸时间会被 422 拒绝 → 用
 *   `datetimeLocalToRfc3339()` 做转换（设计文档 §7.4）；
 * - 422 的 `errors[]` 按 field 映射到对应输入框旁。
 *
 * 预览：复用 `lib/markdown/preview.ts` 的安全子集渲染器（先转义再拼标签），
 * 这是设计文档 §10.3 允许的客户端渲染例外，`v-html` 上必须注明来源。
 */
import {computed, onMounted, ref} from 'vue';

import {apiFetch, apiFetchAll} from '@/lib/api/client';
import {ApiError} from '@/lib/api/errors';
import {type Locale, contentLocale} from '@/i18n/locales';
import {datetimeLocalToRfc3339, toDatetimeLocalValue} from '@/lib/datetime';
import {renderPreviewMarkdown} from '@/lib/markdown/preview';
import type {Article, Category, CommentApproval} from '@/lib/api/types';
import {errorMessage, notify} from '../feedback';
import {t} from '../i18n';

import ToggleSwitch from '../components/ToggleSwitch.vue';
import {adminHref, navigate, route} from '../router';
import ArticleEditorActions from '../components/ArticleEditorActions.vue';

const slug = computed(() => route.query.get('slug') ?? '');
const isNew = computed(() => route.view === 'article-new' || !slug.value);

const title = ref('');
const slugInput = ref('');
const summary = ref('');
const contentMd = ref('');
const language = ref<Locale>('zh-CN');
const categoryId = ref('');
const publishAtLocal = ref('');
const allowComment = ref(true);
const approval = ref<CommentApproval>('inherit');

const status = ref<string>('draft');
const articleId = ref<string | null>(null);
const categories = ref<Category[]>([]);
const tab = ref<'write' | 'preview'>('write');
const loading = ref(false);
const saving = ref(false);
const busyAction = ref(false);
const fieldErrors = ref<Record<string, string>>({});
const generalError = ref<string | null>(null);
const timezone = ref(
  typeof Intl !== 'undefined'
    ? Intl.DateTimeFormat().resolvedOptions().timeZone
    : 'UTC',
);

const approvalOptions: Array<{value: CommentApproval; labelKey: string}> = [
  {value: 'inherit', labelKey: 'admin.editor.approvalInherit'},
  {value: 'required', labelKey: 'admin.editor.approvalRequired'},
  {value: 'not_required', labelKey: 'admin.editor.approvalNotRequired'},
];

/** 预览 HTML：来源是 lib/markdown/preview.ts（先对整个输入做 HTML 转义，
 * 再只生成我们自己拼的固定标签，链接协议仅允许 http/https/mailto/相对路径）。 */
const previewHtml = computed(() => renderPreviewMarkdown(contentMd.value));

function applyFieldErrors(error: unknown): void {
  if (error instanceof ApiError) {
    const mapped: Record<string, string> = {};
    for (const [field, message] of Object.entries(error.fieldErrors())) {
      // 后端 message 是英文：这里只用于定位字段，展示时用通用文案。
      mapped[field] = t('errors.fieldInvalid');
      void message;
    }
    fieldErrors.value = mapped;
  }
}

async function loadCategories(): Promise<void> {
  try {
    categories.value = await apiFetchAll<Category>('/categories');
  } catch {
    categories.value = [];
  }
}

function syncSlug(canonical: string): void {
  slugInput.value = canonical;
  if (canonical !== slug.value) {
    navigate(adminHref('articles/edit', {slug: canonical}), {replace: true});
  }
}

async function loadArticle(): Promise<void> {
  if (!slug.value) {
    return;
  }
  loading.value = true;
  generalError.value = null;
  try {
    const article = await apiFetch<Article>(
      `/articles/${encodeURIComponent(slug.value)}`,
    );
    title.value = article.title;
    language.value = contentLocale(article.locale);
    syncSlug(article.slug);
    summary.value = article.summary ?? '';
    contentMd.value = article.content_md;
    categoryId.value = article.category?.id ?? '';
    allowComment.value = article.allow_comment;
    approval.value = article.require_comment_approval;
    status.value = article.status;
    articleId.value = article.id;
    // publish_at（UTC）→ 本机墙上时间，提交时再补回偏移量，保证往返不漂移。
    publishAtLocal.value = article.publish_at
      ? toDatetimeLocalValue(article.publish_at)
      : '';
  } catch (error) {
    generalError.value = errorMessage(error, t);
  } finally {
    loading.value = false;
  }
}

function buildBody(): Record<string, unknown> {
  const body: Record<string, unknown> = {
    title: title.value.trim(),
    locale: language.value,
    summary: summary.value.trim() || null,
    content_md: contentMd.value,
    category_id: categoryId.value || null,
    allow_comment: allowComment.value,
    require_comment_approval: approval.value,
  };
  if (slugInput.value.trim()) {
    body['slug'] = slugInput.value.trim();
  }
  return body;
}

async function save(): Promise<void> {
  fieldErrors.value = {};
  generalError.value = null;

  if (!title.value.trim()) {
    fieldErrors.value = {title: t('admin.editor.requiredTitle')};
    return;
  }
  if (!contentMd.value.trim()) {
    fieldErrors.value = {content_md: t('admin.editor.requiredContent')};
    return;
  }

  saving.value = true;
  try {
    if (isNew.value) {
      const created = await apiFetch<Article>('/articles', {
        method: 'POST',
        body: buildBody(),
      });
      notify(t('admin.editor.created'), 'success');
      // 切到编辑模式，避免重复创建
      navigate(adminHref('articles/edit', {slug: created.slug}), {
        replace: true,
      });
      await loadArticle();
    } else {
      const updated = await apiFetch<Article>(
        `/articles/${encodeURIComponent(slug.value)}`,
        {
          method: 'PATCH',
          body: buildBody(),
        },
      );
      syncSlug(updated.slug);
      status.value = updated.status;
      articleId.value = updated.id;
      notify(t('admin.editor.saved'), 'success');
    }
  } catch (error) {
    applyFieldErrors(error);
    generalError.value = errorMessage(error, t);
  } finally {
    saving.value = false;
  }
}

async function schedule(): Promise<void> {
  if (!articleId.value) {
    generalError.value = t('admin.editor.requiredTitle');
    return;
  }
  if (!publishAtLocal.value) {
    return;
  }

  busyAction.value = true;
  try {
    await apiFetch(`/articles/${articleId.value}/status`, {
      method: 'PUT',
      // 裸时间会被后端 422 拒绝，这里补上本机偏移量。
      body: {
        status: 'scheduled',
        publish_at: datetimeLocalToRfc3339(publishAtLocal.value),
      },
    });
    notify(t('admin.editor.saved'), 'success');
    await loadArticle();
  } catch (error) {
    generalError.value = errorMessage(error, t);
  } finally {
    busyAction.value = false;
  }
}

async function publishNow(): Promise<void> {
  if (!articleId.value) {
    return;
  }
  if (
    !window.confirm(t('admin.articles.publishConfirm', {title: title.value}))
  ) {
    return;
  }
  busyAction.value = true;
  try {
    await apiFetch(`/articles/${articleId.value}/status`, {
      method: 'PUT',
      body:
        status.value === 'pending'
          ? {status: 'approved', expected_status: 'pending'}
          : {status: 'published'},
    });
    notify(t('admin.articles.published'), 'success');
    await loadArticle();
  } catch (error) {
    generalError.value = errorMessage(error, t);
  } finally {
    busyAction.value = false;
  }
}

async function archive(): Promise<void> {
  if (!articleId.value) {
    return;
  }
  if (
    !window.confirm(t('admin.articles.archiveConfirm', {title: title.value}))
  ) {
    return;
  }
  busyAction.value = true;
  try {
    await apiFetch(`/articles/${articleId.value}/status`, {
      method: 'PUT',
      body: {status: 'archived'},
    });
    notify(t('admin.articles.archived'), 'success');
    await loadArticle();
  } catch (error) {
    generalError.value = errorMessage(error, t);
  } finally {
    busyAction.value = false;
  }
}

onMounted(async () => {
  await Promise.all([loadCategories(), loadArticle()]);
});
</script>

<template>
  <section>
    <header class="mb-4">
      <h1 class="m-0 text-2xl font-bold">
        {{ isNew ? t('admin.editor.newTitle') : t('admin.editor.editTitle') }}
      </h1>
      <p class="m-0 text-fg-muted">
        {{ t('admin.editor.timezoneHint', {timezone}) }}
        <span v-if="!isNew" class="badge ms-2">{{ status }}</span>
      </p>
    </header>

    <p v-if="loading" class="text-fg-muted" role="status">
      {{ t('common.state.loading') }}
    </p>

    <p
      v-if="generalError"
      class="card p-4 text-danger"
      role="alert"
      data-testid="editor-error"
    >
      {{ generalError }}
    </p>

    <form class="grid gap-4" @submit.prevent="save">
      <label class="admin-field">
        <span
          >{{ t('admin.editor.fieldTitle') }}
          <span aria-hidden="true">*</span></span
        >
        <input
          v-model="title"
          class="field"
          :class="{'field-invalid': fieldErrors['title']}"
          required
          :aria-describedby="fieldErrors['title'] ? 'err-title' : undefined"
          data-testid="editor-title"
        />
        <span v-if="fieldErrors['title']" id="err-title" class="admin-error">
          {{ fieldErrors['title'] }}
        </span>
      </label>

      <label class="admin-field">
        <span>{{ t('admin.editor.fieldSlug') }}</span>
        <input
          v-model="slugInput"
          class="field"
          :class="{'field-invalid': fieldErrors['slug']}"
          :aria-describedby="fieldErrors['slug'] ? 'err-slug' : 'hint-slug'"
          data-testid="editor-slug"
        />
        <span
          v-if="fieldErrors['slug']"
          id="err-slug"
          class="admin-error"
          data-testid="slug-error"
        >
          {{ fieldErrors['slug'] }}
        </span>
        <span v-else id="hint-slug" class="text-sm text-fg-muted">{{
          t('admin.editor.slugHint')
        }}</span>
      </label>

      <label class="admin-field">
        <span>{{ t('admin.editor.fieldSummary') }}</span>
        <textarea v-model="summary" class="field" rows="2" />
      </label>

      <label class="admin-field">
        <span>{{ t('admin.editor.fieldCategory') }}</span>
        <select v-model="categoryId" class="field">
          <option value="">{{ t('admin.editor.noCategory') }}</option>
          <option
            v-for="category in categories"
            :key="category.id"
            :value="category.id"
          >
            {{ category.name }}
          </option>
        </select>
      </label>

      <label class="admin-field">
        <span>{{ t('admin.editor.fieldLanguage') }}</span>
        <select v-model="language" class="field">
          <option value="zh-CN">{{ t('common.lang.zhCN') }}</option>
          <option value="en">{{ t('common.lang.en') }}</option>
        </select>
      </label>

      <!-- 正文：源码 / 预览两个页签 -->
      <div>
        <div class="mb-1 flex gap-2" role="tablist">
          <button
            class="btn"
            type="button"
            role="tab"
            :aria-selected="tab === 'write'"
            :class="{'btn-primary': tab === 'write'}"
            @click="tab = 'write'"
          >
            {{ t('admin.editor.tabWrite') }}
          </button>
          <button
            class="btn"
            type="button"
            role="tab"
            :aria-selected="tab === 'preview'"
            :class="{'btn-primary': tab === 'preview'}"
            @click="tab = 'preview'"
          >
            {{ t('admin.editor.tabPreview') }}
          </button>
        </div>

        <label v-if="tab === 'write'" class="admin-field">
          <span class="sr-only">{{ t('admin.editor.fieldContent') }}</span>
          <textarea
            v-model="contentMd"
            class="field font-mono"
            rows="18"
            :aria-describedby="
              fieldErrors['content_md'] ? 'err-content' : 'hint-content'
            "
            data-testid="editor-content"
          />
          <span id="hint-content" class="text-sm text-fg-muted">{{
            t('admin.editor.markdownHint')
          }}</span>
          <span
            v-if="fieldErrors['content_md']"
            id="err-content"
            class="admin-error"
          >
            {{ fieldErrors['content_md'] }}
          </span>
        </label>

        <div v-else class="card p-4">
          <p v-if="!contentMd.trim()" class="m-0 text-fg-muted">
            {{ t('admin.editor.previewEmpty') }}
          </p>
          <!-- 预览 HTML 来源：lib/markdown/preview.ts（先整体 HTML 转义，再只生成固定白名单标签；
               链接协议仅允许 http/https/mailto/相对路径），因此这里可以安全使用 v-html。 -->
          <!-- eslint-disable-next-line vue/no-v-html -- 见上方注释：HTML 来自自研白名单渲染器 -->
          <div v-else class="prose" v-html="previewHtml" />
          <p class="mt-2 mb-0 text-sm text-fg-muted">
            {{ t('admin.editor.previewHint') }}
          </p>
        </div>
      </div>

      <ToggleSwitch
        v-model="allowComment"
        :label="t('admin.editor.fieldAllowComment')"
      />

      <label class="admin-field">
        <span>{{ t('admin.editor.fieldRequireCommentApproval') }}</span>
        <select v-model="approval" class="field">
          <option
            v-for="option in approvalOptions"
            :key="option.value"
            :value="option.value"
          >
            {{ t(option.labelKey) }}
          </option>
        </select>
      </label>

      <label class="admin-field">
        <span>{{ t('admin.editor.fieldPublishAt') }}</span>
        <input
          v-model="publishAtLocal"
          class="field"
          type="datetime-local"
          :aria-describedby="'hint-publish-at'"
          data-testid="editor-publish-at"
        />
        <span id="hint-publish-at" class="text-sm text-fg-muted">{{
          t('admin.editor.publishAtHint')
        }}</span>
      </label>

      <ArticleEditorActions
        :article-id="articleId"
        :status="status"
        :saving="saving"
        :busy-action="busyAction"
        :publish-at-local="publishAtLocal"
        @schedule="schedule"
        @publish="publishNow"
        @archive="archive"
      />
    </form>
  </section>
</template>

<style scoped>
.admin-field {
  display: block;
  margin: 0;
}

.admin-field > span:first-child {
  display: block;
  margin-block-end: 0.25rem;
  font-size: 0.9rem;
}

.admin-inline {
  display: flex;
  align-items: center;
  gap: 0.4rem;
}

.admin-error {
  display: block;
  color: var(--danger);
  font-size: 0.85rem;
}
</style>
