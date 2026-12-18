/**
 * §7 用例 3（不可跳过）：**422 的字段错误映射到对应表单字段**。
 *
 * 同时覆盖：
 * - `problem.type` → i18n key 的映射完整性与未知 type 回退；
 * - 未知 type 必须被登记（便于发现后端新增了 type）；
 * - 429 的 Retry-After 透出。
 */
import {beforeEach, describe, expect, it} from 'vitest';

import {ApiError} from '@/lib/api/errors';
import {apiFetch} from '@/lib/api/client';
import {
  KNOWN_PROBLEM_SUFFIXES,
  clearUnknownProblemTypes,
  getUnknownProblemTypes,
  problemI18nKey,
  problemSuffix,
} from '@/lib/problem';
import {installFetchMock, jsonResponse, problemResponse} from '../helpers/api';

beforeEach(() => {
  clearUnknownProblemTypes();
});

describe('422 字段错误映射', () => {
  it('errors[] 按 field 映射到表单字段', async () => {
    const mock = installFetchMock(() =>
      problemResponse('validation-failed', 422, {
        errors: [
          {field: 'slug', message: 'must contain only lowercase letters'},
          {field: 'title', message: 'must not be empty'},
          {field: 'slug', message: 'duplicate'},
        ],
      }),
    );

    const error = await apiFetch('/articles', {method: 'POST', body: {}}).catch(
      (err: unknown) => err,
    );
    expect(error).toBeInstanceOf(ApiError);

    const fields = (error as ApiError).fieldErrors();
    expect(fields['slug']).toContain('lowercase');
    expect(fields['title']).toContain('empty');
    // 同字段多条错误只保留第一条，避免界面重复提示
    expect(Object.keys(fields)).toHaveLength(2);
    mock.restore();
  });

  it('没有 errors[] 时 fieldErrors() 返回空对象', async () => {
    const mock = installFetchMock(() =>
      problemResponse('validation-failed', 422),
    );
    const error = (await apiFetch('/x', {method: 'POST', body: {}}).catch(
      (e: unknown) => e,
    )) as ApiError;
    expect(error.fieldErrors()).toEqual({});
    mock.restore();
  });
});

describe('problem.type → i18n key', () => {
  it('按后缀匹配，域名变化不影响映射', () => {
    expect(problemSuffix('https://blog-backend.local/problems/forbidden')).toBe(
      'forbidden',
    );
    expect(problemSuffix('https://another.example/problems/forbidden')).toBe(
      'forbidden',
    );
    expect(problemSuffix('forbidden')).toBe('forbidden');
  });

  it('API.md 里声明的每一个 type 都有映射', () => {
    for (const suffix of KNOWN_PROBLEM_SUFFIXES) {
      const mapped = problemI18nKey(
        `https://blog-backend.local/problems/${suffix}`,
        400,
      );
      expect(mapped.known, `${suffix} 缺少映射`).toBe(true);
      expect(mapped.key.startsWith('errors.')).toBe(true);
    }
  });

  it('未知 type 回退到状态码文案并被登记', () => {
    const mapped = problemI18nKey(
      'https://blog-backend.local/problems/brand-new-problem',
      409,
    );
    expect(mapped.known).toBe(false);
    expect(mapped.key).toBe('errors.status4xx');

    const recorded = getUnknownProblemTypes();
    expect(recorded.map(item => item.type)).toContain('brand-new-problem');
    expect(recorded[0]?.count).toBe(1);
  });

  it('5xx 回退到 status5xx', () => {
    expect(problemI18nKey('https://x/problems/whatever', 503).key).toBe(
      'errors.status5xx',
    );
  });
});

describe('429 限流', () => {
  it('Retry-After 被解析出来', async () => {
    const mock = installFetchMock(
      () =>
        new Response(
          JSON.stringify({
            type: 'https://blog-backend.local/problems/rate-limited',
            title: 'Too Many Requests',
            status: 429,
            detail: 'slow down',
          }),
          {
            status: 429,
            headers: {
              'Content-Type': 'application/problem+json',
              'Retry-After': '42',
            },
          },
        ),
    );

    const error = (await apiFetch('/auth/sessions', {
      method: 'POST',
      csrf: 'skip',
      body: {},
    }).catch((e: unknown) => e)) as ApiError;

    expect(error.status).toBe(429);
    expect(error.retryAfterSeconds).toBe(42);
    mock.restore();
  });
});

describe('响应解析', () => {
  it('非 JSON 响应原样返回文本（例如 Prometheus 指标 /metrics）', async () => {
    const mock = installFetchMock(
      () => new Response('metric 1\n', {status: 200}),
    );
    const result = await apiFetch<string>('/x');
    expect(result).toBe('metric 1\n');
    mock.restore();
  });

  it('声明是 JSON 但内容不是合法 JSON 时抛网络错误（不静默返回空）', async () => {
    const mock = installFetchMock(
      () =>
        new Response('<html>oops</html>', {
          status: 200,
          headers: {'Content-Type': 'application/json'},
        }),
    );
    await expect(apiFetch('/x')).rejects.toThrow(/JSON/);
    mock.restore();
  });

  it('204 返回 undefined 且不报错', async () => {
    const mock = installFetchMock(() => new Response(null, {status: 204}));
    await expect(apiFetch('/x', {method: 'DELETE'})).resolves.toBeUndefined();
    mock.restore();
  });

  it('连接失败映射成 NetworkError', async () => {
    installFetchMock(() => {
      throw new TypeError('fetch failed');
    });
    await expect(apiFetch('/x')).rejects.toThrow(/网络请求失败/);
  });

  it('信封的 data 与 meta 都被保留', async () => {
    const mock = installFetchMock(() =>
      jsonResponse({
        data: [1, 2],
        meta: {page_size: 20, next_cursor: 'abc', has_more: true},
      }),
    );
    const {apiFetchWithMeta} = await import('@/lib/api/client');
    const result = await apiFetchWithMeta<number[]>('/articles');
    expect(result.data).toEqual([1, 2]);
    expect(result.meta['next_cursor']).toBe('abc');
    mock.restore();
  });
});
