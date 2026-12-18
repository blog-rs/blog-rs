<script setup lang="ts">
/**
 * 评论审批。
 *
 * 契约（API.md §11）：
 * - `GET /comments?status=pending`（管理员）；
 * - `PATCH /comments/{id}`（`{"status": "visible" | "rejected"}`）；
 * - 评论正文是 Markdown 原文：这里**只当纯文本显示**（设计文档 §10.4：
 *   用户可控文本渲染为文本而非 HTML），不引入任何客户端 Markdown 渲染。
 */
import {onMounted, ref} from 'vue';

import {apiFetch} from '@/lib/api/client';
import {formatTimeField} from '@/lib/datetime';
import type {Comment} from '@/lib/api/types';
import {errorMessage, notify, useAsync} from '../feedback';
import {t} from '../i18n';
import {usePagedList} from '../usePagedList';

const tab = ref<'pending' | 'article'>('pending');
const articleId = ref('');
const busyId = ref<string | null>(null);

const pending = usePagedList<Comment>({
  path: '/comments',
  pageSize: 20,
  query: () => ({status: 'pending'}),
});

const byArticle = useAsync<Comment[]>(async () => {
  if (!articleId.value.trim()) {
    return [];
  }
  const result = await apiFetch<Comment[]>(
    `/articles/${encodeURIComponent(articleId.value.trim())}/comments`,
    {query: {page_size: 100, sort: 'created_at:asc'}},
  );
  return result ?? [];
}, t);

function authorName(comment: Comment): string {
  return (
    comment.author?.display_name ??
    comment.author?.username ??
    t('common.comment.authorAnonymized')
  );
}

async function decide(
  comment: Comment,
  action: 'approve' | 'reject',
): Promise<void> {
  const confirmKey =
    action === 'approve'
      ? 'admin.comments.approveConfirm'
      : 'admin.comments.rejectConfirm';
  if (!window.confirm(t(confirmKey, {name: authorName(comment)}))) {
    return;
  }

  busyId.value = comment.id;
  try {
    await apiFetch(`/comments/${comment.id}`, {
      method: 'PATCH',
      body: {status: action === 'approve' ? 'visible' : 'rejected'},
    });
    notify(
      action === 'approve'
        ? t('admin.comments.approved')
        : t('admin.comments.rejected'),
      'success',
    );
    await pending.reload();
    if (tab.value === 'article') {
      await byArticle.reload();
    }
  } catch (error) {
    notify(errorMessage(error, t), 'error');
  } finally {
    busyId.value = null;
  }
}

onMounted(async () => {
  await pending.reload();
});
</script>

