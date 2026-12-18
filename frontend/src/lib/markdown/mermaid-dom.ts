/** 为构建期 Mermaid 提供 jsdom 环境与 SVG 尺寸估算。 */
interface DomWindow {
  document: {
    body: {innerHTML: string};
    createElement: (tag: string) => unknown;
  };
  Element: {prototype: BBoxHost};
  SVGElement?: {prototype: BBoxHost};
  SVGGraphicsElement?: {prototype: BBoxHost};
  DOMParser: unknown;
  XMLSerializer: unknown;
  HTMLElement: unknown;
  Node: unknown;
  getComputedStyle: (element: unknown) => unknown;
}

interface BBoxHost {
  getBBox?: () => Box;
  getComputedTextLength?: () => number;
}

interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

interface MeasuredElement {
  localName?: string;
  textContent?: string | null;
  childElementCount?: number;
  children?: Array<MeasuredElement & BBoxHost>;
  getAttribute?: (name: string) => string | null;
  getBBox?: () => Box;
}

let domReady: Promise<void> | null = null;

function bbox(this: MeasuredElement): Box {
  const tag = (this.localName || '').toLowerCase();
  if (['text', 'tspan', 'span', 'p', 'div'].includes(tag)) {
    const text = (this.textContent || '').trim();
    return {x: 0, y: 0, width: Math.max(8, text.length * 8), height: 18};
  }
  if (tag === 'rect' || tag === 'foreignobject') {
    return rectBox(this);
  }
  if (tag === 'g' || tag === 'svg') {
    return groupBox(this.children ?? []);
  }
  return emptyBox();
}

function emptyBox(): Box {
  return {x: 0, y: 0, width: 0, height: 0};
}

function rectBox(element: MeasuredElement): Box {
  const width = Number(element.getAttribute?.('width'));
  const height = Number(element.getAttribute?.('height'));
  if (width > 0 && height > 0) {
    return {
      x: Number(element.getAttribute?.('x') || 0),
      y: Number(element.getAttribute?.('y') || 0),
      width,
      height,
    };
  }
  return emptyBox();
}

function translatedBox(child: MeasuredElement): Box | null {
  if (child.localName === 'style' || child.localName === 'defs') {
    return null;
  }
  if (typeof child.getBBox !== 'function') {
    return null;
  }
  const box = child.getBBox();
  if (!box.width && !box.height) {
    return null;
  }
  const transform = child.getAttribute?.('transform') || '';
  const match = /translate\(\s*(-?[\d.]+)(?:[ ,]+(-?[\d.]+))?/.exec(transform);
  if (!match) {
    return box;
  }
  const [, dx, dy = '0'] = match;
  return {...box, x: box.x + Number(dx), y: box.y + Number(dy)};
}

function groupBox(children: MeasuredElement[]): Box {
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const child of children) {
    const box = translatedBox(child);
    if (!box) {
      continue;
    }
    minX = Math.min(minX, box.x);
    minY = Math.min(minY, box.y);
    maxX = Math.max(maxX, box.x + box.width);
    maxY = Math.max(maxY, box.y + box.height);
  }
  if (minX === Infinity) {
    return emptyBox();
  }
  return {
    x: minX,
    y: minY,
    width: Math.max(1, maxX - minX),
    height: Math.max(1, maxY - minY),
  };
}

export async function ensureDom(): Promise<void> {
  domReady ??= (async () => {
    const {JSDOM} = await import('jsdom');
    const dom = new JSDOM('<!DOCTYPE html><html><body></body></html>', {
      pretendToBeVisual: true,
      url: 'http://localhost/',
    });
    const window = dom.window as unknown as DomWindow;
    const globals = globalThis as unknown as Record<string, unknown>;
    globals['window'] = window;
    globals['document'] = window.document;
    globals['DOMParser'] = window.DOMParser;
    globals['XMLSerializer'] = window.XMLSerializer;
    globals['HTMLElement'] = window.HTMLElement;
    globals['SVGElement'] = window.SVGElement;
    globals['Element'] = window.Element;
    globals['Node'] = window.Node;
    globals['getComputedStyle'] = window.getComputedStyle.bind(window);
    globals['requestAnimationFrame'] = (callback: (time: number) => void) =>
      setTimeout(() => callback(Date.now()), 16);
    globals['CSSStyleSheet'] = class CSSStyleSheet {
      cssRules: Array<{cssText: string}> = [];
      insertRule(rule: string, index = this.cssRules.length): number {
        this.cssRules.splice(index, 0, {cssText: rule});
        return index;
      }
      replaceSync(text: string): void {
        this.cssRules = [{cssText: text}];
      }
      replace(text: string): Promise<CSSStyleSheet> {
        this.replaceSync(text);
        return Promise.resolve(this);
      }
    };
    const hosts = [
      window.Element,
      window.SVGElement,
      window.SVGGraphicsElement,
    ];
    for (const host of hosts) {
      if (!host) {
        continue;
      }
      host.prototype.getBBox = bbox;
      host.prototype.getComputedTextLength = function computedTextLength(
        this: MeasuredElement,
      ) {
        return Math.max(8, bbox.call(this).width);
      };
    }
  })();
  await domReady;
}
