<script setup lang="ts">
/**
 * 用户编辑子页（/admin/users/edit?id=…）。
 *
 * 从列表页进入；封禁/解封、管理员开关与内容权限矩阵都集中在这里。
 *
 * 契约：
 * - 详情 `GET /users/{id}`；
 * - 封禁 `PUT /users/{id}/ban`（原因 + 截止时间，或永久）；
 * - 解封 `DELETE /users/{id}/ban`；
 * - 权限 `PUT /users/{id}/permissions`；
 * - 管理员 `PUT /users/{id}/admin`。
 */
import {computed, onMounted, ref, watch} from 'vue';

import {apiFetch} from '@/lib/api/client';
import {ApiError} from '@/lib/api/errors';
import {datetimeLocalToRfc3339, formatTimeField} from '@/lib/datetime';
import PermissionEditor from '../components/PermissionEditor.vue';
import type {PermissionMatrix, User} from '@/lib/api/types';
import {errorMessage, notify, useAsync} from '../feedback';
import {t} from '../i18n';
import {adminHref, route} from '../router';
import {session} from '../session';

import BanDialog from '../components/BanDialog.vue';
import ToggleSwitch from '../components/ToggleSwitch.vue';

const userId = ref<string | null>(route.query.get('id') ?? null);

const detail = useAsync<User>(async () => {
  const id = userId.value;
  if (!id) {
    throw new Error('[admin] 缺少用户 id');
  }
  return apiFetch<User>(`/users/${encodeURIComponent(id)}`);
}, t);

const permEdit = ref<PermissionMatrix>({
  post: {own: 'F', other: '1'},
  comment: {own: 'F', other: '1'},
});
const isAdminEdit = ref(false);
const savingPerms = ref(false);
const savingAdmin = ref(false);
const savingBan = ref(false);

const banDialogOpen = ref(false);
const banTarget = ref<User | null>(null);
const banError = ref<{field: string | null; message: string} | null>(null);

const isSelf = computed(() => {
  const user = detail.data.value;
  return user !== null && user.id === session.user?.id;
});

const title = computed(() => {
  const user = detail.data.value;
  return user ? user.display_name || user.username : (userId.value ?? '');
});

watch(detail.data, user => {
  if (user === null) {
    return;
  }
  permEdit.value = user.permissions ?? {
    post: {own: '1', other: '1'},
    comment: {own: '1', other: '1'},
  };
  isAdminEdit.value = user.is_admin ?? false;
});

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

function openBanDialog(user: User): void {
  banTarget.value = user;
  banError.value = null;
  banDialogOpen.value = true;
}

async function submitBan(payload: {
  reason: string | null;
  until: string | null;
}): Promise<void> {
  const user = banTarget.value;
  if (user === null) {
    return;
  }
  savingBan.value = true;
  banError.value = null;
  try {
    await apiFetch(`/users/${encodeURIComponent(user.id)}/ban`, {
      method: 'PUT',
      body: {
        reason: payload.reason,
        until: payload.until ? datetimeLocalToRfc3339(payload.until) : null,
      },
    });
    notify(t('admin.users.banned'), 'success');
    banDialogOpen.value = false;
    await detail.reload();
  } catch (err) {
    if (err instanceof ApiError && err.status === 422) {
      const field = Object.keys(err.fieldErrors())[0] ?? null;
      const label =
        field === 'until'
          ? t('admin.ban.until')
          : field === 'reason'
            ? t('admin.ban.reason')
            : t('admin.ban.field');
      banError.value = {
        field,
        message: t('admin.ban.invalidField', {field: label}),
      };
      return;
    }
    banError.value = {field: null, message: errorMessage(err, t)};
  } finally {
    savingBan.value = false;
  }
}

async function unbanUser(user: User): Promise<void> {
  const name = user.display_name || user.username;
  if (!window.confirm(t('admin.users.unbanConfirm', {name}))) {
    return;
  }
  savingBan.value = true;
  try {
    await apiFetch(`/users/${encodeURIComponent(user.id)}/ban`, {
      method: 'DELETE',
    });
    notify(t('admin.users.unbanned'), 'success');
    await detail.reload();
  } catch (err) {
    notify(errorMessage(err, t), 'error');
  } finally {
    savingBan.value = false;
  }
}

async function savePermissions(): Promise<void> {
  const user = detail.data.value;
  if (user === null) {
    return;
  }
  savingPerms.value = true;
  try {
    await apiFetch(`/users/${encodeURIComponent(user.id)}/permissions`, {
      method: 'PUT',
      body: {permissions: permEdit.value},
    });
    notify(t('admin.users.saved'), 'success');
    await detail.reload();
  } catch (err) {
    notify(errorMessage(err, t), 'error');
  } finally {
    savingPerms.value = false;
  }
}

async function saveAdmin(): Promise<void> {
  const user = detail.data.value;
  if (user === null) {
    return;
  }
  savingAdmin.value = true;
  try {
    await apiFetch(`/users/${encodeURIComponent(user.id)}/admin`, {
      method: 'PUT',
      body: {is_admin: isAdminEdit.value},
    });
    notify(t('admin.users.saved'), 'success');
    await detail.reload();
  } catch (err) {
    notify(errorMessage(err, t), 'error');
  } finally {
    savingAdmin.value = false;
  }
}

onMounted(() => {
  void detail.reload();
});
</script>

