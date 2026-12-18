import {apiFetch} from '@/lib/api/client';
import type {Article} from '@/lib/api/types';
import {readViewer} from '@/lib/api/viewer';

const link = document.querySelector<HTMLAnchorElement>('[data-article-edit]');
const articleId = link?.dataset['articleEdit'];

if (link && articleId) {
  void readViewer()
    .then(viewer =>
      viewer
        ? apiFetch<Pick<Article, 'can_edit' | 'slug'>>(
            `/articles/${encodeURIComponent(articleId)}`,
          )
        : null,
    )
    .then(article => {
      if (!article?.can_edit || !article.slug) {
        return;
      }
      link.href = `/admin/articles/edit?${new URLSearchParams({slug: article.slug})}`;
      link.hidden = false;
    })
    .catch(() => {
      // Anonymous, expired or unavailable: the edit link stays hidden.
    });
}
