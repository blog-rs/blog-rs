import {apiFetch} from '@/lib/api/client';

const counter = document.querySelector<HTMLElement>('[data-article-views]');
const id = counter?.dataset['articleViews'];
const label = counter?.dataset['viewLabel'];

if (counter && id && label) {
  void apiFetch<{view_count: number}>(
    `/articles/${encodeURIComponent(id)}/views`,
    {
      method: 'POST',
      csrf: 'skip',
    },
  )
    .then(({view_count}) => {
      if (Number.isSafeInteger(view_count) && view_count >= 0) {
        counter.textContent = label.replace('{count}', String(view_count));
      }
    })
    .catch(() => {
      // The static snapshot remains readable if the counter is unavailable.
    });
}