<template>
  <section data-testid="user-edit-page">
    <div class="flex flex-wrap items-center gap-2">
      <a class="btn" :href="adminHref('users')" data-testid="user-back">
        ← {{ t('admin.users.backToList') }}
      </a>
    </div>

    <h1 class="mt-4 text-2xl font-bold">{{ title }}</h1>
    <p class="text-fg-muted">{{ t('admin.users.editSubtitle') }}</p>

    <p v-if="detail.loading.value" class="text-fg-muted">
      {{ t('common.state.loading') }}
    </p>
    <p v-else-if="detail.error.value" class="admin-error" role="alert">
      {{ detail.error.value }}
    </p>

    <template v-else-if="detail.data.value">
      <section class="card mt-4 p-4">
        <h2 class="mt-0 text-lg font-semibold">
          {{ t('admin.users.profileTitle') }}
        </h2>
        <dl class="admin-detail">
          <div>
            <dt>{{ t('admin.users.group') }}</dt>
            <dd>{{ detail.data.value.group }}</dd>
          </div>
          <div>
            <dt>{{ t('admin.users.status') }}</dt>
            <dd>{{ banLabel(detail.data.value) }}</dd>
          </div>
          <div v-if="detail.data.value.ban">
            <dt>{{ t('admin.users.banReason') }}</dt>
            <dd data-testid="user-ban-reason">
              {{ detail.data.value.ban.reason || t('common.none') }}
            </dd>
          </div>
          <div v-if="detail.data.value.ban">
            <dt>{{ t('admin.users.banStartedAt') }}</dt>
            <dd>{{ formatBanTime(detail.data.value.ban.banned_at) }}</dd>
          </div>
          <div>
            <dt>{{ t('admin.users.twoFactor') }}</dt>
            <dd>
              {{ t('admin.profile.totpStatus') }}:
              {{
                detail.data.value.two_factor?.totp_enabled
                  ? t('admin.profile.enabled')
                  : t('admin.profile.disabled')
              }}
              · {{ t('admin.profile.emailTwoFactorStatus') }}:
              {{
                detail.data.value.two_factor?.email_enabled
                  ? t('admin.profile.enabled')
                  : t('admin.profile.disabled')
              }}
            </dd>
          </div>
          <div>
            <dt>{{ t('admin.users.email') }}</dt>
            <dd>
              {{
                detail.data.value.email_verified_at
                  ? t('admin.users.emailVerified')
                  : t('admin.users.emailNotVerified')
              }}
            </dd>
          </div>
          <div>
            <dt>{{ t('admin.users.lastLoginAt') }}</dt>
            <dd>
              <time
                v-if="detail.data.value.last_login_at"
                :datetime="detail.data.value.last_login_at"
                >{{ formatTimeField(detail.data.value, 'last_login_at') }}</time
              ><template v-else>{{ t('common.none') }}</template>
            </dd>
          </div>
          <div>
            <dt>{{ t('admin.users.timezone') }}</dt>
            <dd>{{ detail.data.value.timezone ?? t('common.none') }}</dd>
          </div>
        </dl>

        <p v-if="isSelf" class="admin-warning" role="note">
          {{ t('admin.users.selfEditWarning') }}
        </p>

        <div class="mt-2 flex flex-wrap gap-2">
          <button
            class="btn"
            type="button"
            :disabled="isSelf || savingBan"
            data-testid="user-detail-ban"
            @click="openBanDialog(detail.data.value)"
          >
            {{
              detail.data.value.status === 'banned'
                ? t('admin.users.editBan')
                : t('admin.users.ban')
            }}
          </button>
          <button
            v-if="detail.data.value.status === 'banned'"
            class="btn"
            type="button"
            :disabled="savingBan || isSelf"
            data-testid="user-detail-unban"
            @click="unbanUser(detail.data.value)"
          >
            {{ t('admin.users.unban') }}
          </button>
        </div>
      </section>

      <section class="card mt-4 p-4">
        <h2 class="mt-0 text-lg font-semibold">
          {{ t('admin.users.adminTitle') }}
        </h2>
        <p class="text-sm text-fg-muted">{{ t('admin.users.adminHint') }}</p>
        <div class="mt-2">
          <ToggleSwitch
            v-model="isAdminEdit"
            :disabled="savingAdmin || isSelf"
            testid="user-admin-toggle"
            :label="t('admin.users.adminLabel')"
          />
        </div>
        <button
          class="btn btn-primary mt-2"
          type="button"
          :disabled="savingAdmin || isSelf"
          data-testid="user-save-admin"
          @click="saveAdmin"
        >
          {{
            savingAdmin ? t('common.state.saving') : t('admin.users.saveAdmin')
          }}
        </button>
      </section>

      <section class="card mt-4 p-4">
        <h2 class="mt-0 text-lg font-semibold">
          {{ t('admin.users.permissionsTitle') }}
        </h2>
        <p class="text-sm text-fg-muted">
          {{ t('admin.users.permissionsHint') }}
        </p>
        <PermissionEditor v-model="permEdit" />
        <button
          class="btn btn-primary mt-2"
          type="button"
          :disabled="savingPerms"
          data-testid="user-save-permissions"
          @click="savePermissions"
        >
          {{
            savingPerms
              ? t('common.state.saving')
              : t('admin.users.savePermissions')
          }}
        </button>
      </section>
    </template>

    <BanDialog
      :open="banDialogOpen"
      :user="banTarget"
      :saving="savingBan"
      :server-error="banError"
      @close="
        banDialogOpen = false;
        banError = null;
      "
      @submit="submitBan"
    />
  </section>
</template>

<style scoped>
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

.admin-detail {
  display: grid;
  gap: 0.35rem;
  margin-block: 0.5rem;
}

.admin-detail > div {
  display: flex;
  gap: 0.5rem;
}

.admin-detail dt {
  min-width: 8rem;
  color: var(--fg-muted);
}

.admin-detail dd {
  margin: 0;
}
</style>
