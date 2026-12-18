/**
 * 轻量提示（toast）与异步状态。
 *
 * 不引入任何状态管理库：后台只需要「消息列表」和「加载/错误」两件事。
 */

import {type Ref, reactive, readonly, ref} from 'vue';

import {
  ApiError,
  CsrfTokenMissingError,
  NetworkError,
  SessionExpiredError,
  TimeoutError,
} from '@/lib/api/errors';
import {problemI18nKey, rateLimitParams} from '@/lib/problem';

export type NoticeKind = 'info' | 'success' | 'error';

export interface Notice {
  id: number;
  kind: NoticeKind;
  message: string;
}

const items = reactive<Notice[]>([]);
let nextId = 1;

/** 消息列表（只读）。 */
export const notices = readonly(items);

/** 推送一条消息。`message` 必须是**已本地化**的文案。 */
export function notify(message: string, kind: NoticeKind = 'info'): void {
  const id = nextId++;
  items.push({id, kind, message});
  if (kind !== 'error') {
    // 成功/提示 3 秒后自动消失；错误保留，等用户手动关闭。
    window.setTimeout(() => dismiss(id), kind === 'success' ? 4000 : 6000);
  }
}

/** 关闭一条消息。 */
export function dismiss(id: number): void {
  const index = items.findIndex(item => item.id === id);
  if (index >= 0) {
    items.splice(index, 1);
  }
}

/**
 * 把任意错误映射成**可读文案**。
 *
 * 硬性要求（设计文档 §5.1）：绝不把后端英文 `detail` 当界面文案。
 * 这里返回的是 i18n key 解析后的本地化字符串。
 */
export function errorMessage(
  error: unknown,
  t: (key: string, params?: Record<string, string | number>) => string,
): string {
  if (error instanceof ApiError) {
    const mapped = problemI18nKey(error.type, error.status);
    if (error.status === 429) {
      return t(mapped.key, rateLimitParams(error.retryAfterSeconds));
    }
    return t(mapped.key);
  }
  if (error instanceof CsrfTokenMissingError) {
    return t('errors.csrfMissing');
  }
  if (error instanceof TimeoutError) {
    return t('errors.timeout');
  }
  if (error instanceof NetworkError) {
    return t('errors.network');
  }
  if (error instanceof SessionExpiredError) {
    return t('errors.unauthorized');
  }
  return t('errors.unknown');
}

export interface AsyncState<T> {
  data: Ref<T | null>;
  loading: Ref<boolean>;
  error: Ref<string | null>;
  reload: () => Promise<void>;
}

/**
 * 极简异步数据加载（替代 React Query 级别的东西）。
 *
 * @param loader 拉取函数
 * @param t      文案函数
 */
export function useAsync<T>(
  loader: () => Promise<T>,
  t: (key: string, params?: Record<string, string | number>) => string,
): AsyncState<T> {
  const data = ref<T | null>(null) as Ref<T | null>;
  const loading = ref(false);
  const error = ref<string | null>(null);

  async function reload(): Promise<void> {
    loading.value = true;
    error.value = null;
    try {
      data.value = await loader();
    } catch (err) {
      error.value = errorMessage(err, t);
      data.value = null;
    } finally {
      loading.value = false;
    }
  }

  return {data, loading, error, reload};
}
