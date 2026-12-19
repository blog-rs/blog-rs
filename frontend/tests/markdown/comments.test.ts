import {describe, expect, it} from 'vitest';
import {renderCommentMarkdown} from '@/lib/markdown/comments';

describe('comment Markdown', () => {
  it('keeps formatting and links as text, and renders only code', async () => {
    const html = await renderCommentMarkdown(
      [
        '# title',
        '**bold** [link](https://example.com) and `x < y`.',
        '',
        '```js',
        'const n = 1;',
        '```',
        '',
        '<span data-nav-icon="font-awesome">text</span>',
      ].join('\n'),
    );
    expect(html).toContain('# title');
    expect(html).toContain('**bold** [link](https://example.com)');
    expect(html).toContain('<code>x &lt; y</code>');
    expect(html).toContain('class="code-window"');
    expect(html).toContain('JavaScript');
    expect(html).not.toMatch(/<(?:h1|strong|a|span data-nav-icon)\b/);
  });

  it('highlights a declared Rust block with theme classes and numbers lines', async () => {
    const html = await renderCommentMarkdown(
      '~~~rust\nlet answer = 42;\n\nfn main() {}\n~~~',
    );
    expect(html).toMatch(
      /class="comment-token-light-[a-f0-9]+ comment-token-dark-[a-f0-9]+ comment-syntax-token"/,
    );
    expect(html.match(/data-code-line="[1-3]"/g)).toEqual([
      'data-code-line="1"',
      'data-code-line="2"',
      'data-code-line="3"',
    ]);
    expect(html).not.toContain('style=');
  });

  it('keeps all eight lines in one code area before the disclosure', async () => {
    const lines = Array.from({length: 8}, (_, i) => `line ${i + 1}`);
    const long = await renderCommentMarkdown(
      ['```', ...lines, '```'].join('\n'),
    );
    expect(long.match(/<pre\b/g)).toHaveLength(1);
    expect(long).toMatch(
      /data-code-line="7">line 7<\/span>\n<span class="code-window__extra"><span[^>]*data-code-line="8">line 8<\/span>\n<\/span><\/code><\/pre><details[^>]*><summary/,
    );
    expect(
      await renderCommentMarkdown(
        ['```', ...lines.slice(0, 7), '```'].join('\n'),
      ),
    ).not.toContain('<details');
  });
});
