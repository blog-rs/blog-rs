<script setup lang="ts">
/**
 * 分类：两级列表 + 新建/编辑表单 + 删除。
 *
 * 契约（API.md §9）：
 * - 列表 `GET /categories`（游标分页，走 usePagedList）；
 * - 新建 `POST /categories`，编辑 `PATCH /categories/{id}`，删除 `DELETE /categories/{id}`；
 * - `parent_id` 最多两级：上级必须是顶级分类，否则 422。
 *
 * 422 的 `errors[]` 通过 `ApiError.fieldErrors()` 映射到对应输入框旁。
 * 注意：后端的 `message` 是英文（API.md 开头声明全站英文输出），
 * **绝不渲染**；这里只按字段名定位，文案用本地化的 `errors.fieldInvalid`。
 */
import {computed, onMounted, ref} from 'vue';

import {apiFetch} from '@/lib/api/client';
import {ApiError} from '@/lib/api/errors';
import type {Category} from '@/lib/api/types';
import {errorMessage, notify} from '../feedback';
import {t} from '../i18n';
import {usePagedList} from '../usePagedList';

interface CategoryForm {
  /** null 表示新建；否则是被编辑分类的 id。 */
  id: string | null;
  name: string;
  slug: string;
  description: string;
  /** 空串表示作为顶级分类（提交时转成 null）。 */
  parentId: string;
}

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
} = usePagedList<Category>({path: '/categories', pageSize: 100});

const saving = ref(false);
const busyId = ref<string | null>(null);
const fieldErrors = ref<Record<string, string>>({});

function emptyForm(): CategoryForm {
  return {id: null, name: '', slug: '', description: '', parentId: ''};
}

const form = ref<CategoryForm>(emptyForm());

/** 顶级分类（`parent_id === null`）。 */
const roots = computed(() =>
  items.value.filter(item => item.parent_id === null),
);

/** 上级分类只能选顶级分类，且不能选自己。 */
const parentOptions = computed(() =>
  roots.value.filter(item => item.id !== form.value.id),
);

/** 某个顶级分类下的子分类（用于缩进展示）。 */
function childrenOf(parentId: string): Category[] {
  return items.value.filter(item => item.parent_id === parentId);
}

function startCreate(): void {
  form.value = emptyForm();
  fieldErrors.value = {};
}

function startEdit(category: Category): void {
  form.value = {
    id: category.id,
    name: category.name,
    slug: category.slug,
    description: category.description ?? '',
    parentId: category.parent_id ?? '',
  };
  fieldErrors.value = {};
}

/** 把 422 的字段错误落到对应输入框；只保留字段位置，不展示后端英文。 */
function applyFieldErrors(err: unknown): void {
  fieldErrors.value = {};
  if (err instanceof ApiError && err.status === 422) {
    const localized: Record<string, string> = {};
    for (const field of Object.keys(err.fieldErrors())) {
      localized[field] = t('errors.fieldInvalid');
    }
    fieldErrors.value = localized;
  }
}

async function save(): Promise<void> {
  if (saving.value) {
    return;
  }
  saving.value = true;
  fieldErrors.value = {};

  const body: Record<string, unknown> = {
    name: form.value.name.trim(),
    description: form.value.description.trim(),
    parent_id: form.value.parentId === '' ? null : form.value.parentId,
  };
  const slug = form.value.slug.trim();
  // 留空表示交给后端生成（见 admin.categories.slugHint）。
  if (slug.length > 0) {
    body['slug'] = slug;
  }

  try {
    if (form.value.id === null) {
      await apiFetch('/categories', {method: 'POST', body});
      notify(t('admin.categories.created'), 'success');
    } else {
      await apiFetch(`/categories/${encodeURIComponent(form.value.id)}`, {
        method: 'PATCH',
        body,
      });
      notify(t('admin.categories.saved'), 'success');
    }
    startCreate();
    await reload();
  } catch (err) {
    applyFieldErrors(err);
    notify(errorMessage(err, t), 'error');
  } finally {
    saving.value = false;
  }
}

