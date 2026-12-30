/**
 * 统一的 API 客户端。
 *
 * 硬性约定（frontend-design.md §6、frontend-ai-prompt.md §3.1）：
 * 1. 组件里**禁止**直接 `fetch`，一律走这里；
 * 2. 写操作必须带 `X-CSRF-Token`（值来自 JS 可读的 CSRF Cookie，名字见
 *    [`CSRF_COOKIE_NAMES`]，读取见 [`readCsrfToken`]）；
 * 3. `POST` 必须带 `Idempotency-Key`；
 * 4. **401 刷新必须单飞**：并发 401 只发一次 `PUT /auth/sessions/current`，
 *    其余请求排队等同一个 Promise；每个请求最多重放一次；
 *    `/auth/sessions/current` 自身 401 时不再尝试；
 * 5. 请求带 `X-Timezone`，让后端渲染 `*_local` 字段。
 *
 * 令牌只存在于 HttpOnly Cookie 里，前端**不读写** localStorage/sessionStorage。
 */

import {
  ApiError,
  CsrfTokenMissingError,
  NetworkError,
  SessionExpiredError,
  TimeoutError,
} from './errors';
import {CSRF_COOKIE_NAMES} from './csrf-cookie';
import {newIdempotencyKey} from './idempotency';
import type {Envelope, FieldError, ProblemDetails} from './types';

/** 可注入的运行时依赖（便于单测替换，不在业务代码里改）。 */
export interface ApiClientOptions {
  basePath: string;
  timeoutMs: number;
  fetchImpl: typeof fetch;
  readCookie: (name: string) => string | null;
  /** 会话彻底失效时的回调（后台会用它跳登录页）。 */
  onSessionExpired: (() => void) | null;
  /** 会话恢复成功后的回调（用于刷新权限缓存）。 */
  onSessionRefreshed: (() => void) | null;
  /** 生成幂等键；测试里可替换成确定性实现。 */
  generateIdempotencyKey: () => string;
}

const DEFAULT_BASE_PATH = '/api/v1';
const DEFAULT_TIMEOUT_MS = 30_000;

/** HTTP 方法里需要 CSRF 与幂等保护的那部分。 */
const WRITE_METHODS = new Set(['POST', 'PATCH', 'PUT', 'DELETE']);

/** 这些路径本身属于认证流程，不能在 401 时再触发刷新（否则会递归）。 */
const AUTH_EXEMPT_PATHS = new Set([
  '/auth/sessions',
  '/auth/sessions/current',
  '/auth/2fa/challenges',
]);

/** 读取 CSRF token：走可注入的 `readCookie`，默认实现读 `document.cookie`。 */
export function readCsrfToken(): string | null {
  for (const name of CSRF_COOKIE_NAMES) {
    const token = apiClientOptions.readCookie(name);
    if (token) {
      return token;
    }
  }
  return null;
}

/** 按名字读一个 Cookie。CSRF 走 `readCsrfToken`（要同时看带前缀的名字）。 */
function defaultReadCookie(name: string): string | null {
  if (typeof document === 'undefined') {
    return null;
  }
  const prefix = `${name}=`;
  for (const part of document.cookie.split(';')) {
    const trimmed = part.trim();
    if (trimmed.startsWith(prefix)) {
      return decodeURIComponent(trimmed.slice(prefix.length));
    }
  }
  return null;
}

function envBasePath(): string {
  try {
    const fromEnv = import.meta.env?.PUBLIC_BLOG_API_BASE_PATH;
    if (typeof fromEnv === 'string' && fromEnv.length > 0) {
      return '/' + fromEnv.replace(/^\/+|\/+$/g, '');
    }
  } catch {
    // 非 Vite 环境（如 Node 单测）走默认值
  }
  return DEFAULT_BASE_PATH;
}

/** 全局可变配置。测试通过 `resetApiClient()` / 直接改字段来注入替身。 */
export const apiClientOptions: ApiClientOptions = {
  basePath: envBasePath(),
  timeoutMs: DEFAULT_TIMEOUT_MS,
  fetchImpl: (...args) => globalThis.fetch(...args),
  readCookie: defaultReadCookie,
  onSessionExpired: null,
  onSessionRefreshed: null,
  generateIdempotencyKey: newIdempotencyKey,
};

