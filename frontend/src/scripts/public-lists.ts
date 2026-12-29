import {contentLocale, localePath} from '@/i18n';
import {
  type ArticleQuery,
  fetchArticles,
  fetchCategories,
} from '@/lib/content/public-client';
import {formatTimeField} from '@/lib/datetime';
import {escapeHtml} from '@/lib/markdown/preview';
import {
  breadcrumbs,
  emptyState,
  postList,
  sectionHeading,
  sidebar,
} from '@/lib/views/butterfly';
import type {ArticleSummary, Category} from '@/lib/api/types';
import {
  HOME,
  container,
  failure,
  locale,
  setAside,
  setHero,
  setLayout,
  siteInfo,
  t,
  viewNotFound,
} from './public-shell';

function listPageHeader(description?: string): string {
  return `<header class="mb-6">
    <p class="mt-2 text-fg-muted">${escapeHtml(description ?? '')}</p>
  </header>`;
}

// 视图

export async function viewHome(signal: AbortSignal): Promise<void> {
  const [{items}, categories, site] = await Promise.all([
    fetchArticles({page_size: 6}, signal),
    fetchCategories(signal).catch(() => [] as Category[]),
    siteInfo(signal, true),
  ]);
  signal.throwIfAborted();
  setHero({title: site.title, description: site.description, home: true});
  setLayout({split: true, padded: false});
  setAside(sidebar(locale, site, items, categories));
  container().innerHTML = `<section aria-labelledby="latest-heading">
      ${sectionHeading(
        t('blog.home.latestTitle'),
        localePath('/articles', locale),
        t('blog.home.viewAll'),
      )}
      ${items.length === 0 ? emptyState(t('blog.home.empty')) : postList(locale, items)}
    </section>`;
}

type Results = Awaited<ReturnType<typeof fetchArticles>>;

function showResults(
  first: Results,
  query: ArticleQuery,
  signal: AbortSignal,
  render: (items: ArticleSummary[]) => string = items =>
    postList(locale, items),
): void {
  const host = container().querySelector<HTMLElement>('[data-results]');
  if (!host) {
    return;
  }
  const items = new Map(first.items.map(item => [item.id, item]));
  let cursor = first.meta.next_cursor;
  host.innerHTML = `<div data-list aria-live="polite">${render([...items.values()])}</div>
    <div data-list-error></div>
    <p class="mt-6 text-center" data-more ${cursor ? '' : 'hidden'}>
      <button type="button" class="btn" data-load-more>${escapeHtml(t('common.loadMore'))}</button>
    </p>`;
  const list = host.querySelector<HTMLElement>('[data-list]')!;
  const errorHost = host.querySelector<HTMLElement>('[data-list-error]')!;
  const more = host.querySelector<HTMLElement>('[data-more]')!;
  const button = host.querySelector<HTMLButtonElement>('[data-load-more]')!;
  button.addEventListener(
    'click',
    async () => {
      if (!cursor || button.disabled) {
        return;
      }
      button.disabled = true;
      errorHost.replaceChildren();
      try {
        const next = await fetchArticles({...query, cursor}, signal);
        signal.throwIfAborted();
        for (const item of next.items) {
          items.set(item.id, item);
        }
        list.innerHTML = render([...items.values()]);
        cursor =
          next.meta.next_cursor === cursor ? null : next.meta.next_cursor;
        more.hidden = !cursor;
      } catch (error) {
        if (!signal.aborted) {
          errorHost.innerHTML = failure(error);
        }
      } finally {
        if (!signal.aborted) {
          button.disabled = false;
        }
      }
    },
    {signal},
  );
}

export async function viewArticleList(signal: AbortSignal): Promise<void> {
  const query = {page_size: 10};
  const [first, categories, site] = await Promise.all([
    fetchArticles(query, signal),
    fetchCategories(signal).catch(() => [] as Category[]),
    siteInfo(signal),
  ]);
  signal.throwIfAborted();
  setHero({title: t('blog.articles.title')});
  setLayout({split: true, padded: true});
  setAside(sidebar(locale, site, first.items, categories));
  container().innerHTML = `${breadcrumbs(locale, [
    {href: HOME, label: t('common.nav.home')},
    {label: t('common.nav.articles')},
  ])}
    ${listPageHeader(t('blog.articles.description'))}
    <div data-results></div>`;
  showResults(first, query, signal);
}

