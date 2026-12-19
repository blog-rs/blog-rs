/**
 * Markdown 渲染的清洗白名单（frontend-design.md §10.3）。
 *
 * 后端只存 Markdown 原文，`<script>` 是合法文本，因此渲染层必须做白名单清洗。
 * 本工程的渲染**只发生在构建期**，客户端不引入 Markdown 解析器，
 * 所以运行时不存在 XSS 面；即便如此，白名单依然是硬性要求。
 *
 * 规则：
 * - 未知标签删掉；`script` / `style` 连内容一起删（`hast-util-sanitize` 的 `strip`）；
 * - 链接协议只允许 http / https / mailto，`javascript:` 与 `data:` 一律丢弃；
 * - 图片只允许 http / https 与同源相对路径；
 * - 表单类元素只保留 GFM 任务列表需要的 `input[type=checkbox]`。
 */

import {defaultSchema} from 'rehype-sanitize';

/** 我们额外允许的语义化标签。 */
const EXTRA_TAG_NAMES = [
  'img',
  'figure',
  'figcaption',
  'details',
  'summary',
  'del',
  'ins',
  'kbd',
  'mark',
  'section',
  // GFM 任务列表会生成 <input type="checkbox" disabled>
  'input',
];

/** 从 defaultSchema 的 attributes 定义里取一份可扩展副本。 */
const baseAttributes = (defaultSchema.attributes ?? {}) as Record<
  string,
  unknown[]
>;

export const sanitizeSchema = {
  ...defaultSchema,
  tagNames: [
    ...new Set([...(defaultSchema.tagNames ?? []), ...EXTRA_TAG_NAMES]),
  ],
  attributes: {
    ...baseAttributes,
    a: [
      ...((baseAttributes['a'] as unknown[]) ?? []),
      'target',
      'rel',
      'dataExternal',
      'className',
      'ariaHidden',
    ],
    img: ['src', 'alt', 'title', 'width', 'height', 'loading', 'decoding'],
    code: [['className', /^(language-.+|math-inline|math-display)$/]],
    pre: [['className', /^(language-.+|math-display)$/]],
    input: [['type', 'checkbox'], 'checked', 'disabled'],
    th: ['align', 'colSpan', 'rowSpan', 'scope'],
    td: ['align', 'colSpan', 'rowSpan'],
    section: ['className'],
    span: ['className'],
  },
  protocols: {
    ...defaultSchema.protocols,
    // 明确排除 javascript: / data: / vbscript:
    href: ['http', 'https', 'mailto'],
    src: ['http', 'https'],
    cite: ['http', 'https'],
    // 表单提交地址与任何内联样式都不需要。
    action: [],
  },
  // `user-content-` 前缀避免 id 与宿主页面冲突（defaultSchema 默认值，这里显式写出）。
  clobberPrefix: defaultSchema.clobberPrefix ?? 'user-content-',
};
