<script setup lang="ts">
/**
 * 告警：列表 + 「只看未处理」过滤 + 确认。
 *
 * 契约（API.md §16）：
 * - 列表 `GET /alerts`，`?resolved=false` 只看未处理（游标分页）；
 * - 确认 `PATCH /alerts/{id}`（幂等）；
 * - 告警表是**追加写入 + 只能确认**的，没有删除端点 —— 因此界面刻意不提供删除入口。
 *
 * severity 语义：已 EOL → critical；临近 EOL / 主版本已停止支持 / 版本未知 → warning；
 * 其余 → info。徽标文案走 i18n，不直接显示后端英文。
 */
import {onMounted, ref, watch} from 'vue';

import {apiFetch} from '@/lib/api/client';
import {formatTimeField} from '@/lib/datetime';
import type {Alert, AlertSeverity} from '@/lib/api/types';
import {errorMessage, notify} from '../feedback';
import {t} from '../i18n';

import ToggleSwitch from '../components/ToggleSwitch.vue';
import {usePagedList} from '../usePagedList';

const unresolvedOnly = ref(false);
const busyId = ref<number | null>(null);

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
} = usePagedList<Alert>({
  path: '/alerts',
  query: () => ({resolved: unresolvedOnly.value ? 'false' : undefined}),
});

// 过滤条件变化 → 从第一页重新加载。
watch(unresolvedOnly, () => {
  void reload();
});

function severityLabel(severity: AlertSeverity): string {
  if (severity === 'critical') {
    return t('admin.alerts.severityCritical');
  }
  if (severity === 'warning') {
    return t('admin.alerts.severityWarning');
  }
  return t('admin.alerts.severityInfo');
}

/**
 * 剩余天数：优先按 `details.eol` 与当前日期实时计算，
 * 避免展示后端/样例数据里过时的 `days_remaining`；
 * 没有 `eol` 时退回快照值（API.md §16）。
 */
function daysRemaining(alert: Alert): number | null {
  const eol = alert.details?.['eol'];
  if (typeof eol === 'string') {
    const end = Date.parse(`${eol}T00:00:00Z`);
    if (Number.isFinite(end)) {
      const today = new Date().toISOString().slice(0, 10);
      const start = Date.parse(`${today}T00:00:00Z`);
      return Math.round((end - start) / 86_400_000);
    }
  }
  const value = alert.details?.['days_remaining'];
  return typeof value === 'number' ? value : null;
}

function daysLabel(days: number): string {
  return days < 0
    ? t('admin.alerts.daysOverdue', {days: -days})
    : t('admin.alerts.daysRemaining', {days});
}

async function acknowledge(alert: Alert): Promise<void> {
  if (!window.confirm(t('admin.alerts.acknowledgeConfirm'))) {
    return;
  }
  busyId.value = alert.id;
  try {
    await apiFetch(`/alerts/${alert.id}`, {
      method: 'PATCH',
      body: {acknowledged: true},
    });
    notify(t('admin.alerts.acknowledged'), 'success');
    await reload();
  } catch (err) {
    notify(errorMessage(err, t), 'error');
  } finally {
    busyId.value = null;
  }
}

onMounted(() => {
  void reload();
});
</script>

<template>
  <section>
    <h1 class="mt-0 text-2xl font-bold">{{ t('admin.alerts.title') }}</h1>
    <p class="text-fg-muted">{{ t('admin.alerts.subtitle') }}</p>

    <ToggleSwitch
      v-model="unresolvedOnly"
      class="mt-3"
      testid="alerts-unresolved-only"
      :label="t('admin.alerts.filterUnresolved')"
    />

    <p v-if="loading" class="mt-4 text-fg-muted">
      {{ t('common.state.loading') }}
    </p>
    <p v-else-if="error" class="admin-error mt-4" role="alert">{{ error }}</p>
    <p v-else-if="items.length === 0" class="mt-4 text-fg-muted">
      {{ t('admin.alerts.empty') }}
    </p>

    <ul v-else class="m-0 mt-4 list-none space-y-3 p-0">
      <li v-for="alert in items" :key="alert.id" class="card p-3">
        <p class="mt-0 flex flex-wrap items-center gap-2">
          <span class="badge" :data-severity="alert.severity">{{
            severityLabel(alert.severity)
          }}</span>
          <span class="font-medium">{{ alert.subject }}</span>
          <code class="text-sm">{{ alert.kind }}</code>
          <span v-if="daysRemaining(alert) !== null" class="badge">
            {{ daysLabel(daysRemaining(alert) ?? 0) }}
          </span>
        </p>

        <p class="text-sm">{{ alert.message }}</p>
        <p class="text-sm text-fg-muted">
          {{ t('admin.alerts.createdAt') }}:
          <time :datetime="alert.created_at">{{
            formatTimeField(alert, 'created_at')
          }}</time>
          <template v-if="alert.acknowledged_at">
            · {{ t('admin.alerts.acknowledgedAt') }}:
            <time :datetime="alert.acknowledged_at">{{
              formatTimeField(alert, 'acknowledged_at')
            }}</time>
          </template>
        </p>

        <details v-if="alert.details" class="mt-2">
          <summary>{{ t('admin.alerts.details') }}</summary>
          <pre class="admin-json">{{
            JSON.stringify(alert.details, null, 2)
          }}</pre>
        </details>

        <button
          class="btn btn-primary mt-2"
          type="button"
          :disabled="busyId === alert.id || alert.acknowledged_at !== null"
          data-testid="alert-ack"
          @click="acknowledge(alert)"
        >
          {{ t('admin.alerts.acknowledge') }}
        </button>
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
.admin-error {
  color: var(--danger);
  margin-block: 0.5rem;
}

.admin-checkbox {
  display: inline-flex;
  align-items: center;
  gap: 0.4rem;
  font-size: 0.9rem;
}

.admin-json {
  margin: 0.5rem 0 0;
  padding: 0.5rem;
  overflow-x: auto;
  border: 1px solid var(--border);
  border-radius: var(--radius);
  background-color: var(--surface-muted);
  font-size: 0.85rem;
}
</style>
