/**
 * 路由层的构建期数据加载。
 *
 * 为什么单独一层：
 * - `getStaticPaths()` 与实际渲染需要同一份数据，放在这里可以避免重复抓取；
 * - 中英文两套路由文件共用这些函数，保证两种语言的页面结构完全一致；
 * - Markdown 渲染也在这一层完成（构建期渲染，客户端零解析器）。
 */

import {type Locale, contentLocale} from '@/i18n';
import {codeWindowLabels} from '../markdown/code-window-labels';

import type {
  Article,
  ArticleSummary,
  Category,
  Comment,
  Page,
} from '../api/types';
import {getContentSource} from '../content';
import {type PaginatedPage, collectArticlePages} from '../content/paginated';
import {createMarkdownRenderer} from '../markdown';
import {getSiteInfo} from '../site';
import {
  THEME_CREDIT_URL,
  outboundConfirmationPath,
} from '../site/outbound-confirmations';
import {linkPolicy} from '../site/outbound-links';

export interface RenderedArticle {
  article: Article;
  html: string;
  headings: Array<{depth: number; id: string; text: string}>;
  comments: Comment[];
  outboundDestinations: string[];
}

export interface RenderedPage {
  page: Page;
  html: string;
  headings: Array<{depth: number; id: string; text: string}>;
  outboundDestinations: string[];
}

/** Markdown 渲染器按站点地址缓存（外链判定需要 site host）。 */
let rendererPromise: ReturnType<typeof createMarkdownRenderer> | null = null;

async function getRenderer() {
  if (!rendererPromise) {
    const site = await getSiteInfo();
    rendererPromise = createMarkdownRenderer({
      siteUrl: site.baseUrl,
      trustedLinkHosts: import.meta.env.BLOG_TRUSTED_LINK_HOSTS ?? '',
      confirmationPath: outboundConfirmationPath,
    });
  }
  return rendererPromise;
}

// 首页

let homePromise: Promise<{articles: ArticleSummary[]}> | undefined;

export function loadHome(): Promise<{articles: ArticleSummary[]}> {
  homePromise ??= getContentSource()
    .then(source =>
      source.listArticles({page_size: 10, sort: 'published_at:desc'}),
    )
    .then(({items}) => ({articles: items}));
  return homePromise;
}

// 文章列表

/** 文章列表的总页数（构建期沿游标链枚举）。 */
export async function loadArticlePages(): Promise<
  Array<PaginatedPage<ArticleSummary>>
> {
  const result = await collectArticlePages('articles:published', {
    page_size: 20,
    sort: 'published_at:desc',
    status: 'published',
  });
  return result.pages;
}

/** 文章详情的所有 slug。 */
let articlePaths: Promise<Array<{slug: string}>> | undefined;

export function getArticlePaths(): Promise<Array<{slug: string}>> {
  articlePaths ??= readArticlePaths();
  return articlePaths;
}

async function readArticlePaths(): Promise<Array<{slug: string}>> {
  const source = await getContentSource();
  const articles = await source.listAllArticles({status: 'published'});
  // 防御：slug 为 `page` 的文章会被 /articles/page/2 这种分页路由遮蔽，构建期就告警。
  for (const article of articles) {
    if (article.slug === 'page') {
      console.warn(
        '[routes] 存在 slug 为 "page" 的文章，它与 /articles/page/[page] 分页路由冲突，' +
          '该文章的详情页可能无法访问。请在后端改掉这个 slug。',
      );
    }
  }
  return articles.map(article => ({slug: article.slug}));
}

/** 渲染一篇文章（含目录与评论）。 */
export function loadArticle(slug: string, locale: Locale = 'zh-CN') {
  return cacheRender(articleRenders, slug, locale, () =>
    renderArticle(slug, locale),
  );
}

const articleRenders = new Map<string, Promise<RenderedArticle | null>>();
const pageRenders = new Map<string, Promise<RenderedPage | null>>();

function cacheRender<T>(
  cache: Map<string, Promise<T>>,
  slug: string,
  locale: Locale,
  render: () => Promise<T>,
): Promise<T> {
  if (import.meta.env.DEV) {
    return render();
  }
  const key = `${locale}:${slug}`;
  let promise = cache.get(key);
  if (!promise) {
    promise = render();
    cache.set(key, promise);
  }
  return promise;
}