export async function viewCategories(signal: AbortSignal): Promise<void> {
  const [categories, {items: recent}, site] = await Promise.all([
    fetchCategories(signal),
    fetchArticles({page_size: 4}, signal).catch(() => ({
      items: [] as ArticleSummary[],
    })),
    siteInfo(signal),
  ]);
  signal.throwIfAborted();
  setHero({title: t('blog.categories.title')});
  setLayout({split: true, padded: true});
  setAside(sidebar(locale, site, recent, categories));

  const topLevel = categories.filter(category => category.parent_id === null);
  const childrenOf = (parentId: string): Category[] =>
    categories.filter(category => category.parent_id === parentId);

  const items = topLevel
    .map(
      category => `<li class="butterfly-category">
        <h2 class="m-0 text-lg font-semibold">
          <a href="${escapeHtml(localePath(`/categories/${category.slug}`, locale))}" class="no-underline">${escapeHtml(category.name)}</a>
          <span class="badge ms-2">${escapeHtml(t('blog.categories.articleCount', {count: category.article_count}))}</span>
        </h2>
        ${category.description ? `<p class="mt-1 mb-0 text-fg-muted">${escapeHtml(category.description)}</p>` : ''}
        ${
          childrenOf(category.id).length > 0
            ? `<ul class="mt-3 m-0 list-none space-y-1 border-s border-border ps-4">${childrenOf(
                category.id,
              )
                .map(
                  child =>
                    `<li><a href="${escapeHtml(localePath(`/categories/${child.slug}`, locale))}" class="no-underline hover:underline">${escapeHtml(child.name)}</a>
                     <span class="badge ms-2">${escapeHtml(t('blog.categories.articleCount', {count: child.article_count}))}</span></li>`,
                )
                .join('')}</ul>`
            : ''
        }
      </li>`,
    )
    .join('');

  container().innerHTML = `${breadcrumbs(locale, [
    {href: HOME, label: t('common.nav.home')},
    {label: t('common.nav.categories')},
  ])}
    ${listPageHeader(t('blog.categories.description'))}
    ${topLevel.length === 0 ? emptyState(t('blog.categories.empty')) : `<ul class="m-0 grid list-none gap-3 p-0 sm:grid-cols-2">${items}</ul>`}`;
}

export async function viewCategory(
  slug: string,
  signal: AbortSignal,
): Promise<void> {
  const [categories, site] = await Promise.all([
    fetchCategories(signal),
    siteInfo(signal),
  ]);
  signal.throwIfAborted();
  const category =
    categories.find(item => item.id === slug) ??
    categories.find(item => item.slug === slug);
  if (!category) {
    return viewNotFound();
  }
  const query = {page_size: 10, category_id: category.id};
  const first = await fetchArticles(query, signal);
  signal.throwIfAborted();
  setHero({title: category.name});
  setLayout({split: true, padded: true});
  setAside(sidebar(locale, site, first.items, categories));
  container().innerHTML = `${breadcrumbs(locale, [
    {href: HOME, label: t('common.nav.home')},
    {
      href: localePath('/categories', locale),
      label: t('common.nav.categories'),
    },
    {label: category.name},
  ])}
    ${listPageHeader(category.description ?? undefined)}
    <div data-results></div>
    <p class="mt-6"><a class="no-underline hover:underline" href="${escapeHtml(localePath('/categories', locale))}">${escapeHtml(t('blog.category.backToCategories'))}</a></p>`;
  showResults(first, query, signal, items =>
    items.length
      ? postList(locale, items)
      : emptyState(t('blog.category.empty')),
  );
}

function groupByMonth(items: ArticleSummary[]) {
  const buckets = new Map<
    string,
    {year: number; month: number; items: ArticleSummary[]}
  >();
  for (const article of items) {
    const stamp =
      article.published_at_local ?? article.published_at ?? article.created_at;
    const date = stamp ? new Date(stamp) : null;
    const valid = date && !Number.isNaN(date.valueOf());
    const year = valid ? date.getFullYear() : 0;
    const month = valid ? date.getMonth() + 1 : 0;
    const key = `${year}-${String(month).padStart(2, '0')}`;
    const bucket = buckets.get(key) ?? {year, month, items: []};
    bucket.items.push(article);
    buckets.set(key, bucket);
  }

  return buckets;
}

