<script setup lang="ts">
/**
 * 封禁对话框：原因 + 日期时间选择，或直接永久封禁。
 *
 * 只负责收集输入并抛出 `submit`；API 调用与刷新由 UsersView 负责。
 */
import {computed, nextTick, onBeforeUnmount, ref, watch} from 'vue';

import type {User} from '@/lib/api/types';
import {parseWallClock, toDatetimeLocalValue} from '@/lib/datetime';
import {t} from '../i18n';

import DateTimePicker from './DateTimePicker.vue';

const props = defineProps<{
  open: boolean;
  user: User | null;
  saving: boolean;
  /** 服务端 422 的字段错误（field 为后端字段名）。 */
  serverError?: {field: string | null; message: string} | null;
}>();

const emit = defineEmits<{
  close: [];
  submit: [payload: {reason: string | null; until: string | null}];
}>();

const reason = ref('');
const untilLocal = ref('');
const error = ref<string | null>(null);
const errorField = ref<'reason' | 'until' | null>(null);
const reasonInput = ref<HTMLTextAreaElement | null>(null);

const isEditing = computed(() => Boolean(props.user?.ban));
const title = computed(() =>
  isEditing.value ? t('admin.ban.editTitle') : t('admin.ban.createTitle'),
);

watch(
  () => [props.open, props.user] as const,
  async ([open]) => {
    if (!open) {
      return;
    }
    error.value = null;
    errorField.value = null;
    reason.value = props.user?.ban?.reason ?? '';
    untilLocal.value = props.user?.ban?.banned_until
      ? toDatetimeLocalValue(props.user.ban.banned_until)
      : '';
    await nextTick();
    reasonInput.value?.focus();
  },
);

function close(): void {
  if (props.saving) {
    return;
  }
  emit('close');
}

function untilIsFuture(): boolean {
  const clock = parseWallClock(untilLocal.value);
  if (!clock) {
    return false;
  }
  const at = new Date(
    clock.year,
    clock.month - 1,
    clock.day,
    clock.hour,
    clock.minute,
    clock.second,
  );
  return at.getTime() > Date.now();
}

function submitTimed(): void {
  if (props.saving) {
    return;
  }
  if (!untilLocal.value) {
    error.value = t('admin.ban.untilRequired');
    errorField.value = 'until';
    return;
  }
  if (!untilIsFuture()) {
    error.value = t('admin.ban.untilFuture');
    errorField.value = 'until';
    return;
  }
  error.value = null;
  errorField.value = null;
  emit('submit', {
    reason: reason.value.trim() || null,
    until: untilLocal.value,
  });
}

function submitPermanent(): void {
  if (props.saving) {
    return;
  }
  error.value = null;
  errorField.value = null;
  emit('submit', {
    reason: reason.value.trim() || null,
    until: null,
  });
}

const shownError = computed(
  () => error.value ?? props.serverError?.message ?? null,
);
const shownField = computed<'reason' | 'until' | null>(() => {
  const field = errorField.value ?? props.serverError?.field ?? null;
  if (field === 'reason' || field === 'until') {
    return field;
  }
  return null;
});

function clearError(): void {
  error.value = null;
  errorField.value = null;
}

function onKeydown(event: KeyboardEvent): void {
  if (event.key === 'Escape') {
    close();
  }
}

watch(
  () => props.open,
  open => {
    if (open) {
      document.addEventListener('keydown', onKeydown);
    } else {
      document.removeEventListener('keydown', onKeydown);
    }
  },
);

onBeforeUnmount(() => document.removeEventListener('keydown', onKeydown));
</script>

<template>
  <Teleport to="body">
    <div v-if="open" class="ban-overlay" @mousedown.self="close">
      <section
        class="ban-dialog card"
        role="dialog"
        aria-modal="true"
        :aria-label="title"
        data-testid="ban-dialog"
      >
        <header class="ban-dialog__header">
          <h2 class="ban-dialog__title">{{ title }}</h2>
          <button
            type="button"
            class="ban-dialog__close"
            :aria-label="t('common.action.close')"
            @click="close"
          >
            ×
          </button>
        </header>

        <p class="text-sm text-fg-muted">
          {{
            t('admin.ban.target', {
              name: user?.display_name || user?.username || '',
            })
          }}
        </p>

        <label class="ban-dialog__field">
          <span>{{ t('admin.ban.reason') }}</span>
          <textarea
            ref="reasonInput"
            v-model="reason"
            class="field"
            :class="{'field-invalid': shownField === 'reason'}"
            rows="3"
            maxlength="500"
            :placeholder="t('admin.ban.reasonPlaceholder')"
            data-testid="ban-reason"
            @input="clearError"
          ></textarea>
        </label>

        <div
          class="ban-dialog__field"
          :class="{'ban-dialog__field--invalid': shownField === 'until'}"
        >
          <span>{{ t('admin.ban.until') }}</span>
          <DateTimePicker
            v-model="untilLocal"
            :label="t('admin.ban.until')"
            @update:model-value="clearError"
          />
          <small class="text-fg-muted">{{ t('admin.ban.timezoneHint') }}</small>
        </div>

        <p
          v-if="shownError"
          class="ban-dialog__error"
          role="alert"
          data-testid="ban-error"
        >
          {{ shownError }}
        </p>

        <footer class="ban-dialog__footer">
          <button type="button" class="btn" :disabled="saving" @click="close">
            {{ t('common.action.cancel') }}
          </button>
          <button
            type="button"
            class="btn btn-danger"
            :disabled="saving"
            data-testid="ban-permanent"
            @click="submitPermanent"
          >
            {{ t('admin.ban.permanent') }}
          </button>
          <button
            type="button"
            class="btn btn-primary"
            :disabled="saving"
            data-testid="ban-confirm"
            @click="submitTimed"
          >
            {{ saving ? t('common.state.saving') : t('admin.ban.confirm') }}
          </button>
        </footer>
      </section>
    </div>
  </Teleport>
</template>

<style scoped>
.ban-overlay {
  position: fixed;
  inset: 0;
  z-index: 60;
  display: grid;
  place-items: center;
  padding: 1rem;
  background-color: rgb(0 0 0 / 0.45);
}

.ban-dialog {
  width: min(26rem, 100%);
  margin: 0;
  padding: 1.1rem 1.2rem 1.2rem;
}

.ban-dialog__header {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.ban-dialog__title {
  margin: 0;
  font-size: 1.15rem;
  font-weight: 600;
}

.ban-dialog__close {
  border: none;
  background: transparent;
  color: var(--fg-muted);
  font-size: 1.4rem;
  line-height: 1;
  cursor: pointer;
}

.ban-dialog__field {
  display: block;
  margin-block-start: 0.85rem;
}

.ban-dialog__field > span {
  display: block;
  margin-block-end: 0.25rem;
  font-size: 0.85rem;
  color: var(--fg-muted);
}

.ban-dialog__field--invalid :deep(.dtp__trigger) {
  border-color: var(--danger);
}

.ban-dialog__error {
  margin-block-start: 0.6rem;
  color: var(--danger);
  font-size: 0.85rem;
}

.ban-dialog__footer {
  display: flex;
  flex-wrap: wrap;
  justify-content: flex-end;
  gap: 0.5rem;
  margin-block-start: 1rem;
}
</style>