async function renderArticle(
  slug: string,
  locale: Locale = 'zh-CN',
): Promise<RenderedArticle | null> {
  const source = await getContentSource();
  const article = await source.getArticle(slug);
  if (!article) {
    return null;
  }

  const [renderer, comments] = await Promise.all([
    getRenderer(),
    source.listComments(article.id),
  ]);
  const rendered = await renderer.render(
    article.content_md,
    codeWindowLabels(contentLocale(article.locale)),
    locale,
  );
  return {
    article,
    ...rendered,
    comments,
  };
}

// 分类

let categoriesPromise: Promise<Category[]> | undefined;

export function loadCategories(): Promise<Category[]> {
  categoriesPromise ??= getContentSource().then(source =>
    source.listCategories(),
  );
  return categoriesPromise;
}

/** 分类分页：`/categories/{slug}` 与 `/categories/{slug}/page/{n}`。 */
export async function loadCategoryPages(slug: string): Promise<{
  category: Category;
  pages: Array<PaginatedPage<ArticleSummary>>;
} | null> {
  const source = await getContentSource();
  const category = await source.getCategoryBySlug(slug);
  if (!category) {
    return null;
  }

  const result = await collectArticlePages(`category:${category.id}`, {
    page_size: 20,
    sort: 'published_at:desc',
    status: 'published',
    category_id: category.id,
  });
  return {category, pages: result.pages};
}

// 独立页面

export async function getPagePaths(): Promise<Array<{slug: string}>> {
  const source = await getContentSource();
  const pages = await source.listPages();
  return pages.map(page => ({slug: page.slug}));
}

export function loadPage(slug: string, locale: Locale = 'zh-CN') {
  return cacheRender(pageRenders, slug, locale, () => renderPage(slug, locale));
}

async function renderPage(
  slug: string,
  locale: Locale = 'zh-CN',
): Promise<RenderedPage | null> {
  const source = await getContentSource();
  const page = await source.getPage(slug);
  if (!page) {
    return null;
  }
  const renderer = await getRenderer();
  const rendered = await renderer.render(
    page.content_md,
    codeWindowLabels(contentLocale(undefined)),
    locale,
  );
  return {page, ...rendered};
}

/** Known destinations become normal static pages, so visitors can continue without JavaScript. */
export async function loadOutboundDestinations(): Promise<string[]> {
  const [articles, pages, site] = await Promise.all([
    getArticlePaths(),
    getPagePaths(),
    getSiteInfo(),
  ]);
  const targets = new Set<string>();
  const policy = linkPolicy(
    site.baseUrl,
    import.meta.env.BLOG_TRUSTED_LINK_HOSTS ?? '',
    'zh-CN',
  );
  if (policy(THEME_CREDIT_URL)?.confirmation) {
    targets.add(THEME_CREDIT_URL);
  }
  for (const {slug} of articles) {
    (await loadArticle(slug))?.outboundDestinations.forEach(url =>
      targets.add(url),
    );
  }
  for (const {slug} of pages) {
    (await loadPage(slug))?.outboundDestinations.forEach(url =>
      targets.add(url),
    );
  }
  return [...targets];
}

// 归档

export async function loadArchive(): Promise<ArticleSummary[]> {
  const source = await getContentSource();
  return source.listAllArticles({
    status: 'published',
    sort: 'published_at:desc',
  });
}

// RSS

export async function loadFeedArticles(locale: Locale): Promise<{
  articles: ArticleSummary[];
  site: Awaited<ReturnType<typeof getSiteInfo>>;
}> {
  const source = await getContentSource();
  const [articles, site] = await Promise.all([
    source.listAllArticles({status: 'published', sort: 'published_at:desc'}),
    getSiteInfo(),
  ]);
  // RSS 只带最近的 20 篇，避免订阅源无限膨胀。
  return {
    articles: articles
      .filter(article => contentLocale(article.locale) === locale)
      .slice(0, 20),
    site,
  };
}
