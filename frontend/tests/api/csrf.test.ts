/**
 * §7 用例 2（不可跳过）：**CSRF 缺失必须失败，且界面能给出可读提示**。
 *
 * 双层含义：
 * 1. 带 CSRF Cookie（`__Host-csrf_token`，dev 下为 `csrf_token`）时，
 *    写请求必须带上 `X-CSRF-Token`（双提交）；
 * 2. Cookie 缺失时，写请求在**本地**就被拒绝（不发出去），并映射成
 *    `errors.csrfMissing` 这条可读文案 —— 而不是把后端的英文 `detail` 抛给用户。
 *
 * 另外覆盖：幂等键、X-Timezone、GET 不需要 CSRF、登录等认证入口豁免。
 */
import {describe, expect, it} from 'vitest';

import {apiClientOptions, apiFetch} from '@/lib/api/client';
import {ApiError, CsrfTokenMissingError} from '@/lib/api/errors';
import {createTranslator} from '@/i18n';
import {installFetchMock, jsonResponse, problemResponse} from '../helpers/api';

describe('CSRF 双提交', () => {
  it('写请求带上 X-CSRF-Token（值来自 csrf_token Cookie）', async () => {
    const mock = installFetchMock(
      () => jsonResponse({data: {id: 'x'}, meta: {}}),
      {
        csrfToken: 'token-abc',
      },
    );

    await apiFetch('/articles', {method: 'POST', body: {title: 't'}});

    const request = mock.requests[0];
    expect(request?.method).toBe('POST');
    expect(request?.headers.get('X-CSRF-Token')).toBe('token-abc');
    mock.restore();
  });

  it('写请求刷新会话后用新 CSRF 令牌重放，沿用原幂等键', async () => {
    let token = 'before-refresh';
    const mock = installFetchMock((request, index) => {
      if (index === 0) {
        return problemResponse('unauthorized', 401);
      }
      if (request.url.endsWith('/auth/sessions/current')) {
        token = 'after-refresh';
      }
      return jsonResponse({data: {}, meta: {}});
    });
    apiClientOptions.readCookie = () => token;

    try {
      await apiFetch('/articles/id/comments', {
        method: 'POST',
        body: {content_md: 'Hello'},
      });
      const [original, , replay] = mock.requests;
      expect(original?.headers.get('X-CSRF-Token')).toBe('before-refresh');
      expect(replay?.headers.get('X-CSRF-Token')).toBe('after-refresh');
      expect(replay?.headers.get('Idempotency-Key')).toBe(
        original?.headers.get('Idempotency-Key'),
      );
    } finally {
      mock.restore();
    }
  });

  it('缺少 CSRF Cookie 时，写请求在本地被阻断，且不发网络请求', async () => {
    const mock = installFetchMock(() => jsonResponse({data: {}, meta: {}}), {
      csrfToken: null,
    });

    await expect(
      apiFetch('/articles', {method: 'POST', body: {}}),
    ).rejects.toBeInstanceOf(CsrfTokenMissingError);
    // 关键：请求根本没有发出去
    expect(mock.requests).toHaveLength(0);
    mock.restore();
  });

  it('两个 Cookie 名字都读，`__Host-` 前缀优先', async () => {
    const mock = installFetchMock(() => jsonResponse({data: {}, meta: {}}));
    try {
      apiClientOptions.readCookie = name =>
        name === '__Host-csrf_token' ? 'prefixed' : 'legacy';
      await apiFetch('/articles', {method: 'POST', body: {}});
      expect(mock.requests[0]?.headers.get('X-CSRF-Token')).toBe('prefixed');

      // 只有旧名字（dev 模式，或带前缀的那个还没下发）时退回旧名字。
      apiClientOptions.readCookie = name =>
        name === 'csrf_token' ? 'legacy' : null;
      await apiFetch('/articles', {method: 'POST', body: {}});
      expect(mock.requests[1]?.headers.get('X-CSRF-Token')).toBe('legacy');
    } finally {
      mock.restore();
    }
  });

  it('CSRF 缺失的错误映射成可读文案（不是后端 detail）', async () => {
    const {t} = createTranslator('zh-CN');
    const message = t('errors.csrfMissing');
    expect(message).not.toContain('csrf_token');
    expect(message.length).toBeGreaterThan(0);
    // 英文界面也有对应文案
    expect(createTranslator('en').t('errors.csrfMissing')).not.toBe('');
  });

  it('GET 不需要 CSRF，也不带幂等键', async () => {
    const mock = installFetchMock(() => jsonResponse({data: [], meta: {}}), {
      csrfToken: null,
    });
    await apiFetch('/articles');
    const request = mock.requests[0];
    expect(request?.headers.get('X-CSRF-Token')).toBeNull();
    expect(request?.headers.get('Idempotency-Key')).toBeNull();
    mock.restore();
  });

  it('登录属于认证入口，即使没有 CSRF Cookie 也要能发出去', async () => {
    const mock = installFetchMock(
      () => jsonResponse({data: {status: 'authenticated'}, meta: {}}),
      {csrfToken: null},
    );

    await apiFetch('/auth/sessions', {
      method: 'POST',
      csrf: 'skip',
      body: {username: 'admin', password: 'secret'},
    });

    expect(mock.requests).toHaveLength(1);
    expect(mock.requests[0]?.url).toContain('/auth/sessions');
    mock.restore();
  });

  it('POST 带 Idempotency-Key，PUT/DELETE 不带', async () => {
    const mock = installFetchMock(() => jsonResponse({data: {}, meta: {}}));

    await apiFetch('/articles', {method: 'POST', body: {}});
    await apiFetch('/articles/1/like', {method: 'PUT'});
    await apiFetch('/articles/1', {method: 'DELETE'});

    expect(mock.requests[0]?.headers.get('Idempotency-Key')).toBe(
      'idempotency-key-for-test',
    );
    expect(mock.requests[1]?.headers.get('Idempotency-Key')).toBeNull();
    expect(mock.requests[2]?.headers.get('Idempotency-Key')).toBeNull();
    // 写操作都要带 CSRF
    for (const request of mock.requests) {
      expect(request.headers.get('X-CSRF-Token')).toBe(
        'csrf-token-from-cookie',
      );
    }
    mock.restore();
  });

  it('请求带 X-Timezone，且时间能被后端用于渲染 *_local', async () => {
    const mock = installFetchMock(() => jsonResponse({data: {}, meta: {}}));
    await apiFetch('/articles');
    expect(mock.requests[0]?.headers.get('X-Timezone')).toBeTruthy();
    mock.restore();
  });

  it('后端 403 的 problem 被解析成 ApiError（界面用 i18n 文案，不显示 detail）', async () => {
    const mock = installFetchMock(() => problemResponse('forbidden', 403));
    const error = await apiFetch('/articles', {method: 'POST', body: {}}).catch(
      (err: unknown) => err,
    );

    expect(error).toBeInstanceOf(ApiError);
    expect((error as ApiError).status).toBe(403);
    // detail 只留在对象里供排查，界面不会用它
    expect((error as ApiError).detail).toContain('english detail');
    mock.restore();
  });
});
