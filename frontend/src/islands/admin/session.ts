/**
 * 会话与权限状态。
 *
 * - 令牌只存在于 HttpOnly Cookie 里，前端不读也不写任何 token；
 * - 权限来自 GET /users/me 的 permissions（PermissionMatrix）与 is_admin；
 * - 前端隐藏菜单 ≠ 授权：每个写操作的 403 都必须被正确处理。
 */
import {computed, reactive, readonly} from 'vue';

import {apiClientOptions, apiFetch} from '@/lib/api/client';
import {ApiError, SessionExpiredError} from '@/lib/api/errors';
import {
  type GroupKey,
  MASK_CREATE,
  MASK_DELETE,
  MASK_READ,
  MASK_UPDATE,
  type PermissionMatrix,
  type User,
  maskBits,
} from '@/lib/api/types';

export type SessionStatus =
  'unknown' | 'anonymous' | 'enrolled-required' | 'banned' | 'authenticated';

/** 封禁信息（来自 `account-banned` 错误）。 */
export interface BanNotice {
  reason: string | null;
  until: string | null;
}

interface SessionState {
  status: SessionStatus;
  user: User | null;
  permissions: PermissionMatrix | null;
  isAdmin: boolean;
  ban: BanNotice | null;
  emailVerificationRequired: boolean;
  siteNotInitialized: boolean;
  loading: boolean;
  error: string | null;
}

const DEFAULT_PERMISSIONS: PermissionMatrix = {
  post: {own: '1', other: '1'},
  comment: {own: '1', other: '1'},
};

const state = reactive<SessionState>({
  status: 'unknown',
  user: null,
  permissions: null,
  isAdmin: false,
  ban: null,
  emailVerificationRequired: false,
  siteNotInitialized: false,
  loading: false,
  error: null,
});

export const session = readonly(state);

/** 当前用户是否内置管理员（后台能力门控）。 */
export const isAdmin = computed(() => state.isAdmin);

export const isAuthenticated = computed(() => state.status === 'authenticated');
export const currentUser = computed(() => state.user);
export const groupKey = computed<GroupKey>(() => state.user?.group ?? 'reader');

/** 当前 PermissionMatrix（未登录时返回只读默认值）。 */
export const permissionMatrix = computed<PermissionMatrix>(
  () => state.permissions ?? DEFAULT_PERMISSIONS,
);

/** 自己的文章是否拥有某个动作位。 */
export function canPost(
  action: 'read' | 'create' | 'update' | 'delete',
  scope: 'own' | 'other' = 'own',
): boolean {
  if (state.isAdmin) {
    return true;
  }
  const mask = maskBits(permissionMatrix.value.post[scope]);
  const bit = {
    read: MASK_READ,
    create: MASK_CREATE,
    update: MASK_UPDATE,
    delete: MASK_DELETE,
  }[action];
  return (mask & bit) !== 0;
}

/** 评论是否拥有某个动作位。 */
export function canComment(
  action: 'read' | 'create' | 'update' | 'delete',
  scope: 'own' | 'other' = 'own',
): boolean {
  if (state.isAdmin) {
    return true;
  }
  const mask = maskBits(permissionMatrix.value.comment[scope]);
  const bit = {
    read: MASK_READ,
    create: MASK_CREATE,
    update: MASK_UPDATE,
    delete: MASK_DELETE,
  }[action];
  return (mask & bit) !== 0;
}

const legacyPermissions = new Map<string, () => boolean>([
  ['article:create', () => canPost('create', 'own')],
  ['article:update:own', () => canPost('update', 'own')],
  ['article:update:any', () => canPost('update', 'other')],
  ['article:delete:own', () => canPost('delete', 'own')],
  ['article:delete:any', () => canPost('delete', 'other')],
  ['article:read', () => canPost('read', 'own') || canPost('read', 'other')],
  ['comment:create', () => canComment('create', 'own')],
  ['comment:update:own', () => canComment('update', 'own')],
  ['comment:delete:own', () => canComment('delete', 'own')],
  ['comment:delete:any', () => canComment('delete', 'other')],
  [
    'comment:read',
    () => canComment('read', 'own') || canComment('read', 'other'),
  ],
]);

/**
 * 兼容旧的字符串权限判定（用于 nav.ts 和各视图）。
 * 只处理新模型里有意义的键；剩余旧键直接返回 false（已无对应位）。
 */
export function can(permission: string): boolean {
  if (state.isAdmin) {
    return true;
  }
  return legacyPermissions.get(permission)?.() ?? false;
}

/** 是否拥有任意一个权限（菜单可见性用）。 */
export function canAny(permissions: string[]): boolean {
  if (permissions.length === 0) {
    return true;
  }
  return permissions.some(permission => can(permission));
}

/** 登录/会话遇到封禁时切换状态，供封禁页渲染。 */
export function markBanned(notice: BanNotice): void {
  state.status = 'banned';
  state.ban = notice;
  state.user = null;
  state.permissions = null;
  state.isAdmin = false;
}

export function setExpiredHandler(handler: () => void): void {
  apiClientOptions.onSessionExpired = handler;
}

function handleForbidden(error: ApiError): void {
  const suffix = error.type.split('/').pop() ?? '';
  if (suffix === 'two-factor-enrollment-required') {
    state.status = 'enrolled-required';
    return;
  }
  if (suffix === 'email-verification-required') {
    state.emailVerificationRequired = true;
    state.status = 'authenticated';
    return;
  }
  if (suffix === 'account-banned') {
    markBanned({
      reason: error.banReason ?? null,
      until: error.bannedUntil ?? null,
    });
    return;
  }

  state.error = 'admin.state.loadFailed';
}

function handleSessionError(error: unknown): void {
  if (
    error instanceof SessionExpiredError ||
    (error instanceof ApiError && error.status === 401)
  ) {
    resetIdentity();
    return;
  }
  if (error instanceof ApiError && error.status === 403) {
    handleForbidden(error);
    return;
  }
  if (error instanceof ApiError && error.status === 503) {
    state.siteNotInitialized = true;
    state.error = 'admin.app.notInitialized.title';
    return;
  }
  state.error = 'admin.state.loadFailed';
}

export async function loadSession(): Promise<void> {
  state.loading = true;
  state.error = null;
  try {
    const user = await apiFetch<User>('/users/me');
    state.user = user;
    state.isAdmin = user.is_admin ?? false;
    state.permissions = user.permissions ?? DEFAULT_PERMISSIONS;
    state.status = 'authenticated';
    state.emailVerificationRequired =
      user.email_verified_at === null || user.email_verified_at === undefined;
    state.siteNotInitialized = false;
  } catch (error) {
    handleSessionError(error);
  } finally {
    state.loading = false;
  }
}

function resetIdentity(): void {
  state.status = 'anonymous';
  state.user = null;
  state.permissions = null;
  state.isAdmin = false;
  state.ban = null;
}

export function clearSession(): void {
  resetIdentity();
  state.emailVerificationRequired = false;
}

export async function refreshSession(): Promise<void> {
  await loadSession();
}
