<script setup lang="ts">
import {can} from '../session';
import {t} from '../i18n';

defineProps<{
  articleId: string | null;
  status: string;
  saving: boolean;
  busyAction: boolean;
  publishAtLocal: string;
}>();
const emit = defineEmits<{schedule: []; publish: []; archive: []}>();
</script>

<template>
  <p class="flex flex-wrap gap-2">
    <button
      class="btn btn-primary"
      type="submit"
      :disabled="saving"
      data-testid="editor-save"
    >
      {{ saving ? t('admin.editor.saving') : t('admin.editor.save') }}
    </button>

    <button
      v-if="articleId && status !== 'pending' && can('article:update:own')"
      class="btn"
      type="button"
      :disabled="busyAction || !publishAtLocal"
      data-testid="editor-schedule"
      @click="emit('schedule')"
    >
      {{ t('admin.editor.schedule') }}
    </button>

    <button
      v-if="articleId && can('article:publish') && status !== 'published'"
      class="btn"
      type="button"
      :disabled="busyAction"
      data-testid="editor-publish"
      @click="emit('publish')"
    >
      {{ t('admin.editor.publishNow') }}
    </button>

    <button
      v-if="articleId && can('article:publish') && status === 'published'"
      class="btn"
      type="button"
      :disabled="busyAction"
      @click="emit('archive')"
    >
      {{ t('admin.articles.archive') }}
    </button>
  </p>
</template>
