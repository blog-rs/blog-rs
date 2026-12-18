/**
 * RSS 2.0。
 *
 * 设计文档 §17 Q8 的推荐：**摘要 + 链接**，而不是全文。
 * 这样既避免把全文缓存到阅读器里导致站点统计失真，也避免正文样式在阅读器里错乱。
 */
import rss from '@astrojs/rss';
import type {APIRoute} from 'astro';

import {createTranslator, localeFromPath, localePath} from '@/i18n';
import {localizedPaths} from '@/lib/pages/localized-paths';
import {loadFeedArticles} from '@/lib/pages/loaders';

export const getStaticPaths = () => localizedPaths([{params: {}}]);

export const GET: APIRoute = async ({url}) => {
  const locale = localeFromPath(url.pathname);
  const {articles, site} = await loadFeedArticles(locale);
  const {t} = createTranslator(locale);

  return rss({
    title: site.title,
    description: site.description || t('blog.rss.description'),
    site: site.baseUrl,
    customData: `<language>${locale}</language>`,
    items: articles.map(article => ({
      title: article.title,
      // pubDate 用绝对 UTC 时刻，阅读器自行按本地时区显示。
      pubDate: article.published_at
        ? new Date(article.published_at)
        : new Date(),
      description: article.summary ?? '',
      link: localePath(`/articles/${article.slug}/`, locale),
      categories: article.category ? [article.category.name] : [],
    })),
  });
};
