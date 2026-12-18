<script setup lang="ts">
import {
  MASK_CREATE,
  MASK_DELETE,
  MASK_READ,
  MASK_UPDATE,
  type PermissionMatrix,
  maskBits,
} from '@/lib/api/types';
import ToggleSwitch from './ToggleSwitch.vue';
import {t} from '../i18n';

const permEdit = defineModel<PermissionMatrix>({required: true});

const RESOURCE_LABELS: Record<string, string> = {
  post: t('admin.users.permPost'),
  comment: t('admin.users.permComment'),
};
/** 矩阵编辑器的四行：资源 × 范围。 */
const RESOURCES = ['post', 'comment'] as const;
type ResourceKey = (typeof RESOURCES)[number];

const SCOPES = [
  {key: 'own', label: () => t('admin.users.permOwn')},
  {key: 'other', label: () => t('admin.users.permOther')},
] as const;
type ScopeKey = (typeof SCOPES)[number]['key'];

const BIT_KEYS = ['read', 'create', 'update', 'delete'] as const;
type BitKey = (typeof BIT_KEYS)[number];

const BIT_VALUES: Record<BitKey, number> = {
  read: MASK_READ,
  create: MASK_CREATE,
  update: MASK_UPDATE,
  delete: MASK_DELETE,
};

const BIT_LABELS: Record<BitKey, string> = {
  read: t('admin.users.permRead'),
  create: t('admin.users.permCreate'),
  update: t('admin.users.permUpdate'),
  delete: t('admin.users.permDelete'),
};

/** 当前掩码里是否包含某个动作位。 */
function hasBit(resource: ResourceKey, scope: ScopeKey, bit: BitKey): boolean {
  return (maskBits(permEdit.value[resource][scope]) & BIT_VALUES[bit]) !== 0;
}

/** 切换一个动作位，并把结果写回十六进制掩码。 */
function setBit(
  resource: ResourceKey,
  scope: ScopeKey,
  bit: BitKey,
  enabled: boolean,
): void {
  const current = maskBits(permEdit.value[resource][scope]);
  const next = enabled ? current | BIT_VALUES[bit] : current & ~BIT_VALUES[bit];
  permEdit.value = {
    ...permEdit.value,
    [resource]: {
      ...permEdit.value[resource],
      [scope]: next.toString(16).toUpperCase(),
    },
  };
}

function resourceLabel(resource: ResourceKey): string {
  return RESOURCE_LABELS[resource] ?? resource;
}

function bitAria(resource: ResourceKey, scope: ScopeKey, bit: BitKey): string {
  return `${resourceLabel(resource)} · ${t(`admin.users.perm${scope === 'own' ? 'Own' : 'Other'}`)} · ${BIT_LABELS[bit]}`;
}
</script>

<template>
  <div class="perm-groups mt-2" data-testid="user-permissions">
    <section v-for="resource in RESOURCES" :key="resource" class="perm-group">
      <header class="perm-group__head">
        <h3 class="perm-group__title">{{ RESOURCE_LABELS[resource] }}</h3>
        <span class="perm-group__hex">
          {{ t('admin.users.permOwn') }}
          <code>{{ permEdit[resource].own }}</code>
          · {{ t('admin.users.permOther') }}
          <code>{{ permEdit[resource].other }}</code>
        </span>
      </header>

      <div
        class="perm-grid"
        role="group"
        :aria-label="RESOURCE_LABELS[resource]"
      >
        <div class="perm-grid__head">
          <span>{{ t('admin.users.permScope') }}</span>
          <span v-for="bit in BIT_KEYS" :key="bit">{{ BIT_LABELS[bit] }}</span>
          <span>{{ t('admin.users.permMask') }}</span>
        </div>
        <div v-for="scope in SCOPES" :key="scope.key" class="perm-grid__row">
          <span class="perm-grid__scope">{{ scope.label() }}</span>
          <ToggleSwitch
            v-for="bit in BIT_KEYS"
            :key="bit"
            :model-value="hasBit(resource, scope.key, bit)"
            :aria-label="bitAria(resource, scope.key, bit)"
            :testid="`perm-${resource}-${scope.key}-${bit}`"
            @update:model-value="setBit(resource, scope.key, bit, $event)"
          />
          <code class="perm-grid__hex">{{
            permEdit[resource][scope.key]
          }}</code>
        </div>
      </div>

      <p class="perm-group__hint">
        {{
          resource === 'post'
            ? t('admin.users.permPostHint')
            : t('admin.users.permCommentHint')
        }}
      </p>
    </section>
  </div>
  <p class="mt-1 text-xs text-fg-muted">{{ t('admin.users.permLegendNew') }}</p>
</template>

<style scoped>
/* 权限矩阵：资源一张卡片，行 = 范围，列 = 读/增/改/删，右侧显示生成的掩码。 */
.perm-groups {
  display: grid;
  gap: 0.9rem;
}

.perm-group {
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 0.75rem 0.9rem;
  background-color: var(--surface-muted);
}

.perm-group__head {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 0.6rem;
  margin-block-end: 0.5rem;
}

.perm-group__title {
  margin: 0;
  font-size: 0.95rem;
  font-weight: 600;
}

.perm-group__hex {
  margin-inline-start: auto;
  font-size: 0.78rem;
  color: var(--fg-muted);
}

.perm-group__hex code {
  padding: 0 0.3rem;
  border: 1px solid var(--border);
  border-radius: 0.3rem;
  background-color: var(--surface);
  font-weight: 600;
  color: var(--fg);
}

.perm-grid {
  display: grid;
  gap: 0.3rem 0.75rem;
}

.perm-grid__head,
.perm-grid__row {
  display: grid;
  grid-template-columns:
    minmax(4.5rem, 1fr) repeat(4, minmax(2.6rem, auto))
    minmax(2.5rem, auto);
  align-items: center;
  gap: 0.5rem;
}

.perm-grid__head {
  font-size: 0.72rem;
  color: var(--fg-muted);
}

.perm-grid__head span:not(:first-child):not(:last-child) {
  text-align: center;
}

.perm-grid__row {
  padding-block: 0.3rem;
  border-block-start: 1px solid var(--border);
}

.perm-grid__scope {
  font-size: 0.85rem;
}

.perm-grid__hex {
  justify-self: end;
  min-width: 1.6rem;
  padding: 0 0.3rem;
  border-radius: 0.3rem;
  background-color: var(--surface);
  border: 1px solid var(--border);
  text-align: center;
  font-weight: 600;
}

.perm-group__hint {
  margin: 0.5rem 0 0;
  font-size: 0.75rem;
  color: var(--fg-muted);
}
</style>
