<script setup lang="ts">
/**
 * 媒体库：列表、上传、复制引用地址、删除。
 *
 * 契约（API.md §17）：
 * - 列表：`GET /media`（游标分页，走 usePagedList）；
 * - 上传：`POST /media`，`multipart/form-data`，字段名 `file`，服务端硬上限 2 MiB（超出 413）；
 * - 删除：`DELETE /media/{id}`（幂等），删掉后引用它的文章会变成坏图，所以必须二次确认。
 *
 * 客户端预检（MIME 白名单 + 2 MiB）**只为体验**：真正的 XSS 防线是服务端的
 * 「MIME 白名单 → magic bytes → 解压炸弹防护 → 全量解码重编码」，这里不复制那套逻辑。
 *
 * 权限：上传需要 `article:create` 或 `page:create`；删除需要上传者本人或 `article:moderate`。
 * 界面不做权限判断，403 由服务端给出并在这里本地化展示。
 */
import {computed, onMounted, ref} from 'vue';

import {apiFetch} from '@/lib/api/client';
import type {MediaItem} from '@/lib/api/types';
import {errorMessage, notify} from '../feedback';
import {t} from '../i18n';
import {usePagedList} from '../usePagedList';

/** 与服务端白名单一致的图片类型（SVG 明确不在其中）。 */
const ALLOWED_MIME = [
  'image/jpeg',
  'image/png',
  'image/webp',
  'image/gif',
  'image/avif',
];

/** 单文件上限 2 MiB（API.md §17）。 */
const MAX_BYTES = 2 * 1024 * 1024;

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
} = usePagedList<MediaItem>({path: '/media', pageSize: 24});

const fileInput = ref<HTMLInputElement | null>(null);
const selectedFile = ref<File | null>(null);
const precheckError = ref<string | null>(null);
const uploading = ref(false);
const busyId = ref<string | null>(null);

const canUpload = computed(
  () => selectedFile.value !== null && !uploading.value,
);

/** 选择文件：只更新本地状态，预检放到提交时（这样用户能看到具体原因）。 */
function onFileChange(event: Event): void {
  const input = event.target as HTMLInputElement;
  selectedFile.value = input.files?.[0] ?? null;
  precheckError.value = null;
}

/** 返回不合格原因的 i18n key；合格返回 null。 */
function precheck(file: File): string | null {
  if (!ALLOWED_MIME.includes(file.type)) {
    return 'admin.media.badType';
  }
  if (file.size > MAX_BYTES) {
    return 'admin.media.tooLarge';
  }
  return null;
}

async function upload(): Promise<void> {
  const file = selectedFile.value;
  if (file === null || uploading.value) {
    return;
  }

  const problem = precheck(file);
  if (problem !== null) {
    // 客户端预检不合格：明确提示并**不发请求**。
    precheckError.value = t(problem);
    notify(t(problem), 'error');
    return;
  }

  uploading.value = true;
  precheckError.value = null;
  try {
    const form = new FormData();
    form.append('file', file);
    // 不设置 Content-Type：让浏览器自己带上 multipart 边界。
    await apiFetch<MediaItem>('/media', {method: 'POST', formData: form});
    notify(t('admin.media.uploaded'), 'success');
    selectedFile.value = null;
    if (fileInput.value) {
      fileInput.value.value = '';
    }
    await reload();
  } catch (err) {
    notify(errorMessage(err, t), 'error');
  } finally {
    uploading.value = false;
  }
}

async function copyUrl(item: MediaItem): Promise<void> {
  try {
    await navigator.clipboard.writeText(item.url);
    notify(t('admin.media.copied'), 'success');
  } catch {
    // 非安全上下文或用户拒绝授权 → 退回手动复制。
    notify(t('common.copyFailed'), 'error');
  }
}

async function remove(item: MediaItem): Promise<void> {
  if (!window.confirm(t('admin.media.deleteConfirm'))) {
    return;
  }
  busyId.value = item.id;
  try {
    await apiFetch(`/media/${encodeURIComponent(item.id)}`, {method: 'DELETE'});
    notify(t('admin.media.deleted'), 'success');
    await reload();
  } catch (err) {
    notify(errorMessage(err, t), 'error');
  } finally {
    busyId.value = null;
  }
}