/** 恢复默认配置（单测用）。 */
export function resetApiClient(): void {
  apiClientOptions.basePath = envBasePath();
  apiClientOptions.timeoutMs = DEFAULT_TIMEOUT_MS;
  apiClientOptions.fetchImpl = (...args) => globalThis.fetch(...args);
  apiClientOptions.readCookie = defaultReadCookie;
  apiClientOptions.onSessionExpired = null;
  apiClientOptions.onSessionRefreshed = null;
  apiClientOptions.generateIdempotencyKey = newIdempotencyKey;
  refreshPromise = null;
  refreshCount = 0;
}

export interface ApiFetchOptions {
  method?: 'GET' | 'POST' | 'PATCH' | 'PUT' | 'DELETE';
  /** JSON 请求体。 */
  body?: unknown;
  /** multipart 上传体（设置了它就不用 body）。 */
  formData?: FormData;
  query?: Record<string, string | number | boolean | null | undefined>;
  /**
   * CSRF 策略：
   * - `required`（默认写操作）：缺 token 直接本地失败；
   * - `optional`：有就带，没有就发（用于 refresh 这类流程）；
   * - `skip`：完全不带（登录、注册、初始化、2FA 挑战）。
   */
  csrf?: 'required' | 'optional' | 'skip';
  /** 覆盖自动生成的幂等键；传 false 表示不带（非 POST 有意义）。 */
  idempotencyKey?: string | false;
  /** 是否携带 X-Timezone（默认携带）。 */
  timezone?: boolean;
  signal?: AbortSignal;
  headers?: Record<string, string>;
}

export interface ApiResult<T> {
  data: T;
  meta: Record<string, unknown>;
  status: number;
}

/** 拼接查询串，跳过空值。 */
function buildQuery(query: ApiFetchOptions['query']): string {
  if (!query) {
    return '';
  }
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(query)) {
    if (value === undefined || value === null || value === '') {
      continue;
    }
    params.set(key, String(value));
  }
  const serialized = params.toString();
  return serialized ? `?${serialized}` : '';
}

/** 取本机时区，失败时交给后端按用户/站点配置决定。 */
export function currentTimezone(): string | null {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || null;
  } catch {
    return null;
  }
}

function isWrite(method: string): boolean {
  return WRITE_METHODS.has(method);
}

/** 组装请求头（CSRF、幂等键、时区）。 */
function buildHeaders(
  method: string,
  path: string,
  options: ApiFetchOptions,
  hasJsonBody: boolean,
): Headers {
  const headers = new Headers(options.headers ?? {});
  headers.set('Accept', 'application/json');
  if (hasJsonBody) {
    headers.set('Content-Type', 'application/json; charset=utf-8');
  }

  if (options.timezone !== false) {
    const zone = currentTimezone();
    if (zone) {
      headers.set('X-Timezone', zone);
    }
  }

  if (method === 'POST' && options.idempotencyKey !== false) {
    headers.set(
      'Idempotency-Key',
      typeof options.idempotencyKey === 'string'
        ? options.idempotencyKey
        : apiClientOptions.generateIdempotencyKey(),
    );
  }

  applyCsrf(headers, method, path, options.csrf);
  return headers;
}

function applyCsrf(
  headers: Headers,
  method: string,
  path: string,
  policy: ApiFetchOptions['csrf'],
): void {
  if (!isWrite(method) || policy === 'skip') {
    return;
  }
  const token = readCsrfToken();
  if (token) {
    headers.set('X-CSRF-Token', token);
  } else if (policy !== 'optional' && !AUTH_EXEMPT_PATHS.has(path)) {
    throw new CsrfTokenMissingError();
  } else {
    headers.delete('X-CSRF-Token');
  }
}

/** 把响应体解析成 ProblemDetails（失败时也要给出可用的默认值）。 */
async function parseProblem(response: Response): Promise<ProblemDetails> {
  let payload: unknown = null;
  try {
    payload = await response.clone().json();
  } catch {
    // 非 JSON 响应（网关错误页等）走默认值
  }
  return normalizeProblem(response, (payload ?? {}) as Partial<ProblemDetails>);
}

