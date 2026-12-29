/**
 * 构建期环境解析（纯 Node，无依赖）。
 *
 * 为什么是 .mjs：
 *   `astro.config.mjs` 在 Vite 之外被 Node 直接加载，不能 import TypeScript；
 *   而构建期的内容源（ContentSource）是 TS。这个文件是两边共用的唯一来源，
 *   用 JSDoc 标注类型，TS 侧（allowJs: true）可以直接获得类型推断。
 *
 * 数据源规则（frontend-design.md §3.2 / §16）：
 *   - 默认 `api`：构建期必须抓到真实后端，抓不到就让构建失败；
 *   - `fixtures`：仅供本地开发与 CI 冒烟，必须显式开启；
 *   - `fixtures` 在 prod 级别环境下会直接抛错，避免样例数据被发上线。
 */

import {existsSync, readFileSync} from 'node:fs';
import {fileURLToPath} from 'node:url';
import {dirname, resolve} from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
/** 仓库根目录（frontend/） */
export const projectRoot = resolve(here, '../../..');

/** @typedef {'api' | 'fixtures'} DataSourceKind */
/** @typedef {'dev' | 'ci' | 'prod'} DeployEnv */

const DEPLOY_ENVS = /** @type {const} */ (['dev', 'ci', 'prod']);

/**
 * @param {string | undefined} value
 * @param {DeployEnv} fallback
 * @returns {DeployEnv}
 */
function parseDeployEnv(value, fallback) {
  if (!value) {
    return fallback;
  }
  const normalized = value.trim().toLowerCase();
  if (DEPLOY_ENVS.includes(/** @type {DeployEnv} */ (normalized))) {
    return /** @type {DeployEnv} */ (normalized);
  }
  throw new Error(
    `[blog] BLOG_ENV 取值非法：'${value}'，只允许 ${DEPLOY_ENVS.join(' | ')}。`,
  );
}

/** 当前部署级别；CI 里应显式设为 ci，生产构建设为 prod。 */
export function resolveDeployEnv() {
  return parseDeployEnv(process.env.BLOG_ENV, 'dev');
}

/** @returns {DataSourceKind} */
export function resolveDataSource() {
  const raw = (process.env.BLOG_DATA_SOURCE ?? '').trim().toLowerCase();
  if (raw === '') {
    return 'api';
  }
  if (raw === 'api' || raw === 'fixtures') {
    return raw;
  }
  throw new Error(
    `[blog] BLOG_DATA_SOURCE 取值非法：'${raw}'，只允许 api | fixtures。`,
  );
}

const ENV_ORDER = {dev: 0, ci: 1, prod: 2};

/**
 * 校验「fixtures 数据源」是否被允许，不允许就直接抛错。
 * 这是一道防呆闸门：CI 可以用样例数据冒烟，但生产构建不允许。
 */
export function assertDataSourceAllowed() {
  const source = resolveDataSource();
  if (source !== 'fixtures') {
    return;
  }

  const current = resolveDeployEnv();
  const max = parseDeployEnv(process.env.BLOG_FIXTURES_MAX_ENV, 'ci');

  if (ENV_ORDER[current] > ENV_ORDER[max]) {
    throw new Error(
      `[blog] 拒绝构建：BLOG_DATA_SOURCE=fixtures 只允许在 <= ${max} 的环境使用，` +
        `当前 BLOG_ENV=${current}。生产构建必须使用真实后端（BLOG_DATA_SOURCE=api）。`,
    );
  }
}

/**
 * 站点对外地址。用于 canonical / OG / sitemap / RSS。
 * 优先级：BLOG_SITE_URL → fixtures 里的 site.base_url → 本地占位值。
 */
export function resolveSiteUrl() {
  const fromEnv = (process.env.BLOG_SITE_URL ?? '').trim();
  if (fromEnv) {
    return httpOrigin(fromEnv, 'BLOG_SITE_URL');
  }

  if (resolveDeployEnv() === 'prod') {
    throw new Error(
      '[blog] 生产构建必须设置 BLOG_SITE_URL（canonical/OG/sitemap 依赖它）。',
    );
  }
  const fromFixtures = readFixtureSetting('site.base_url');
  if (fromFixtures) {
    return httpOrigin(fromFixtures, 'site.base_url');
  }
  return 'http://localhost:4321';
}

/** astro dev 时 /api 的代理目标。 */
export function resolveDevProxy() {
  return (process.env.BLOG_DEV_API_PROXY ?? 'http://127.0.0.1:8787').trim();
}

/**
 * 构建期抓取后端用的绝对地址。
 * 浏览器端始终用同源相对路径，只有 Node 侧抓取需要绝对地址。
 */
export function resolveApiOrigin() {
  const origin = (process.env.BLOG_API_ORIGIN ?? '').trim();
  if (origin) {
    return httpOrigin(origin, 'BLOG_API_ORIGIN');
  }
  // 同源部署下，构建期通常也在网关后面，允许直接用站点地址。
  const siteUrl = (process.env.BLOG_SITE_URL ?? '').trim();
  if (siteUrl) {
    return httpOrigin(siteUrl, 'BLOG_SITE_URL');
  }
  return '';
}

/** 浏览器端用的 API 前缀（同源相对路径）。 */
export function resolveApiBasePath() {
  const base = (process.env.BLOG_API_BASE_PATH ?? '/api/v1').trim();
  return '/' + base.replace(/^\/+|\/+$/g, '');
}

/** 是否允许「站点完全为空」的构建（默认不允许，见 §3.2 第 3 条）。 */
export function allowEmptySite() {
  return (
    (process.env.BLOG_ALLOW_EMPTY_SITE ?? '').trim().toLowerCase() === 'true'
  );
}

/** @param {string} key */
function readFixtureSetting(key) {
  try {
    const file = resolve(projectRoot, 'fixtures/settings.json');
    if (!existsSync(file)) {
      return '';
    }
    const parsed = JSON.parse(readFileSync(file, 'utf8'));
    const value = parsed?.data?.[key];
    return typeof value === 'string' ? value : '';
  } catch {
    return '';
  }
}

/** @param {unknown} value @param {string} key */
export function httpOrigin(value, key) {
  if (
    typeof value === 'string' &&
    /^https?:\/\/[a-z0-9.:[\]-]+\/?$/i.test(value) &&
    URL.canParse(value)
  ) {
    const url = new URL(value);
    if (url.hostname && url.hostname !== '.') {
      return url.origin;
    }
  }
  throw new Error(
    `[blog] ${key} 必须是 HTTP(S) 站点源地址，不能包含用户信息、路径、查询参数或片段。`,
  );
}
