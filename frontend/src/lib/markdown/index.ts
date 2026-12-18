/**
 * 构建期 Markdown → 安全 HTML 管线（frontend-design.md §3.2、§10.3）。
 *
 * 为什么复用 Astro 官方处理器（`@astrojs/markdown-remark`）而不是自己拼 unified：
 * 1. 与 Astro 渲染 `.md` 文件时的行为完全一致，不会出现两套 Markdown 语义；
 * 2. 少 5 个直接依赖（unified / remark-parse / remark-rehype / rehype-stringify / rehype-slug）；
 * 3. 标题 id 与目录直接由官方的 `rehypeHeadingIds` 生成并随 metadata 返回。
 *
 * ⚠ 关键安全细节（不要“优化”掉）：
 * Astro 的管线里 `remark-rehype` 带 `allowDangerousHtml: true`，而官方的
 * `rehype-raw` 是在**所有用户 rehype 插件之后**才执行的（见 markdown-remark 的
 * `createMarkdownProcessor`：先 `use(...用户插件)`，最后
 * `.use(rehypeRaw).use(rehypeStringify)`）。
 *
 * 这意味着：如果直接把 `rehype-sanitize` 放进 `rehypePlugins`，它跑在
 * `rehype-raw` **之前**，此时 `<script>` 还只是 raw 文本节点，清洗看不到它；
 * 随后 `rehype-raw` 会把它们变回真正的元素 —— 清洗等于被绕过。
 *
 * 因此这里用一个「延迟挂载」插件：它在 unified 的 freeze 阶段调用 `this.use()`，
 * 把真正的清洗与后处理插件**追加到管线末尾**，从而保证执行顺序是：
 *   rehype-raw → rehype-sanitize → 标题锚点 → 外链加固 → 公式 → 图表 → 高亮 → 代码窗口 → rehype-stringify
 * 这条顺序有单测覆盖（tests/markdown/sanitize.test.ts，用真实恶意载荷断言）。
 */

import {unified} from '@astrojs/markdown-remark';
import rehypeAutolinkHeadings from 'rehype-autolink-headings';
import rehypeSanitize from 'rehype-sanitize';
import remarkMath from 'remark-math';
import type {Locale} from '@/i18n/locales';
import {linkPolicy} from '@/lib/site/outbound-links';

import {
  type CodeWindowLabels,
  DEFAULT_CODE_LABELS,
  rehypeCodeWindows,
} from './code-window';
import {rehypeHighlight} from './highlight';
import {rehypeMath} from './math';
import {rehypeMermaid} from './mermaid';
import {sanitizeSchema} from './schema';

export interface Heading {
  depth: number;
  id: string;
  text: string;
}

export interface RenderedMarkdown {
  html: string;
  headings: Heading[];
  outboundDestinations: string[];
}

/** 只声明我们用到的 hast 节点结构，避免为一个类型引入额外依赖。 */
interface HastNode {
  type: string;
  tagName?: string;
  value?: string;
  properties?: Record<string, unknown>;
  children?: HastNode[];
}

function rewriteLink(
  properties: Record<string, unknown>,
  resolveLink: ReturnType<typeof linkPolicy>,
): void {
  const href = properties['href'];
  if (typeof href !== 'string' || !href) {
    return;
  }
  const link = resolveLink(href);
  if (!link) {
    delete properties['href'];
    return;
  }
  properties['href'] = link.href;
  if (!link.external) {
    return;
  }
  properties['dataExternal'] = 'true';
  if (link.confirmation) {
    properties['rel'] = ['nofollow'];
    delete properties['target'];
  } else {
    properties['rel'] = ['noopener', 'noreferrer', 'nofollow'];
    properties['target'] = '_blank';
  }
}

function rehypeExternalLinks(resolveLink: ReturnType<typeof linkPolicy>) {
  return (tree: HastNode) => {
    walk(tree);
    function walk(node: HastNode): void {
      const tag = node.type === 'element' ? node.tagName : undefined;
      if (tag === 'a') {
        rewriteLink((node.properties ??= {}), resolveLink);
      }
      // 图片统一懒加载，长文不要一次性拉全部图片（图片尺寸由作者在 Markdown 里给出）。
      if (tag === 'img') {
        const properties = (node.properties ??= {});
        if (!properties['loading']) {
          properties['loading'] = 'lazy';
        }
        if (!properties['decoding']) {
          properties['decoding'] = 'async';
        }
      }
      for (const child of node.children ?? []) {
        walk(child);
      }
    }
  };
}

/** 需要「排在 rehype-raw 之后」的插件：函数，或 `[插件, 选项]`。 */
type LatePlugin = unknown | [unknown, unknown?];

/** Markdown with a top-level title starts one level below the layout's H1. */
function rehypeArticleHeadings() {
  return (tree: HastNode) => {
    const headings: HastNode[] = [];
    walk(tree);
    if (!headings.some(heading => heading.tagName === 'h1')) {
      return;
    }
    for (const heading of headings) {
      heading.tagName = `h${Math.min(Number(heading.tagName?.slice(1)) + 1, 6)}`;
    }

    function walk(node: HastNode): void {
      if (node.type === 'element' && /^h[1-6]$/.test(node.tagName ?? '')) {
        headings.push(node);
      }
      for (const child of node.children ?? []) {
        walk(child);
      }
    }
  };
}

