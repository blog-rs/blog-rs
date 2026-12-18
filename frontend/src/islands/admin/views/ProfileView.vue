<script setup lang="ts">
/**
 * 个人资料：基本信息 + 修改密码 + 两步验证 + 退出所有设备。
 *
 * 契约（API.md §6、§13）：
 * - `GET /users/me` 读资料，`PATCH /users/me` 写 `display_name/avatar_url/bio/timezone`；
 *   头像只接受 http/https，其他协议 422。
 * - `PUT /users/me/password`，body `{current_password,new_password}`；成功后**其他会话全部吊销**，
 *   当前浏览器收到一套新的会话 Cookie。
 * - 2FA：`POST /auth/2fa/totp` 取一次性明文 secret 与 otpauth_uri →
 *   `PUT /auth/2fa/totp` 用验证码完成绑定并**一次性返回 10 个 recovery_codes** →
 *   `POST /auth/2fa/recovery-codes` / `DELETE /auth/2fa/totp`。
 *   策略要求 2FA 时 disable 返回 403（文案由 errorMessage 本地化）。
 * - `DELETE /auth/sessions` 吊销该用户全部会话。
 *
 * 锚点：管理员被强制绑定 2FA 时会被导到 `/admin/profile#2fa`，
 * 因此 2FA 区块必须带 `id="2fa"`，并在挂载时主动滚动过去。
 */
import {onMounted, ref} from 'vue';

import {useTwoFactor} from '../useTwoFactor';
import ProfileBasics from '../components/ProfileBasics.vue';
import {apiFetch} from '@/lib/api/client';
import type {User} from '@/lib/api/types';
import {errorMessage, notify, useAsync} from '../feedback';
import {t} from '../i18n';

const profile = useAsync<User>(async () => apiFetch<User>('/users/me'), t);

const passwordForm = ref({current: '', next: '', confirm: ''});
const savingPassword = ref(false);

const {
  setup,
  setupCode,
  recoveryCodes,
  disableForm,
  regeneratePassword,
  regenerateCode,
  twoFactorBusy,
  totpEnabled,
  emailEnabled,
  startTwoFactorSetup,
  confirmTwoFactor,
  disableTwoFactor,
  regenerateRecoveryCodes,
  copyRecoveryCodes,
} = useTwoFactor(profile);

async function changePassword(): Promise<void> {
  if (passwordForm.value.next !== passwordForm.value.confirm) {
    notify(t('admin.profile.passwordMismatch'), 'error');
    return;
  }
  savingPassword.value = true;
  try {
    await apiFetch('/users/me/password', {
      method: 'PUT',
      body: {
        current_password: passwordForm.value.current,
        new_password: passwordForm.value.next,
      },
    });
    notify(t('admin.profile.passwordChanged'), 'success');
    passwordForm.value = {current: '', next: '', confirm: ''};
  } catch (err) {
    notify(errorMessage(err, t), 'error');
  } finally {
    savingPassword.value = false;
  }
}

async function logoutAll(): Promise<void> {
  if (!window.confirm(t('admin.profile.logoutAllConfirm'))) {
    return;
  }
  try {
    await apiFetch('/auth/sessions', {method: 'DELETE'});
    notify(t('admin.profile.loggedOutAll'), 'success');
  } catch (err) {
    notify(errorMessage(err, t), 'error');
  }
}

onMounted(async () => {
  await profile.reload();
  // 被强制绑定 2FA 的管理员会带着 #2fa 进来，SPA 不会自动滚动，这里补上。
  if (window.location.hash === '#2fa') {
    document.getElementById('2fa')?.scrollIntoView();
  }
});
</script>

