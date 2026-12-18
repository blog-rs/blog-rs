/**
 * `$...$` / `$$...$$` → MathML。
 *
 * remark-math 先把公式收成 `code.math-inline` / `pre > code.math-display`。
 * KaTeX 只用 MathML 输出：没有内联样式，浏览器原生排版，也不需要 katex.css。
 * `trust` 关闭，避免 `\href` / `\includegraphics` 把链接带进来。
 */
import katex from 'katex';
import {cleanMathMarkup} from './generated-markup';

interface HastNode {
  type: string;
  tagName?: string;
  value?: string;
  properties?: Record<string, unknown>;
  children?: HastNode[];
}

function classList(node: HastNode): string[] {
  const value = node.properties?.['className'] ?? node.properties?.['class'];
  if (Array.isArray(value)) {
    return value.map(String);
  }
  if (typeof value === 'string') {
    return value.split(/\s+/).filter(Boolean);
  }
  return [];
}

function textOf(node: HastNode): string {
  if (node.type === 'text') {
    return node.value ?? '';
  }
  return (node.children ?? []).map(textOf).join('');
}

function renderTex(tex: string, display: boolean): string | null {
  try {
    const html = katex.renderToString(tex, {
      displayMode: display,
      output: 'mathml',
      throwOnError: true,
      trust: false,
      maxExpand: 1000,
      maxSize: 500,
    });
    return cleanMathMarkup(html);
  } catch {
    return null;
  }
}

function raw(value: string): HastNode {
  return {type: 'raw', value};
}

function renderFormula(child: HastNode): HastNode | null {
  if (child.tagName === 'pre') {
    const code = (child.children ?? []).find(
      item => item.type === 'element' && item.tagName === 'code',
    );
    if (code && classList(code).includes('math-display')) {
      const html = renderTex(textOf(code), true);
      if (html) {
        return raw(`<div class="math-display">${html}</div>`);
      }
    }
  }

  if (child.tagName === 'code' && classList(child).includes('math-inline')) {
    const html = renderTex(textOf(child), false);
    if (html) {
      return raw(`<span class="math-inline">${html}</span>`);
    }
  }

  return null;
}

/** 替换公式节点。渲染失败时留下原来的代码，后面仍会进代码窗口。 */
export function rehypeMath() {
  return (tree: HastNode) => {
    rewrite(tree);
  };

  function rewrite(node: HastNode): void {
    const children = node.children;
    if (!children) {
      return;
    }
    for (let index = 0; index < children.length; index += 1) {
      const child = children[index];
      if (!child || child.type !== 'element') {
        continue;
      }

      const replacement = renderFormula(child);
      if (replacement) {
        children[index] = replacement;
      } else {
        rewrite(child);
      }
    }
  }
}
