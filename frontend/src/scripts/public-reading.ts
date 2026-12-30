import {runWhenIdle} from './idle';
import {type Locale, contentLocale, localePath} from '@/i18n';
import {fetchArticle, fetchPage} from '@/lib/content/public-client';
import {formatTimeField} from '@/lib/datetime';
import {escapeHtml} from '@/lib/markdown/preview';
import {linkPolicy} from '@/lib/site/outbound-links';
import {breadcrumbs, readingLayout} from '@/lib/views/butterfly';
import type {Article} from '@/lib/api/types';
import {enhanceCodeCopy} from './code-copy';
import {
  HOME,
  container,
  heroTitle,
  locale,
  root,
  setAside,
  setHero,
  setLayout,
  t,
  updateCanonical,
  viewNotFound,
} from './public-shell';

function applyOutboundPolicy(body: Element | null): void {
  const resolve = linkPolicy(
    location.origin,
    root?.dataset['trustedLinkHosts'] ?? '',
    locale,
  );
  for (const anchor of body?.querySelectorAll<HTMLAnchorElement>('a[href]') ??
    []) {
    const href = anchor.getAttribute('href');
    if (!href) {
      continue;
    }
    const result = resolve(href);
    if (!result) {
      anchor.replaceWith(...anchor.childNodes);
      continue;
    }
    if (result.confirmation) {
      const confirmation = new URL(result.href, location.origin);
      confirmation.searchParams.set(
        'from',
        location.pathname + location.search + location.hash,
      );
      anchor.href = confirmation.href;
      anchor.removeAttribute('target');
    } else {
      anchor.href = result.href;
    }
  }
}

function enhanceReading(signal: AbortSignal): void {
  applyOutboundPolicy(container().querySelector('.prose'));
  enhanceCodeCopy(container());
  container()
    .querySelectorAll<HTMLElement>('[data-code-copy]')
    .forEach(node => {
      node.hidden = false;
    });
  scheduleBackgroundEnhancements(container(), signal);
}

function articleHeader(article: Article, language: Locale): string {
  return `<header class="mb-6">
    ${article.summary ? `<p lang="${language}" class="mt-3 text-lg text-fg-muted">${escapeHtml(article.summary)}</p>` : ''}
    <p class="mt-4 flex flex-wrap items-center gap-x-3 gap-y-1 text-sm text-fg-muted">
      <span>${escapeHtml(t('blog.article.author'))}：${escapeHtml(article.author?.display_name ?? article.author?.username ?? t('blog.article.anonymousAuthor'))}</span>
      ${article.can_edit ? `<a class="btn" href="/admin/articles/edit?${new URLSearchParams({slug: article.slug})}">${escapeHtml(t('blog.article.edit'))}</a>` : ''}
      <span data-article-views="${escapeHtml(article.id)}">${escapeHtml(t('blog.article.views', {count: article.view_count}))}</span>
    </p>
  </header>`;
}

export async function viewArticle(
  slug: string,
  signal: AbortSignal,
): Promise<void> {
  const article = await fetchArticle(slug, signal);
  signal.throwIfAborted();
  if (!article) {
    return viewNotFound();
  }
  const language = contentLocale(article.locale);
  const {renderArticleMarkdown} = await import('@/lib/markdown/article');
  signal.throwIfAborted();
  const rendered = await renderArticleMarkdown(
    article.content_md ?? '',
    locale,
  );

  signal.throwIfAborted();
  updateCanonical(`/articles/${encodeURIComponent(article.slug)}`, language);
  const published = formatTimeField(article, 'published_at', locale);
  const meta = [
    published
      ? `<time datetime="${escapeHtml(article.published_at ?? '')}">${escapeHtml(published)}</time>`
      : '',
    article.category
      ? `<a href="${escapeHtml(localePath(`/categories/${article.category.slug}`, locale))}">${escapeHtml(article.category.name)}</a>`
      : '',
    escapeHtml(t('common.units.minutesRead', {count: article.reading_minutes})),
  ]
    .filter(Boolean)
    .join('');

  setHero({title: article.title, metaHtml: meta, article: true});
  heroTitle()?.setAttribute('lang', language);
  setLayout({split: false});
  setAside(null);

  const headerHtml = articleHeader(article, language);
  container().innerHTML = `${breadcrumbs(locale, [
    {href: HOME, label: t('common.nav.home')},
    {href: localePath('/articles', locale), label: t('common.nav.articles')},
    {label: article.title, lang: language},
  ])}
    ${readingLayout(
      locale,
      language,
      rendered.headings,
      headerHtml,
      `<div class="prose" lang="${language}" data-article-body>${rendered.html}</div>
       <p class="mt-10"><a href="${escapeHtml(localePath('/articles', locale))}" class="no-underline hover:underline">${escapeHtml(t('blog.article.backToArticles'))}</a></p>`,
    )}`;

  enhanceReading(signal);

  void fetch(`/api/v1/articles/${encodeURIComponent(article.slug)}/views`, {
    method: 'POST',
    signal,
    credentials: 'same-origin',
  })
    .then(response => response.arrayBuffer())
    .catch(() => undefined);

  void renderComments(article.id, article.slug, article.allow_comment, signal);
}