async function remove(category: Category): Promise<void> {
  if (
    !window.confirm(t('admin.categories.deleteConfirm', {name: category.name}))
  ) {
    return;
  }
  busyId.value = category.id;
  try {
    await apiFetch(`/categories/${encodeURIComponent(category.id)}`, {
      method: 'DELETE',
    });
    notify(t('admin.categories.deleted'), 'success');
    if (form.value.id === category.id) {
      startCreate();
    }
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
    <h1 class="mt-0 text-2xl font-bold">{{ t('admin.categories.title') }}</h1>
    <p class="text-fg-muted">{{ t('admin.categories.subtitle') }}</p>

    <div class="mt-4 grid gap-4 lg:grid-cols-2">
      <!-- 列表 -->
      <div class="card p-4">
        <h2 class="mt-0 text-lg font-semibold">
          {{ t('admin.categories.title') }}
        </h2>
        <p v-if="loading" class="text-fg-muted">
          {{ t('common.state.loading') }}
        </p>
        <p v-else-if="error" class="admin-error" role="alert">{{ error }}</p>
        <p v-else-if="items.length === 0" class="text-fg-muted">
          {{ t('admin.categories.empty') }}
        </p>

        <ul v-else class="m-0 list-none space-y-2 p-0">
          <template v-for="root in roots" :key="root.id">
            <li class="admin-category-row">
              <span class="font-medium">{{ root.name }}</span>
              <code>{{ root.slug }}</code>
              <span class="badge">
                {{ t('admin.categories.articleCount') }}:
                {{ root.article_count }}
              </span>
              <span class="ms-auto flex gap-1">
                <button
                  class="btn"
                  type="button"
                  :aria-label="`${t('admin.categories.edit')} ${root.name}`"
                  @click="startEdit(root)"
                >
                  {{ t('admin.categories.edit') }}
                </button>
                <button
                  class="btn btn-danger"
                  type="button"
                  :disabled="busyId === root.id"
                  :aria-label="`${t('admin.categories.delete')} ${root.name}`"
                  @click="remove(root)"
                >
                  {{ t('admin.categories.delete') }}
                </button>
              </span>
            </li>
            <li
              v-for="child in childrenOf(root.id)"
              :key="child.id"
              class="admin-category-row admin-category-child"
            >
              <span>{{ child.name }}</span>
              <code>{{ child.slug }}</code>
              <span class="badge">
                {{ t('admin.categories.articleCount') }}:
                {{ child.article_count }}
              </span>
              <span class="ms-auto flex gap-1">
                <button
                  class="btn"
                  type="button"
                  :aria-label="`${t('admin.categories.edit')} ${child.name}`"
                  @click="startEdit(child)"
                >
                  {{ t('admin.categories.edit') }}
                </button>
                <button
                  class="btn btn-danger"
                  type="button"
                  :disabled="busyId === child.id"
                  :aria-label="`${t('admin.categories.delete')} ${child.name}`"
                  @click="remove(child)"
                >
                  {{ t('admin.categories.delete') }}
                </button>
              </span>
            </li>
          </template>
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
      </div>

      <!-- 新建 / 编辑 -->
      <form class="card p-4" @submit.prevent="save">
        <h2 class="mt-0 text-lg font-semibold">
          {{
            form.id === null
              ? t('admin.categories.new')
              : t('admin.categories.edit')
          }}
        </h2>

        <label class="admin-field" for="category-name">
          <span>{{ t('admin.categories.name') }}</span>
          <input
            id="category-name"
            v-model="form.name"
            class="field"
            :class="{'field-invalid': fieldErrors['name']}"
            type="text"
            required
            :aria-describedby="
              fieldErrors['name'] ? 'category-name-error' : undefined
            "
            data-testid="category-name"
          />
        </label>
        <p
          v-if="fieldErrors['name']"
          id="category-name-error"
          class="admin-error"
          role="alert"
        >
          {{ fieldErrors['name'] }}
        </p>

        <label class="admin-field" for="category-slug">
          <span>{{ t('admin.categories.slug') }}</span>
          <input
            id="category-slug"
            v-model="form.slug"
            class="field"
            :class="{'field-invalid': fieldErrors['slug']}"
            type="text"
            :aria-describedby="
              fieldErrors['slug'] ? 'category-slug-error' : 'category-slug-hint'
            "
            data-testid="category-slug"
          />
        </label>
        <p
          v-if="fieldErrors['slug']"
          id="category-slug-error"
          class="admin-error"
          role="alert"
        >
          {{ fieldErrors['slug'] }}
        </p>
        <p v-else id="category-slug-hint" class="text-sm text-fg-muted">
          {{ t('admin.categories.slugHint') }}
        </p>

        <label class="admin-field" for="category-description">
          <span>{{ t('admin.categories.description') }}</span>
          <textarea
            id="category-description"
            v-model="form.description"
            class="field"
            :class="{'field-invalid': fieldErrors['description']}"
            rows="3"
            :aria-describedby="
              fieldErrors['description']
                ? 'category-description-error'
                : undefined
            "
            data-testid="category-description"
          ></textarea>
        </label>
        <p
          v-if="fieldErrors['description']"
          id="category-description-error"
          class="admin-error"
          role="alert"
        >
          {{ fieldErrors['description'] }}
        </p>

        <label class="admin-field" for="category-parent">
          <span>{{ t('admin.categories.parent') }}</span>
          <select
            id="category-parent"
            v-model="form.parentId"
            class="field"
            :class="{'field-invalid': fieldErrors['parent_id']}"
            :aria-describedby="
              fieldErrors['parent_id']
                ? 'category-parent-error'
                : 'category-parent-hint'
            "
            data-testid="category-parent"
          >
            <option value="">{{ t('admin.categories.noParent') }}</option>
            <option
              v-for="option in parentOptions"
              :key="option.id"
              :value="option.id"
            >
              {{ option.name }}
            </option>
          </select>
        </label>
        <p
          v-if="fieldErrors['parent_id']"
          id="category-parent-error"
          class="admin-error"
          role="alert"
        >
          {{ fieldErrors['parent_id'] }}
        </p>
        <p v-else id="category-parent-hint" class="text-sm text-fg-muted">
          {{ t('admin.categories.parentHint') }}
          {{ t('admin.categories.depthHint') }}
        </p>

        <div class="mt-3 flex flex-wrap gap-2">
          <button
            class="btn btn-primary"
            type="submit"
            :disabled="saving || form.name.trim().length === 0"
            data-testid="category-save"
          >
            {{ saving ? t('common.state.saving') : t('admin.categories.save') }}
          </button>
          <button
            v-if="form.id !== null"
            class="btn"
            type="button"
            @click="startCreate()"
          >
            {{ t('common.action.cancel') }}
          </button>
        </div>
      </form>
    </div>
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
  margin-block: 0.35rem;
  font-size: 0.9rem;
}

.admin-category-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.5rem;
  font-size: 0.925rem;
}

.admin-category-child {
  margin-inline-start: 1.25rem;
  color: var(--fg-muted);
}
</style>
