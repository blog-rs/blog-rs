<script setup lang="ts">
import {formatTimeField} from '@/lib/datetime';
/**
 * 审计日志：只读列表 + 过滤。
 *
 * 契约（API.md §16）：
 * - `GET /audit-logs`，过滤参数 `actor_id` / `action` / `target_type` / `from` / `to`（游标分页）；
 * - 表是追加写入的，不提供删除端点 —— 界面完全只读；
 * - `before` / `after` 是 JSONB，用 `<details>` + `<pre>` 展示原始 JSON。
 *
 * `from` / `to` 是 RFC 3339；`<input type="datetime-local">` 给出的是不带偏移量的
 * 本地时间，提交前用 `new Date(...).toISOString()` 转成带 `Z` 的绝对时间（API.md §1.1）。
 */
import {onMounted, ref} from 'vue';

import type {AuditLog} from '@/lib/api/types';
import {t} from '../i18n';
import {usePagedList} from '../usePagedList';

const actorId = ref('');
const action = ref('');
const targetType = ref('');
const from = ref('');
const to = ref('');

/** 已应用（已提交）的过滤条件；输入框改动不会立刻请求，点「查询」才生效。 */
const applied = ref({
  actorId: '',
  action: '',
  targetType: '',
  from: '',
  to: '',
});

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
} = usePagedList<AuditLog>({
  path: '/audit-logs',
  query: () => ({
    actor_id: applied.value.actorId.trim() || undefined,
    action: applied.value.action.trim() || undefined,
    target_type: applied.value.targetType.trim() || undefined,
    from: toRfc3339(applied.value.from),
    to: toRfc3339(applied.value.to),
  }),
});

/** 本地时间 → RFC 3339（带 Z）；空值或非法值返回 undefined（查询串会跳过）。 */
function toRfc3339(value: string): string | undefined {
  if (value.trim().length === 0) {
    return undefined;
  }
  const parsed = new Date(value);
  return Number.isNaN(parsed.getTime()) ? undefined : parsed.toISOString();
}

function applyFilters(): void {
  applied.value = {
    actorId: actorId.value,
    action: action.value,
    targetType: targetType.value,
    from: from.value,
    to: to.value,
  };
  void reload();
}

function resetFilters(): void {
  actorId.value = '';
  action.value = '';
  targetType.value = '';
  from.value = '';
  to.value = '';
  applied.value = {actorId: '', action: '', targetType: '', from: '', to: ''};
  void reload();
}

/** JSONB 可能是 null / 标量 / 对象，统一转成可读 JSON 文本。 */
function formatJson(value: unknown): string {
  if (value === undefined) {
    return '';
  }
  try {
    return JSON.stringify(value, null, 2) ?? 'null';
  } catch {
    return '';
  }
}

onMounted(() => {
  void reload();
});
</script>

<template>
  <section>
    <h1 class="mt-0 text-2xl font-bold">{{ t('admin.audit.title') }}</h1>
    <p class="text-fg-muted">{{ t('admin.audit.subtitle') }}</p>

    <!-- 过滤器 -->
    <form
      class="card mt-4 grid gap-3 p-4 sm:grid-cols-2 lg:grid-cols-3"
      @submit.prevent="applyFilters"
    >
      <label class="admin-field" for="audit-actor">
        <span>{{ t('admin.audit.filterActor') }}</span>
        <input
          id="audit-actor"
          v-model="actorId"
          class="field"
          type="text"
          data-testid="audit-actor"
        />
      </label>

      <label class="admin-field" for="audit-action">
        <span>{{ t('admin.audit.filterAction') }}</span>
        <input
          id="audit-action"
          v-model="action"
          class="field"
          type="text"
          data-testid="audit-action"
        />
      </label>

      <label class="admin-field" for="audit-target-type">
        <span>{{ t('admin.audit.filterTargetType') }}</span>
        <input
          id="audit-target-type"
          v-model="targetType"
          class="field"
          type="text"
          data-testid="audit-target-type"
        />
      </label>

      <label class="admin-field" for="audit-from">
        <span>{{ t('admin.audit.filterFrom') }}</span>
        <input
          id="audit-from"
          v-model="from"
          class="field"
          type="datetime-local"
          data-testid="audit-from"
        />
      </label>

      <label class="admin-field" for="audit-to">
        <span>{{ t('admin.audit.filterTo') }}</span>
        <input
          id="audit-to"
          v-model="to"
          class="field"
          type="datetime-local"
          data-testid="audit-to"
        />
      </label>

      <div class="flex flex-wrap items-end gap-2">
        <button class="btn btn-primary" type="submit" data-testid="audit-apply">
          {{ t('admin.audit.apply') }}
        </button>
        <button class="btn" type="button" @click="resetFilters">
          {{ t('admin.audit.reset') }}
        </button>
      </div>
    </form>

    <p v-if="loading" class="mt-4 text-fg-muted">
      {{ t('common.state.loading') }}
    </p>
    <p v-else-if="error" class="admin-error mt-4" role="alert">{{ error }}</p>
    <p v-else-if="items.length === 0" class="mt-4 text-fg-muted">
      {{ t('admin.audit.empty') }}
    </p>

    <ul v-else class="m-0 mt-4 list-none space-y-3 p-0">
      <li v-for="row in items" :key="row.id" class="card p-3">
        <p class="mt-0 flex flex-wrap items-center gap-2 text-sm">
          <span class="badge">{{ row.action }}</span>
          <span
            >{{ t('admin.audit.createdAt') }}:
            <time :datetime="row.created_at">{{
              formatTimeField(row, 'created_at')
            }}</time></span
          >
        </p>
        <dl class="admin-detail">
          <div>
            <dt>{{ t('admin.audit.actor') }}</dt>
            <dd>{{ row.actor_id ?? t('common.none') }}</dd>
          </div>
          <div>
            <dt>{{ t('admin.audit.targetType') }}</dt>
            <dd>{{ row.target_type ?? t('common.none') }}</dd>
          </div>
          <div>
            <dt>{{ t('admin.audit.targetId') }}</dt>
            <dd>{{ row.target_id ?? t('common.none') }}</dd>
          </div>
          <div>
            <dt>{{ t('admin.audit.ip') }}</dt>
            <dd>{{ row.ip ?? t('common.none') }}</dd>
          </div>
          <div>
            <dt>{{ t('admin.audit.requestId') }}</dt>
            <dd>{{ row.request_id ?? t('common.none') }}</dd>
          </div>
        </dl>

        <details class="mt-2">
          <summary>{{ t('admin.audit.before') }}</summary>
          <pre class="admin-json">{{ formatJson(row.before) }}</pre>
        </details>
        <details class="mt-2">
          <summary>{{ t('admin.audit.after') }}</summary>
          <pre class="admin-json">{{ formatJson(row.after) }}</pre>
        </details>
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
  </section>
</template>

<style scoped>
.admin-field {
  display: block;
  margin-block: 0;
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

.admin-detail {
  display: grid;
  gap: 0.25rem;
  margin-block: 0.25rem;
  font-size: 0.9rem;
}

.admin-detail > div {
  display: flex;
  gap: 0.5rem;
}

.admin-detail dt {
  min-width: 7rem;
  color: var(--fg-muted);
}

.admin-detail dd {
  margin: 0;
  word-break: break-all;
}

.admin-json {
  margin: 0.5rem 0 0;
  padding: 0.5rem;
  max-height: 24rem;
  overflow: auto;
  border: 1px solid var(--border);
  border-radius: var(--radius);
  background-color: var(--surface-muted);
  font-size: 0.85rem;
}
</style>
