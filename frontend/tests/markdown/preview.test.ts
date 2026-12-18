/**
 * 编辑器预览渲染器的安全回归测试。
 *
 * 这个渲染器是设计文档 §10.3 允许的「客户端渲染」例外，
 * 因此必须证明它**只能输出我们自己拼的标签**，不可信输入无法变成可执行 HTML。
 */
import {describe, expect, it} from 'vitest';

import {escapeHtml, renderPreviewMarkdown} from '@/lib/markdown/preview';

describe('后台预览渲染器', () => {
  it('转义所有 HTML 元字符', () => {
    expect(escapeHtml('<script>alert(1)</script>')).toBe(
      '&lt;script&gt;alert(1)&lt;/script&gt;',
    );
  });

  it('原始 HTML 不会变成元素（只会显示为文本）', () => {
    const html = renderPreviewMarkdown(
      '<script>alert(1)</script>\n\n<img src=x onerror=alert(1)>',
    );
    expect(html).not.toContain('<script');
    expect(html).not.toContain('<img');
    expect(html).toContain('&lt;script&gt;');
    expect(html).toContain('&lt;img');
  });

  it('javascript: 与 data: 链接被降级为纯文本', () => {
    const html = renderPreviewMarkdown(
      '[点我](javascript:alert(1)) 与 [图](data:text/html,x)',
    );
    expect(html).not.toContain('javascript:');
    expect(html).not.toContain('data:text/html');
    expect(html).toContain('点我');
  });

  it('https 外链带上 noopener/noreferrer/nofollow 与 target', () => {
    const html = renderPreviewMarkdown('[文档](https://example.com/a)');
    expect(html).toContain('href="https://example.com/a"');
    expect(html).toContain('target="_blank"');
    expect(html).toContain('noopener');
    expect(html).toContain('nofollow');
  });

  it('站内相对链接不加 target', () => {
    const html = renderPreviewMarkdown('[站内](/articles/x)');
    expect(html).toContain('href="/articles/x"');
    expect(html).not.toContain('target="_blank"');
  });

  it('构造出预期的结构（标题/列表/代码块/引用）', () => {
    const html = renderPreviewMarkdown(
      [
        '# 标题',
        '',
        '- 一',
        '- 二',
        '',
        '> 引用',
        '',
        '```js',
        'const a = 1;',
        '```',
      ].join('\n'),
    );
    expect(html).toContain('<h1>标题</h1>');
    expect(html).toContain('<ul>');
    expect(html).toContain('<li>一</li>');
    expect(html).toContain('<blockquote>');
    expect(html).toContain('<pre><code>');
    expect(html).toContain('const a = 1;');
  });

  it('代码块里的星号不会被当成强调', () => {
    const html = renderPreviewMarkdown('```\n**not bold**\n```');
    expect(html).not.toContain('<strong>');
  });

  it('属性注入尝试被转义阻断', () => {
    const html = renderPreviewMarkdown(
      '[x](https://e.com/"onmouseover="alert(1))',
    );
    expect(html).not.toContain('onmouseover="alert');
  });
});