/** 人类可读的文件大小（单位是数据，不属于界面文案）。 */
function formatSize(bytes: number): string {
  if (bytes < 1024) {
    return `${bytes} B`;
  }
  const kib = bytes / 1024;
  if (kib < 1024) {
    return `${Math.round(kib)} KiB`;
  }
  return `${(kib / 1024).toFixed(2)} MiB`;
}

onMounted(() => {
  void reload();
});
</script>

<template>
  <section>
    <h1 class="mt-0 text-2xl font-bold">{{ t('admin.media.title') }}</h1>
    <p class="text-fg-muted">{{ t('admin.media.subtitle') }}</p>

    <!-- 上传 -->
    <form class="card mt-4 p-4" @submit.prevent="upload">
      <h2 class="mt-0 text-lg font-semibold">{{ t('admin.media.upload') }}</h2>
      <p class="text-fg-muted">{{ t('admin.media.uploadHint') }}</p>

      <label class="admin-field">
        <span>{{ t('admin.media.selectFile') }}</span>
        <input
          ref="fileInput"
          class="field"
          :class="{'field-invalid': precheckError}"
          type="file"
          accept="image/jpeg,image/png,image/webp,image/gif,image/avif"
          :aria-describedby="precheckError ? 'media-precheck-error' : undefined"
          data-testid="media-file"
          @change="onFileChange"
        />
      </label>

      <p v-if="selectedFile" class="text-sm text-fg-muted">
        {{ selectedFile.name }} · {{ formatSize(selectedFile.size) }}
      </p>
      <p
        v-if="precheckError"
        id="media-precheck-error"
        class="admin-error"
        role="alert"
        data-testid="media-precheck-error"
      >
        {{ precheckError }}
      </p>

      <button
        class="btn btn-primary"
        type="submit"
        :disabled="!canUpload"
        data-testid="media-upload"
      >
        {{ uploading ? t('admin.media.uploading') : t('admin.media.upload') }}
      </button>
      <p class="mt-2 text-sm text-fg-muted">{{ t('admin.media.limitHint') }}</p>
    </form>

    <!-- 列表 -->
    <p v-if="loading" class="mt-4 text-fg-muted">
      {{ t('common.state.loading') }}
    </p>
    <p v-else-if="error" class="admin-error mt-4" role="alert">{{ error }}</p>
    <p v-else-if="items.length === 0" class="mt-4 text-fg-muted">
      {{ t('admin.media.empty') }}
    </p>

    <ul
      v-else
      class="mt-4 grid list-none gap-4 p-0 sm:grid-cols-2 lg:grid-cols-3"
    >
      <li v-for="item in items" :key="item.id" class="card p-3">
        <img
          class="admin-thumb"
          :src="item.url"
          :alt="item.filename ?? item.id"
          loading="lazy"
        />
        <p class="mt-2 break-all text-sm">
          <a :href="item.url" target="_blank" rel="noopener noreferrer">{{
            item.url
          }}</a>
        </p>
        <p class="text-sm text-fg-muted">
          <span class="badge">{{ item.mime }}</span>
          {{
            t('admin.media.dimensions', {
              width: item.width,
              height: item.height,
            })
          }}
          · {{ t('admin.media.sizeLabel') }}: {{ formatSize(item.size_bytes) }}
        </p>
        <div class="mt-2 flex flex-wrap gap-2">
          <button
            class="btn"
            type="button"
            :aria-label="`${t('admin.media.copyUrl')} ${item.filename ?? item.id}`"
            data-testid="media-copy"
            @click="copyUrl(item)"
          >
            {{ t('admin.media.copyUrl') }}
          </button>
          <button
            class="btn btn-danger"
            type="button"
            :disabled="busyId === item.id"
            :aria-label="`${t('admin.media.delete')} ${item.filename ?? item.id}`"
            data-testid="media-delete"
            @click="remove(item)"
          >
            {{ t('admin.media.delete') }}
          </button>
        </div>
      </li>
    </ul>

    <!-- 游标分页：没有页码跳转，只有上一页/下一页 -->
    <nav
      v-if="items.length > 0"
      class="mt-4 flex items-center gap-2"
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

.admin-thumb {
  display: block;
  width: 100%;
  height: 10rem;
  object-fit: cover;
  border: 1px solid var(--border);
  border-radius: var(--radius);
  background-color: var(--surface-muted);
}
</style>
