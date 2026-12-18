/**
 * 搜索结果页的客户端逻辑（渐进增强，无框架依赖）。
 *
 * 为什么不用 Vue 小岛（与 theme-toggle.ts 同一原因）：
 * `client:*` 会让 Astro 把注水运行时**内联**进 HTML，而 CSP 是 `script-src 'self'`。
 * 这里用 Astro 处理的 `<script>`（打包成 `/_assets/*.js` 外部文件），
 * 既能交互，又不需要放宽 CSP，产物也只有几 KB。
 *
 * 安全：
 * - 结果只渲染 `title` / `summary` 这些纯文本字段，**不渲染正文 HTML**；
 * - 一律用 `textContent` 写入，不用 innerHTML 拼数据；
 * - 不引入客户端 Markdown 解析器（设计文档 §10.3）；
 * - 错误文案只来自 i18n（由服务端注入），不展示后端英文 `detail`。
 */
import {apiFetchWithMeta} from '@/lib/api/client';
import {ApiError, NetworkError, TimeoutError} from '@/lib/api/errors';
import {formatTimeField} from '@/lib/datetime';
import {problemSuffix} from '@/lib/problem';
import {type Locale, contentLocale} from '@/i18n/locales';
import type {ArticleSummary, PageMeta} from '@/lib/api/types';

interface Strings {
  prompt: string;
  loading: string;
  empty: string;
  resultsFor: string;
  resultsCount: string;
  loadMore: string;
  status4xx: string;
  status5xx: string;
  unknown: string;
  network: string;
  timeout: string;
  rateLimited: string;
  /** problem.type 后缀 → 文案。 */
  problems: Record<string, string>;
}

interface SearchRoot extends HTMLElement {
  dataset: DOMStringMap & {
    pageSize?: string;
    articleBase?: string;
    locale?: string;
    initialQuery?: string;
    strings?: string;
  };
}

function interpolate(
  template: string,
  params: Record<string, string | number>,
): string {
  return template.replace(/\{(\w+)\}/g, (match, name: string) => {
    const value = params[name];
    return value === undefined ? match : String(value);
  });
}

function searchOptions(root: SearchRoot) {
  const strings = JSON.parse(root.dataset.strings ?? '{}') as Strings;
  const locale = (root.dataset.locale ?? 'zh-CN') as Locale;
  const pageSize = Number.parseInt(root.dataset.pageSize ?? '20', 10);
  const articleBase = root.dataset.articleBase ?? '/articles/';

  return {strings, locale, pageSize, articleBase};
}

