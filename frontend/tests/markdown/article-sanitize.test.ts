/**
 * 上线渲染器（`renderArticleMarkdown`）的清洗回归测试。
 *
 * 为什么单列一个文件：`sanitize.test.ts` 测的是构建期旧管线
 * （`@/lib/markdown` 的 `createMarkdownRenderer`），浏览器端公共站实际走的是
 * `@/lib/markdown/article`。这条链路没有 DOMPurify，安全完全依赖
 * 「先转义、再拼白名单标签」，所以必须有自己的恶意载荷回归。
 */
import {describe, expect, it} from 'vitest';

import {renderArticleMarkdown} from '@/lib/markdown/article';

const ATTACK_MARKDOWN = [
  '# 标题一',
  '',
  '正文段落，包含 **加粗**、`行内代码` 与 [站内链接](/articles/hello)。',
  '',
  '[危险链接](javascript:alert(1))',
  '',
  '![站内图片](/media/cover.png)',
  '',
  '![外链图片](https://cdn.example.com/pic.png)',
  '',
  '![危险图片](javascript:alert(2))',
  '',
  '![伪协议图片](data:image/svg+xml;base64,PHN2Zz4=)',
  '',
  '![协议相对图片](//evil.example.com/track.png)',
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

const html = async () => (await renderArticleMarkdown(ATTACK_MARKDOWN)).html;

describe('文章正文渲染器（浏览器端）', () => {
  it('不产出可执行的 script / iframe / 事件处理属性', async () => {
    const output = await html();
    expect(output).not.toContain('<script');
    expect(output).not.toContain('<iframe');
    expect(output).not.toContain('src="https://evil.example.com"');
    expect(output).not.toMatch(/<img[^>]*\son(?:error|load|click)=/i);
    // 原始 HTML 只会以转义文本出现，不会变成标签。
    expect(output).toContain('&lt;script&gt;');
  });

  it('拒绝 javascript: 链接与危险图片协议', async () => {
    const output = await html();
    expect(output).not.toMatch(/(?:href|src)="javascript:/i);
    expect(output).not.toContain('src="data:');
  });

  it('站内图片渲染为懒加载的 article-img', async () => {
    const output = await html();
    const match = /<img[^>]*\/media\/cover\.png[^>]*>/.exec(output)?.[0] ?? '';
    expect(match).toContain('class="article-img"');
    expect(match).toContain('loading="lazy"');
    expect(match).toContain('decoding="async"');
    expect(match).toContain('alt="站内图片"');
    expect(match).not.toContain('referrerpolicy');
  });

  it('外链图片加 no-referrer，且协议相对地址被拒绝', async () => {
    const output = await html();
    const match =
      /<img[^>]*cdn\.example\.com\/pic\.png[^>]*>/.exec(output)?.[0] ?? '';
    expect(match).toContain('referrerpolicy="no-referrer"');
    expect(output).not.toContain('<img src="//');
  });

  it('被拒绝的图片降级为 alt 文本，而不是静默消失', async () => {
    const output = await html();
    expect(output).toContain('危险图片');
    expect(output).toContain('伪协议图片');
    expect(output).toContain('协议相对图片');
  });

  it('保留白名单结构并收集标题', async () => {
    const {html: output, headings} =
      await renderArticleMarkdown(ATTACK_MARKDOWN);
    expect(output).toContain('<strong>加粗</strong>');
    expect(output).toContain('<code>行内代码</code>');
    expect(output).toContain('href="/articles/hello"');
    expect(headings.map(heading => heading.text)).toEqual(['标题一']);
  });
});

it.each([
  '/media/../api/v1/auth/2fa/totp',
  '/media/%2e%2e/api/v1/settings',
  '/media/..%2fapi/v1/settings',
  '/media/..\\api/v1/settings',
  'https://blog.test/media/../api/v1/settings',
])('拒绝可能指向 API 的图片 %s', async src => {
  const {html} = await renderArticleMarkdown(`![blocked](${src})`);
  expect(html).not.toContain('<img');
  expect(html).toContain('blocked');
});

it('代码围栏格式错误时按普通文本转义并继续处理下一行', async () => {
  const {html, headings} = await renderArticleMarkdown('~~~bad <tag>\n# Next');
  expect(html).toContain('<p>~~~bad &lt;tag&gt;</p>');
  expect(headings.map(heading => heading.text)).toEqual(['Next']);
});
