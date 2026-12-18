<script setup lang="ts">
/**
 * 用户列表：搜索、分页、状态展示与删除。
 *
 * 点击「编辑」进入独立的用户编辑子页（/admin/users/edit?id=…），
 * 封禁/解封、管理员开关与内容权限矩阵都在子页里操作。
 */
import {onMounted, ref} from 'vue';

import {apiFetch} from '@/lib/api/client';
import type {User} from '@/lib/api/types';
import {errorMessage, notify} from '../feedback';
import {t} from '../i18n';
import {adminHref} from '../router';
import {session} from '../session';
import {usePagedList} from '../usePagedList';

const search = ref('');
const busyId = ref<string | null>(null);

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
} = usePagedList<User>({
  path: '/users',
  query: () => ({
    q: search.value.trim().length > 0 ? search.value.trim() : undefined,
  }),
});

function isRowSelf(user: User): boolean {
  return user.id === session.user?.id;
}

function formatBanTime(instant: string): string {
  const date = new Date(instant);
  if (Number.isNaN(date.getTime())) {
    return instant;
  }
  const locale = document.documentElement.lang || 'zh-CN';
  return new Intl.DateTimeFormat(locale, {
    dateStyle: 'medium',
    timeStyle: 'short',
  }).format(date);
}

function banLabel(user: User): string {
  if (user.status !== 'banned') {
    return t('admin.users.statusActive');
  }
  if (!user.ban || !user.ban.banned_until) {
    return t('admin.users.statusPermanent');
  }
  return t('admin.users.statusBannedUntil', {
    until: formatBanTime(user.ban.banned_until),
  });
}

function searchUsers(): void {
  void reload();
}

async function removeUser(user: User): Promise<void> {
  const name = user.display_name || user.username;
  if (!window.confirm(t('admin.users.deleteConfirm', {name}))) {
    return;
  }
  busyId.value = user.id;
  try {
    await apiFetch(`/users/${encodeURIComponent(user.id)}`, {method: 'DELETE'});
    notify(t('admin.users.deleted'), 'success');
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
    <h1 class="mt-0 text-2xl font-bold">{{ t('admin.users.title') }}</h1>
    <p class="text-fg-muted">{{ t('admin.users.subtitle') }}</p>
    <p class="admin-warning" role="note">
      {{ t('admin.users.selfEditWarning') }}
    </p>

    <form
      class="mt-4 flex flex-wrap items-end gap-2"
      @submit.prevent="searchUsers"
    >
      <label class="admin-field mb-0" for="users-search">
        <span>{{ t('common.action.search') }}</span>
        <input
          id="users-search"
          v-model="search"
          class="field"
          type="search"
          :placeholder="t('admin.users.searchPlaceholder')"
          data-testid="users-search"
        />
      </label>
      <button class="btn btn-primary" type="submit" :disabled="loading">
        {{ t('common.action.search') }}
      </button>
    </form>

    <p v-if="loading" class="mt-4 text-fg-muted">
      {{ t('common.state.loading') }}
    </p>
    <p v-else-if="error" class="admin-error mt-4" role="alert">{{ error }}</p>
    <p v-else-if="items.length === 0" class="mt-4 text-fg-muted">
      {{ t('admin.users.empty') }}
    </p>

    <table v-else class="admin-table mt-4">
      <thead>
        <tr>
          <th scope="col">{{ t('admin.users.username') }}</th>
          <th scope="col">{{ t('admin.users.email') }}</th>
          <th scope="col">{{ t('admin.users.group') }}</th>
          <th scope="col">{{ t('admin.users.status') }}</th>
          <th scope="col">{{ t('common.actions') }}</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="user in items" :key="user.id">
          <td>
            {{ user.display_name || user.username }}
            <span v-if="isRowSelf(user)" class="badge">{{
              t('admin.users.username')
            }}</span>
          </td>
          <td>{{ user.email }}</td>
          <td>
            <span class="badge">{{ user.group }}</span>
          </td>
          <td>{{ banLabel(user) }}</td>
          <td class="admin-actions">
            <a
              class="btn"
              :href="adminHref('users/edit', {id: user.id})"
              :aria-label="`${t('admin.users.edit')} ${user.username}`"
              data-testid="user-open"
            >
              {{ t('admin.users.edit') }}
            </a>
            <button
              class="btn btn-danger"
              type="button"
              :disabled="busyId === user.id || isRowSelf(user)"
              :title="
                isRowSelf(user) ? t('admin.users.selfEditWarning') : undefined
              "
              :aria-label="`${t('admin.users.delete')} ${user.username}`"
              data-testid="user-delete"
              @click="removeUser(user)"
            >
              {{ t('admin.users.delete') }}
            </button>
          </td>
        </tr>
      </tbody>
    </table>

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
  margin-block: 0.5rem;
}

.admin-field > span {
  display: block;
  margin-block-end: 0.25rem;
  font-size: 0.85rem;
}

.admin-error {
  color: var(--danger);
  margin-block: 0.5rem;
}

.admin-warning {
  margin-block: 0.5rem;
  padding: 0.5rem 0.7rem;
  border: 1px solid var(--warning);
  border-radius: var(--radius);
  background-color: var(--surface-muted);
  font-size: 0.9rem;
}

.admin-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 0.925rem;
}

.admin-table th,
.admin-table td {
  text-align: start;
  padding: 0.4rem 0.5rem;
  border-block-end: 1px solid var(--border);
}

.admin-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 0.35rem;
}
</style>
