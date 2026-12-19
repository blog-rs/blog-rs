/**
 * 文章正文的**浏览器端** Markdown 渲染。
 *
 * 为什么需要它：公共站点已改为运行时从后端读取内容，正文不再在构建期由
 * remark/rehype 预渲染，因此必须在浏览器里完成渲染。
 *
 * 安全策略（顺序不可颠倒，与 `preview.ts` 一致）：
 * 1. **先对每一行做 HTML 转义**，所以 `<script>`、`onerror=` 永远只是文本；
 * 2. 再只把受支持的 Markdown 结构替换成我们自己拼出来的固定标签；
 * 3. 链接协议白名单（http/https/mailto/相对路径/#），其它降级为纯文本；
 * 4. 代码高亮复用已存在的 Shiki 惰性分包，输出的是 hast → HTML，本身已转义。
 *
 * 因此本模块不存在「把不可信 HTML 插进 DOM」的路径，也不需要 DOMPurify 或 jsdom。
 *
 * 当前支持：标题（带锚点 id）、段落、有序/无序列表、引用、围栏代码块（含高亮）、
 * 分隔线、GFM 表格、行内代码/加粗/斜体/删除线/链接、图片。
 * 未支持（会退化成纯文本）：原始 HTML、脚注、公式块以外的扩展、Mermaid 以外的图表。
 */

import {toHtml} from 'hast-util-to-html';

import {createTranslator} from '@/i18n';
import type {Locale} from '@/i18n/locales';

import {highlightCommentCode} from './comment-highlight';
import {
  type CodeWindowLabels,
  type HastNode,
  codeWindowFor,
} from './code-window';
import {codeWindowLabels} from './code-window-labels';
import {escapeHtml} from './preview';

/** 目录条目。 */
export interface Heading {
  depth: number;
  id: string;
  text: string;
}