function normalizeProblem(
  response: Response,
  candidate: Partial<ProblemDetails>,
): ProblemDetails {
  return {
    type: typeof candidate.type === 'string' ? candidate.type : '',
    title:
      typeof candidate.title === 'string'
        ? candidate.title
        : response.statusText,
    status:
      typeof candidate.status === 'number' ? candidate.status : response.status,
    detail: typeof candidate.detail === 'string' ? candidate.detail : '',
    ...(typeof candidate.instance === 'string'
      ? {instance: candidate.instance}
      : {}),
    ...(Array.isArray(candidate.errors)
      ? {errors: candidate.errors as FieldError[]}
      : {}),
    ...(typeof candidate.banned_until === 'string'
      ? {banned_until: candidate.banned_until}
      : {}),
    ...(typeof candidate.ban_reason === 'string'
      ? {ban_reason: candidate.ban_reason}
      : {}),
  };
}

/** 解析 Retry-After（秒或 HTTP 日期）。 */
function parseRetryAfter(response: Response): number | undefined {
  const raw = response.headers.get('Retry-After');
  if (!raw) {
    return undefined;
  }
  const seconds = Number.parseInt(raw, 10);
  if (Number.isFinite(seconds)) {
    return seconds;
  }
  const date = Date.parse(raw);
  if (Number.isFinite(date)) {
    return Math.max(0, Math.round((date - Date.now()) / 1000));
  }
  return undefined;
}

async function toApiError(response: Response, path: string): Promise<ApiError> {
  const problem = await parseProblem(response);
  return new ApiError({
    status: problem.status,
    type: problem.type,
    title: problem.title,
    detail: problem.detail,
    instance: problem.instance ?? path,
    errors: problem.errors,
    retryAfterSeconds: parseRetryAfter(response),
    requestId: response.headers.get('X-Request-Id') ?? undefined,
    bannedUntil: problem.banned_until,
    banReason: problem.ban_reason,
  });
}

// 单飞刷新（single-flight）
//
// 为什么必须单飞：refresh token 是一次性轮换的。并发多个 401 各自去 refresh
// 会互相作废，触发后端的「令牌复用 = 泄露」逻辑，把该用户**所有会话**吊销，
// 用户被强制登出（设计文档 §6.2）。

let refreshPromise: Promise<void> | null = null;
let refreshCount = 0;

/** 单测用：读取 refresh 实际发起次数。 */
export function refreshInvocationCount(): number {
  return refreshCount;
}

/** 单测用：当前是否有刷新在飞行中。 */
export function isRefreshing(): boolean {
  return refreshPromise !== null;
}

async function performRefresh(): Promise<void> {
  refreshCount += 1;
  const headers = buildHeaders(
    'PUT',
    '/auth/sessions/current',
    {csrf: 'optional'},
    false,
  );
  const response = await rawFetch('/auth/sessions/current', {
    method: 'PUT',
    headers,
  });

  if (!response.ok) {
    // /auth/sessions/current 自身 401 时不再尝试刷新，直接判定会话失效。
    throw new SessionExpiredError();
  }
  apiClientOptions.onSessionRefreshed?.();
}

/**
 * 触发（或复用）一次会话刷新。
 * 并发调用只会真正发一次请求，其余等待同一个 Promise。
 */
export function refreshSession(): Promise<void> {
  if (!refreshPromise) {
    refreshPromise = performRefresh().finally(() => {
      refreshPromise = null;
    });
  }
  return refreshPromise;
}

/** 发请求的最小实现（不含重试），供 refresh 与主流程共用。 */
async function rawFetch(
  path: string,
  init: RequestInit,
  signal?: AbortSignal,
): Promise<Response> {
  const url = `${apiClientOptions.basePath}${path}`;
  const timeoutMs = apiClientOptions.timeoutMs;

  // 超时与外部取消合并；AbortSignal.any 在 Node 20+/现代浏览器都可用。
  const timeoutSignal = AbortSignal.timeout(timeoutMs);
  const combined =
    signal && typeof AbortSignal.any === 'function'
      ? AbortSignal.any([signal, timeoutSignal])
      : timeoutSignal;

  try {
    return await apiClientOptions.fetchImpl(url, {
      ...init,
      // 同源部署：Cookie 自动携带，不需要 CORS 预检。
      credentials: 'same-origin',
      signal: combined,
    });
  } catch (error) {
    if (timeoutSignal.aborted) {
      throw new TimeoutError(timeoutMs);
    }
    if (error instanceof DOMException && error.name === 'AbortError') {
      throw error;
    }
    throw new NetworkError('[api] 网络请求失败', error);
  }
}