function setupSearch(root: SearchRoot): void {
  const {strings, locale, pageSize, articleBase} = searchOptions(root);

  const form = root.querySelector<HTMLFormElement>('[data-search-form]');
  const input = root.querySelector<HTMLInputElement>('[data-search-input]');
  const submit = root.querySelector<HTMLButtonElement>('[data-search-submit]');
  const hint = root.querySelector<HTMLElement>('[data-search-hint]');
  const meta = root.querySelector<HTMLElement>('[data-search-meta]');
  const status = root.querySelector<HTMLElement>('[data-search-status]');
  const list = root.querySelector<HTMLUListElement>('[data-search-list]');
  const empty = root.querySelector<HTMLElement>('[data-search-empty]');
  const error = root.querySelector<HTMLElement>('[data-search-error]');
  const more = root.querySelector<HTMLElement>('[data-search-more]');
  const moreButton = root.querySelector<HTMLButtonElement>(
    '[data-search-more-button]',
  );
  if (!form || !input || !list) {
    return;
  }
  // 嵌套函数里 TS 无法保留上面的收窄结果，这里固定成非空引用。
  const listEl = list;

  let query = root.dataset.initialQuery ?? '';
  let nextCursor: string | null = null;
  let loading = false;

  function setText(node: HTMLElement | null, text: string): void {
    if (node) {
      node.textContent = text;
    }
  }

  function toggle(node: HTMLElement | null, visible: boolean): void {
    if (node) {
      node.hidden = !visible;
    }
  }

  /** 把错误映射成 i18n 文案（绝不展示后端英文 detail）。 */
  function errorText(err: unknown): string {
    if (err instanceof ApiError) {
      const suffix = problemSuffix(err.type);
      const mapped = suffix ? strings.problems[suffix] : undefined;
      if (mapped) {
        return mapped;
      }
      if (err.status === 429) {
        return interpolate(strings.rateLimited, {
          seconds:
            err.retryAfterSeconds && err.retryAfterSeconds > 0
              ? err.retryAfterSeconds
              : 60,
        });
      }
      return err.status >= 500 ? strings.status5xx : strings.status4xx;
    }
    if (err instanceof TimeoutError) {
      return strings.timeout;
    }
    if (err instanceof NetworkError) {
      return strings.network;
    }
    return strings.unknown;
  }

  /** 用 DOM API 构造结果项，数据一律走 textContent。 */
  function renderItems(items: ArticleSummary[]): DocumentFragment {
    const fragment = document.createDocumentFragment();
    for (const article of items) {
      const li = document.createElement('li');
      li.className = 'card p-4';

      const heading = document.createElement('h2');
      heading.className = 'm-0 text-lg font-semibold';
      const link = document.createElement('a');
      link.className = 'no-underline';
      link.href = `${articleBase}${article.slug}`;
      link.lang = contentLocale(article.locale);
      link.textContent = article.title;
      heading.append(link);
      li.append(heading);

      if (article.summary) {
        const summary = document.createElement('p');
        summary.className = 'mt-1 mb-0 text-fg-muted';
        summary.lang = link.lang;
        summary.textContent = article.summary;
        li.append(summary);
      }

      const published = formatTimeField(article, 'published_at', locale, {
        withTime: false,
      });
      if (published) {
        const paragraph = document.createElement('p');
        paragraph.className = 'm-0 mt-1 text-sm text-fg-muted';
        const time = document.createElement('time');
        if (article.published_at) {
          time.dateTime = article.published_at;
        }
        time.textContent = published;
        paragraph.append(time);
        li.append(paragraph);
      }

      fragment.append(li);
    }
    return fragment;
  }

  async function run(cursor: string | null, append: boolean): Promise<void> {
    if (loading) {
      return;
    }
    loading = true;
    submit?.setAttribute('disabled', 'true');
    setText(status, strings.loading);
    toggle(status, true);
    toggle(error, false);
    toggle(more, false);

    try {
      const result = await apiFetchWithMeta<ArticleSummary[]>('/articles', {
        query: {
          q: query,
          page_size: pageSize,
          cursor,
          sort: 'published_at:desc',
          status: 'published',
        },
      });
      const items = Array.isArray(result.data) ? result.data : [];
      const pageMeta = result.meta as unknown as PageMeta;
      nextCursor =
        typeof pageMeta.next_cursor === 'string' ? pageMeta.next_cursor : null;

      if (!append) {
        listEl.replaceChildren();
      }
      listEl.append(renderItems(items));
      if (!append) {
        const total = listEl.childElementCount;
        setText(
          meta,
          `${interpolate(strings.resultsFor, {query})} · ${interpolate(strings.resultsCount, {count: total})}`,
        );
        toggle(meta, true);
        toggle(empty, total === 0);
      }
      toggle(more, Boolean(nextCursor));
    } catch (err) {
      if (!append) {
        listEl.replaceChildren();
        toggle(meta, false);
        toggle(empty, false);
      }
      setText(error, errorText(err));
      toggle(error, true);
    } finally {
      loading = false;
      submit?.removeAttribute('disabled');
      toggle(status, false);
      setText(status, '');
    }
  }

  async function submitForm(): Promise<void> {
    query = input?.value.trim() ?? '';
    if (!query) {
      return;
    }

    // 关键词写进 URL，便于分享与刷新（不触发整页跳转）。
    const url = new URL(window.location.href);
    url.searchParams.set('q', query);
    window.history.replaceState({}, '', url);

    toggle(hint, false);
    nextCursor = null;
    await run(null, false);
  }

  form.addEventListener('submit', event => {
    event.preventDefault();
    void submitForm();
  });

  moreButton?.addEventListener('click', () => {
    if (!nextCursor) {
      return;
    }
    void run(nextCursor, true);
  });

  setText(moreButton, strings.loadMore);
  setText(hint, strings.prompt);

  const initial = query.trim();
  if (initial) {
    input.value = initial;
    query = initial;
    toggle(hint, false);
    void run(null, false);
  }
}

for (const root of document.querySelectorAll<SearchRoot>(
  '[data-search-root]',
)) {
  const strings = root.dataset.strings;
  if (!strings) {
    continue;
  }
  try {
    setupSearch(root);
  } catch (err) {
    console.warn('[search] 初始化失败', err);
  }
}
