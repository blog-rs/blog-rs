<script setup lang="ts">
/**
 * 站点设置：可读化渲染 + 只提交被修改过的键。
 *
 * 契约（API.md §15）：
 * - 读取 `GET /settings`，返回「白名单键 → 值」的扁平对象；
 * - 保存 `PATCH /settings`，只接受白名单键，未知键 422；
 * - 只读键：`security.*` 与 `eol.safe_mode_strict`，由配置/环境决定，界面禁用且**不提交**。
 *
 * 可读性：每个键都有中文/英文标签与说明（`admin.settings.labels|hints`），
 * 按 `site / content / comment / registration / csp` 分组；只读键折叠进 `<details>`。
 */
import {computed, onMounted, ref, watch} from 'vue';

import {apiFetch} from '@/lib/api/client';
import type {SiteSettings} from '@/lib/api/types';
import {errorMessage, notify, useAsync} from '../feedback';
import {t} from '../i18n';

import ToggleSwitch from '../components/ToggleSwitch.vue';

const settings = useAsync<SiteSettings>(
  async () => (await apiFetch<SiteSettings>('/settings')) ?? {},
  t,
);

const draft = ref<SiteSettings>({});
const original = ref<SiteSettings>({});
const saving = ref(false);

watch(settings.data, value => {
  const source = value ?? {};
  original.value = {...source};
  draft.value = {...source};
});

const keys = computed(() => Object.keys(draft.value));

/** 只读键：security.* 与 eol.safe_mode_strict。 */
function isReadonly(key: string): boolean {
  return (
    key.startsWith('security.') ||
    key === 'eol.safe_mode_strict' ||
    (key === 'site.base_url' &&
      draft.value['security.site_url_managed'] === true)
  );
}

const editableKeys = computed(() => keys.value.filter(key => !isReadonly(key)));
const readonlyKeys = computed(() => keys.value.filter(key => isReadonly(key)));

const changedKeys = computed(() =>
  editableKeys.value.filter(key => draft.value[key] !== original.value[key]),
);

function labelFor(key: string): string {
  const translation = t(`admin.settings.labels.${key}` as never);
  return translation === `admin.settings.labels.${key}` ? key : translation;
}

function hintFor(key: string): string {
  const translation = t(`admin.settings.hints.${key}` as never);
  return translation === `admin.settings.hints.${key}`
    ? t('admin.settings.unknownKeyHint')
    : translation;
}

const GROUP_ORDER = [
  'site',
  'content',
  'comment',
  'registration',
  'csp',
] as const;

/** 按前缀分组；未知前缀落到「其他」。 */
const groups = computed(() => {
  const buckets = new Map<string, string[]>();
  for (const key of editableKeys.value) {
    const prefix = key.split('.')[0] ?? 'other';
    const group = (GROUP_ORDER as readonly string[]).includes(prefix)
      ? prefix
      : 'other';
    buckets.set(group, [...(buckets.get(group) ?? []), key]);
  }
  const order = [...GROUP_ORDER, 'other'];
  return order
    .filter(group => (buckets.get(group) ?? []).length > 0)
    .map(group => ({
      id: group,
      label: (() => {
        const translation = t(`admin.settings.groups.${group}` as never);
        return translation === `admin.settings.groups.${group}`
          ? group
          : translation;
      })(),
      keys: buckets.get(group) ?? [],
    }));
});

function inputId(key: string): string {
  return `setting-${key.replace(/[^a-z0-9]+/gi, '-')}`;
}

function isChanged(key: string): boolean {
  return draft.value[key] !== original.value[key];
}

function changedCount(list: string[]): number {
  return list.filter(isChanged).length;
}

function setNumber(key: string, event: Event): void {
  const target = event.target;
  if (!(target instanceof HTMLInputElement)) {
    return;
  }
  const parsed = Number(target.value);
  draft.value[key] = Number.isFinite(parsed) ? parsed : 0;
}

function setText(key: string, event: Event): void {
  const target = event.target;
  if (target instanceof HTMLInputElement) {
    draft.value[key] = target.value;
  }
}

async function save(): Promise<void> {
  if (saving.value || changedKeys.value.length === 0) {
    return;
  }
  saving.value = true;
  const body: SiteSettings = {};
  for (const key of changedKeys.value) {
    const value = draft.value[key];
    if (value !== undefined) {
      body[key] = value;
    }
  }
  try {
    await apiFetch('/settings', {method: 'PATCH', body});
    notify(t('admin.settings.saved'), 'success');
    await settings.reload();
  } catch (caught) {
    notify(errorMessage(caught, t), 'error');
  } finally {
    saving.value = false;
  }
}

onMounted(() => {
  void settings.reload();
});
</script>

