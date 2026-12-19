/**
 * 构建前步骤：把后端 `site.base_url` 注入为 `BLOG_SITE_URL`（单一真源）。
 *
 * 为什么：构建期 canonical / sitemap / RSS 用 `BLOG_SITE_URL`，而运行时
 * 客户端外壳用后端 `site.base_url`。两者各自配置就会漂移（sitemap 指向 A，
 * 页面 canonical 指向 B）。这里以**后端为准**，人工配置的 secret 仅作兜底。
 *
 * 行为：
 * - 取 `GET {origin}{basePath}/settings` 的 `site.base_url`；
 * - 是合法的绝对 http(s) URL 时写入 `$GITHUB_ENV`（本地运行时只打印）；
 * - 与已有 `BLOG_SITE_URL` 不一致时输出警告（不覆盖人工兜底前先看清楚）；
 * - 后端没有可用值且没有兜底值 → exit 1（prod 构建本来也会因此失败）。
 */

import {appendFileSync} from 'node:fs';

import {
  resolveApiBasePath,
  resolveApiOrigin,
} from '../src/lib/config/build-env.mjs';

/** @param {string} value */
function stripTrailingSlash(value) {
  return value.replace(/\/+$/, '');
}

/** @param {unknown} value @returns {value is string} */
function isAbsoluteHttpUrl(value) {
  if (typeof value !== 'string' || value.trim() === '') {
    return false;
  }
  try {
    const url = new URL(value.trim());
    return url.protocol === 'http:' || url.protocol === 'https:';
  } catch {
    return false;
  }
}

async function main() {
  const origin = resolveApiOrigin();
  if (!origin) {
    throw new Error(
      '没有可用的后端地址，请设置 BLOG_API_ORIGIN 或 BLOG_SITE_URL。',
    );
  }
  const url = `${origin}${resolveApiBasePath()}/settings`;

  let response;
  try {
    response = await fetch(url, {
      headers: {Accept: 'application/json'},
      signal: AbortSignal.timeout(30_000),
    });
  } catch (error) {
    throw new Error(
      `抓取站点设置失败：${url}\n  原因：${error instanceof Error ? error.message : String(error)}`,
      {cause: error},
    );
  }
  if (!response.ok) {
    throw new Error(`抓取站点设置返回 ${response.status}：${url}`);
  }

  const payload = await response.json();
  const backendUrl = payload?.data?.['site.base_url'];
  const fallback = (process.env.BLOG_SITE_URL ?? '').trim();

  if (isAbsoluteHttpUrl(backendUrl)) {
    const normalized = stripTrailingSlash(backendUrl.trim());
    if (fallback && stripTrailingSlash(fallback) !== normalized) {
      console.warn(
        `[site-url] ⚠ BLOG_SITE_URL 与后端 site.base_url 不一致：\n` +
          `    构建期配置：${fallback}\n` +
          `    后端设置：  ${normalized}\n` +
          `    以内容后端为准（单一真源），请把 BLOG_SITE_URL 同步或删除。`,
      );
    }
    console.log(`[site-url] 使用后端 site.base_url：${normalized}`);
    if (process.env.GITHUB_ENV) {
      appendFileSync(process.env.GITHUB_ENV, `BLOG_SITE_URL=${normalized}\n`);
    }
    return;
  }

  if (fallback) {
    console.warn(
      `[site-url] ⚠ 后端的 site.base_url 不是合法的绝对 URL（${String(backendUrl ?? '')}），` +
        `沿用 BLOG_SITE_URL=${fallback}。`,
    );
    return;
  }
  throw new Error(
    '[site-url] 后端 site.base_url 未设置且没有 BLOG_SITE_URL 兜底。' +
      '请在后台「设置」里填写站点地址，或配置 BLOG_SITE_URL。',
  );
}

main().catch(error => {
  console.error(
    `[site-url] ${error instanceof Error ? error.message : String(error)}`,
  );
  process.exit(1);
});
