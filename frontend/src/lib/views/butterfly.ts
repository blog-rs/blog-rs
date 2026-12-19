/**
 * 公共站点的 Butterfly 视图构建器（纯字符串，运行在浏览器里）。
 *
 * 为什么单独一层：页面结构必须与 `components/**` 里的 Astro 版本保持一致，
 * 才能继续使用 Hexo Butterfly 主题的全部样式。这里逐块对齐原组件的 class 与语义标签。
 *
 * 安全：所有插值都经过 `escapeHtml`；正文 HTML 来自转义优先的 Markdown 渲染器。
 */

import {type Locale, contentLocale, createTranslator, localePath} from '@/i18n';
import {formatTimeField} from '@/lib/datetime';
import {type TocHeading, tocHeadings} from '@/lib/markdown/toc';
import {escapeHtml} from '@/lib/markdown/preview';
import type {ArticleSummary, Category, PublicSiteInfo} from '@/lib/api/types';

export interface Crumb {
  href?: string;
  label: string;
  lang?: Locale;
}

export function breadcrumbs(locale: Locale, items: Crumb[]): string {
  const {t} = createTranslator(locale);
  const parts = items
    .map((item, index) => {
      const separator = index > 0 ? '<span aria-hidden="true">/</span>' : '';
      const body = item.href
        ? `<a href="${escapeHtml(item.href)}"${item.lang ? ` lang="${item.lang}"` : ''} class="no-underline hover:underline">${escapeHtml(item.label)}</a>`
        : `<span aria-current="page"${item.lang ? ` lang="${item.lang}"` : ''}>${escapeHtml(item.label)}</span>`;
      return `<li class="flex items-center gap-2">${separator}${body}</li>`;
    })
    .join('');
  return `<nav aria-label="${escapeHtml(t('common.nav.label'))}" class="mb-4 text-sm text-fg-muted">
    <ol class="m-0 flex list-none flex-wrap items-center gap-2 p-0">${parts}</ol>
  </nav>`;
}

export function emptyState(message: string): string {
  return `<p class="card p-6 text-center text-fg-muted" role="status">${escapeHtml(message)}</p>`;
}

const COVERS = ['river', 'forest', 'coast'];

export function articleCard(
  locale: Locale,
  article: ArticleSummary,
  index: number,
): string {
  const {t} = createTranslator(locale);
  const language = contentLocale(article.locale);
  const published = formatTimeField(article, 'published_at', locale, {
    withTime: false,
  });
  return `<article class="butterfly-post butterfly-panel">
    <div class="butterfly-post__cover">
      <img src="/butterfly/${COVERS[index % COVERS.length]}.webp" width="960" height="320" alt="" loading="lazy" decoding="async" />
    </div>
    <div class="butterfly-post__copy">
      <h2 class="butterfly-post__title">
        <a href="${escapeHtml(localePath(`/articles/${article.slug}`, locale))}" lang="${language}">${escapeHtml(article.title)}</a>
      </h2>
      <p class="butterfly-post__meta">
        ${published ? `<time datetime="${escapeHtml(article.published_at ?? '')}">${escapeHtml(published)}</time>` : ''}
        ${
          article.category
            ? `<a href="${escapeHtml(localePath(`/categories/${article.category.slug}`, locale))}">${escapeHtml(article.category.name)}</a>`
            : ''
        }
        <span>${escapeHtml(t('common.units.minutesRead', {count: article.reading_minutes}))}</span>
      </p>
      ${article.summary ? `<p lang="${language}" class="butterfly-post__summary">${escapeHtml(article.summary)}</p>` : ''}
    </div>
  </article>`;
}

export function postList(locale: Locale, articles: ArticleSummary[]): string {
  const {t} = createTranslator(locale);
  if (articles.length === 0) {
    return emptyState(t('blog.articles.empty'));
  }
  return `<ul class="butterfly-post-list">${articles
    .map((article, index) => `<li>${articleCard(locale, article, index)}</li>`)
    .join('')}</ul>`;
}

export function tableOfContents(
  locale: Locale,
  headings: TocHeading[],
  headingId: string,
  contentLanguage: Locale,
): string {
  const {t} = createTranslator(locale);
  const visible = tocHeadings(headings);
  if (visible.length === 0) {
    return '';
  }
  return `<aside class="text-sm" aria-labelledby="${headingId}">
    <h2 id="${headingId}" class="mt-0 text-base font-semibold">${escapeHtml(t('blog.article.tableOfContents'))}</h2>
    <ul class="m-0 list-none space-y-1 p-0">
      ${visible
        .map(
          heading =>
            `<li class="${heading.depth === 3 ? 'ms-4' : ''}"><a href="#${escapeHtml(heading.id)}" lang="${contentLanguage}" class="text-fg-muted no-underline hover:underline">${escapeHtml(heading.text)}</a></li>`,
        )
        .join('')}
    </ul>
  </aside>`;
}

