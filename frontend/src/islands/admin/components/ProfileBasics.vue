<script setup lang="ts">
import {ref, watch} from 'vue';
import {apiFetch} from '@/lib/api/client';
import type {User} from '@/lib/api/types';
import {errorMessage, notify} from '../feedback';
import {t} from '../i18n';

const props = defineProps<{user: User | null}>();
const emit = defineEmits<{saved: []}>();

interface ProfileForm {
  displayName: string;
  avatarUrl: string;
  bio: string;
  timezone: string;
}

const form = ref<ProfileForm>({
  displayName: '',
  avatarUrl: '',
  bio: '',
  timezone: '',
});
const savingProfile = ref(false);

watch(
  () => props.user,
  user => {
    if (user === null) {
      return;
    }
    form.value = {
      displayName: user.display_name ?? '',
      avatarUrl: user.avatar_url ?? '',
      bio: user.bio ?? '',
      timezone: user.timezone ?? '',
    };
  },
  {immediate: true},
);

async function saveProfile(): Promise<void> {
  if (savingProfile.value) {
    return;
  }
  savingProfile.value = true;
  try {
    await apiFetch('/users/me', {
      method: 'PATCH',
      body: {
        display_name: form.value.displayName.trim(),
        // 空串不是合法 URL：清空头像用 null（API.md 只写了 http/https 的限制）。
        avatar_url:
          form.value.avatarUrl.trim().length > 0
            ? form.value.avatarUrl.trim()
            : null,
        bio: form.value.bio,
        timezone:
          form.value.timezone.trim().length > 0
            ? form.value.timezone.trim()
            : null,
      },
    });
    notify(t('admin.profile.saved'), 'success');
    emit('saved');
  } catch (err) {
    notify(errorMessage(err, t), 'error');
  } finally {
    savingProfile.value = false;
  }
}
</script>

<template>
  <!-- 基本信息 -->
  <form class="card mt-4 p-4" @submit.prevent="saveProfile">
    <h2 class="mt-0 text-lg font-semibold">
      {{ t('admin.profile.basicTitle') }}
    </h2>

    <label class="admin-field" for="profile-email">
      <span>{{ t('admin.users.email') }}</span>
      <input
        id="profile-email"
        class="field"
        type="text"
        :value="user?.email ?? ''"
        disabled
        readonly
      />
    </label>

    <label class="admin-field" for="profile-display-name">
      <span>{{ t('admin.profile.displayName') }}</span>
      <input
        id="profile-display-name"
        v-model="form.displayName"
        class="field"
        type="text"
        data-testid="profile-display-name"
      />
    </label>

    <label class="admin-field" for="profile-avatar">
      <span>{{ t('admin.profile.avatarUrl') }}</span>
      <input
        id="profile-avatar"
        v-model="form.avatarUrl"
        class="field"
        type="url"
        aria-describedby="profile-avatar-hint"
        data-testid="profile-avatar"
      />
    </label>
    <p id="profile-avatar-hint" class="text-sm text-fg-muted">
      {{ t('admin.profile.avatarUrlHint') }}
    </p>

    <label class="admin-field" for="profile-bio">
      <span>{{ t('admin.profile.bio') }}</span>
      <textarea
        id="profile-bio"
        v-model="form.bio"
        class="field"
        rows="3"
      ></textarea>
    </label>

    <label class="admin-field" for="profile-timezone">
      <span>{{ t('admin.profile.timezone') }}</span>
      <input
        id="profile-timezone"
        v-model="form.timezone"
        class="field"
        type="text"
      />
    </label>

    <button
      class="btn btn-primary"
      type="submit"
      :disabled="savingProfile"
      data-testid="profile-save"
    >
      {{ savingProfile ? t('common.state.saving') : t('admin.profile.save') }}
    </button>
  </form>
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
</style>
