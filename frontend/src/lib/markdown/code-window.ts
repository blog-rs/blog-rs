/**
 * 把围栏代码块包成 macOS 风格的窗口（红绿灯标题栏 + 复制按钮）。
 *
 * 必须排在 `rehype-sanitize` 之后：窗口是我们自己生成的标签，
 * 不能先交给白名单再被删掉；代码文本此时已经过清洗。
 * 复制按钮默认 `hidden`，由外部脚本 `scripts/code-copy.ts` 启用。
 * 没有 JavaScript 时窗口仍在，只是没有一个点了没反应的按钮。
 */

export interface HastNode {
  type: string;
  tagName?: string;
  value?: string;
  properties?: Record<string, unknown>;
  children?: HastNode[];
}

export interface CodeWindowLabels {
  copyLabel: string;
  copiedLabel: string;
  expandLabel: string;
  collapseLabel: string;
}

const LANGUAGE_NAMES: Record<string, string> = {
  js: 'JavaScript',
  jsx: 'JavaScript',
  ts: 'TypeScript',
  tsx: 'TypeScript',
  py: 'Python',
  python: 'Python',
  rs: 'Rust',
  rust: 'Rust',
  sql: 'SQL',
  html: 'HTML',
  css: 'CSS',
  json: 'JSON',
  md: 'Markdown',
  yml: 'YAML',
  yaml: 'YAML',
};

function element(
  tagName: string,
  properties: Record<string, unknown>,
  children: HastNode[] = [],
): HastNode {
  return {type: 'element', tagName, properties, children};
}

function text(value: string): HastNode {
  return {type: 'text', value};
}

/** 从 `language-*` 读出标题栏上显示的语言名。只保留安全字符。 */
function languageLabel(pre: HastNode): string {
  const code = (pre.children ?? []).find(
    child => child.type === 'element' && child.tagName === 'code',
  );
  const className = code?.properties?.['className'];
  const classes = Array.isArray(className)
    ? className.map(String)
    : typeof className === 'string'
      ? className.split(/\s+/)
      : [];
  const raw =
    classes
      .find(name => name.startsWith('language-'))
      ?.slice('language-'.length) ?? '';
  const safe = raw.replace(/[^a-z0-9+.#-]/gi, '').slice(0, 32);
  if (!safe) {
    return '';
  }
  return LANGUAGE_NAMES[safe.toLowerCase()] ?? safe;
}

function copyIcon(): HastNode {
  return element(
    'svg',
    {
      viewBox: '0 0 16 16',
      width: 14,
      height: 14,
      ariaHidden: 'true',
      className: ['code-window__icon'],
    },
    [
      element('rect', {
        x: 5.5,
        y: 1.5,
        width: 8,
        height: 10,
        rx: 1.4,
        fill: 'none',
        stroke: 'currentColor',
        strokeWidth: 1.3,
      }),
      element('rect', {
        x: 2.5,
        y: 4.5,
        width: 8,
        height: 10,
        rx: 1.4,
        fill: 'none',
        stroke: 'currentColor',
        strokeWidth: 1.3,
      }),
    ],
  );
}

export function codeWindowFor(
  pre: HastNode,
  labels: CodeWindowLabels,
): HastNode {
  const language = languageLabel(pre);
  const barChildren: HastNode[] = [
    element('span', {className: ['code-window__dots'], ariaHidden: 'true'}, [
      element('span', {
        className: ['code-window__dot', 'code-window__dot--close'],
      }),
      element('span', {
        className: ['code-window__dot', 'code-window__dot--minimize'],
      }),
      element('span', {
        className: ['code-window__dot', 'code-window__dot--zoom'],
      }),
    ]),
  ];
  if (language) {
    barChildren.push(
      element('span', {className: ['code-window__title']}, [text(language)]),
    );
  }
  barChildren.push(
    element(
      'button',
      {
        type: 'button',
        className: ['code-window__copy'],
        hidden: true,
        dataCodeCopy: 'true',
        dataCopyLabel: labels.copyLabel,
        dataCopiedLabel: labels.copiedLabel,
        ariaLabel: labels.copyLabel,
      },
      [
        copyIcon(),
        element('span', {dataCodeCopyLabel: 'true'}, [text(labels.copyLabel)]),
      ],
    ),
  );

  return element('div', {className: ['code-window']}, [
    element('div', {className: ['code-window__bar']}, barChildren),
    ...foldCode(pre, labels),
  ]);
}

function codeLines(node: HastNode): HastNode[][] {
  if (node.type === 'text') {
    return (node.value ?? '')
      .split('\n')
      .map(part => (part ? [text(part)] : []));
  }

  const lines: HastNode[][] = [[]];
  for (const child of node.children ?? []) {
    const [first = [], ...rest] = codeLines(child);
    lines.at(-1)!.push(...first);
    lines.push(...rest);
  }
  return lines.map(line => (line.length ? [{...node, children: line}] : []));
}

function foldCode(pre: HastNode, labels: CodeWindowLabels): HastNode[] {
  const code =
    pre.children?.find(
      node => node.type === 'element' && node.tagName === 'code',
    ) ?? pre;
  const lines = codeLines(code);
  const trailingBreak = lines.length > 1 && lines.at(-1)?.length === 0;
  if (trailingBreak) {
    lines.pop();
  }

  const numbered = lines.map((line, index) => {
    const row = element(
      'span',
      {className: ['code-window__line'], dataCodeLine: String(index + 1)},
      line[0]?.children,
    );
    // Keep line separators as text so copying returns the original snippet.
    return index < lines.length - 1 || trailingBreak
      ? [row, text('\n')]
      : [row];
  });
  code.children = numbered.slice(0, 7).flat();
  if (numbered.length <= 7) {
    return [pre];
  }

  code.children.push(
    element(
      'span',
      {className: ['code-window__extra']},
      numbered.slice(7).flat(),
    ),
  );
  return [
    pre,
    element('details', {className: ['code-window__fold']}, [
      element('summary', {}, [
        element('span', {className: ['code-window__expand']}, [
          text(labels.expandLabel),
        ]),
        element('span', {className: ['code-window__collapse']}, [
          text(labels.collapseLabel),
        ]),
      ]),
    ]),
  ];
}

export const DEFAULT_CODE_LABELS: CodeWindowLabels = {
  copyLabel: '复制',
  copiedLabel: '已复制',
  expandLabel: '展开代码',
  collapseLabel: '收起代码',
};

/** rehype 插件：把每棵树里的 `pre` 换成窗口。 */
export function rehypeCodeWindows(labels: CodeWindowLabels) {
  return (tree: HastNode) => {
    wrap(tree);

    function wrap(node: HastNode): void {
      const children = node.children;
      if (!children) {
        return;
      }
      for (let index = 0; index < children.length; index += 1) {
        const child = children[index];
        if (!child) {
          continue;
        }
        if (child.type === 'element' && child.tagName === 'pre') {
          children[index] = codeWindowFor(child, labels);
          continue;
        }
        wrap(child);
      }
    }
  };
}
