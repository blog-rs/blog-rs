/**
 * `problem.type` → i18n key 的映射表（frontend-design.md §5.1）。
 *
 * 规则：
 * 1. **不渲染后端 `detail`**：后端输出是英文且不保证稳定。
 * 2. 只按 URI 的**后缀**匹配（`.../problems/forbidden` → `forbidden`），
 *    这样后端换域名也不会让整张表失效。
 * 3. 未知 type：按 HTTP status 回退到通用文案，并记录下来（开发期 console.warn，
 *    生产期计入本地计数器，在 /admin 仪表盘显示），以便发现后端新增了 type。
 */

import type {ProblemDetails} from '../api/types';

/** 后端已声明的 type 后缀（API.md §1.3 的状态码表 + §3 的 not-ready）。 */
export const KNOWN_PROBLEM_SUFFIXES = [
  'bad-request',
  'unauthorized',
  'forbidden',
  'two-factor-enrollment-required',
  'email-verification-required',
  'not-found',
  'method-not-allowed',
  'conflict',
  'gone',
  'payload-too-large',
  'unsupported-media-type',
  'validation-failed',
  'rate-limited',
  'internal-error',
  'service-unavailable',
  'gateway-timeout',
  'not-ready',
] as const;

export type ProblemSuffix = (typeof KNOWN_PROBLEM_SUFFIXES)[number];

/** 后缀 → i18n key 后缀（errors 命名空间内）。 */
const SUFFIX_TO_MESSAGE_KEY: Record<string, string> = {
  'bad-request': 'badRequest',
  unauthorized: 'unauthorized',
  forbidden: 'forbidden',
  'two-factor-enrollment-required': 'twoFactorEnrollmentRequired',
  'email-verification-required': 'emailVerificationRequired',
  'not-found': 'notFound',
  'method-not-allowed': 'methodNotAllowed',
  conflict: 'conflict',
  gone: 'gone',
  'payload-too-large': 'payloadTooLarge',
  'unsupported-media-type': 'unsupportedMediaType',
  'validation-failed': 'validationFailed',
  'rate-limited': 'rateLimited',
  'internal-error': 'internalError',
  'service-unavailable': 'serviceUnavailable',
  'gateway-timeout': 'gatewayTimeout',
  'not-ready': 'notReady',
};

/** 非 HTTP 来源的错误（网络层、CSRF 本地阻断）也用同一套 key。 */
export const CLIENT_ERROR_KEYS = [
  'network',
  'timeout',
  'csrfMissing',
  'offline',
] as const;

/** 从 type URI 里取后缀。 */
export function problemSuffix(type: string | undefined | null): string {
  if (!type) {
    return '';
  }
  const trimmed = type.trim();
  const marker = '/problems/';
  const index = trimmed.lastIndexOf(marker);
  const raw = index >= 0 ? trimmed.slice(index + marker.length) : trimmed;
  return raw.replace(/\/+$/, '');
}

/** 未知 type 的本地登记表（用于 /admin 仪表盘告警）。 */
const unknownProblemTypes = new Map<
  string,
  {count: number; firstSeenAt: string}
>();

/** 记录一个未映射的 type。 */
export function recordUnknownProblemType(type: string): void {
  const key = problemSuffix(type) || '(empty)';
  const existing = unknownProblemTypes.get(key);
  if (existing) {
    existing.count += 1;
    return;
  }
  unknownProblemTypes.set(key, {
    count: 1,
    firstSeenAt: new Date().toISOString(),
  });
}

/** 读取未映射 type 的快照。 */
export function getUnknownProblemTypes(): Array<{
  type: string;
  count: number;
  firstSeenAt: string;
}> {
  return [...unknownProblemTypes.entries()].map(([type, info]) => ({
    type,
    ...info,
  }));
}

/** 仅测试用：清空登记表。 */
export function clearUnknownProblemTypes(): void {
  unknownProblemTypes.clear();
}

/** 按 HTTP status 取通用回退 key。 */
function statusFallbackKey(status: number): string {
  if (status >= 500) {
    return 'status5xx';
  }
  if (status >= 400) {
    return 'status4xx';
  }
  return 'unknown';
}

export interface ProblemMessage {
  /** errors 命名空间下的 key，例如 `problem.forbidden`。 */
  key: string;
  /** 是否命中已知映射；false 表示走了回退。 */
  known: boolean;
}

/**
 * 把 problem.type 映射成 i18n key。
 *
 * @param type   RFC 9457 的 type URI
 * @param status HTTP 状态码（回退用）
 */
export function problemI18nKey(
  type: string | undefined | null,
  status: number,
): ProblemMessage {
  const suffix = problemSuffix(type);
  const mapped = suffix ? SUFFIX_TO_MESSAGE_KEY[suffix] : undefined;

  if (mapped) {
    return {key: `errors.${mapped}`, known: true};
  }

  if (type) {
    recordUnknownProblemType(type);
    if (isDev()) {
      // 开发模式：明确告警，提示前端补映射（设计文档 §5.1 第 4 条）。
      console.warn(
        `[problem] 未映射的 problem.type：'${type}'（status=${status}）。` +
          '请在 src/lib/problem/index.ts 的映射表中补充，或确认后端是否新增了错误类型。',
      );
    }
  }

  return {key: `errors.${statusFallbackKey(status)}`, known: false};
}

/** 把一个 ProblemDetails 映射成界面文案 key（含字段级错误）。 */
export function problemToMessage(
  problem: ProblemDetails,
): ProblemMessage & {fieldKeys: string[]} {
  const message = problemI18nKey(problem.type, problem.status);
  return {
    ...message,
    fieldKeys: (problem.errors ?? []).map(item => item.field),
  };
}

/** 429 的 Retry-After 秒数换算成文案参数。 */
export function rateLimitParams(retryAfterSeconds: number | undefined): {
  seconds: number;
} {
  return {
    seconds:
      retryAfterSeconds && retryAfterSeconds > 0 ? retryAfterSeconds : 60,
  };
}

function isDev(): boolean {
  try {
    // Vitest（Node）里 import.meta.env 可能不存在，做了兜底。
    return import.meta.env?.DEV ?? process.env.NODE_ENV !== 'production';
  } catch {
    return true;
  }
}
