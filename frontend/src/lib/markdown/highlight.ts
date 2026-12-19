/**
 * 构建期语法高亮。
 *
 * Shiki 默认把颜色写在 style 属性上，会被 `style-src 'self'` 整段丢掉。
 * 这里改成「一个颜色对一个 class」，颜色写进外部样式表。
 * 亮色 / 暗色各取 github 主题的前景色，跟站点的 data-theme 切换对齐。
 */
import {createHash} from 'node:crypto';

import {type Highlighter, createHighlighter} from 'shiki';

import {addExtrasCss} from './extras-css.mjs';

interface HastNode {
  type: string;
  tagName?: string;
  value?: string;
  properties?: Record<string, unknown>;
  children?: HastNode[];
}

import {codeLanguage} from './code-language';

const SKIPPED = new Set(['math', 'mermaid', 'text', 'plain', 'txt']);

let highlighterPromise: Promise<Highlighter> | null = null;
const loaded = new Set<string>();

function highlighter(): Promise<Highlighter> {
  highlighterPromise ??= createHighlighter({
    themes: ['github-light', 'github-dark'],
    langs: [],
  });
  return highlighterPromise;
}

function tokenClass(light: string, dark: string): string | null {
  if (!/^#[0-9a-f]{3,8}$/i.test(light) || !/^#[0-9a-f]{3,8}$/i.test(dark)) {
    return null;
  }
  const key = `${light.toLowerCase()}|${dark.toLowerCase()}`;
  const name = `tok-${createHash('sha1').update(key).digest('hex').slice(0, 8)}`;
  addExtrasCss(
    name,
    `.${name}{color:${light.toLowerCase()}}[data-theme="dark"] .${name}{color:${dark.toLowerCase()}}@media (prefers-color-scheme: dark){:root:not([data-theme]) .${name}{color:${dark.toLowerCase()}}}`,
  );
  return name;
}

function paintToken(node: HastNode): void {
  const style = node.properties?.['style'];
  if (typeof style === 'string') {
    const light = /--shiki-light:(#[0-9a-f]{3,8})/i.exec(style)?.[1];
    const dark = /--shiki-dark:(#[0-9a-f]{3,8})/i.exec(style)?.[1];
    delete node.properties?.['style'];
    if (light && dark) {
      const name = tokenClass(light, dark);
      if (name) {
        node.properties = {...node.properties, className: [name]};
      }
    }
  }
}

function paint(node: HastNode): void {
  paintToken(node);
  for (const child of node.children ?? []) {
    paint(child);
  }
}

async function highlighterFor(lang: string): Promise<Highlighter> {
  const engine = await highlighter();
  if (!loaded.has(lang)) {
    await engine.loadLanguage(lang as never);
    loaded.add(lang);
  }
  return engine;
}

function rawLanguage(code: HastNode): string {
  const classes = classList(code);
  return (
    classes
      .find(name => name.startsWith('language-'))
      ?.slice('language-'.length) ?? ''
  );
}

/** 把 `pre > code` 的文本换成带 class 的高亮节点。不认识的语言保持原样。 */
export async function highlightCode(pre: HastNode): Promise<void> {
  const code = (pre.children ?? []).find(
    child => child.type === 'element' && child.tagName === 'code',
  );
  if (!code) {
    return;
  }
  const raw = rawLanguage(code);
  const lang = codeLanguage(raw);
  if (!lang || SKIPPED.has(lang)) {
    return;
  }

  const source = textOf(code);
  try {
    const engine = await highlighterFor(lang);
    const tree = engine.codeToHast(source, {
      lang,
      themes: {light: 'github-light', dark: 'github-dark'},
      defaultColor: false,
    }) as unknown as HastNode;
    const highlighted = findCode(tree);
    if (!highlighted?.children) {
      return;
    }
    paint(highlighted);
    code.children = highlighted.children;
    code.properties = {className: [`language-${raw || lang}`]};
    if (pre.properties) {
      delete pre.properties['style'];
    }
  } catch {
    // 未知语言或语法包缺失：保留纯文本代码块
  }
}

function findCode(node: HastNode): HastNode | null {
  if (node.type === 'element' && node.tagName === 'code') {
    return node;
  }
  for (const child of node.children ?? []) {
    const found = findCode(child);
    if (found) {
      return found;
    }
  }
  return null;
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

export function rehypeHighlight() {
  return async (tree: HastNode) => {
    const blocks: HastNode[] = [];
    collect(tree);
    for (const pre of blocks) {
      await highlightCode(pre);
    }

    function collect(node: HastNode): void {
      if (node.type === 'element' && node.tagName === 'pre') {
        blocks.push(node);
        return;
      }
      for (const child of node.children ?? []) {
        collect(child);
      }
    }
  };
}
