// Node only. Never expose the build credential through import.meta.env,
// query strings, URLs derived from content, or cross-origin redirects.
/** @param {string} url */
function buildHeaders(url) {
  const headers = new Headers({Accept: 'application/json'});
  const token = process.env.BLOG_CI_TOKEN;
  if (!token) {
    return headers;
  }
  if (!/^[a-f0-9]{64}$/i.test(token)) {
    throw new Error('BLOG_CI_TOKEN 必须是 32 字节随机值的 64 位十六进制编码。');
  }
  const origin = process.env.BLOG_API_ORIGIN?.trim();
  if (!origin || new URL(origin).origin !== new URL(url).origin) {
    throw new Error('启用 CI 凭证需要显式指定同源的 BLOG_API_ORIGIN。');
  }
  const api = new URL(url);
  const local = ['localhost', '127.0.0.1', '[::1]'].includes(api.hostname);
  if (api.protocol !== 'https:' && !(local && api.protocol === 'http:')) {
    throw new Error('CI 凭证只能通过 HTTPS 或本机回环地址发送。');
  }
  headers.set('X-Blog-CI-Token', token);
  return headers;
}

/** @param {string|null} value @param {number} attempt */
function waitTime(value, attempt) {
  if (!value) {
    return 1000 * 2 ** attempt;
  }
  const ms = /^\d+$/.test(value)
    ? Number(value) * 1000
    : Date.parse(value) - Date.now();
  return Number.isFinite(ms) ? Math.max(1000, ms) : Infinity;
}

/** @param {string} url */
export async function fetchBuildJson(url) {
  const headers = buildHeaders(url);
  for (let attempt = 0; ; attempt++) {
    const response = await fetch(url, {
      headers,
      redirect: 'error',
      signal: AbortSignal.timeout(30_000),
    });
    if (response.status !== 429 || attempt >= 2) {
      return response;
    }
    const wait = waitTime(response.headers.get('Retry-After'), attempt);
    if (wait > 65_000) {
      return response;
    }
    await response.body?.cancel();
    await new Promise(resolve => setTimeout(resolve, wait + 100));
  }
}