/** 正文 + 目录的共用布局（窄屏 inline、宽屏 side，与 WithTableOfContents 一致）。 */
export function readingLayout(
  locale: Locale,
  contentLanguage: Locale,
  headings: TocHeading[],
  headerHtml: string,
  bodyHtml: string,
): string {
  const visible = tocHeadings(headings);
  const layoutClass =
    visible.length > 0
      ? 'butterfly-reading butterfly-reading--with-toc'
      : 'butterfly-reading';
  const inline = visible.length
    ? `<div class="butterfly-toc butterfly-toc--inline">${tableOfContents(locale, headings, 'toc-heading-inline', contentLanguage)}</div>`
    : '';
  const side = visible.length
    ? `<div class="butterfly-toc butterfly-toc--side butterfly-panel">${tableOfContents(locale, headings, 'toc-heading', contentLanguage)}</div>`
    : '';
  return `<div class="${layoutClass}">
    <article class="butterfly-panel butterfly-reading__article">
      ${headerHtml}
      ${inline}
      ${bodyHtml}
    </article>
    ${side}
  </div>`;
}

/** 侧栏：站点名片 + 最新文章 + 分类（与 BlogSidebar 一致）。 */
export function sidebar(
  locale: Locale,
  site: PublicSiteInfo,
  articles: ArticleSummary[],
  categories: Category[],
): string {
  const {t} = createTranslator(locale);
  const recent = articles
    .slice(0, 4)
    .map(article => {
      const when = article.published_at
        ? formatTimeField(article, 'published_at', locale, {withTime: false})
        : '';
      return `<li><a href="${escapeHtml(localePath(`/articles/${article.slug}`, locale))}">${escapeHtml(article.title)}</a>${
        when
          ? `<time datetime="${escapeHtml(article.published_at ?? '')}">${escapeHtml(when)}</time>`
          : ''
      }</li>`;
    })
    .join('');
  const cats = categories
    .slice(0, 6)
    .map(
      category =>
        `<li class="butterfly-widget__category"><a href="${escapeHtml(localePath(`/categories/${category.slug}`, locale))}">${escapeHtml(category.name)}</a><span>${escapeHtml(t('blog.categories.articleCount', {count: category.article_count}))}</span></li>`,
    )
    .join('');

  return `<aside class="butterfly-aside" aria-label="${escapeHtml(site.title)}">
    <section class="butterfly-panel butterfly-profile">
      <img src="/favicon.svg" alt="" width="76" height="76" />
      <h2>${escapeHtml(site.title)}</h2>
      ${site.description ? `<p>${escapeHtml(site.description)}</p>` : ''}
      <div class="butterfly-profile__links">
        <a href="${escapeHtml(localePath('/articles', locale))}">${escapeHtml(t('common.nav.articles'))}</a>
        <a href="${escapeHtml(localePath('/categories', locale))}">${escapeHtml(t('common.nav.categories'))}</a>
        <a href="${escapeHtml(localePath('/archive', locale))}">${escapeHtml(t('common.nav.archive'))}</a>
      </div>
      <a class="butterfly-profile__rss" href="${escapeHtml(localePath('/rss.xml', locale))}">${escapeHtml(t('common.nav.rss'))}</a>
    </section>
    ${recent ? `<section class="butterfly-panel butterfly-widget"><h2>${escapeHtml(t('blog.home.latestTitle'))}</h2><ul>${recent}</ul></section>` : ''}
    ${cats ? `<section class="butterfly-panel butterfly-widget"><h2>${escapeHtml(t('common.nav.categories'))}</h2><ul>${cats}</ul></section>` : ''}
  </aside>`;
}

/** 首页区块标题（最新文章 + 查看全部）。 */
export function sectionHeading(
  title: string,
  href: string,
  linkLabel: string,
): string {
  return `<div class="butterfly-section-heading">
    <h2 id="latest-heading" class="m-0 text-2xl font-semibold">${escapeHtml(title)}</h2>
    <a href="${escapeHtml(href)}" class="no-underline hover:underline">${escapeHtml(linkLabel)}</a>
  </div>`;
}
