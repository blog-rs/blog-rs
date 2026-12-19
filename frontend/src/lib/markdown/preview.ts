/**
 * 后台编辑器里的 Markdown **预览**渲染（安全子集）。
 *
 * 为什么需要一个客户端渲染器：
 * 编辑器要「源码 + 预览」（设计文档 §4.2），而预览必须在输入时即时更新。
 * 设计文档 §10.3 默认禁止客户端 Markdown 渲染（因为它会带来运行时 XSS 面），
 * 若确实需要，必须做白名单清洗并**在代码里注释说明清洗来源** —— 本文件就是那个来源。
 *
 * 安全策略（顺序不可颠倒）：
 * 1. **先对整个输入做 HTML 转义**，因此 `<script>`、`onerror=` 之类永远只是文本；
 * 2. 再只把极少数 Markdown 结构替换成我们自己生成的固定标签；
 * 3. 链接只允许 http / https / mailto，其他协议（javascript:、data:）一律降级为纯文本；
 * 4. 不使用任何第三方解析器，也不依赖 DOMPurify（因为没有“先渲染再清洗”这一步）。
 *
 * 因此这个渲染器**只会输出我们自己拼出来的标签与属性**，
 * 不存在“把不可信 HTML 插进 DOM”的路径。
 */

const ESCAPE_MAP: Record<string, string> = {
  '&': '&amp;',
  '<': '&lt;',
  '>': '&gt;',
  '"': '&quot;',
  "'": '&#39;',
};

/** 第 1 步：转义。 */
export function escapeHtml(input: string): string {
  return input.replace(/[&<>"']/g, char => ESCAPE_MAP[char] ?? char);
}

const SAFE_PROTOCOL = /^(https?:|mailto:|\/|#)/i;

/** 行内规则：`code`、**bold**、*italic*、[text](url)。输入必须已经转义。 */
function renderInline(escaped: string): string {
  let out = escaped;

  // 行内代码优先（避免代码里的星号被当成强调）
  out = out.replace(
    /`([^`]+)`/g,
    (_match, code: string) => `<code>${code}</code>`,
  );
  out = out.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
  out = out.replace(/(^|[^*])\*([^*\n]+)\*/g, '$1<em>$2</em>');
  out = out.replace(/~~([^~]+)~~/g, '<del>$1</del>');

  // 链接：协议不在白名单时保留纯文本（不生成 <a>）
  out = out.replace(
    /\[([^\]]+)\]\(([^)\s]+)\)/g,
    (_match, text: string, href: string) => {
      // 注意：href 也已被转义，&amp; 之类的实体不影响协议判定。
      if (!SAFE_PROTOCOL.test(href)) {
        return text;
      }
      const external = /^https?:/i.test(href);
      const rel = external
        ? ' rel="noopener noreferrer nofollow" target="_blank"'
        : '';
      return `<a href="${href}"${rel}>${text}</a>`;
    },
  );

  return out;
}

function standaloneBlock(line: string): string | null {
  if (line.trim() === '') {
    return '';
  }
  const heading = /^(#{1,4})\s+(.*)$/.exec(line);
  if (heading) {
    const level = heading[1]?.length ?? 1;
    return `<h${level}>${renderInline(heading[2] ?? '')}</h${level}>`;
  }
  if (/^(---+|\*\*\*+)$/.test(line.trim())) {
    return '<hr />';
  }
  const quote = /^&gt;\s?(.*)$/.exec(line);
  if (quote) {
    return `<blockquote><p>${renderInline(quote[1] ?? '')}</p></blockquote>`;
  }
  return null;
}

/**
 * 把 Markdown 子集渲染成安全 HTML。
 *
 * 支持：标题、段落、无序/有序列表、引用、围栏代码块、分隔线、行内样式与链接。
 * 不支持（会退化成纯文本）：原始 HTML、表格、脚注、图片。
 * 预览只需要“看起来对”，真正的渲染由构建期的 remark/rehype 管线负责。
 */
export function renderPreviewMarkdown(markdown: string): string {
  const lines = markdown.replace(/\r\n/g, '\n').split('\n');
  const html: string[] = [];

  let inCode = false;
  let inList: 'ul' | 'ol' | null = null;
  let paragraph: string[] = [];

  const flushParagraph = (): void => {
    if (paragraph.length === 0) {
      return;
    }
    html.push(`<p>${renderInline(paragraph.join(' '))}</p>`);
    paragraph = [];
  };

  const closeList = (): void => {
    if (inList) {
      html.push(`</${inList}>`);
      inList = null;
    }
  };

  function appendItem(match: RegExpExecArray): void {
    flushParagraph();
    const tag = /\d/.test(match[1] ?? '') ? 'ol' : 'ul';
    if (inList !== tag) {
      closeList();
      html.push(`<${tag}>`);
      inList = tag;
    }
    html.push(`<li>${renderInline(match[2] ?? '')}</li>`);
  }

  for (const rawLine of lines) {
    const escapedLine = escapeHtml(rawLine);

    // 围栏代码块
    if (escapedLine.trimStart().startsWith('```')) {
      flushParagraph();
      closeList();
      html.push(inCode ? '</code></pre>' : '<pre><code>');
      inCode = !inCode;
      continue;
    }
    if (inCode) {
      html.push(`${escapedLine}\n`);
      continue;
    }

    const block = standaloneBlock(escapedLine);
    if (block !== null) {
      flushParagraph();
      closeList();
      if (block) {
        html.push(block);
      }
      continue;
    }

    const item = /^\s*([-*+]|\d+[.)])\s+(.*)$/.exec(escapedLine);
    if (item) {
      appendItem(item);
      continue;
    }

    closeList();
    paragraph.push(escapedLine);
  }

  flushParagraph();
  if (inCode) {
    html.push('</code></pre>');
  }
  closeList();

  return html.join('\n');
}
