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

import {fetchBuildJson} from '../src/lib/config/build-fetch.mjs';
import {
  httpOrigin,
  resolveApiBasePath,
  resolveApiOrigin,
} from '../src/lib/config/build-env.mjs';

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
    response = await fetchBuildJson(url);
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

  const normalized = backendUrl
    ? httpOrigin(backendUrl, 'site.base_url')
    : httpOrigin(fallback, 'BLOG_SITE_URL');
  if (
    backendUrl &&
    fallback &&
    httpOrigin(fallback, 'BLOG_SITE_URL') !== normalized
  ) {
    console.warn(
      '[site-url] BLOG_SITE_URL 与后端设置不一致，本次构建使用后端设置。',
    );
  }
  console.log(
    `[site-url] ${backendUrl ? '使用后端 site.base_url' : '沿用 BLOG_SITE_URL'} ${normalized}`,
  );
  if (process.env.GITHUB_ENV) {
    appendFileSync(process.env.GITHUB_ENV, `BLOG_SITE_URL=${normalized}\n`);
  }
}

main().catch(error => {
  console.error(
    `[site-url] ${error instanceof Error ? error.message : String(error)}`,
  );
  process.exit(1);
});
