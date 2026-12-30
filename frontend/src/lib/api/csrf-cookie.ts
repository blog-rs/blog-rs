/**
 * CSRF Cookie 的名字与读取方式。
 *
 * 后端在 Cookie 带 `Secure` 属性时（dev 模式以外的全部环境）把名字写成
 * `__Host-csrf_token`，否则写成 `csrf_token`（`backend/docs/API.md` §1.4）。
 * 页面无法可靠推断后端用的是哪一个，所以两个都看，`__Host-` 优先。
 *
 * 读两个名字不会削弱 CSRF 保护：服务端只认与自身配置一致的那一个名字，
 * 另一个名字里即使被兄弟子域塞了值，也只会让请求以 401 收场。
 *
 * 这个模块刻意不依赖 `client.ts`，公共站外壳（`lib/content/public-client.ts`）
 * 才能只引它而不带上完整的 API 客户端。
 */

/** CSRF Cookie 的名字，按优先级排列。 */
export const CSRF_COOKIE_NAMES = ['__Host-csrf_token', 'csrf_token'] as const;

/** 直接从 `document.cookie` 读 CSRF token（浏览器环境）。 */
export function csrfTokenFromDocument(): string | null {
  if (typeof document === 'undefined') {
    return null;
  }
  const jar = document.cookie.split(';').map(part => part.trim());
  for (const name of CSRF_COOKIE_NAMES) {
    const prefix = `${name}=`;
    const hit = jar.find(part => part.startsWith(prefix));
    if (hit) {
      return decodeURIComponent(hit.slice(prefix.length));
    }
  }
  return null;
}
