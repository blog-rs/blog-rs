/**
 * 把 ```mermaid 围栏在构建期画成 SVG。
 *
 * 不把 Mermaid 的运行时带到浏览器：公共页没有客户端渲染器。
 * jsdom 没有 SVG 的 getBBox / CSSStyleSheet，这里补上测量和样式表，
 * 再把 `<style>` 抽到外部样式表（CSP 不允许内联 style）。
 * securityLevel=strict，输出经 SVG 白名单，样式表限制在各 SVG 的作用域。
 */
import {createHash} from 'node:crypto';

import {ensureDom} from './mermaid-dom';
import {addExtrasCss} from './extras-css.mjs';
import {cleanSvgMarkup, markupWindow} from './generated-markup';

interface HastNode {
  type: string;
  tagName?: string;
  value?: string;
  properties?: Record<string, unknown>;
  children?: HastNode[];
}

const MAX_SOURCE = 8_000;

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

const ANIMATIONS = ['edge-animation-frame', 'dash'];
const RESOURCE_ATTRIBUTE =
  /^(?:fill|stroke|filter|mask|clip-path|marker(?:-(?:start|mid|end))?)$/i;
const LOCAL_URL = /url\(\s*(['"]?)#[\w:.-]+\1\s*\)/gi;

function safeCssValue(value: string): boolean {
  const withoutLocalUrls = value.replace(LOCAL_URL, '');
  return (
    !/[\\@]/.test(withoutLocalUrls) &&
    !/\b(?!(?:rgba?|hsla?|calc|min|max|clamp|var)\()[\w-]+\s*\(/i.test(
      withoutLocalUrls,
    )
  );
}

function declarations(style: CSSStyleDeclaration, id: string): string {
  return Array.from(style)
    .filter(name => safeCssValue(style.getPropertyValue(name)))
    .map(name => {
      let value = style.getPropertyValue(name);
      if (name === 'animation' || name === 'animation-name') {
        value = value.replace(
          /\b(?:edge-animation-frame|dash)\b/g,
          name => `${id}-${name}`,
        );
      }
      const priority = style.getPropertyPriority(name) ? ' !important' : '';
      return `${name}:${value}${priority};`;
    })
    .join('');
}

function scopedCss(source: string, id: string): string {
  const sheet = new markupWindow.CSSStyleSheet();
  sheet.replaceSync(source);
  const scope = new RegExp(`^#${id}(?=$|[\\s.:\\[>])`);
  const styles: string[] = [];
  for (const rule of sheet.cssRules) {
    if (rule instanceof markupWindow.CSSStyleRule) {
      const selectors = rule.selectorText.split(',');
      if (
        selectors.every(
          selector => scope.test(selector.trim()) && !/[+~\\]/.test(selector),
        )
      ) {
        styles.push(`${rule.selectorText}{${declarations(rule.style, id)}}`);
      }
    } else if (
      rule instanceof markupWindow.CSSKeyframesRule &&
      ANIMATIONS.includes(rule.name)
    ) {
      const frames = Array.from(rule.cssRules, frame => {
        const keyframe = frame as CSSKeyframeRule;
        return `${keyframe.keyText}{${declarations(keyframe.style, id)}}`;
      });
      styles.push(`@keyframes ${id}-${rule.name}{${frames.join('')}}`);
    }
  }
  return styles.join('\n');
}

function collectInlineStyles(
  root: Element,
  id: string,
  styles: string[],
): void {
  const inline = markupWindow.document.createElement('span').style;
  for (const [index, element] of [
    root,
    ...root.querySelectorAll('*'),
  ].entries()) {
    for (const attr of Array.from(element.attributes)) {
      if (RESOURCE_ATTRIBUTE.test(attr.name) && !safeCssValue(attr.value)) {
        element.removeAttribute(attr.name);
      }
    }
    const content = element.getAttribute('style');
    if (!content) {
      continue;
    }
    inline.cssText = content;
    element.removeAttribute('style');
    const style = declarations(inline, id);
    if (!style) {
      continue;
    }
    const name = `diagram-style-${index}`;
    element.classList.add(name);
    styles.push(`#${id}${element === root ? '' : ' '}.${name}{${style}}`);
  }
}
function cleanSvg(
  svg: string,
  id: string,
): {markup: string; css: string} | null {
  const template = markupWindow.document.createElement('template');
  template.innerHTML = svg;
  const root = template.content.firstElementChild;
  if (
    root?.localName !== 'svg' ||
    root.id !== id ||
    root.getAttribute('aria-roledescription') === 'error'
  ) {
    return null;
  }
  const styles: string[] = [];
  for (const style of root.querySelectorAll('style')) {
    styles.push(scopedCss(style.textContent ?? '', id));
    style.remove();
  }
  collectInlineStyles(root, id, styles);
  const markup = cleanSvgMarkup(root.outerHTML);
  return markup ? {markup, css: styles.join('\n')} : null;
}

async function draw(
  source: string,
  theme: 'neutral' | 'dark',
  id: string,
): Promise<string | null> {
  await ensureDom();
  const mermaid = (await import('mermaid')).default;
  mermaid.initialize({
    startOnLoad: false,
    securityLevel: 'strict',
    secure: [
      'securityLevel',
      'secure',
      'startOnLoad',
      'maxTextSize',
      'maxEdges',
      'suppressErrorRendering',
      'theme',
      'themeCSS',
      'themeVariables',
      'fontFamily',
      'htmlLabels',
      'flowchart',
    ],
    htmlLabels: false,
    fontFamily: 'sans-serif',
    theme,
    logLevel: 'fatal',
  });
  try {
    const {svg} = await mermaid.render(id, source);
    const cleaned = cleanSvg(svg, id);
    if (!cleaned) {
      return null;
    }
    if (cleaned.css) {
      addExtrasCss(`mermaid-${id}`, cleaned.css);
    }
    return cleaned.markup;
  } catch {
    return null;
  } finally {
    const body = (globalThis as {document?: {body?: {innerHTML: string}}})
      .document?.body;
    if (body) {
      body.innerHTML = '';
    }
  }
}

async function renderDiagram(
  source: string,
  position: number,
): Promise<string | null> {
  const digest = createHash('sha256')
    .update(source)
    .update(String(position))
    .digest('hex')
    .slice(0, 12);
  const light = await draw(source, 'neutral', `md${digest}l`);
  const dark = await draw(source, 'dark', `md${digest}d`);
  if (!light) {
    return null;
  }
  const darkMarkup = dark ?? light;
  return `<figure class="markdown-diagram"><div class="markdown-diagram__light">${light}</div><div class="markdown-diagram__dark">${darkMarkup}</div></figure>`;
}

// Mermaid configuration and its rendering document are process-wide singletons.
let diagramQueue: Promise<unknown> = Promise.resolve();

export function rehypeMermaid() {
  return async (tree: HastNode) => {
    const jobs: Array<{parent: HastNode; index: number; source: string}> = [];
    walk(tree);
    for (const [position, job] of jobs.entries()) {
      if (job.source.length > MAX_SOURCE) {
        continue;
      }
      const pending = diagramQueue.then(() =>
        renderDiagram(job.source, position),
      );
      diagramQueue = pending.catch(() => undefined);
      const html = await pending.catch(() => null);
      const children = job.parent.children;
      if (!html || !children) {
        continue;
      }
      children[job.index] = {type: 'raw', value: html};
    }

    function walk(node: HastNode): void {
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
          const code = (child.children ?? []).find(
            item => item.type === 'element' && item.tagName === 'code',
          );
          if (code && classList(code).includes('language-mermaid')) {
            jobs.push({parent: node, index, source: textOf(code).trim()});
            continue;
          }
        }
        if (child.type === 'element') {
          walk(child);
        }
      }
    }
  };
}
