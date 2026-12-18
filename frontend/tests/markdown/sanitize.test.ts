/**
 * Markdown 白名单清洗的回归测试。
 *
 * 这些用例直接使用 fixtures 里那篇带恶意载荷的文章内容，
 * 断言「不可信 Markdown → 安全 HTML」这条链路真的生效，
 * 而不是只靠 review（设计文档 §10.3）。
 */
import {describe, expect, it} from 'vitest';

import {createMarkdownRenderer} from '@/lib/markdown';

const SAFE_MARKDOWN = [
  '# 标题一',
  '',
  '正文段落，包含 **加粗** 与 `行内代码`。',
  '',
  '## 二级标题',
  '',
  '- 列表项一',
  '- 列表项二',
  '',
  '| 列 | 值 |',
  '| --- | --- |',
  '| a | b |',
  '',
  '```js',
  'const answer = 42;',
  '```',
  '',
  '[站内链接](/articles/hello)',
  '',
  '[站外链接](https://example.com/doc)',
  '',
  '[危险链接](javascript:alert(1))',
  '',
  '![图片](/media/cover.png)',
  '',
  '<details><summary>可折叠的安全标签</summary>内容</details>',
  '',
  '<script>alert("xss-script-tag")</script>',
  '',
  '<img src=x onerror="alert(\'xss-onerror\')">',
  '',
  '<iframe src="https://evil.example.com"></iframe>',
  '',
  '<a href="javascript:alert(\'xss-inline-js\')">内联危险链接</a>',
  '',
].join('\n');

async function render(markdown: string) {
  const renderer = createMarkdownRenderer({
    siteUrl: 'https://blog.example.com',
  });
  return renderer.render(markdown);
}

describe('Markdown 渲染与清洗', () => {
  it('丢弃 script / iframe，且不保留其子内容', async () => {
    const {html} = await render(SAFE_MARKDOWN);
    expect(html).not.toContain('<script');
    expect(html).not.toContain('xss-script-tag');
    expect(html).not.toContain('<iframe');
    expect(html).not.toContain('evil.example.com');
  });

  it('剥离事件处理属性', async () => {
    const {html} = await render(SAFE_MARKDOWN);
    expect(html).not.toContain('onerror');
    expect(html).not.toContain('xss-onerror');
  });

  it('拒绝 javascript: 协议的链接（内联 HTML 与 Markdown 两种来源都拒绝）', async () => {
    const {html} = await render(SAFE_MARKDOWN);
    expect(html).not.toContain('javascript:');
    expect(html).not.toContain('xss-inline-js');
  });

  it('保留白名单内的结构与 GFM 能力', async () => {
    const {html} = await render(SAFE_MARKDOWN);
    expect(html).toContain('<table>');
    expect(html).toContain('<pre>');
    expect(html).toContain('<strong>加粗</strong>');
    // 白名单允许 details/summary：说明是「清洗」而不是「一律丢弃原始 HTML」。
    expect(html).toContain('<details>');
    expect(html).toContain('<summary>');
  });

  it('收集标题用于目录，并带上锚点 id', async () => {
    const {html, headings} = await render(SAFE_MARKDOWN);
    expect(headings.map(heading => heading.text)).toEqual([
      '标题一',
      '二级标题',
    ]);
    expect(headings[0]?.id).toBeTruthy();
    expect(html).toContain(`id="${headings[0]?.id}"`);
  });

  it('站内和白名单链接直达，其余站外链接先确认', async () => {
    const {html} = await render(SAFE_MARKDOWN);
    expect(html).toContain('href="/out?url=https%3A%2F%2Fexample.com%2Fdoc"');
    expect(html).toContain('href="/articles/hello"');
    const renderer = createMarkdownRenderer({
      siteUrl: 'https://blog.example.com',
      trustedLinkHosts: 'example.com',
    });
    const trusted = await renderer.render(SAFE_MARKDOWN);
    const link =
      /<a[^>]*href="https:\/\/example\.com\/doc"[^>]*>/.exec(
        trusted.html,
      )?.[0] ?? '';
    expect(link).toContain('target="_blank"');
    expect(link).toContain('noopener');
  });

  it('图片默认懒加载', async () => {
    const {html} = await render(SAFE_MARKDOWN);
    expect(html).toContain('loading="lazy"');
  });

  it('围栏代码块包成窗口，并带上语言名与默认隐藏的复制按钮', async () => {
    const {html} = await render(
      '```bash\n#!/bin/bash\n\necho "Hello World!"\n```\n',
    );
    expect(html).toContain('class="code-window"');
    expect(html).toContain('code-window__dot--close');
    expect(html).toContain('>bash<');
    expect(html).toContain('data-code-copy="true"');
    expect(html).toContain('hidden');
    expect(html).toContain('#!/bin/bash');
    expect(html).not.toContain('<script');
  });

  it('行内代码不会被包进窗口', async () => {
    const {html} = await render('只有 `行内` 代码。');
    expect(html).not.toContain('code-window');
    expect(html).toContain('<code>行内</code>');
  });
});
