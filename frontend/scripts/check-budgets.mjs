#!/usr/bin/env node
/** Counts gzip bytes for each page's static and deferred JS graphs and stylesheets. */
import {existsSync, readFileSync, readdirSync} from 'node:fs';
import {
  basename,
  dirname,
  isAbsolute,
  join,
  relative,
  resolve,
  sep,
} from 'node:path';
import {fileURLToPath} from 'node:url';
import {gzipSync} from 'node:zlib';
import {init, parse} from 'es-module-lexer';

const distDir = fileURLToPath(new URL('../dist/', import.meta.url));
const budgets = {
  publicJs: 30,
  publicCss: 20,
  publicLazyJs: 300,
  // 公式与图表是「打开页面后后台静默加载」的重型库（KaTeX + Mermaid），
  // 单独计量：首屏与普通延迟加载仍受上面的严格预算约束。
  publicEnhancementJs: 2200,
  adminJs: 250,
  adminLazyJs: 60,
};
const labels = {
  publicJs: '公共页首屏 JS',
  publicCss: '公共页首屏 CSS',
  publicLazyJs: '公共页延迟加载 JS',
  publicEnhancementJs: '公共页按需增强 JS（公式/图表）',
  adminJs: '后台首屏 JS',
  adminLazyJs: '后台延迟加载 JS',
};
const sizeCache = new Map();
const importsCache = new Map();

function* htmlFiles(directory) {
  for (const entry of readdirSync(directory, {withFileTypes: true})) {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) {
      yield* htmlFiles(path);
    } else if (entry.name.endsWith('.html')) {
      yield path;
    }
  }
}

function gzipBytes(file) {
  if (!sizeCache.has(file)) {
    sizeCache.set(file, gzipSync(readFileSync(file)).length);
  }
  return sizeCache.get(file);
}

