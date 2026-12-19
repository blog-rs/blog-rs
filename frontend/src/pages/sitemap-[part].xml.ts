import type {APIRoute, GetStaticPaths} from 'astro';

import {
  DEFAULT_LOCALE,
  LOCALES,
  alternateLinks,
  contentLocale,
  localePath,
} from '@/i18n/locales';
import {resolveSiteUrl} from '@/lib/config/build-env.mjs';
import {getContentSource} from '@/lib/content';
import {escapeHtml} from '@/lib/markdown/preview';

const NAMESPACE = 'http://www.sitemaps.org/schemas/sitemap/0.9';
// 为 XML 文件的大小上限留出空间，尤其是带有 hreflang 的条目。
const URLS_PER_FILE = 10_000;

interface Entry {
  path: string;
  alternatePath?: string;
  updatedAt?: string | null;
}

type Props = {files: string[]} | {entries: Entry[]};

export const getStaticPaths = (async () => {
  const source = await getContentSource();
  const [articles, pages, categories] = await Promise.all([
    source.listAllArticles({status: 'published'}),
    source.listPages(),
    source.listCategories(),
  ]);

  // 动态详情没有对应的静态 HTML，必须从公开数据源枚举其真实路径。
  const localizedPaths = [
    '/',
    '/articles',
    '/categories',
    '/archive',
    ...categories.map(({slug}) => `/categories/${encodeURIComponent(slug)}`),
  ];
  const entries: Entry[] = [
    ...localizedPaths.flatMap(path =>
      LOCALES.map(locale => ({
        path: localePath(path, locale),
        alternatePath: path,
      })),
    ),
    ...articles.map(article => ({
      path: localePath(
        `/articles/${encodeURIComponent(article.slug)}`,
        contentLocale(article.locale),
      ),
      updatedAt: article.updated_at,
    })),
    ...pages.map(page => ({
      path: localePath(
        `/pages/${encodeURIComponent(page.slug)}`,
        DEFAULT_LOCALE,
      ),
      updatedAt: page.updated_at,
    })),
  ];
  const uniqueEntries = [
    ...new Map(entries.map(entry => [entry.path, entry])).values(),
  ];
  const parts = [];
  for (let offset = 0; offset < uniqueEntries.length; offset += URLS_PER_FILE) {
    parts.push({
      params: {part: String(parts.length)},
      props: {entries: uniqueEntries.slice(offset, offset + URLS_PER_FILE)},
    });
  }

  return [
    {
      params: {part: 'index'},
      props: {files: parts.map(({params}) => `/sitemap-${params.part}.xml`)},
    },
    ...parts,
  ];
}) satisfies GetStaticPaths;

export const GET: APIRoute<Props> = ({props, site}) => {
  const baseUrl = new URL('/', site ?? resolveSiteUrl()).href;
  const absoluteUrl = (path: string) => escapeHtml(new URL(path, baseUrl).href);
  const body =
    'files' in props
      ? `<sitemapindex xmlns="${NAMESPACE}">${props.files
          .map(path => `<sitemap><loc>${absoluteUrl(path)}</loc></sitemap>`)
          .join('')}</sitemapindex>`
      : `<urlset xmlns="${NAMESPACE}" xmlns:xhtml="http://www.w3.org/1999/xhtml">${props.entries
          .map(({path, alternatePath, updatedAt}) => {
            const timestamp = updatedAt ? Date.parse(updatedAt) : NaN;
            const lastmod = Number.isFinite(timestamp)
              ? `<lastmod>${new Date(timestamp).toISOString()}</lastmod>`
              : '';
            const alternates = alternatePath
              ? alternateLinks(alternatePath, baseUrl)
                  .map(
                    ({hreflang, href}) =>
                      `<xhtml:link rel="alternate" hreflang="${hreflang}" href="${escapeHtml(href)}"/>`,
                  )
                  .join('')
              : '';
            return `<url><loc>${absoluteUrl(path)}</loc>${lastmod}${alternates}</url>`;
          })
          .join('')}</urlset>`;

  return new Response(`<?xml version="1.0" encoding="UTF-8"?>\n${body}\n`, {
    headers: {'Content-Type': 'application/xml; charset=utf-8'},
  });
};
