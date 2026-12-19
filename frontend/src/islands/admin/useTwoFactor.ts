import {computed, ref} from 'vue';
import {apiFetch} from '@/lib/api/client';
import type {TwoFactorSetup, User} from '@/lib/api/types';
import {type AsyncState, errorMessage, notify} from './feedback';
import {t} from './i18n';

/** `PUT /auth/2fa/totp` 的返回（recovery_codes 只返回这一次）。 */
interface EnableResult {
  enabled: boolean;
  recovery_codes: string[];
}

/** 在资料刷新期间保留仅展示一次的恢复码。 */
export function useTwoFactor(profile: AsyncState<User>) {
  const setup = ref<TwoFactorSetup | null>(null);
  const setupCode = ref('');
  const recoveryCodes = ref<string[]>([]);
  const disableForm = ref({password: '', code: ''});
  const regeneratePassword = ref('');
  const regenerateCode = ref('');
  const twoFactorBusy = ref(false);

  const totpEnabled = computed(
    () => profile.data.value?.two_factor?.totp_enabled === true,
  );
  const emailEnabled = computed(
    () => profile.data.value?.two_factor?.email_enabled === true,
  );

  /** 第一步：向服务端申请一个待确认的 TOTP secret（明文只出现这一次）。 */
  async function startTwoFactorSetup(): Promise<void> {
    twoFactorBusy.value = true;
    try {
      setup.value = await apiFetch<TwoFactorSetup>('/auth/2fa/totp', {
        method: 'POST',
      });
      recoveryCodes.value = [];
    } catch (err) {
      notify(errorMessage(err, t), 'error');
    } finally {
      twoFactorBusy.value = false;
    }
  }

  /** 第二步：用验证码确认绑定，并**一次性**展示恢复码。 */
  async function confirmTwoFactor(): Promise<void> {
    if (setupCode.value.trim().length === 0) {
      return;
    }
    twoFactorBusy.value = true;
    try {
      const result = await apiFetch<EnableResult>('/auth/2fa/totp', {
        method: 'PUT',
        body: {code: setupCode.value.trim()},
      });
      recoveryCodes.value = result.recovery_codes;
      setup.value = null;
      setupCode.value = '';
      notify(t('admin.profile.twoFactorEnabled'), 'success');
      await profile.reload();
    } catch (err) {
      notify(errorMessage(err, t), 'error');
    } finally {
      twoFactorBusy.value = false;
    }
  }

  async function disableTwoFactor(): Promise<void> {
    twoFactorBusy.value = true;
    try {
      await apiFetch('/auth/2fa/totp', {
        method: 'DELETE',
        body: {
          password: disableForm.value.password,
          code: disableForm.value.code.trim(),
        },
      });
      disableForm.value = {password: '', code: ''};
      recoveryCodes.value = [];
      notify(t('admin.profile.twoFactorDisabled'), 'success');
      await profile.reload();
    } catch (err) {
      notify(errorMessage(err, t), 'error');
    } finally {
      twoFactorBusy.value = false;
    }
  }

  async function regenerateRecoveryCodes(): Promise<void> {
    twoFactorBusy.value = true;
    try {
      const result = await apiFetch<EnableResult>('/auth/2fa/recovery-codes', {
        method: 'POST',
        body: {
          password: regeneratePassword.value,
          code: regenerateCode.value.trim(),
        },
      });
      recoveryCodes.value = result.recovery_codes;
      regeneratePassword.value = '';
      regenerateCode.value = '';
      notify(t('admin.profile.recoveryCodesRegenerated'), 'success');
    } catch (err) {
      notify(errorMessage(err, t), 'error');
    } finally {
      twoFactorBusy.value = false;
    }
  }

  async function copyRecoveryCodes(): Promise<void> {
    try {
      await navigator.clipboard.writeText(recoveryCodes.value.join('\n'));
      notify(t('admin.profile.codesCopied'), 'success');
    } catch {
      notify(t('common.copyFailed'), 'error');
    }
  }

  return {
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
  };
}
