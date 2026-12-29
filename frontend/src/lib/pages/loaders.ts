/**
 * 路由层的构建期数据加载。
 *
 * 为什么单独一层：
 * - `getStaticPaths()` 与实际渲染需要同一份数据，放在这里可以避免重复抓取；
 * - 中英文两套路由文件共用这些函数，保证两种语言的页面结构完全一致；
 * - Markdown 渲染也在这一层完成（构建期渲染，客户端零解析器）。
 */

import {type Locale, contentLocale} from '@/i18n';
import type {ArticleSummary, Category} from '../api/types';
import {getContentSource} from '../content';
import {type PaginatedPage, collectArticlePages} from '../content/paginated';
import {createMarkdownRenderer} from '../markdown';
import {getSiteInfo} from '../site';
import {
  THEME_CREDIT_URL,
  outboundConfirmationPath,
} from '../site/outbound-confirmations';
import {linkPolicy} from '../site/outbound-links';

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

/** Known destinations become normal static pages, so visitors can continue without JavaScript. */
export async function loadOutboundDestinations(): Promise<string[]> {
  const source = await getContentSource();
  const [articles, pages, site, renderer] = await Promise.all([
    getArticlePaths(),
    source.listPages(),
    getSiteInfo(),
    getRenderer(),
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
  // Comments are unrelated to link discovery. Discard each rendered body as
  // soon as its destinations have been collected, including for large sites.
  async function collect(markdown: string) {
    const rendered = await renderer.render(markdown);
    rendered.outboundDestinations.forEach(url => targets.add(url));
  }
  for (const {slug} of articles) {
    const article = await source.getArticle(slug);
    if (article) {
      await collect(article.content_md);
    }
  }
  for (const page of pages) {
    await collect(page.content_md);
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