function localFile(directory, asset) {
  const path = resolve(directory, asset.split(/[?#]/, 1)[0]);
  const relativePath = relative(distDir, path);
  if (relativePath.split(sep)[0] === '..' || isAbsolute(relativePath)) {
    throw new Error(`资源位于构建目录外：${asset}`);
  }
  return path;
}

function assetsFor(html) {
  const urls = new Set();
  for (const [tag] of html.matchAll(/<(?:script|link)\b[^>]+>/g)) {
    const isScript = tag.startsWith('<script');
    const isAssetLink = /\brel="(?:stylesheet|modulepreload)"/.test(tag);
    if (!isScript && !isAssetLink) {
      continue;
    }
    const href = (isScript ? /\bsrc="([^"]+)"/ : /\bhref="([^"]+)"/).exec(
      tag,
    )?.[1];
    if (href?.startsWith('/') && !href.startsWith('//')) {
      urls.add(localFile(distDir, href.slice(1)));
    }
  }
  return urls;
}

function importsOf(file) {
  const cached = importsCache.get(file);
  if (cached) {
    return cached;
  }
  const code = readFileSync(file, 'utf8');
  const [imports] = parse(code, file);
  const edges = [];
  for (const entry of imports) {
    // Rolldown also emits dynamic imports using template literals.
    const raw = code.slice(entry.start, entry.end);
    const lazy = entry.type === 'dynamic';
    const specifier =
      entry.specifier ??
      (lazy && /^`[^`$]+`$/.test(raw) ? raw.slice(1, -1) : null);
    if (!specifier || !/^(?:\.\.?\/|\/(?!\/))/.test(specifier)) {
      continue;
    }
    if (!/\.(?:m?js)(?:[?#]|$)/.test(specifier)) {
      continue;
    }
    const path = specifier.startsWith('/')
      ? localFile(distDir, specifier.slice(1))
      : localFile(dirname(file), specifier);
    edges.push({path, lazy});
  }
  importsCache.set(file, edges);
  return edges;
}

function dependencyGraph(entries, includeLazy) {
  const seen = new Set(entries);
  for (const file of seen) {
    for (const edge of importsOf(file)) {
      if (includeLazy || !edge.lazy) {
        seen.add(edge.path);
      }
    }
  }
  return seen;
}

/**
 * 从若干根模块出发求闭包。
 *
 * `skip` 用来**截断回边**：动态 chunk 会静态回引入口 chunk（共享工具函数），
 * 若不截断，沿着这条边会走回入口并再次展开所有动态导入，导致分类失真。
 */
function closure(roots, {includeLazy = true, skip = new Set()} = {}) {
  const seen = new Set();
  const stack = [...roots];
  while (stack.length > 0) {
    const file = stack.pop();
    if (file === undefined || seen.has(file) || skip.has(file)) {
      continue;
    }
    seen.add(file);
    for (const edge of importsOf(file)) {
      if (includeLazy || !edge.lazy) {
        stack.push(edge.path);
      }
    }
  }
  return seen;
}

function kb(files) {
  return [...files].reduce((total, file) => total + gzipBytes(file), 0) / 1024;
}

function check() {
  const pages = [];
  for (const file of htmlFiles(distDir)) {
    const page = relative(distDir, file);
    const assets = [...assetsFor(readFileSync(file, 'utf8'))];
    const js = assets.filter(asset => /\.m?js$/.test(asset));
    const initial = dependencyGraph(js, false);
    // 由 math-client / mermaid-client 动态引入的整棵子树算「按需增强」，
    // 从普通延迟加载里剥离，避免重型图形库掩盖真正的回归。
    const enhancementRoots = new Set();
    for (const file of js) {
      for (const edge of importsOf(file)) {
        if (
          edge.lazy &&
          /^(?:math-client|mermaid-client)\b/i.test(basename(edge.path))
        ) {
          enhancementRoots.add(edge.path);
        }
      }
    }
    const enhancement = closure(enhancementRoots, {
      includeLazy: true,
      skip: initial,
    });
    const deferred = [...dependencyGraph(js, true)].filter(
      asset => !initial.has(asset) && !enhancement.has(asset),
    );
    pages.push({
      page,
      admin: page.split(sep)[0] === 'admin',
      jsKb: kb(initial),
      cssKb: kb(assets.filter(asset => asset.endsWith('.css'))),
      lazyJsKb: kb(deferred),
      enhancementKb: kb(enhancement),
    });
  }
  if (!pages.some(page => !page.admin)) {
    throw new Error('没有解析到任何公共页面。');
  }

  const checks = {
    publicJs: [false, 'jsKb'],
    publicCss: [false, 'cssKb'],
    publicLazyJs: [false, 'lazyJsKb'],
    publicEnhancementJs: [false, 'enhancementKb'],
    adminJs: [true, 'jsKb'],
    adminLazyJs: [true, 'lazyJsKb'],
  };
  const asJson = process.argv.includes('--json');
  if (asJson) {
    console.log(JSON.stringify({budgets, pages}, null, 2));
  }
  for (const [key, [admin, metric]] of Object.entries(checks)) {
    const peak = pages
      .filter(page => page.admin === admin)
      .reduce((max, page) => (page[metric] > max[metric] ? page : max), {
        [metric]: 0,
        page: '-',
      });
    if (!asJson) {
      console.log(
        `[budget] ${labels[key]}：${peak[metric].toFixed(2)} KB（${peak.page}）预算 ≤ ${budgets[key]} KB`,
      );
    }
    if (peak[metric] > budgets[key]) {
      console.error(`[budget] ✗ ${labels[key]}超标：${peak.page}`);
      process.exitCode = 1;
    }
  }
  if (!asJson && !process.exitCode) {
    console.log('[budget] ✓ 体积预算全部达标');
  }
}

try {
  if (!existsSync(distDir)) {
    throw new Error('找不到 dist/，请先运行 pnpm build。');
  }
  await init;
  check();
} catch (error) {
  console.error(`[budget] ✗ ${error.message}`);
  process.exitCode = 1;
}
