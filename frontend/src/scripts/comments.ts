import {apiFetch, apiFetchWithMeta} from '@/lib/api/client';
import {
  ApiError,
  CsrfTokenMissingError,
  SessionExpiredError,
} from '@/lib/api/errors';
import type {Comment} from '@/lib/api/types';
import {readViewer} from '@/lib/api/viewer';
import {formatTimeField} from '@/lib/datetime';
import type {Locale} from '@/i18n/locales';
import {problemSuffix} from '@/lib/problem';
import type {CodeWindowLabels} from '@/lib/markdown/code-window';
import {enhanceCodeCopy} from './code-copy';

interface Labels {
  code: CodeWindowLabels;
  count: string;
  authorAnonymized: string;
  replyTo: string;
  contentRequired: string;
  submitError: string;
  permissionRequired: string;
  emailVerificationRequired: string;
  posted: string;
  pending: string;
}

function sessionLost(err: unknown): boolean {
  return (
    err instanceof SessionExpiredError ||
    err instanceof CsrfTokenMissingError ||
    (err instanceof ApiError && err.status === 401)
  );
}

function commentFields(form: HTMLFormElement | null) {
  const input = form?.querySelector<HTMLTextAreaElement>(
    '[data-comment-input]',
  );
  const submit = form?.querySelector<HTMLButtonElement>('button[type=submit]');
  const error = form?.querySelector<HTMLElement>('[data-comment-error]');
  const replyContext = form?.querySelector<HTMLElement>(
    '[data-comment-reply-context]',
  );
  const replyLabel = form?.querySelector<HTMLElement>(
    '[data-comment-reply-label]',
  );

  return {input, submit, error, replyContext, replyLabel};
}

