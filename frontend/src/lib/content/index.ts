/**
 * 构建期内容源。
 *
 * 存在的理由（frontend-design.md §3.2）：
 * 公共站点是纯静态产物，数据必须在 `astro build` 时抓到。
 * **抓取失败必须让构建失败**，绝不能产出一个空站点 —— 这是最容易出的生产事故。
 *
 * 两种实现：
 * - `api`（默认，生产唯一允许）：调真实后端的 `/api/v1/**`；
 * - `fixtures`：读仓库内 `fixtures/*.json`，仅供本地开发与 CI 冒烟。
 *
 * 选择逻辑集中在 `build-env.mjs`，并有一道防呆闸门：
 * `BLOG_DATA_SOURCE=fixtures` 在 BLOG_ENV=prod 时直接抛错。
 */

import {
  type DataSourceKind,
  allowEmptySite,
  assertDataSourceAllowed,
  resolveDataSource,
  resolveDeployEnv,
} from '../config/build-env.mjs';
import type {
  Article,
  ArticleSummary,
  Category,
  Comment,
  ListQuery,
  Page,
  PageMeta,
  PublicSiteInfo,
} from '../api/types';
import {createApiContentSource} from './api-source';
import {createFixtureContentSource} from './fixture-source';

export interface ArticleListResult {
  items: ArticleSummary[];
  meta: PageMeta;
}

/** 公共站点需要的内容读取接口（匿名只读，设计文档 §3.4）。 */
export interface ContentSource {
  readonly kind: DataSourceKind;
  getSiteInfo(): Promise<PublicSiteInfo>;
  listArticles(query?: ListQuery): Promise<ArticleListResult>;
  /** 构建期枚举全部已发布文章（内部处理游标翻页）。 */
  listAllArticles(
    query?: Omit<ListQuery, 'cursor' | 'page_size'>,
  ): Promise<ArticleSummary[]>;
  getArticle(slug: string): Promise<Article | null>;
  listCategories(): Promise<Category[]>;
  getCategoryBySlug(slug: string): Promise<Category | null>;
  listPages(): Promise<Page[]>;
  getPage(slug: string): Promise<Page | null>;
  listComments(articleId: string): Promise<Comment[]>;
}

let cached: Promise<ContentSource> | null = null;

/**
 * 取当前构建使用的内容源（同一进程内复用，避免重复抓取）。
 *
 * 注意：这里**不做任何降级**。数据源是 `api` 时，抓取失败会抛错并让构建失败，
 * 不会静默换成 fixtures。
 */
export function getContentSource(): Promise<ContentSource> {
  if (!cached) {
    assertDataSourceAllowed();
    const kind = resolveDataSource();
    cached =
      kind === 'api'
        ? checkedSource(createApiContentSource())
        : createFixtureContentSource().then(source => source);
    if (kind === 'fixtures') {
      // 明确、醒目地提示这是样例数据。
      console.warn(
        '[content] ⚠ 正在使用 fixtures 样例数据源构建站点。' +
          '该产物**不得**发布到生产环境；生产构建必须设置 BLOG_DATA_SOURCE=api。',
      );
    }
  }
  return cached;
}

async function checkedSource(source: ContentSource): Promise<ContentSource> {
  if (!import.meta.env.DEV || resolveDeployEnv() === 'prod') {
    await assertSiteHasContent(source);
  }
  return source;
}

/** 单测用：清掉缓存。 */
export function resetContentSource(): void {
  cached = null;
}

/**
 * 构建期安全检查：拒绝产出「空站点」（§3.2 第 3 条）。
 *
 * 允许显式用 `BLOG_ALLOW_EMPTY_SITE=true` 放行（用于刚初始化、还没有内容的站点）。
 */
export async function assertSiteHasContent(
  source: ContentSource,
): Promise<void> {
  if (allowEmptySite()) {
    return;
  }
  const [articles, pages] = await Promise.all([
    source.listAllArticles({status: 'published'}),
    source.listPages(),
  ]);
  if (articles.length === 0 && pages.length === 0) {
    throw new Error(
      '[content] 拒绝构建：后端返回了 0 篇文章且 0 个独立页面，这会产出一个空站点。\n' +
        '  可能原因：后端未启动、匿名读取被拒绝（设计文档 §3.4 的阻塞项）、' +
        '或确实还没有已发布内容。\n' +
        '  如果站点确实可以为空，请显式设置 BLOG_ALLOW_EMPTY_SITE=true。',
    );
  }
}

export type {DataSourceKind};
