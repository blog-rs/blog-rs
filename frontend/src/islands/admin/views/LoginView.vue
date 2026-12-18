<script setup lang="ts">
/**
 * 登录 + 两步验证（两阶段）。
 *
 * 契约（API.md §5、§6）：
 * - `POST /auth/sessions` 有三种返回：authenticated / 2fa_required / 2fa_enrollment_required；
 * - 2FA 第二阶段用 `POST /auth/2fa/challenges`，需要 `2fa_challenge` Cookie（HttpOnly）；
 * - 登录本身没有会话，因此**不带 CSRF**（csrf: 'skip'）。
 *
 * 安全：失败时后端对「账号不存在」与「密码错误」返回同一响应，
 * 界面也显示同一条文案，不泄漏账号是否存在。
 */
import {computed, ref} from 'vue';

import {apiFetch} from '@/lib/api/client';
import {ApiError} from '@/lib/api/errors';
import type {LoginResult} from '@/lib/api/types';
import {adminHref, finishLogin} from '../router';
import {loadSession, markBanned, session} from '../session';
import {errorMessage, notify} from '../feedback';
import {t} from '../i18n';

import ToggleSwitch from '../components/ToggleSwitch.vue';

type Stage = 'credentials' | 'challenge' | 'enroll';

const stage = ref<Stage>('credentials');
const username = ref('');
const password = ref('');
const code = ref('');
const method = ref<'totp' | 'email' | 'recovery_code'>('totp');
const trustDevice = ref(false);
const submitting = ref(false);
const errorText = ref<string | null>(null);
const emailSent = ref(false);
const methods = ref<string[]>(['totp']);

const canSubmit = computed(
  () => username.value.trim().length > 0 && password.value.length > 0,
);
const canVerify = computed(() => code.value.trim().length >= 4);

async function submitCredentials(): Promise<void> {
  if (!canSubmit.value || submitting.value) {
    return;
  }
  submitting.value = true;
  errorText.value = null;
  try {
    const result = await apiFetch<LoginResult>('/auth/sessions', {
      method: 'POST',
      csrf: 'skip',
      body: {username: username.value.trim(), password: password.value},
    });

    await handleLoginResult(result);
  } catch (error) {
    if (isAccountBanned(error)) {
      markBanned({
        reason: error.banReason ?? null,
        until: error.bannedUntil ?? null,
      });
      return;
    }
    errorText.value = errorMessage(error, t);
  } finally {
    submitting.value = false;
  }
}

async function handleLoginResult(result: LoginResult): Promise<void> {
  if (result.status === 'authenticated') {
    await loadSession();
    finishLogin();
    return;
  }
  if (result.status === '2fa_required') {
    methods.value = result.methods.length > 0 ? result.methods : ['totp'];
    method.value = methods.value.includes('totp')
      ? 'totp'
      : (methods.value[0] as 'email');
    stage.value = 'challenge';
    return;
  }
  // 2fa_enrollment_required：会话受限，只能做绑定与登出。
  stage.value = 'enroll';
}

function isAccountBanned(error: unknown): error is ApiError {
  return error instanceof ApiError && error.type.endsWith('/account-banned');
}

async function sendEmailCode(): Promise<void> {
  errorText.value = null;
  try {
    await apiFetch('/auth/2fa/email-codes', {method: 'POST', csrf: 'skip'});
    emailSent.value = true;
    method.value = 'email';
    notify(t('admin.login.emailCodeSent'), 'success');
  } catch (error) {
    errorText.value = errorMessage(error, t);
  }
}

async function submitChallenge(): Promise<void> {
  if (!canVerify.value || submitting.value) {
    return;
  }
  submitting.value = true;
  errorText.value = null;
  try {
    await apiFetch('/auth/2fa/challenges', {
      method: 'POST',
      csrf: 'skip',
      body: {
        method: method.value,
        code: code.value.trim(),
        trust_device: trustDevice.value,
      },
    });
    await loadSession();
    finishLogin();
  } catch (error) {
    if (isAccountBanned(error)) {
      markBanned({
        reason: error.banReason ?? null,
        until: error.bannedUntil ?? null,
      });
      return;
    }
    errorText.value = errorMessage(error, t);
  } finally {
    submitting.value = false;
  }
}
</script>

