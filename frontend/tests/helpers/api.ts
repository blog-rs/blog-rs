/**
 * API 客户端测试用的小工具。
 *
 * 注入 fetch / Cookie / 幂等键生成器，避免测试依赖真实浏览器环境。
 */
import {apiClientOptions, resetApiClient} from '@/lib/api/client';
import {CSRF_COOKIE_NAMES} from '@/lib/api/csrf-cookie';

export interface RecordedRequest {
  url: string;
  method: string;
  headers: Headers;
  body: string | null;
}

export interface FetchMock {
  requests: RecordedRequest[];
  calls: (predicate?: (request: RecordedRequest) => boolean) => number;
  restore: () => void;
}

type Handler = (
  request: RecordedRequest,
  index: number,
) => Response | Promise<Response>;

/** 构造一个 JSON 信封响应。 */
export function jsonResponse(
  body: unknown,
  status = 200,
  headers: Record<string, string> = {},
): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: {'Content-Type': 'application/json; charset=utf-8', ...headers},
  });
}

/** 构造 RFC 9457 problem 响应。 */
export function problemResponse(
  suffix: string,
  status: number,
  extra: Record<string, unknown> = {},
): Response {
  return jsonResponse(
    {
      type: `https://blog-backend.local/problems/${suffix}`,
      title: suffix,
      status,
      detail: 'english detail from backend',
      ...extra,
    },
    status,
    {'Content-Type': 'application/problem+json'},
  );
}

/** 安装 fetch 替身，并记录每一次请求。 */
export function installFetchMock(
  handler: Handler,
  options: {csrfToken?: string | null} = {},
): FetchMock {
  resetApiClient();

  const requests: RecordedRequest[] = [];
  apiClientOptions.fetchImpl = (async (
    input: RequestInfo | URL,
    init?: RequestInit,
  ) => {
    const url =
      typeof input === 'string'
        ? input
        : input instanceof URL
          ? input.href
          : input.url;
    const headers = new Headers(init?.headers ?? {});
    const request: RecordedRequest = {
      url,
      method: (init?.method ?? 'GET').toUpperCase(),
      headers,
      body: typeof init?.body === 'string' ? init.body : null,
    };
    requests.push(request);
    return handler(request, requests.length - 1);
  }) as typeof fetch;

  const csrf =
    options.csrfToken === undefined
      ? 'csrf-token-from-cookie'
      : options.csrfToken;
  apiClientOptions.readCookie = (name: string) =>
    (CSRF_COOKIE_NAMES as readonly string[]).includes(name) ? csrf : null;
  apiClientOptions.generateIdempotencyKey = () => 'idempotency-key-for-test';

  return {
    requests,
    calls: predicate => requests.filter(predicate ?? (() => true)).length,
    restore: () => resetApiClient(),
  };
}
