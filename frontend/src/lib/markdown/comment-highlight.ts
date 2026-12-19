import {createHighlighterCore} from 'shiki/core';
import {createJavaScriptRegexEngine} from 'shiki/engine/javascript';
import light from 'shiki/dist/themes/github-light.mjs';
import dark from 'shiki/dist/themes/github-dark.mjs';

import {codeLanguage} from './code-language';
import type {HastNode} from './code-window';

const languages = {
  bash: () => import('shiki/dist/langs/bash.mjs'),
  c: () => import('shiki/dist/langs/c.mjs'),
  cpp: () => import('shiki/dist/langs/cpp.mjs'),
  css: () => import('shiki/dist/langs/css.mjs'),
  diff: () => import('shiki/dist/langs/diff.mjs'),
  go: () => import('shiki/dist/langs/go.mjs'),
  html: () => import('shiki/dist/langs/html.mjs'),
  java: () => import('shiki/dist/langs/java.mjs'),
  javascript: () => import('shiki/dist/langs/javascript.mjs'),
  json: () => import('shiki/dist/langs/json.mjs'),
  jsx: () => import('shiki/dist/langs/jsx.mjs'),
  markdown: () => import('shiki/dist/langs/markdown.mjs'),
  python: () => import('shiki/dist/langs/python.mjs'),
  rust: () => import('shiki/dist/langs/rust.mjs'),
  sql: () => import('shiki/dist/langs/sql.mjs'),
  toml: () => import('shiki/dist/langs/toml.mjs'),
  tsx: () => import('shiki/dist/langs/tsx.mjs'),
  typescript: () => import('shiki/dist/langs/typescript.mjs'),
  yaml: () => import('shiki/dist/langs/yaml.mjs'),
};

type Language = keyof typeof languages;
let highlighter: ReturnType<typeof createHighlighterCore> | undefined;
const loaded = new Map<Language, Promise<void>>();

function tokenClass(
  theme: 'light' | 'dark',
  color: string | undefined,
): string {
  return color && /^#[a-f\d]{6}$/i.test(color)
    ? `comment-token-${theme}-${color.slice(1).toLowerCase()}`
    : '';
}

async function highlighterFor(lang: Language) {
  highlighter ??= createHighlighterCore({
    themes: [light, dark],
    langs: [],
    engine: createJavaScriptRegexEngine(),
  });
  const engine = await highlighter;
  let ready = loaded.get(lang);
  if (!ready) {
    ready = engine.loadLanguage(languages[lang]());
    loaded.set(lang, ready);
  }
  await ready;

  return engine;
}

export async function highlightCommentCode(
  source: string,
  language: string,
): Promise<HastNode[] | null> {
  const lang = codeLanguage(language) as Language;
  if (!Object.hasOwn(languages, lang)) {
    return null;
  }
  try {
    const engine = await highlighterFor(lang);
    const lines = engine.codeToTokensWithThemes(source, {
      lang,
      themes: {light: light.name, dark: dark.name},
    });
    const nodes: HastNode[] = [];
    for (const [index, line] of lines.entries()) {
      if (index) {
        nodes.push({type: 'text', value: '\n'});
      }
      for (const token of line) {
        const colors = [
          tokenClass('light', token.variants['light']?.color),
          tokenClass('dark', token.variants['dark']?.color),
        ].filter(Boolean);
        const text: HastNode = {type: 'text', value: token.content};
        nodes.push(
          colors.length
            ? {
                type: 'element',
                tagName: 'span',
                properties: {className: [...colors, 'comment-syntax-token']},
                children: [text],
              }
            : text,
        );
      }
    }
    return nodes;
  } catch {
    // An unavailable grammar must not hide the code.
    return null;
  }
}