<template>
  <section>
    <h1 class="mt-0 text-2xl font-bold">{{ t('admin.profile.title') }}</h1>
    <p class="text-fg-muted">{{ t('admin.profile.subtitle') }}</p>

    <p v-if="profile.loading.value" class="mt-4 text-fg-muted">
      {{ t('common.state.loading') }}
    </p>
    <p v-else-if="profile.error.value" class="admin-error mt-4" role="alert">
      {{ profile.error.value }}
    </p>

    <template v-else>
      <ProfileBasics :user="profile.data.value" @saved="profile.reload" />

      <!-- 修改密码 -->
      <form class="card mt-4 p-4" @submit.prevent="changePassword">
        <h2 class="mt-0 text-lg font-semibold">
          {{ t('admin.profile.passwordTitle') }}
        </h2>

        <label class="admin-field" for="password-current">
          <span>{{ t('admin.profile.currentPassword') }}</span>
          <input
            id="password-current"
            v-model="passwordForm.current"
            class="field"
            type="password"
            autocomplete="current-password"
          />
        </label>

        <label class="admin-field" for="password-new">
          <span>{{ t('admin.profile.newPassword') }}</span>
          <input
            id="password-new"
            v-model="passwordForm.next"
            class="field"
            type="password"
            autocomplete="new-password"
          />
        </label>

        <label class="admin-field" for="password-confirm">
          <span>{{ t('admin.profile.confirmPassword') }}</span>
          <input
            id="password-confirm"
            v-model="passwordForm.confirm"
            class="field"
            type="password"
            autocomplete="new-password"
            aria-describedby="password-confirm-hint"
          />
        </label>
        <p
          v-if="
            passwordForm.next !== passwordForm.confirm &&
            passwordForm.confirm.length > 0
          "
          id="password-confirm-hint"
          class="admin-error"
          role="alert"
        >
          {{ t('admin.profile.passwordMismatch') }}
        </p>

        <button
          class="btn btn-primary"
          type="submit"
          :disabled="savingPassword"
          data-testid="profile-password"
        >
          {{
            savingPassword
              ? t('common.state.saving')
              : t('admin.profile.changePassword')
          }}
        </button>
      </form>

      <!-- 两步验证（强制绑定时会被锚点跳转到这里） -->
      <section id="2fa" class="card mt-4 p-4">
        <h2 class="mt-0 text-lg font-semibold">
          {{ t('admin.profile.twoFactorTitle') }}
        </h2>

        <dl class="admin-status">
          <div>
            <dt>{{ t('admin.profile.totpStatus') }}</dt>
            <dd>
              {{
                totpEnabled
                  ? t('admin.profile.enabled')
                  : t('admin.profile.disabled')
              }}
            </dd>
          </div>
          <div>
            <dt>{{ t('admin.profile.emailTwoFactorStatus') }}</dt>
            <dd>
              {{
                emailEnabled
                  ? t('admin.profile.enabled')
                  : t('admin.profile.disabled')
              }}
            </dd>
          </div>
        </dl>

        <!-- 未启用：先取 secret，再确认验证码 -->
        <template v-if="!totpEnabled">
          <button
            v-if="setup === null"
            class="btn btn-primary"
            type="button"
            :disabled="twoFactorBusy"
            data-testid="profile-2fa-enable"
            @click="startTwoFactorSetup"
          >
            {{ t('admin.profile.enableTwoFactor') }}
          </button>

          <div v-else class="admin-setup">
            <p class="text-fg-muted">{{ t('admin.profile.otpauthHint') }}</p>
            <label class="admin-field" for="twofa-secret">
              <span>{{ t('admin.profile.secretLabel') }}</span>
              <input
                id="twofa-secret"
                class="field"
                type="text"
                :value="setup.secret"
                readonly
              />
            </label>
            <label class="admin-field" for="twofa-uri">
              <span>{{ t('admin.profile.twoFactorTitle') }}</span>
              <input
                id="twofa-uri"
                class="field"
                type="text"
                :value="setup.otpauth_uri"
                readonly
              />
            </label>
            <label class="admin-field" for="twofa-code">
              <span>{{ t('admin.profile.codeLabel') }}</span>
              <input
                id="twofa-code"
                v-model="setupCode"
                class="field"
                type="text"
                inputmode="numeric"
                autocomplete="one-time-code"
                data-testid="profile-2fa-code"
              />
            </label>
            <div class="flex flex-wrap gap-2">
              <button
                class="btn btn-primary"
                type="button"
                :disabled="twoFactorBusy || setupCode.trim().length === 0"
                data-testid="profile-2fa-confirm"
                @click="confirmTwoFactor"
              >
                {{ t('admin.profile.confirmCode') }}
              </button>
              <button class="btn" type="button" @click="setup = null">
                {{ t('common.action.cancel') }}
              </button>
            </div>
          </div>
        </template>

        <!-- 已启用：关闭 + 重新生成恢复码 -->
        <template v-else>
          <p class="text-sm text-fg-muted">
            {{ t('admin.profile.disableHint') }}
          </p>
          <label class="admin-field" for="twofa-disable-password">
            <span>{{ t('admin.profile.currentPassword') }}</span>
            <input
              id="twofa-disable-password"
              v-model="disableForm.password"
              class="field"
              type="password"
              autocomplete="current-password"
            />
          </label>
          <label class="admin-field" for="twofa-disable-code">
            <span>{{ t('admin.profile.codeLabel') }}</span>
            <input
              id="twofa-disable-code"
              v-model="disableForm.code"
              class="field"
              type="text"
              inputmode="numeric"
              autocomplete="one-time-code"
            />
          </label>
          <button
            class="btn btn-danger"
            type="button"
            :disabled="twoFactorBusy"
            data-testid="profile-2fa-disable"
            @click="disableTwoFactor"
          >
            {{ t('admin.profile.disableTwoFactor') }}
          </button>

          <h3 class="mt-4 text-base font-semibold">
            {{ t('admin.profile.recoveryCodesTitle') }}
          </h3>
          <p class="text-sm text-fg-muted">
            {{ t('admin.profile.recoveryCodesHint') }}
          </p>
          <p class="text-sm text-fg-muted">
            {{ t('admin.profile.regenerateRecoveryCodesHint') }}
          </p>
          <label class="admin-field" for="twofa-regenerate-password">
            <span>{{ t('admin.profile.currentPassword') }}</span>
            <input
              id="twofa-regenerate-password"
              v-model="regeneratePassword"
              class="field"
              type="password"
              autocomplete="current-password"
            />
          </label>
          <label class="admin-field" for="twofa-regenerate-code">
            <span>{{ t('admin.profile.codeLabel') }}</span>
            <input
              id="twofa-regenerate-code"
              v-model="regenerateCode"
              class="field"
              type="text"
              autocomplete="one-time-code"
            />
          </label>
          <button
            class="btn"
            type="button"
            :disabled="
              twoFactorBusy ||
              regeneratePassword.length === 0 ||
              regenerateCode.trim().length === 0
            "
            data-testid="profile-2fa-regenerate"
            @click="regenerateRecoveryCodes"
          >
            {{ t('admin.profile.regenerateRecoveryCodes') }}
          </button>
        </template>

        <!-- 恢复码：只在这里显示一次 -->
        <div
          v-if="recoveryCodes.length > 0"
          class="admin-recovery"
          data-testid="profile-recovery-codes"
        >
          <h3 class="mt-4 text-base font-semibold">
            {{ t('admin.profile.recoveryCodesTitle') }}
          </h3>
          <p class="text-sm text-fg-muted">
            {{ t('admin.profile.recoveryCodesHint') }}
          </p>
          <ul class="m-0 list-none columns-2 gap-4 p-0">
            <li v-for="code in recoveryCodes" :key="code">
              <code>{{ code }}</code>
            </li>
          </ul>
          <button class="btn mt-2" type="button" @click="copyRecoveryCodes">
            {{ t('admin.profile.copyCodes') }}
          </button>
        </div>
      </section>

      <!-- 会话 -->
      <section class="card mt-4 p-4">
        <h2 class="mt-0 text-lg font-semibold">
          {{ t('admin.profile.sessionsTitle') }}
        </h2>
        <button
          class="btn btn-danger"
          type="button"
          data-testid="profile-logout-all"
          @click="logoutAll"
        >
          {{ t('admin.profile.logoutAll') }}
        </button>
      </section>
    </template>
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

.admin-status {
  display: grid;
  gap: 0.35rem;
  margin-block: 0.5rem;
}

.admin-status > div {
  display: flex;
  gap: 0.5rem;
}

.admin-status dt {
  min-width: 8rem;
  color: var(--fg-muted);
}

.admin-status dd {
  margin: 0;
}

.admin-setup {
  margin-block-start: 0.5rem;
}

.admin-recovery {
  margin-block-start: 0.5rem;
  padding: 0.75rem;
  border: 1px solid var(--warning);
  border-radius: var(--radius);
  background-color: var(--surface-muted);
}
</style>