<template>
  <section>
    <header class="mb-4">
      <h1 class="m-0 text-2xl font-bold">{{ t('admin.comments.title') }}</h1>
      <p class="m-0 text-fg-muted">{{ t('admin.comments.subtitle') }}</p>
    </header>

    <div class="mb-4 flex gap-2" role="tablist">
      <button
        class="btn"
        type="button"
        role="tab"
        :aria-selected="tab === 'pending'"
        :class="{'btn-primary': tab === 'pending'}"
        data-testid="comments-tab-pending"
        @click="tab = 'pending'"
      >
        {{ t('admin.comments.tabPending') }}
      </button>
      <button
        class="btn"
        type="button"
        role="tab"
        :aria-selected="tab === 'article'"
        :class="{'btn-primary': tab === 'article'}"
        data-testid="comments-tab-article"
        @click="tab = 'article'"
      >
        {{ t('admin.comments.tabByArticle') }}
      </button>
    </div>

    <!-- 待审评论 -->
    <template v-if="tab === 'pending'">
      <p v-if="pending.loading.value" class="text-fg-muted" role="status">
        {{ t('common.state.loading') }}
      </p>
      <p
        v-else-if="pending.error.value"
        class="card p-4 text-danger"
        role="alert"
      >
        {{ pending.error.value }}
      </p>
      <p
        v-else-if="pending.items.value.length === 0"
        class="card p-4 text-fg-muted"
        data-testid="comments-empty"
      >
        {{ t('admin.comments.empty') }}
      </p>

      <ul v-else class="m-0 grid list-none gap-3 p-0">
        <li
          v-for="comment in pending.items.value"
          :key="comment.id"
          class="card p-4"
          :data-testid="`comment-${comment.id}`"
        >
          <p
            class="m-0 flex flex-wrap items-center gap-x-3 text-sm text-fg-muted"
          >
            <strong class="text-fg">{{ authorName(comment) }}</strong>
            <time :datetime="comment.created_at ?? undefined">{{
              formatTimeField(comment, 'created_at')
            }}</time>
            <span class="badge">{{ t('blog.comments.pendingBadge') }}</span>
            <span class="text-xs"
              >{{ t('admin.comments.articleIdLabel') }}:
              {{ comment.article_id }}</span
            >
          </p>

          <!-- 评论文本是不可信内容：只用插值当纯文本显示，绝不 v-html -->
          <p class="mt-2 whitespace-pre-wrap">{{ comment.content_md }}</p>

          <p class="m-0 flex gap-2">
            <button
              class="btn btn-primary"
              type="button"
              :disabled="busyId === comment.id"
              :data-testid="`comment-approve-${comment.id}`"
              @click="decide(comment, 'approve')"
            >
              {{ t('admin.comments.approve') }}
            </button>
            <button
              class="btn btn-danger"
              type="button"
              :disabled="busyId === comment.id"
              :data-testid="`comment-reject-${comment.id}`"
              @click="decide(comment, 'reject')"
            >
              {{ t('admin.comments.reject') }}
            </button>
          </p>
        </li>
      </ul>

      <nav
        class="mt-4 flex items-center gap-3"
        :aria-label="t('common.pagination.label')"
      >
        <button
          class="btn"
          type="button"
          :disabled="!pending.canGoPrevious.value"
          @click="pending.previous()"
        >
          ← {{ t('common.pagination.previous') }}
        </button>
        <button
          class="btn"
          type="button"
          :disabled="!pending.hasMore.value"
          @click="pending.next()"
        >
          {{ t('common.pagination.next') }} →
        </button>
      </nav>
    </template>

    <!-- 按文章查看 -->
    <template v-else>
      <form
        class="card mb-4 flex flex-wrap items-end gap-3 p-4"
        @submit.prevent="byArticle.reload()"
      >
        <label class="flex flex-col gap-1 text-sm">
          <span>{{ t('admin.comments.articleIdLabel') }}</span>
          <input
            v-model="articleId"
            class="field"
            :placeholder="t('admin.comments.articleIdPlaceholder')"
            data-testid="comments-article-id"
          />
        </label>
        <button
          class="btn btn-primary"
          type="submit"
          data-testid="comments-article-load"
        >
          {{ t('common.action.search') }}
        </button>
      </form>

      <p v-if="byArticle.loading.value" class="text-fg-muted" role="status">
        {{ t('common.state.loading') }}
      </p>
      <p
        v-else-if="byArticle.error.value"
        class="card p-4 text-danger"
        role="alert"
      >
        {{ byArticle.error.value }}
      </p>
      <p
        v-else-if="(byArticle.data.value ?? []).length === 0"
        class="card p-4 text-fg-muted"
      >
        {{ t('common.state.empty') }}
      </p>
      <ul v-else class="m-0 grid list-none gap-3 p-0">
        <li
          v-for="comment in byArticle.data.value ?? []"
          :key="comment.id"
          class="card p-4"
        >
          <p class="m-0 text-sm text-fg-muted">
            <strong class="text-fg">{{ authorName(comment) }}</strong>
            · <span class="badge">{{ comment.status }}</span>
          </p>
          <p class="mt-1 whitespace-pre-wrap">{{ comment.content_md }}</p>
          <p class="m-0 flex gap-2">
            <button
              class="btn btn-primary"
              type="button"
              @click="decide(comment, 'approve')"
            >
              {{ t('admin.comments.approve') }}
            </button>
            <button
              class="btn btn-danger"
              type="button"
              @click="decide(comment, 'reject')"
            >
              {{ t('admin.comments.reject') }}
            </button>
          </p>
        </li>
      </ul>
    </template>
  </section>
</template>
