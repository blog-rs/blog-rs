import {toHtml} from 'hast-util-to-html';
import {fromMarkdown} from 'mdast-util-from-markdown';

import {
  type CodeWindowLabels,
  DEFAULT_CODE_LABELS,
  codeWindowFor,
} from './code-window';
import {escapeHtml} from './preview';

interface InlineNode {
  type: string;
  value?: string;
}

function renderInline(nodes: InlineNode[]): string {
  return nodes
    .map(child => {
      switch (child.type) {
        case 'text':
          return escapeHtml(child.value ?? '');
        case 'inlineCode':
          return `<code>${escapeHtml(child.value ?? '')}</code>`;
        case 'break':
          return '<br />';
        default:
          return '';
      }
    })
    .join('');
}

const disabled = [
  'attention',
  'autolink',
  'blockQuote',
  'definition',
  'hardBreakEscape',
  'headingAtx',
  'htmlFlow',
  'htmlText',
  'labelEnd',
  'labelStartImage',
  'labelStartLink',
  'list',
  'setextUnderline',
  'thematicBreak',
];

async function highlightBlock(value: string, lang?: string | null) {
  if (!lang) {
    return null;
  }
  const highlighter = await import('./comment-highlight').catch(() => null);
  return highlighter?.highlightCommentCode(value, lang);
}

/** Parse code as CommonMark; everything else is escaped and displayed as text. */
export async function renderCommentMarkdown(
  content: string,
  labels: CodeWindowLabels = DEFAULT_CODE_LABELS,
): Promise<string> {
  const tree = fromMarkdown(content, {
    extensions: [{disable: {null: disabled}}],
  });
  const blocks = await Promise.all(
    tree.children.map(async node => {
      if (node.type === 'code') {
        const value = node.value ? `${node.value}\n` : '';
        const highlighted = await highlightBlock(value, node.lang);
        const window = codeWindowFor(
          {
            type: 'element',
            tagName: 'pre',
            children: [
              {
                type: 'element',
                tagName: 'code',
                properties: node.lang
                  ? {className: [`language-${node.lang}`]}
                  : {},
                children: highlighted ?? [{type: 'text', value}],
              },
            ],
          },
          labels,
        );
        return toHtml(window as Parameters<typeof toHtml>[0]);
      }
      if (node.type === 'paragraph') {
        return `<p class="whitespace-pre-wrap">${renderInline(node.children as unknown as InlineNode[])}</p>`;
      }
      return escapeHtml(
        content.slice(node.position?.start.offset, node.position?.end.offset),
      );
    }),
  );
  return blocks.join('\n');
}