export function mountComments(root: HTMLElement): void {
  const articleId = root.dataset['articleId'];
  const rawLabels = root.dataset['labels'];
  if (!articleId || !rawLabels) {
    return;
  }
  const path = `/articles/${encodeURIComponent(articleId)}/comments`;
  const labels = JSON.parse(rawLabels) as Labels;
  const locale = root.dataset['locale'] as Locale;
  const list = root.querySelector<HTMLUListElement>('[data-comments-list]')!;
  const empty = root.querySelector<HTMLElement>('[data-comments-empty]')!;
  const count = root.querySelector<HTMLElement>('[data-comments-count]')!;
  const template = root.querySelector<HTMLTemplateElement>(
    '[data-comment-item]',
  )!;
  const loadError = root.querySelector<HTMLElement>(
    '[data-comments-load-error]',
  )!;
  const more = root.querySelector<HTMLButtonElement>('[data-comments-more]')!;
  const login = root.querySelector<HTMLElement>('[data-comments-login]');
  const form = root.querySelector<HTMLFormElement>('[data-comment-form]');
  const {input, submit, error, replyContext, replyLabel} = commentFields(form);
  const result = root.querySelector<HTMLElement>('[data-comment-result]');

  const comments = new Map<string, Comment>();
  let viewer: Awaited<ReturnType<typeof readViewer>> = null;
  let cursor: string | null = null;
  let loading = false;
  let replyingTo: string | null = null;
  let renderVersion = 0;

  function showSession(): void {
    if (form) {
      form.hidden = viewer === null;
    }
    if (login) {
      login.hidden = viewer !== null;
    }
  }

  function selectParent(parent: Comment | null, name = ''): void {
    replyingTo = parent?.id ?? null;
    if (replyContext) {
      replyContext.hidden = !parent;
    }
    if (replyLabel) {
      replyLabel.textContent = parent
        ? labels.replyTo.replace('{name}', () => name)
        : '';
    }
    if (parent) {
      input?.focus();
    }
  }

  function commentItem(
    comment: Comment,
    html: string | undefined,
  ): HTMLLIElement {
    const li = template.content.firstElementChild!.cloneNode(
      true,
    ) as HTMLLIElement;
    const name =
      comment.author?.display_name ??
      comment.author?.username ??
      labels.authorAnonymized;
    li.querySelector<HTMLElement>('[data-comment-author]')!.textContent = name;
    const body = li.querySelector<HTMLElement>('[data-comment-body]')!;

    if (html !== undefined) {
      body.innerHTML = html;
    } else {
      const paragraph = document.createElement('p');
      paragraph.className = 'whitespace-pre-wrap';
      paragraph.textContent = comment.content_md;
      body.replaceChildren(paragraph);
    }
    li.querySelector<HTMLElement>('[data-comment-pending]')!.hidden =
      comment.status !== 'pending';

    const time = li.querySelector<HTMLTimeElement>('[data-comment-time]')!;
    const date = formatTimeField(comment, 'created_at', locale);
    time.hidden = !date;
    time.textContent = date;
    if (comment.created_at) {
      time.dateTime = comment.created_at;
    }

    if (!comment.parent_id) {
      li.className = 'card p-4';
    }
    const reply = li.querySelector<HTMLButtonElement>('[data-comment-reply]')!;
    if (canReply(comment)) {
      reply.hidden = false;
      reply.setAttribute(
        'aria-label',
        labels.replyTo.replace('{name}', () => name),
      );
      reply.addEventListener('click', () => selectParent(comment, name));
    }
    return li;
  }

  function canReply(comment: Comment): boolean {
    return Boolean(
      viewer && form && !comment.parent_id && comment.status === 'visible',
    );
  }

  async function render(): Promise<void> {
    const version = ++renderVersion;
    const visible = [...comments.values()].filter(
      comment =>
        comment.status === 'visible' ||
        (viewer !== null &&
          comment.status === 'pending' &&
          comment.author?.id === viewer.id),
    );
    visible.sort((left, right) =>
      (left.created_at ?? '').localeCompare(right.created_at ?? ''),
    );
    // Only possible code syntax needs the code-only parser and its optional language imports.
    const needsCode = visible.map(({content_md}) =>
      /`|(?:^|\n)(?: {0,3}~{3}|[\t ]{4}|\t)/.test(content_md),
    );
    const renderer = needsCode.some(Boolean)
      ? await import('@/lib/markdown/comments').catch(() => null)
      : null;
    const rendered = await Promise.all(
      visible.map((comment, index) =>
        needsCode[index]
          ? renderer?.renderCommentMarkdown(comment.content_md, labels.code)
          : undefined,
      ),
    );
    if (version !== renderVersion) {
      return;
    }
    const nodes = new Map<string, HTMLLIElement>();

    for (const [index, comment] of visible.entries()) {
      nodes.set(comment.id, commentItem(comment, rendered[index]));
    }

    showThreads(visible, nodes);
  }

  function showThreads(
    visible: Comment[],
    nodes: Map<string, HTMLLIElement>,
  ): void {
    const fragment = document.createDocumentFragment();
    let total = 0;
    for (const comment of visible) {
      const li = nodes.get(comment.id)!;
      if (!comment.parent_id) {
        fragment.append(li);
        total += 1;
      } else {
        const thread = nodes
          .get(comment.parent_id)
          ?.querySelector<HTMLUListElement>('[data-comment-children]');
        if (thread) {
          thread.hidden = false;
          thread.append(li);
          total += 1;
        }
      }
    }
    empty.hidden = total > 0;
    count.hidden = cursor !== null;
    count.textContent = labels.count.replace('{count}', String(total));
    list.replaceChildren(fragment);
    enhanceCodeCopy(list);
  }

  async function loadComments(): Promise<void> {
    if (loading) {
      return;
    }
    loading = true;
    more.disabled = true;
    try {
      const {data, meta} = await apiFetchWithMeta<Comment[]>(path, {
        query: {page_size: 100, cursor},
      });
      for (const comment of data) {
        comments.set(comment.id, comment);
      }
      cursor =
        typeof meta['next_cursor'] === 'string' ? meta['next_cursor'] : null;
      loadError.hidden = true;
      more.hidden = !cursor;
      await render();
    } catch {
      loadError.hidden = false;
    } finally {
      loading = false;
      more.disabled = false;
    }
  }

  more.addEventListener('click', () => {
    void loadComments();
  });
  form
    ?.querySelector('[data-comment-cancel]')
    ?.addEventListener('click', () => {
      selectParent(null);
      input?.focus();
    });

  function submitError(err: unknown): string {
    if (!(err instanceof ApiError)) {
      return labels.submitError;
    }
    // A denied create and a missing article can both return 404.
    if (err.status === 404 && viewer?.canCreateComment === false) {
      return labels.permissionRequired;
    }
    if (err.status !== 403) {
      return labels.submitError;
    }
    return problemSuffix(err.type) === 'email-verification-required'
      ? labels.emailVerificationRequired
      : labels.permissionRequired;
  }

  if (form && input && submit && error && result) {
    form.addEventListener('submit', async event => {
      event.preventDefault();
      if (submit.disabled) {
        return;
      }
      const content = input.value.trim();
      error.hidden = true;
      result.textContent = '';
      if (content.length === 0 || [...content].length > 10_000) {
        error.textContent = labels.contentRequired;
        error.hidden = false;
        input.focus();
        return;
      }

      submit.disabled = true;
      input.readOnly = true;
      try {
        const comment = await apiFetch<Comment>(path, {
          method: 'POST',
          body: {content_md: content, parent_id: replyingTo},
        });
        comments.set(comment.id, comment);
        input.value = '';
        selectParent(null);
        result.textContent =
          comment.status === 'pending' ? labels.pending : labels.posted;
        await render();
      } catch (err) {
        if (sessionLost(err)) {
          viewer = null;
          showSession();
          await render();
        } else {
          error.textContent = submitError(err);
          error.hidden = false;
        }
      } finally {
        submit.disabled = false;
        input.readOnly = false;
      }
    });
  }

  void readViewer().then(current => {
    viewer = current;
    showSession();
    return loadComments();
  });
}
