import {afterEach, expect, it, vi} from 'vitest';

import {apiClientOptions, resetApiClient} from '@/lib/api/client';

afterEach(() => {
  vi.unstubAllGlobals();
  resetApiClient();
});

it('内网 HTTP 缺少 randomUUID 时仍用 Web Crypto 生成独立幂等键', () => {
  const getRandomValues = vi.fn(crypto.getRandomValues.bind(crypto));
  vi.stubGlobal('crypto', {getRandomValues});
  resetApiClient();
  const first = apiClientOptions.generateIdempotencyKey();
  const next = apiClientOptions.generateIdempotencyKey();
  expect(first).toMatch(
    /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/,
  );
  expect(next).not.toBe(first);
  expect(getRandomValues).toHaveBeenCalledTimes(2);
});

it('安全上下文优先调用浏览器的 randomUUID', () => {
  const randomUUID = vi.fn(() => 'native-uuid');
  vi.stubGlobal('crypto', {randomUUID});
  expect(apiClientOptions.generateIdempotencyKey()).toBe('native-uuid');
  expect(randomUUID).toHaveBeenCalledOnce();
});

it('没有安全随机源时拒绝生成幂等键', () => {
  vi.stubGlobal('crypto', {});
  expect(() => apiClientOptions.generateIdempotencyKey()).toThrow();
});