/**
 * 收集标题（目录用）。
 *
 * 必须排在 `rehype-sanitize` **之后**：清洗会给 id 加 `clobberPrefix`（防 DOM clobbering），
 * 如果在清洗前收集，目录里的锚点会与实际 DOM 的 id 不一致 —— 点击目录会失效。
 * 所以这里读的是「最终产物上的真实 id」。
 */
function rehypeCollectHeadings(sink: Heading[]) {
  return (tree: HastNode) => {
    walk(tree);

    function walk(node: HastNode): void {
      if (node.type === 'element' && /^h[1-4]$/.test(node.tagName ?? '')) {
        const id =
          typeof node.properties?.['id'] === 'string'
            ? node.properties['id']
            : '';
        if (id) {
          sink.push({
            depth: Number((node.tagName ?? 'h2').slice(1)),
            id,
            text: textOf(node).trim(),
          });
        }
      }
      for (const child of node.children ?? []) {
        walk(child);
      }
    }
  };
}

/** 取节点下的纯文本。 */
function textOf(node: HastNode): string {
  if (node.type === 'text') {
    return node.value ?? '';
  }
  return (node.children ?? []).map(textOf).join('');
}

/**
 * 延迟挂载：在 freeze 阶段把插件追加到管线末尾。
 *
 * unified 在 freeze 时按下标遍历 attachers 并逐个调用，因此在 attacher 里
 * `this.use()` 追加的插件会被继续处理，且顺序排在当前插件之后 ——
 * Astro 内置的 `rehype-raw` 也就在我们之前执行。
 */
function rehypeAfterRaw(latePlugins: LatePlugin[]) {
  return function attachLate(this: {
    use: (plugin: unknown, options?: unknown) => void;
  }) {
    for (const entry of latePlugins) {
      if (Array.isArray(entry)) {
        const [plugin, options] = entry;
        if (options === undefined) {
          this.use(plugin);
        } else {
          this.use(plugin, options);
        }
      } else {
        this.use(entry);
      }
    }
  };
}

export interface MarkdownRendererOptions {
  /** 站点地址，用于判定「站外链接」。 */
  siteUrl: string;
  trustedLinkHosts?: string;
  confirmationPath?: (destination: string, locale: Locale) => string;
}

/** 创建一个构建期渲染器。 */
export function createMarkdownRenderer(options: MarkdownRendererOptions) {
  return {
    async render(
      markdown: string,
      labels: CodeWindowLabels = DEFAULT_CODE_LABELS,
      locale: Locale = 'zh-CN',
    ): Promise<RenderedMarkdown> {
      // 每次渲染都新建处理器：标题收集需要一个本次调用专属的 sink，
      // 而 Astro 构建是并发渲染多个页面的，共享 sink 会串数据。
      // 处理器构建成本很低（模块已缓存），换来的是并发安全。
      const headings: Heading[] = [];
      const outboundDestinations = new Set<string>();
      const confirmationPath = options.confirmationPath;
      const processor = unified({
        remarkPlugins: [[remarkMath, {singleDollarTextMath: true}]],
        rehypePlugins: [
          rehypeAfterRaw([
            [rehypeSanitize, sanitizeSchema],
            rehypeArticleHeadings,
            [rehypeCollectHeadings, headings],
            [
              rehypeAutolinkHeadings,
              {
                behavior: 'append',
                properties: {
                  className: ['heading-anchor'],
                  ariaHidden: 'true',
                  tabIndex: -1,
                },
                content: {type: 'text', value: '#'},
              },
            ],
            [
              rehypeExternalLinks,
              linkPolicy(
                options.siteUrl,
                options.trustedLinkHosts ?? '',
                locale,
                confirmationPath
                  ? destination => {
                      outboundDestinations.add(destination);
                      return confirmationPath(destination, locale);
                    }
                  : undefined,
              ),
            ],
            rehypeMath,
            rehypeMermaid,
            rehypeHighlight,
            [rehypeCodeWindows, labels],
          ]),
          // rehypeAfterRaw 是「在 freeze 阶段追加插件」的 attacher，签名与普通 rehype
          // 插件不同，官方 RehypePlugins 类型描述不了它，因此显式断言一次。
        ] as unknown as NonNullable<
          Parameters<typeof unified>[0]
        >['rehypePlugins'],
      });

      // 不用 Astro 自带的 Shiki：它把颜色写进 style 属性，过不了 style-src 'self'。
      // 高亮在 rehypeHighlight 里改成 class，样式进 markdown-extras.css。
      const renderer = await processor.createRenderer({syntaxHighlight: false});
      const result = await renderer.render(markdown);
      return {
        html: result.code,
        headings,
        outboundDestinations: [...outboundDestinations],
      };
    },
  };
}

export type MarkdownRenderer = ReturnType<typeof createMarkdownRenderer>;
