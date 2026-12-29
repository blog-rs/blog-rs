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

/**
 * SVG 里的 `<style>` 插入文档后是**全局生效**的，`style` 属性同理。
 * 只按标签白名单放行不够：CSS 文本可以 `@import` 外部样式、用 `url()` 发起请求，
 * 或用 `position: fixed` 盖住整页。因此去掉这些能"离开当前文档"的构造，
 * Mermaid 自己用到的 `url(#id)`（渐变、箭头标记）原样保留。
 */
const CSS_HAZARDS: Array<[RegExp, string]> = [
  [/@import\b[^;]*;?/gi, ''],
  [/url\(\s*(?!['"]?#)[^)]*\)/gi, 'none'],
  [/expression\s*\([^)]*\)/gi, 'none'],
  [/-moz-binding\s*:[^;}]*;?/gi, ''],
  [/behaviou?r\s*:[^;}]*;?/gi, ''],
];

function scrubCss(css: string): string {
  let safe = css;
  for (const [pattern, replacement] of CSS_HAZARDS) {
    safe = safe.replace(pattern, replacement);
  }
  return safe;
}

function scrubAttributes(element: Element): void {
  for (const attribute of [...element.attributes]) {
    const name = attribute.name.toLowerCase();
    if (
      name.startsWith('on') ||
      name === 'src' ||
      ((name === 'href' || name === 'xlink:href') &&
        !attribute.value.startsWith('#'))
    ) {
      element.removeAttribute(attribute.name);
    } else if (name === 'style') {
      attribute.value = scrubCss(attribute.value);
    }
  }
}

function scrubChildren(element: Element): void {
  for (const child of [...element.children]) {
    const tag = child.localName.toLowerCase();
    const tags =
      child.namespaceURI === 'http://www.w3.org/2000/svg'
        ? SVG_TAGS
        : LABEL_TAGS;
    if (!tags.has(tag)) {
      child.remove();
      continue;
    }
    if (tag === 'style') {
      // 文本子节点不在元素白名单的检查范围内，必须单独处理。
      child.textContent = scrubCss(child.textContent ?? '');
    }
    scrub(child);
  }
}

function scrub(element: Element): void {
  scrubAttributes(element);
  scrubChildren(element);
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