function timelineHtml(items: ArticleSummary[]): string {
  const buckets = groupByMonth(items);
  const timeline = [...buckets.entries()]
    .sort((a, b) => b[0].localeCompare(a[0]))
    .map(
      ([key, bucket]) => `<section aria-labelledby="archive-${key}">
        <h2 id="archive-${key}" class="mb-2 text-xl font-semibold">
          ${escapeHtml(t('blog.archive.monthHeading', {year: bucket.year, month: bucket.month}))}
          <span class="badge ms-2">${escapeHtml(t('blog.archive.countInMonth', {count: bucket.items.length}))}</span>
        </h2>
        <ul class="m-0 list-none space-y-1 p-0">
          ${bucket.items
            .map(article => {
              const when = formatTimeField(article, 'published_at', locale, {
                withTime: false,
              });
              return `<li class="flex flex-wrap items-baseline gap-x-3">
                <time class="text-sm text-fg-muted" datetime="${escapeHtml(article.published_at ?? '')}">${escapeHtml(when ?? '')}</time>
                <a href="${escapeHtml(localePath(`/articles/${article.slug}`, locale))}" lang="${contentLocale(article.locale)}" class="no-underline hover:underline">${escapeHtml(article.title)}</a>
              </li>`;
            })
            .join('')}
        </ul>
      </section>`,
    )
    .join('');

  return items.length === 0
    ? emptyState(t('blog.archive.empty'))
    : `<div class="butterfly-timeline">${timeline}</div>`;
}

export async function viewArchive(signal: AbortSignal): Promise<void> {
  const query = {page_size: 100};
  const [first, categories, site] = await Promise.all([
    fetchArticles(query, signal),
    fetchCategories(signal).catch(() => [] as Category[]),
    siteInfo(signal),
  ]);
  signal.throwIfAborted();
  setHero({title: t('blog.archive.title')});
  setLayout({split: true, padded: true});
  setAside(sidebar(locale, site, first.items.slice(0, 4), categories));
  container().innerHTML = `${breadcrumbs(locale, [
    {href: HOME, label: t('common.nav.home')},
    {label: t('common.nav.archive')},
  ])}
    ${listPageHeader(t('blog.archive.description'))}
    <div data-results></div>`;
  showResults(first, query, signal, timelineHtml);
}

export async function viewSearch(
  query: string,
  signal: AbortSignal,
): Promise<void> {
  await siteInfo(signal);
  signal.throwIfAborted();
  setHero({title: t('common.search.title')});
  setLayout({split: false, padded: true});
  setAside(null);
  container().innerHTML = `${breadcrumbs(locale, [
    {href: HOME, label: t('common.nav.home')},
    {label: t('common.search.title')},
  ])}
    <form class="mb-6 flex flex-wrap gap-2" data-search-form role="search">
      <label class="sr-only" for="search-input">${escapeHtml(t('common.search.title'))}</label>
      <input id="search-input" class="field max-w-md flex-1" type="search" name="q" value="${escapeHtml(query)}" placeholder="${escapeHtml(t('common.search.placeholder'))}" autocomplete="off" />
      <button type="submit" class="btn btn-primary">${escapeHtml(t('common.search.submit'))}</button>
    </form>
    <div data-results></div>`;

  const host = container().querySelector<HTMLElement>('[data-results]');
  if (!host) {
    return;
  }
  if (!query) {
    host.innerHTML = `<p class="text-fg-muted">${escapeHtml(t('common.search.prompt'))}</p>`;
    return;
  }
  host.innerHTML = `<p class="text-fg-muted">${escapeHtml(t('common.search.loading'))}</p>`;
  try {
    const params = {page_size: 20, q: query};
    const first = await fetchArticles(params, signal);
    signal.throwIfAborted();
    showResults(first, params, signal, items =>
      items.length
        ? postList(locale, items)
        : emptyState(t('common.search.empty')),
    );
  } catch (error) {
    if (!signal.aborted) {
      host.innerHTML = failure(error);
    }
  }
}