const SAFE_PROTOCOL = /^(https?:|mailto:|\/|#)/i;

function safeMediaPath(path: string): boolean {
  return path.startsWith('/media/') && !/%(?:2f|5c|25)/i.test(path);
}

/**
 * 图片源白名单：外链只允许 http(s)，站内只允许 `/media/**`（媒体库）。
 * `data:`、`javascript:`、协议相对的 `//host` 一律拒绝，降级为 alt 文本。
 */
function safeImageSource(src: string): boolean {
  if (!/^(https?:\/\/|\/media\/)/i.test(src) || src.includes('\\')) {
    return false;
  }
  const origin = globalThis.location?.origin ?? 'https://blog.invalid';
  try {
    const url = new URL(src, origin);
    if (url.username || url.password || /^\/api(?:\/|$)/i.test(url.pathname)) {
      return false;
    }
    return url.origin !== origin || safeMediaPath(url.pathname);
  } catch {
    return false;
  }
}

/** 行内公式的占位符（U+0000 哨兵，不会出现在正常 Markdown 文本里）。 */
const MATH_SENTINEL = '\u0000';

/**
 * 行内规则。
 *
 * 顺序很重要：**先从原文里摘出行内公式并换成占位符**，再整体转义、加行内标签，
 * 最后把占位符替换成公式容器 —— 这样公式里的 `*`、`_` 不会被当成强调。
 * 输入是**原始文本**（内部负责转义）。
 */
function renderInline(raw: string): string {
  const maths: string[] = [];
  const withTokens = raw.replace(/\$([^$\n]+?)\$/g, (match, tex: string) => {
    if (!tex.trim() || /^\s|\s$/.test(tex)) {
      return match;
    }
    maths.push(tex);
    return `${MATH_SENTINEL}${maths.length - 1}${MATH_SENTINEL}`;
  });

  let out = escapeHtml(withTokens);
  out = out.replace(/`([^`]+)`/g, (_m, code: string) => `<code>${code}</code>`);
  out = out.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
  out = out.replace(/(^|[^*])\*([^*\n]+)\*/g, '$1<em>$2</em>');
  out = out.replace(/~~([^~]+)~~/g, '<del>$1</del>');
  // 图片必须先于链接处理：否则 `![alt](src)` 会被链接规则吃掉前导的 `!`。
  out = out.replace(
    /!\[([^\]]*)\]\(([^)\s]+)\)/g,
    (_m, alt: string, src: string) => {
      if (!safeImageSource(src)) {
        return alt;
      }
      const external = /^https?:\/\//i.test(src);
      // 外链图不发送 Referer，避免把文章地址泄露给第三方图床。
      const referrer = external ? ' referrerpolicy="no-referrer"' : '';
      return `<img src="${src}" alt="${alt}" loading="lazy" decoding="async" class="article-img"${referrer} />`;
    },
  );
  out = out.replace(
    /\[([^\]]+)\]\(([^)\s]+)\)/g,
    (_m, text: string, href: string) => {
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

  return out.replace(
    new RegExp(`${MATH_SENTINEL}(\\d+)${MATH_SENTINEL}`, 'g'),
    (_m, index: string) =>
      `<span class="math-inline" data-tex="${escapeHtml(maths[Number(index)] ?? '')}"></span>`,
  );
}

function slugify(text: string): string {
  const plain = text
    .replace(/<[^>]*>/g, '')
    .replace(/&[a-z]+;/gi, '')
    .trim()
    .toLowerCase();
  const slug = plain.replace(/[^\p{L}\p{N}]+/gu, '-').replace(/^-+|-+$/g, '');
  return slug.length > 0 ? slug : 'section';
}

function isTableSeparator(line: string): boolean {
  return /^\s*\|?[\s:|-]+\|[\s:|-]*$/.test(line) && line.includes('-');
}

function splitTableRow(line: string): string[] {
  const trimmed = line.trim().replace(/^\|/, '').replace(/\|$/, '');
  return trimmed.split('|').map(cell => cell.trim());
}

async function renderCodeBlock(
  language: string,
  source: string,
  labels: CodeWindowLabels,
): Promise<string> {
  const highlighted = language
    ? await highlightCommentCode(source, language).catch(() => null)
    : null;
  const code: HastNode = {
    type: 'element',
    tagName: 'code',
    properties: language ? {className: [`language-${language}`]} : {},
    children: highlighted ?? [{type: 'text', value: source}],
  };
  const pre: HastNode = {type: 'element', tagName: 'pre', children: [code]};
  // 与构建期 `rehypeCodeWindows` 完全一致的 macOS 窗口外壳（红黄绿点 + 语言名 + 复制按钮）
  const window = codeWindowFor(pre, labels);
  return toHtml(window as Parameters<typeof toHtml>[0]);
}

/**
 * Mermaid 图表占位符。
 *
 * 首屏只输出带源码的 `<figure>`（源码在 `<details>` 里可读、可复制），
 * 真正的绘图由 `mermaid-client` 在空闲时动态加载后填充 `.mermaid-slot`。
 */
function renderMermaidFigure(source: string, sourceLabel: string): string {
  return `<figure class="mermaid-figure" data-mermaid-source="${escapeHtml(source)}">
    <div class="mermaid-slot" role="img" aria-label="Mermaid diagram"></div>
    <details class="mermaid-source"><summary>${escapeHtml(sourceLabel)}</summary><pre><code class="language-mermaid">${escapeHtml(source)}</code></pre></details>
  </figure>`;
}

/** 正文若自带一级标题，整体降一级，避免与页面的 <h1> 冲突。 */
function hasTopLevelHeading(markdown: string): boolean {
  let inFence = false;
  for (const line of markdown.split('\n')) {
    if (/^\s*(```+|~~~+)/.test(line)) {
      inFence = !inFence;
      continue;
    }
    if (!inFence && /^#\s+/.test(line)) {
      return true;
    }
  }
  return false;
}

