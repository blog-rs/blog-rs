import {contentLocale, localePath} from '@/i18n';
import {
  fetchArticles,
  fetchCategories,
  fetchCategory,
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

export async function viewHome(): Promise<void> {
  const site = await siteInfo(true);
  const [{items}, categories] = await Promise.all([
    fetchArticles({page_size: 6}),
    fetchCategories().catch(() => [] as Category[]),
  ]);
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

export async function viewArticleList(): Promise<void> {
  const first = await fetchArticles({page_size: 10});
  const categories = await fetchCategories().catch(() => [] as Category[]);
  const site = await siteInfo();
  setHero({title: t('blog.articles.title')});
  setLayout({split: true, padded: true});
  setAside(sidebar(locale, site, first.items, categories));
  container().innerHTML = `${breadcrumbs(locale, [
    {href: HOME, label: t('common.nav.home')},
    {label: t('common.nav.articles')},
  ])}
    ${listPageHeader(t('blog.articles.description'))}
    <div data-list>${postList(locale, first.items)}</div>
    <p class="mt-6 text-center" data-more hidden>
      <button type="button" class="btn" data-load-more>${escapeHtml(t('common.loadMore'))}</button>
    </p>`;

  let cursor = first.meta.next_cursor;
  const moreWrap = container().querySelector<HTMLElement>('[data-more]');
  const listWrap = container().querySelector<HTMLElement>('[data-list]');
  if (cursor && moreWrap) {
    moreWrap.hidden = false;
  }

  container()
    .querySelector('[data-load-more]')
    ?.addEventListener('click', async event => {
      const button = event.currentTarget as HTMLButtonElement;
      if (!cursor || !listWrap) {
        return;
      }
      button.disabled = true;
      try {
        const next = await fetchArticles({page_size: 10, cursor});
        const list = listWrap.querySelector('ul.butterfly-post-list');
        const appended = next.items
          .map(item => postList(locale, [item]))
          .join('')
          .replace(/<\/?ul[^>]*>/g, '');
        if (list) {
          list.insertAdjacentHTML('beforeend', appended);
        } else {
          listWrap.innerHTML = postList(locale, next.items);
        }
        cursor = next.meta.next_cursor;
        if (!cursor && moreWrap) {
          moreWrap.hidden = true;
        }
      } catch (error) {
        listWrap.insertAdjacentHTML('beforeend', failure(error));
      } finally {
        button.disabled = false;
      }
    });
}

export async function viewCategories(): Promise<void> {
  const categories = await fetchCategories();
  const recent = (
    await fetchArticles({page_size: 4}).catch(() => ({
      items: [] as ArticleSummary[],
    }))
  ).items;
  const site = await siteInfo();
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

export async function viewCategory(slug: string): Promise<void> {
  const category = await fetchCategory(slug);
  if (!category) {
    return viewNotFound();
  }
  const [{items}, categories] = await Promise.all([
    fetchArticles({page_size: 10, category_id: category.id}),
    fetchCategories().catch(() => [] as Category[]),
  ]);
  const site = await siteInfo();
  setHero({title: category.name});
  setLayout({split: true, padded: true});
  setAside(sidebar(locale, site, items, categories));
  container().innerHTML = `${breadcrumbs(locale, [
    {href: HOME, label: t('common.nav.home')},
    {
      href: localePath('/categories', locale),
      label: t('common.nav.categories'),
    },
    {label: category.name},
  ])}
    ${listPageHeader(category.description ?? undefined)}
    ${items.length === 0 ? emptyState(t('blog.category.empty')) : postList(locale, items)}
    <p class="mt-6"><a class="no-underline hover:underline" href="${escapeHtml(localePath('/categories', locale))}">${escapeHtml(t('blog.category.backToCategories'))}</a></p>`;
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

export async function viewArchive(): Promise<void> {
  const {items} = await fetchArticles({page_size: 100});
  const categories = await fetchCategories().catch(() => [] as Category[]);
  const site = await siteInfo();
  setHero({title: t('blog.archive.title')});
  setLayout({split: true, padded: true});
  setAside(sidebar(locale, site, items.slice(0, 4), categories));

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

  container().innerHTML = `${breadcrumbs(locale, [
    {href: HOME, label: t('common.nav.home')},
    {label: t('common.nav.archive')},
  ])}
    ${listPageHeader(t('blog.archive.description'))}
    ${items.length === 0 ? emptyState(t('blog.archive.empty')) : `<div class="butterfly-timeline">${timeline}</div>`}`;
}

export async function viewSearch(query: string): Promise<void> {
  await siteInfo();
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

  const results = container().querySelector<HTMLElement>('[data-results]');
  container()
    .querySelector<HTMLFormElement>('[data-search-form]')
    ?.addEventListener('submit', event => {
      event.preventDefault();
      const form = event.currentTarget as HTMLFormElement;
      const value = String(new FormData(form).get('q') ?? '').trim();
      const url = new URL(window.location.href);
      if (value) {
        url.searchParams.set('q', value);
      } else {
        url.searchParams.delete('q');
      }
      window.history.pushState({}, '', url);
      void runSearch(value, results);
    });

  await runSearch(query, results);
}

async function runSearch(
  query: string,
  host: HTMLElement | null,
): Promise<void> {
  if (!host) {
    return;
  }
  if (!query) {
    host.innerHTML = `<p class="text-fg-muted">${escapeHtml(t('common.search.prompt'))}</p>`;
    return;
  }
  host.innerHTML = `<p class="text-fg-muted">${escapeHtml(t('common.search.loading'))}</p>`;
  try {
    const {items} = await fetchArticles({page_size: 20, q: query});
    host.innerHTML =
      items.length === 0
        ? emptyState(t('common.search.empty'))
        : postList(locale, items);
  } catch (error) {
    host.innerHTML = failure(error);
  }
}
