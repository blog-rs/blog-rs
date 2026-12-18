/**
 * Mermaid 图表的**浏览器端**增量渲染（按需 chunk）。
 *
 * 与 KaTeX 一样由空闲回调动态 import：首屏不下载 mermaid（它很大）。
 * 渲染结果在惰性模板中按 SVG 和 HTML 白名单清洗后再注入；原始源码保留在
 * `<details>` 里，便于复制与在禁用 JS 时阅读。
 */
import mermaid from 'mermaid';

let initialized = false;

function ensureInitialized(): void {
  if (initialized) {
    return;
  }
  mermaid.initialize({
    startOnLoad: false,
    securityLevel: 'strict',
    theme: 'default',
    fontFamily: 'inherit',
    flowchart: {htmlLabels: false},
    sequence: {useMaxWidth: true},
  });
  initialized = true;
}

// Mermaid uses foreignObject for text. Allow only label markup there,
// and keep drawing primitives and fragment references in SVG.
const LABEL_TAGS = new Set([
  'div',
  'span',
  'p',
  'br',
  'strong',
  'b',
  'i',
  'em',
  'small',
  'sub',
  'sup',
  'code',
]);
const SVG_TAGS = new Set([
  'svg',
  'g',
  'defs',
  'title',
  'desc',
  'style',
  'foreignobject',
  'text',
  'tspan',
  'rect',
  'path',
  'circle',
  'ellipse',
  'line',
  'polyline',
  'polygon',
  'marker',
  'clippath',
  'mask',
  'pattern',
  'lineargradient',
  'radialgradient',
  'stop',
  'symbol',
  'use',
  'a',
  'textpath',
  'filter',
  'fedropshadow',
  'fegaussianblur',
]);

function scrub(element: Element): void {
  for (const attribute of [...element.attributes]) {
    const name = attribute.name.toLowerCase();
    if (
      name.startsWith('on') ||
      name === 'src' ||
      ((name === 'href' || name === 'xlink:href') &&
        !attribute.value.startsWith('#'))
    ) {
      element.removeAttribute(attribute.name);
    }
  }
  for (const child of [...element.children]) {
    const tags =
      child.namespaceURI === 'http://www.w3.org/2000/svg'
        ? SVG_TAGS
        : LABEL_TAGS;
    if (tags.has(child.localName.toLowerCase())) {
      scrub(child);
    } else {
      child.remove();
    }
  }
}

function sanitizeSvg(svg: string): Element | null {
  const template = document.createElement('template');
  template.innerHTML = svg;
  const root = template.content.querySelector('svg');
  if (!root) {
    return null;
  }
  scrub(root);
  return document.importNode(root, true);
}

/** 把 `[data-mermaid-source]` 占位符替换为渲染后的图表。 */
export async function enhanceMermaid(scope: ParentNode): Promise<void> {
  ensureInitialized();
  for (const figure of scope.querySelectorAll<HTMLElement>(
    '[data-mermaid-source]',
  )) {
    if (figure.dataset['rendered'] === 'true') {
      continue;
    }
    const source = figure.dataset['mermaidSource'] ?? '';
    const slot = figure.querySelector<HTMLElement>('.mermaid-slot');
    if (!source.trim() || !slot) {
      continue;
    }
    try {
      const {svg} = await mermaid.render(
        `mermaid-${Math.random().toString(36).slice(2)}`,
        source,
      );
      const clean = sanitizeSvg(svg);
      if (!clean) {
        throw new Error('mermaid svg 解析失败');
      }
      slot.replaceChildren(clean);
      figure.dataset['rendered'] = 'true';
      figure.classList.add('mermaid-figure--ready');
    } catch {
      // 语法错误：保留 <details> 里的源码，不做任何破坏性替换
      figure.classList.add('mermaid-figure--failed');
    }
  }
}
