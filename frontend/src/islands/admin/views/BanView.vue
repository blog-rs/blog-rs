<script setup lang="ts">
/**
 * 封禁提示页：被禁账号尝试登录时展示。
 *
 * 信息来自登录/会话返回的 `account-banned` 问题详情（原因、解封时间）。
 */
import {computed} from 'vue';

import {adminHref, navigate} from '../router';
import {clearSession, session} from '../session';
import {t} from '../i18n';

const until = computed(() => {
  const raw = session.ban?.until;
  if (!raw) {
    return null;
  }
  const date = new Date(raw);
  if (Number.isNaN(date.getTime())) {
    return raw;
  }
  const locale = document.documentElement.lang || 'zh-CN';
  return new Intl.DateTimeFormat(locale, {
    dateStyle: 'long',
    timeStyle: 'short',
  }).format(date);
});

const permanent = computed(() => session.ban !== null && !session.ban.until);

function backToLogin(): void {
  clearSession();
  navigate(adminHref('login'), {replace: true});
}
</script>

<template>
  <section class="ban-page">
    <div class="ban-page__card card">
      <div class="ban-page__icon" aria-hidden="true">
        <svg viewBox="0 0 24 24">
          <path d="M12 3l7 3v5c0 4.4-3 8.4-7 10-4-1.6-7-5.6-7-10V6l7-3z" />
          <path d="M9 9l6 6M15 9l-6 6" />
        </svg>
      </div>

      <h1 class="ban-page__title">{{ t('admin.ban.pageTitle') }}</h1>
      <p class="ban-page__subtitle">{{ t('admin.ban.pageSubtitle') }}</p>

      <dl class="ban-page__details">
        <div v-if="session.ban?.reason">
          <dt>{{ t('admin.ban.reason') }}</dt>
          <dd data-testid="ban-page-reason">{{ session.ban.reason }}</dd>
        </div>
        <div>
          <dt>{{ t('admin.ban.until') }}</dt>
          <dd data-testid="ban-page-until">
            {{ permanent ? t('admin.ban.permanentLabel') : until }}
          </dd>
        </div>
      </dl>

      <div class="ban-page__actions">
        <a class="btn" href="/">{{ t('admin.app.backToSite') }}</a>
        <button type="button" class="btn btn-primary" @click="backToLogin">
          {{ t('admin.ban.backToLogin') }}
        </button>
      </div>
    </div>
  </section>
</template>

<style scoped>
.ban-page {
  flex: 1;
  display: grid;
  place-items: center;
  padding: 2rem 1rem;
}

.ban-page__card {
  width: min(30rem, 100%);
  padding: 2rem;
  text-align: center;
}

.ban-page__icon {
  width: 3rem;
  height: 3rem;
  margin: 0 auto 1rem;
  color: var(--danger);
}

.ban-page__icon svg {
  width: 100%;
  height: 100%;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.6;
  stroke-linecap: round;
  stroke-linejoin: round;
}

.ban-page__title {
  margin: 0;
  font-size: 1.4rem;
  font-weight: 700;
}

.ban-page__subtitle {
  margin: 0.5rem 0 0;
  color: var(--fg-muted);
  font-size: 0.95rem;
}

.ban-page__details {
  margin: 1.25rem 0 0;
  padding: 0.9rem 1rem;
  border: 1px solid var(--border);
  border-radius: var(--radius);
  background-color: var(--surface-muted);
  text-align: start;
}

.ban-page__details div + div {
  margin-block-start: 0.6rem;
}

.ban-page__details dt {
  font-size: 0.75rem;
  color: var(--fg-muted);
}

.ban-page__details dd {
  margin: 0.15rem 0 0;
  overflow-wrap: anywhere;
}

.ban-page__actions {
  display: flex;
  justify-content: center;
  gap: 0.6rem;
  margin-block-start: 1.5rem;
}
</style>
