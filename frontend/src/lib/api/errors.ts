/**
 * API 错误类型。
 *
 * 设计要点（frontend-design.md §5）：
 * - 后端所有输出是英文，**界面绝不直接展示 `detail`**；
 *   组件通过 `problemI18nKey()` 把 `problem.type` 映射成本地化文案。
 * - 因此这里保留 `detail` 只用于开发期排查与日志，不用于渲染。
 */

import type {FieldError} from './types';

/** 后端返回的 RFC 9457 错误。 */
export class ApiError extends Error {
  readonly status: number;
  readonly type: string;
  readonly title: string;
  readonly detail: string;
  readonly instance: string | undefined;
  readonly errors: FieldError[];
  readonly retryAfterSeconds: number | undefined;
  readonly requestId: string | undefined;
  /** 仅 `account-banned`：解封时间（RFC 3339；缺省表示永久）。 */
  readonly bannedUntil: string | undefined;
  /** 仅 `account-banned`：封禁原因。 */
  readonly banReason: string | undefined;

  constructor(init: {
    status: number;
    type: string;
    title: string;
    detail: string;
    instance?: string | undefined;
    errors?: FieldError[] | undefined;
    retryAfterSeconds?: number | undefined;
    requestId?: string | undefined;
    bannedUntil?: string | undefined;
    banReason?: string | undefined;
  }) {
    // message 只用于日志/单测断言，不用于界面渲染。
    super(`[api] ${init.status} ${init.type}: ${init.detail}`);
    this.name = 'ApiError';
    this.status = init.status;
    this.type = init.type;
    this.title = init.title;
    this.detail = init.detail;
    this.instance = init.instance;
    this.errors = init.errors ?? [];
    this.retryAfterSeconds = init.retryAfterSeconds;
    this.requestId = init.requestId;
    this.bannedUntil = init.bannedUntil;
    this.banReason = init.banReason;
  }

  /** 422 时的字段错误，按 field 索引，方便直接喂给表单。 */
  fieldErrors(): Record<string, string> {
    /** @type {Record<string, string>} */
    const result: Record<string, string> = {};
    for (const item of this.errors) {
      // 同一个字段多条错误时保留第一条，避免界面出现重复提示。
      if (!(item.field in result)) {
        result[item.field] = item.message;
      }
    }
    return result;
  }
}

/** 网络层失败（DNS、断网、CORS 等），拿不到任何后端响应。 */
export class NetworkError extends Error {
  // Error 自 ES2022 起就有 cause，这里显式声明 override。
  override readonly cause: unknown;

  constructor(message: string, cause?: unknown) {
    super(message);
    this.name = 'NetworkError';
    this.cause = cause;
  }
}

/** 请求超时（AbortSignal）。 */
export class TimeoutError extends Error {
  readonly timeoutMs: number;

  constructor(timeoutMs: number) {
    super(`[api] 请求超过 ${timeoutMs}ms 未完成`);
    this.name = 'TimeoutError';
    this.timeoutMs = timeoutMs;
  }
}

/**
 * 写请求缺少 CSRF token。
 *
 * 这是**前端主动失败**：不带 `X-CSRF-Token` 的写请求必然被后端拒绝（401），
 * 与其发出去再看错误，不如在本地就给出可读提示（设计文档 §6.1、§5.2）。
 */
export class CsrfTokenMissingError extends Error {
  constructor() {
    super('[api] 缺少 csrf_token Cookie，写请求已在本地阻断');
    this.name = 'CsrfTokenMissingError';
  }
}

/** 会话已失效且刷新失败，需要跳登录页。 */
export class SessionExpiredError extends Error {
  constructor() {
    super('[api] 会话已失效，刷新失败');
    this.name = 'SessionExpiredError';
  }
}

/** 后端返回 503 且站点未初始化 —— 全局拦截，展示说明页（§5.2）。 */
export class SiteNotInitializedError extends Error {
  constructor() {
    super('[api] 站点尚未初始化（503）');
    this.name = 'SiteNotInitializedError';
  }
}