<template>
  <section>
    <h1 class="mt-0 text-2xl font-bold">{{ t('admin.settings.title') }}</h1>
    <p class="text-fg-muted">{{ t('admin.settings.subtitle') }}</p>

    <p v-if="settings.loading.value" class="mt-4 text-fg-muted">
      {{ t('common.state.loading') }}
    </p>
    <p v-else-if="settings.error.value" class="admin-error mt-4" role="alert">
      {{ settings.error.value }}
    </p>
    <p v-else-if="keys.length === 0" class="mt-4 text-fg-muted">
      {{ t('admin.settings.empty') }}
    </p>

    <form v-else class="mt-4 space-y-4" @submit.prevent="save">
      <section
        v-for="group in groups"
        :key="group.id"
        class="card settings-group"
      >
        <header class="settings-group__header">
          <h2 class="settings-group__title">{{ group.label }}</h2>
          <span
            v-if="changedCount(group.keys) > 0"
            class="badge settings-group__badge"
          >
            {{
              t('admin.settings.unsavedCount', {
                count: changedCount(group.keys),
              })
            }}
          </span>
        </header>
        <div class="admin-settings-list settings-group__body">
          <div
            v-for="key in group.keys"
            :key="key"
            class="admin-setting-row"
            :class="{'admin-setting-row--changed': isChanged(key)}"
          >
            <div class="admin-setting-row__label">
              <label :for="inputId(key)" class="settings-label">{{
                labelFor(key)
              }}</label>
              <p class="m-0 text-sm text-fg-muted">{{ hintFor(key) }}</p>
              <code class="text-xs text-fg-muted">{{ key }}</code>
            </div>
            <div class="admin-setting-row__control settings-control">
              <ToggleSwitch
                v-if="typeof draft[key] === 'boolean'"
                :id="inputId(key)"
                :model-value="draft[key] === true"
                :testid="inputId(key)"
                :label="
                  draft[key] === true
                    ? t('admin.settings.boolTrue')
                    : t('admin.settings.boolFalse')
                "
                @update:model-value="draft[key] = $event"
              />
              <input
                v-else-if="typeof draft[key] === 'number'"
                :id="inputId(key)"
                class="field settings-input"
                type="number"
                :value="String(draft[key])"
                :data-testid="inputId(key)"
                @input="setNumber(key, $event)"
              />
              <input
                v-else
                :id="inputId(key)"
                class="field settings-input"
                type="text"
                :value="String(draft[key] ?? '')"
                :data-testid="inputId(key)"
                @input="setText(key, $event)"
              />
              <span v-if="isChanged(key)" class="settings-unsaved">
                {{ t('admin.settings.unsaved') }}
              </span>
            </div>
          </div>
        </div>
      </section>

      <details
        v-if="readonlyKeys.length > 0"
        class="card settings-group settings-group--readonly"
      >
        <summary class="settings-group__summary">
          {{ t('admin.settings.readonlySection') }}
          <span class="badge ms-2">{{ readonlyKeys.length }}</span>
        </summary>
        <div class="admin-settings-list settings-group__body">
          <div v-for="key in readonlyKeys" :key="key" class="admin-setting-row">
            <div class="admin-setting-row__label">
              <span class="font-medium">{{ labelFor(key) }}</span>
              <p class="m-0 text-sm text-fg-muted">{{ hintFor(key) }}</p>
              <code class="text-xs text-fg-muted">{{ key }}</code>
            </div>
            <div class="admin-setting-row__control">
              <input
                class="field settings-input"
                type="text"
                :value="String(draft[key] ?? '')"
                disabled
              />
            </div>
          </div>
        </div>
      </details>

      <div class="settings-actions">
        <button
          class="btn btn-primary"
          type="submit"
          :disabled="saving || changedKeys.length === 0"
          data-testid="settings-save"
        >
          {{ saving ? t('common.state.saving') : t('admin.settings.save') }}
        </button>
        <span class="text-sm text-fg-muted">
          {{ t('common.total', {count: changedKeys.length}) }}
        </span>
      </div>
    </form>
  </section>
</template>

<style scoped>
.settings-group {
  padding: 0;
  overflow: hidden;
}

.settings-group__header {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.5rem;
  padding: 0.85rem 1.1rem;
  border-block-end: 1px solid var(--border);
  background-color: var(--surface-muted);
}

.settings-group__title {
  margin: 0;
  font-size: 1rem;
  font-weight: 600;
}

.settings-group__badge {
  border-color: var(--accent);
  color: var(--accent);
}

.settings-group__body {
  margin-top: 0;
  padding: 0.25rem 1.1rem;
}

.settings-group__body .admin-setting-row {
  padding-block: 0.8rem;
  align-items: center;
}

.settings-group__body .admin-setting-row:last-child {
  padding-block-end: 0.8rem;
  border-block-end: 0;
}

.admin-setting-row--changed {
  box-shadow: inset 3px 0 0 var(--accent);
  padding-inline-start: 0.7rem;
}

.settings-label {
  font-weight: 500;
}

.settings-control {
  gap: 0.6rem;
  flex-wrap: wrap;
}

.settings-input {
  width: min(100%, 16rem);
}

.settings-unsaved {
  padding: 0.05rem 0.45rem;
  border: 1px solid var(--accent);
  border-radius: 999px;
  color: var(--accent);
  font-size: 0.72rem;
  white-space: nowrap;
}

.settings-group--readonly {
  padding: 1rem 1.1rem;
}

.settings-group__summary {
  cursor: pointer;
  font-weight: 600;
}

.settings-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.75rem;
}
</style>