const FENCE = /^\s*(```+|~~~+)\s*([\w+#.-]*)\s*$/;
const HEADING = /^(#{1,6})\s+(.*)$/;
const DIVIDER = /^\s*(-{3,}|\*{3,}|_{3,})\s*$/;
const QUOTE = /^\s*>\s?/;
const UNORDERED = /^\s*[-*+]\s+(.*)$/;
const ORDERED = /^\s*\d+[.)]\s+(.*)$/;
const BLOCK_STARTS = [
  FENCE,
  HEADING,
  DIVIDER,
  QUOTE,
  UNORDERED,
  ORDERED,
  /^\s*\$\$/,
  /^\s*$/,
];

/** 逐行消费块；块首行由主循环读取，解析器只消费后续属于本块的行。 */
class ArticleLines {
  private index = 0;
  constructor(private readonly lines: string[]) {}

  get done(): boolean {
    return this.index >= this.lines.length;
  }

  peek(offset = 0): string {
    return this.lines[this.index + offset] ?? '';
  }

  read(): string {
    return this.lines[this.index++] ?? '';
  }

  startsTable(line: string, offset = 0): boolean {
    return line.includes('|') && isTableSeparator(this.peek(offset));
  }

  fence(marker: string): string {
    const body: string[] = [];
    while (!this.done) {
      const line = this.read();
      if (line.trimStart().startsWith(marker)) {
        break;
      }
      body.push(line);
    }
    return body.join('\n');
  }

  table(line: string): string {
    const header = splitTableRow(line);
    this.read(); // 分隔行
    const rows: string[][] = [];
    while (!this.done && this.peek().includes('|')) {
      rows.push(splitTableRow(this.read()));
    }
    const head = header.map(
      cell => `<th scope="col">${renderInline(cell)}</th>`,
    );
    const body = rows.map(
      row =>
        `<tr>${row.map(cell => `<td>${renderInline(cell)}</td>`).join('')}</tr>`,
    );
    return `<div class="table-scroll"><table><thead><tr>${head.join('')}</tr></thead><tbody>${body.join('')}</tbody></table></div>`;
  }

  math(line: string): string {
    const first = line.trim().slice(2);
    const body: string[] = [];
    if (first.endsWith('$$')) {
      body.push(first.slice(0, -2));
    } else {
      body.push(first);
      while (!this.done) {
        const current = this.read();
        const close = current.indexOf('$$');
        if (close >= 0) {
          body.push(current.slice(0, close));
          break;
        }
        body.push(current);
      }
    }
    return `<div class="math-display" data-tex="${escapeHtml(body.join('\n').trim())}"></div>`;
  }

  quote(line: string): string {
    const quote = [line.replace(QUOTE, '')];
    while (QUOTE.test(this.peek())) {
      quote.push(this.read().replace(QUOTE, ''));
    }
    return `<blockquote><p>${renderInline(quote.join(' '))}</p></blockquote>`;
  }

  list(first: string, tag: 'ol' | 'ul'): string {
    const pattern = tag === 'ol' ? ORDERED : UNORDERED;
    const items = [first];
    while (pattern.test(this.peek())) {
      items.push(this.read());
    }
    const contents = items.map(
      item => `<li>${renderInline(item.replace(pattern, '$1'))}</li>`,
    );
    return `<${tag}>${contents.join('')}</${tag}>`;
  }

  paragraph(line: string): string {
    const paragraph = [line];
    while (!this.done) {
      const current = this.peek();
      if (
        BLOCK_STARTS.some(pattern => pattern.test(current)) ||
        this.startsTable(current, 1)
      ) {
        break;
      }
      paragraph.push(this.read());
    }
    return `<p>${renderInline(paragraph.join(' '))}</p>`;
  }

  textBlock(line: string): string {
    if (DIVIDER.test(line)) {
      return '<hr />';
    }
    if (QUOTE.test(line)) {
      return this.quote(line);
    }
    if (UNORDERED.test(line)) {
      return this.list(line, 'ul');
    }
    if (ORDERED.test(line)) {
      return this.list(line, 'ol');
    }
    return this.paragraph(line);
  }
}

/** 渲染文章正文，同时返回标题集合用于目录。 */
export async function renderArticleMarkdown(
  markdown: string,
  locale: Locale = 'zh-CN',
): Promise<{html: string; headings: Heading[]}> {
  const labels = codeWindowLabels(locale);
  const sourceLabel = createTranslator(locale).t('blog.article.diagramSource');
  const lines = new ArticleLines(markdown.replace(/\r\n/g, '\n').split('\n'));
  const html: string[] = [];
  const headings: Heading[] = [];
  const shift = hasTopLevelHeading(markdown) ? 1 : 0;
  const usedIds = new Map<string, number>();

  const uniqueId = (base: string): string => {
    const seen = usedIds.get(base) ?? 0;
    usedIds.set(base, seen + 1);
    return seen === 0 ? base : `${base}-${seen}`;
  };

  function renderHeading(heading: RegExpExecArray): string {
    const depth = Math.min((heading[1]?.length ?? 1) + shift, 6);
    const rawText = heading[2] ?? '';
    const inline = renderInline(rawText);
    const id = `user-content-${uniqueId(slugify(rawText))}`;
    if (depth <= 4) {
      headings.push({depth, id, text: rawText.replace(/[*`]/g, '')});
    }
    return `<h${depth} id="${id}">${inline}</h${depth}>`;
  }

  async function renderFence(fence: RegExpExecArray): Promise<string> {
    const [, marker = '```', language = ''] = fence;
    const source = lines.fence(marker);
    return language.toLowerCase() === 'mermaid'
      ? renderMermaidFigure(source, sourceLabel)
      : renderCodeBlock(language, source, labels);
  }

  while (!lines.done) {
    const line = lines.read();
    if (!line.trim()) {
      continue;
    }
    const fence = FENCE.exec(line);
    const heading = HEADING.exec(line);
    if (fence) {
      html.push(await renderFence(fence));
    } else if (lines.startsTable(line)) {
      html.push(lines.table(line));
    } else if (line.trimStart().startsWith('$$')) {
      html.push(lines.math(line));
    } else if (heading) {
      html.push(renderHeading(heading));
    } else {
      html.push(lines.textBlock(line));
    }
  }
  return {html: html.join('\n'), headings};
}