function prepareRequest(path: string, options: ApiFetchOptions) {
  const method = options.method ?? 'GET';
  const hasJsonBody =
    options.body !== undefined && options.formData === undefined;
  const headers = buildHeaders(method, path, options, hasJsonBody);

  const requestInit: RequestInit = {method, headers};
  if (options.formData !== undefined) {
    requestInit.body = options.formData;
  } else if (hasJsonBody) {
    requestInit.body = JSON.stringify(options.body);
  }

  return {method, headers, requestInit};
}

/** 带信封的请求：返回 data + meta（列表分页需要 meta）。 */
export async function apiFetchWithMeta<T>(
  path: string,
  options: ApiFetchOptions = {},
): Promise<ApiResult<T>> {
  const {method, headers, requestInit} = prepareRequest(path, options);
  const url = `${path}${buildQuery(options.query)}`;
  let response = await rawFetch(url, requestInit, options.signal);

  // ---- 401 → 单飞刷新 → 重放一次 ----
  // 注意这里不是循环：刷新后只重放一次，重放仍然 401 就直接上报，
  // 避免与「refresh 自身 401」形成无限重试。
  if (response.status === 401 && !AUTH_EXEMPT_PATHS.has(path)) {
    try {
      await refreshSession();
    } catch {
      apiClientOptions.onSessionExpired?.();
      throw new SessionExpiredError();
    }
    applyCsrf(headers, method, path, options.csrf);
    response = await rawFetch(url, requestInit, options.signal);
  }

  if (!response.ok) {
    throw await toApiError(response, path);
  }

  return parseApiResult<T>(response);
}

async function parseApiResult<T>(response: Response): Promise<ApiResult<T>> {
  if (response.status === 204) {
    return {data: undefined as T, meta: {}, status: 204};
  }

  // 非 JSON 响应（例如 /metrics 的文本格式）原样返回文本，
  // 不要因为解析失败就当成网络错误 —— 那会把「端点存在但格式不同」误报成故障。
  const contentType = response.headers.get('Content-Type') ?? '';
  if (!contentType.toLowerCase().includes('json')) {
    const text = await response.text();
    return {data: text as unknown as T, meta: {}, status: response.status};
  }

  let payload: unknown;
  try {
    payload = await response.json();
  } catch {
    throw new NetworkError('[api] 响应不是合法 JSON');
  }

  // 统一信封：{ data, meta }
  if (payload && typeof payload === 'object' && 'data' in payload) {
    const envelope = payload as Envelope<T>;
    return {
      data: envelope.data,
      meta: (envelope.meta ?? {}) as Record<string, unknown>,
      status: response.status,
    };
  }

  // 少数端点（如 /metrics）不套信封，原样返回。
  return {data: payload as T, meta: {}, status: response.status};
}

/** 只取 data 的常用形式。 */
export async function apiFetch<T>(
  path: string,
  options: ApiFetchOptions = {},
): Promise<T> {
  const result = await apiFetchWithMeta<T>(path, options);
  return result.data;
}

/** Collects the complete list for small lookup tables such as category selectors. */
export async function apiFetchAll<T>(path: string): Promise<T[]> {
  const items: T[] = [];
  const seen = new Set<string>();
  let cursor: string | null = null;
  do {
    const result: ApiResult<T[]> = await apiFetchWithMeta<T[]>(path, {
      query: {cursor, page_size: 100},
    });
    items.push(...result.data);
    const next = result.meta['next_cursor'];
    cursor = typeof next === 'string' && next ? next : null;
    if (cursor) {
      if (seen.has(cursor)) {
        throw new NetworkError('API cursor did not advance');
      }
      seen.add(cursor);
    }
  } while (cursor);
  return items;
}
