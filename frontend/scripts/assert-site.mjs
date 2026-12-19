/**
 * 构建前检查：拒绝产出「空站点」（frontend-design.md §3.2 第 3 条）。
 *
 * - 仅在 BLOG_DATA_SOURCE=api 时生效；fixtures 模式直接跳过；
 * - 后端返回 0 篇已发布文章且 0 个独立页面时 exit 1；
 * - 刚初始化、确实还没有内容的站点，可显式设置 BLOG_ALLOW_EMPTY_SITE=true 放行。
 */

import {
  allowEmptySite,
  resolveApiBasePath,
  resolveApiOrigin,
  resolveDataSource,
} from '../src/lib/config/build-env.mjs';

/** @param {string} base @param {string} path */
async function countItems(base, path) {
  const url = `${base}${path}`;
  let response;
  try {
    response = await fetch(url, {
      headers: {Accept: 'application/json'},
      signal: AbortSignal.timeout(30_000),
    });
  } catch (error) {
    throw new Error(
      `抓取后端失败：${url}\n  原因：${error instanceof Error ? error.message : String(error)}`,
      {cause: error},
    );
  }
  if (!response.ok) {
    throw new Error(`后端返回 ${response.status}：${url}`);
  }
  const payload = await response.json();
  return Array.isArray(payload?.data) ? payload.data.length : 0;
}

async function main() {
  if (resolveDataSource() === 'fixtures') {
    console.log('[assert-site] 数据源为 fixtures，跳过空站点检查。');
    return;
  }
  if (allowEmptySite()) {
    console.log('[assert-site] BLOG_ALLOW_EMPTY_SITE=true，跳过空站点检查。');
    return;
  }

  const origin = resolveApiOrigin();
  if (!origin) {
    throw new Error(
      '没有可用的后端地址，请设置 BLOG_API_ORIGIN 或 BLOG_SITE_URL。',
    );
  }
  const base = `${origin}${resolveApiBasePath()}`;

  const [articles, pages] = await Promise.all([
    countItems(base, '/articles?page_size=1&status=published'),
    countItems(base, '/pages?page_size=1&status=published'),
  ]);

  if (articles === 0 && pages === 0) {
    throw new Error(
      '后端返回了 0 篇文章且 0 个独立页面，这会产出一个空站点。\n' +
        '  可能原因：后端未启动、匿名读取被拒绝、或确实还没有已发布内容。\n' +
        '  如果站点确实可以为空，请显式设置 BLOG_ALLOW_EMPTY_SITE=true。',
    );
  }
  console.log(
    `[assert-site] ok：已发布文章 ${articles > 0 ? '≥1' : 0}，独立页面 ${pages > 0 ? '≥1' : 0}。`,
  );
}

main().catch(error => {
  console.error(
    `[assert-site] 拒绝构建：${error instanceof Error ? error.message : String(error)}`,
  );
  process.exit(1);
});