<template>
  <section class="admin-login card">
    <h1 class="mt-0 text-2xl font-bold">{{ t('admin.login.title') }}</h1>

    <!-- 第一阶段：账号密码 -->
    <form v-if="stage === 'credentials'" @submit.prevent="submitCredentials">
      <p class="text-fg-muted">{{ t('admin.login.subtitle') }}</p>

      <label class="admin-field">
        <span>{{ t('admin.login.username') }}</span>
        <input
          v-model="username"
          class="field"
          name="username"
          autocomplete="username"
          required
          data-testid="login-username"
        />
      </label>

      <label class="admin-field">
        <span>{{ t('admin.login.password') }}</span>
        <input
          v-model="password"
          class="field"
          type="password"
          name="password"
          autocomplete="current-password"
          required
          data-testid="login-password"
        />
      </label>

      <p
        v-if="errorText"
        class="admin-error"
        role="alert"
        data-testid="login-error"
      >
        {{ errorText }}
      </p>

      <button
        class="btn btn-primary"
        type="submit"
        :disabled="submitting || !canSubmit"
        data-testid="login-submit"
      >
        {{ submitting ? t('admin.login.submitting') : t('admin.login.submit') }}
      </button>
    </form>

    <!-- 第二阶段：两步验证 -->
    <form v-else-if="stage === 'challenge'" @submit.prevent="submitChallenge">
      <h2 class="text-xl font-semibold">
        {{ t('admin.login.challengeTitle') }}
      </h2>
      <p class="text-fg-muted">
        {{
          method === 'email'
            ? t('admin.login.challengeDescriptionEmail')
            : method === 'recovery_code'
              ? t('admin.login.challengeDescriptionRecovery')
              : t('admin.login.challengeDescription')
        }}
      </p>

      <fieldset v-if="methods.length > 1" class="admin-fieldset">
        <legend>{{ t('admin.login.methodTotp') }}</legend>
        <label v-if="methods.includes('totp')" class="admin-radio">
          <input v-model="method" type="radio" value="totp" />
          <span>{{ t('admin.login.methodTotp') }}</span>
        </label>
        <label v-if="methods.includes('email')" class="admin-radio">
          <input v-model="method" type="radio" value="email" />
          <span>{{ t('admin.login.methodEmail') }}</span>
        </label>
        <label v-if="methods.includes('recovery_code')" class="admin-radio">
          <input v-model="method" type="radio" value="recovery_code" />
          <span>{{ t('admin.login.methodRecoveryCode') }}</span>
        </label>
      </fieldset>

      <label class="admin-field">
        <span>{{ t('admin.login.codeLabel') }}</span>
        <input
          v-model="code"
          class="field"
          name="code"
          inputmode="numeric"
          autocomplete="one-time-code"
          required
          data-testid="login-code"
        />
      </label>

      <ToggleSwitch
        v-model="trustDevice"
        :label="t('admin.login.trustDevice')"
      />

      <p
        v-if="errorText"
        class="admin-error"
        role="alert"
        data-testid="login-error"
      >
        {{ errorText }}
      </p>

      <div class="mt-3 flex flex-wrap gap-2">
        <button
          class="btn btn-primary"
          type="submit"
          :disabled="submitting || !canVerify"
          data-testid="login-verify"
        >
          {{
            submitting ? t('admin.login.verifying') : t('admin.login.verify')
          }}
        </button>
        <button
          v-if="methods.includes('email')"
          class="btn"
          type="button"
          :disabled="emailSent"
          @click="sendEmailCode"
        >
          {{ t('admin.login.sendEmailCode') }}
        </button>
        <button class="btn" type="button" @click="stage = 'credentials'">
          {{ t('admin.login.backToLogin') }}
        </button>
      </div>
    </form>

    <!-- 强制绑定 2FA -->
    <div v-else>
      <h2 class="text-xl font-semibold">
        {{ t('admin.login.enrollmentTitle') }}
      </h2>
      <p class="text-fg-muted">{{ t('admin.login.enrollmentDescription') }}</p>
      <a class="btn btn-primary mt-3" :href="adminHref('profile')">
        {{ t('admin.login.enrollmentCta') }}
      </a>
    </div>

    <p
      v-if="session.status === 'anonymous' && session.error"
      class="admin-error"
      role="alert"
    >
      {{ t(session.error) }}
    </p>
  </section>
</template>

<style scoped>
.admin-login {
  max-width: 26rem;
  margin: 3rem auto;
  padding: 1.5rem;
  width: 100%;
}

.admin-field {
  display: block;
  margin-block: 0.75rem;
}

.admin-field > span {
  display: block;
  margin-block-end: 0.25rem;
  font-size: 0.9rem;
}

.admin-fieldset {
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 0.5rem 0.75rem;
  margin-block: 0.75rem;
}

.admin-radio,
.admin-checkbox {
  display: flex;
  align-items: center;
  gap: 0.4rem;
  font-size: 0.9rem;
}

.admin-error {
  color: var(--danger);
  margin-block: 0.5rem;
}
</style>