async function renderComments(
  articleId: string,
  slug: string,
  allowComment: boolean,
  signal: AbortSignal,
): Promise<void> {
  const template = document.querySelector<HTMLTemplateElement>(
    '[data-comments-shell]',
  );
  const host = template?.content
    .querySelector<HTMLElement>('#comments')
    ?.cloneNode(true);
  if (!(host instanceof HTMLElement)) {
    return;
  }
  host.dataset['articleId'] = articleId;
  const login = host.querySelector<HTMLAnchorElement>(
    '[data-comments-login] a',
  );
  if (login) {
    const next = `${localePath(`/articles/${slug}`, locale)}#comments`;
    login.href = `/admin/login?${new URLSearchParams({next})}`;
  }
  if (!allowComment) {
    host.querySelector('[data-comments-login]')?.remove();
    host.querySelector('[data-comment-form]')?.remove();
    const closed = document.createElement('p');
    closed.textContent = t('blog.comments.closed');
    host.prepend(closed);
  }
  container().append(host);
  if (location.hash === '#comments') {
    host.scrollIntoView();
  }
  const {mountComments} = await import('@/scripts/comments');
  if (!signal.aborted) {
    mountComments(host);
  }
}

export async function viewPage(
  slug: string,
  signal: AbortSignal,
): Promise<void> {
  const page = await fetchPage(slug, signal);
  signal.throwIfAborted();
  if (!page) {
    return viewNotFound();
  }
  const {renderArticleMarkdown} = await import('@/lib/markdown/article');
  signal.throwIfAborted();
  const rendered = await renderArticleMarkdown(page.content_md, locale);
  signal.throwIfAborted();
  updateCanonical(`/pages/${encodeURIComponent(page.slug)}`);
  setHero({title: page.title});
  setLayout({split: false});
  setAside(null);
  container().innerHTML = `${breadcrumbs(locale, [
    {href: HOME, label: t('common.nav.home')},
    {label: page.title},
  ])}
    ${readingLayout(
      locale,
      contentLocale('zh-CN'),
      rendered.headings,
      '',
      `<div class="prose" lang="zh-CN" data-page-body>${rendered.html}</div>`,
    )}`;
  enhanceReading(signal);
}

/**
 * 后台静默加载「增强型」资源。
 *
 * 首屏只渲染占位符；页面 load 之后在空闲回调里才去动态 import 对应的 chunk，
 * 因此既不阻塞首屏，也不会在文章里没有公式/图表时白白下载。
 * 全部是浏览器侧模块（KaTeX / Mermaid / DOMPurify），不涉及任何 Node API。
 */
function scheduleBackgroundEnhancements(
  scope: HTMLElement,
  signal: AbortSignal,
): void {
  runWhenIdle(() => {
    if (signal.aborted) {
      return;
    }
    if (scope.querySelector('[data-tex]')) {
      void import('@/lib/markdown/math-client')
        .then(module => {
          if (!signal.aborted) {
            return module.enhanceMath(scope);
          }
        })
        .catch(() => undefined);
    }
    if (scope.querySelector('[data-mermaid-source]')) {
      void import('@/lib/markdown/mermaid-client')
        .then(module => {
          return signal.aborted ? undefined : module.enhanceMermaid(scope);
        })
        .catch(() => undefined);
    }
  });
}
