import {describe, expect, it} from 'vitest';

import {createMarkdownRenderer} from '@/lib/markdown';

async function render(markdown: string) {
  const renderer = createMarkdownRenderer({
    siteUrl: 'https://blog.example.com',
  });
  return renderer.render(markdown);
}

describe('Markdown 扩展', () => {
  it('reserves h1 for the page title and keeps existing Markdown anchors', async () => {
    const {html, headings} = await render(
      '# Intro\n\n## Details\n\n[Back](#user-content-intro)',
    );
    expect(html).not.toContain('<h1');
    expect(html).toContain('<h2 id="user-content-intro"');
    expect(html).toContain('<h3 id="user-content-details"');
    expect(html).toContain('href="#user-content-intro"');
    expect(headings).toEqual([
      {depth: 2, id: 'user-content-intro', text: 'Intro'},
      {depth: 3, id: 'user-content-details', text: 'Details'},
    ]);
  });

  it('渲染 GFM 表格、删除线和任务列表', async () => {
    const {html} = await render(
      [
        '| 能力 | 状态 |',
        '| --- | --- |',
        '| 表格 | 有 |',
        '',
        '- [x] 已完成',
        '',
        '~~旧说法~~',
      ].join('\n'),
    );
    expect(html).toContain('<table>');
    expect(html).toContain('<td>表格</td>');
    expect(html).toContain('type="checkbox"');
    expect(html).toContain('checked');
    expect(html).toContain('<del>旧说法</del>');
  });

  it('把行内和行间公式渲染成 MathML，且没有内联样式', async () => {
    const {html} = await render(
      '质能 $E = mc^2$。\n\n$$\n\\int_0^1 x\\,dx = \\frac{1}{2}\n$$\n',
    );
    expect(html).toContain('<math');
    expect(html).toContain('display="block"');
    expect(html).not.toContain('style=');
    expect(html).not.toContain('<script');
  });

  it('拒绝把脚本藏进公式', async () => {
    const {html} = await render('$<script>alert(1)</script>$\n');
    expect(html).not.toContain('<script');
    expect(html).toContain('&lt;script&gt;');
  });

  it('用 class 高亮代码，不写 style 属性', async () => {
    const {html} = await render(
      '```rust\nfn main() {\n    let x = 1;\n}\n```\n',
    );
    expect(html).toContain('class="code-window"');
    expect(html).toContain('language-rust');
    expect(html).toMatch(/class="tok-[0-9a-f]+"/);
    expect(html).toContain('fn');
    expect(html).not.toContain('style=');
  });

  it('保留同一个代码区的所有高亮，折叠控件位于代码区之后', async () => {
    const code = Array.from(
      {length: 8},
      (_, i) => `let line${i + 1} = 1;`,
    ).join('\n');
    const {html} = await render(`\`\`\`js\n${code}\n\`\`\``);
    expect(html.match(/<pre\b/g)).toHaveLength(1);
    const [first, rest] = html.split('<span class="code-window__extra">');
    expect(rest).toMatch(/<\/code><\/pre><details/);
    expect(first).toContain('line7');
    expect(first).toContain('data-code-line="7"');
    expect(rest).toContain('data-code-line="8"');
    expect(first).not.toContain('line8');
    expect(first).toContain('tok-');
    expect(rest).toContain('line8');
    expect(rest).toContain('tok-');
  });

  it('把 Mermaid 画成 SVG，并去掉脚本和内联样式', async () => {
    const {html} = await render(
      '```mermaid\nflowchart LR\n  A[Markdown] --> B[HTML]\n```\n',
    );
    expect(html).toContain('<svg');
    expect(html).toContain('Markdown');
    expect(html).toContain('markdown-diagram__dark');
    expect(html).not.toContain('<script');
    expect(html).not.toMatch(/[\s]style="/);
    expect(html).not.toContain('javascript:');
  });
});
