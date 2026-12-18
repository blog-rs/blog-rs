/**
 * §7 用例 1（不可跳过）：**并发 401 只触发一次 refresh**。
 *
 * 为什么这条最重要：refresh token 是一次性轮换的。如果 5 个并发请求各自去
 * refresh，就会互相作废，触发后端的「令牌复用 = 泄露」逻辑，
 * 把该用户**所有会话**吊销（设计文档 §6.2）。
 *
 * 断言：5 个并发请求同时 401 时，`PUT /auth/sessions/current` 恰好被调用 1 次，
 * 且 5 个请求都成功重放。
 */
import {describe, expect, it, vi} from 'vitest';

import {apiFetch, resetApiClient} from '@/lib/api/client';
import {SessionExpiredError} from '@/lib/api/errors';
import {installFetchMock, jsonResponse, problemResponse} from '../helpers/api';

describe('并发 401 的单飞刷新', () => {
  it('5 个并发 401 只发一次 refresh，且 5 个请求都成功重放', async () => {
    // 前 5 次业务请求返回 401，之后（重放）返回 200。
    let dataCalls = 0;
    const mock = installFetchMock(request => {
      if (request.url.endsWith('/auth/sessions/current')) {
        return jsonResponse({data: {status: 'authenticated'}, meta: {}});
      }
      dataCalls += 1;
      if (dataCalls <= 5) {
        return problemResponse('unauthorized', 401);
      }
      return jsonResponse({data: {id: `article-${dataCalls}`}, meta: {}});
    });

    const results = await Promise.all([
      apiFetch('/articles/a'),
      apiFetch('/articles/b'),
      apiFetch('/articles/c'),
      apiFetch('/articles/d'),
      apiFetch('/articles/e'),
    ]);

    // 业务请求 = 5 次首发 + 5 次重放
    expect(dataCalls).toBe(10);
    // 刷新恰好 1 次
    expect(
      mock.calls(request => request.url.endsWith('/auth/sessions/current')),
    ).toBe(1);
    // 5 个请求都拿到了数据（不是被拒绝）
    expect(results).toHaveLength(5);
    for (const result of results) {
      expect(result).toBeTruthy();
    }
    mock.restore();
  });

  it('refresh 自身 401 时不再尝试刷新，并抛出会话失效', async () => {
    const mock = installFetchMock(request => {
      if (request.url.endsWith('/auth/sessions/current')) {
        return problemResponse('unauthorized', 401);
      }
      return problemResponse('unauthorized', 401);
    });

    const expired = vi.fn();
    const {apiClientOptions} = await import('@/lib/api/client');
    apiClientOptions.onSessionExpired = expired;

    await expect(apiFetch('/articles/a')).rejects.toBeInstanceOf(
      SessionExpiredError,
    );
    // 只尝试了一次 refresh（没有递归、没有重试风暴）
    expect(
      mock.calls(request => request.url.endsWith('/auth/sessions/current')),
    ).toBe(1);
    expect(expired).toHaveBeenCalledTimes(1);
    mock.restore();
  });

  it('每个请求最多重放一次（重放后仍 401 就不再刷新）', async () => {
    let dataCalls = 0;
    const mock = installFetchMock(request => {
      if (request.url.endsWith('/auth/sessions/current')) {
        return jsonResponse({data: {status: 'authenticated'}, meta: {}});
      }
      dataCalls += 1;
      return problemResponse('unauthorized', 401);
    });

    await expect(apiFetch('/articles/a')).rejects.toMatchObject({status: 401});
    expect(dataCalls).toBe(2); // 首发 + 重放一次
    expect(
      mock.calls(request => request.url.endsWith('/auth/sessions/current')),
    ).toBe(1);
    mock.restore();
  });

  it('刷新成功后 onSessionRefreshed 被调用一次', async () => {
    const {apiClientOptions} = await import('@/lib/api/client');
    resetApiClient();
    let dataCalls = 0;
    const refreshed = vi.fn();
    const mock = installFetchMock(request => {
      if (request.url.endsWith('/auth/sessions/current')) {
        return jsonResponse({data: {}, meta: {}});
      }
      dataCalls += 1;
      return dataCalls === 1
        ? problemResponse('unauthorized', 401)
        : jsonResponse({data: 1, meta: {}});
    });
    apiClientOptions.onSessionRefreshed = refreshed;

    await apiFetch('/articles/a');
    expect(refreshed).toHaveBeenCalledTimes(1);
    mock.restore();
  });
});
