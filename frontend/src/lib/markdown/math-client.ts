/**
 * KaTeX 数学公式的**浏览器端**增量渲染（按需 chunk）。
 *
 * 由 `scripts/public-app.ts` 在页面 load 之后的空闲回调里动态 import，
 * 因此首屏不下载它；文章里没有公式时甚至不会请求这个 chunk。
 *
 * 输出用 `output: 'mathml'`：KaTeX 的原生 MathML 不写内联 `style`，
 * 因此不会撞上网关的 `style-src 'self'`；浏览器自带 MathML 排版，也不需要额外 CSS。
 */
import katex from 'katex';

/** 把 `[data-tex]` 占位符替换为排版后的公式。 */
export function enhanceMath(scope: ParentNode): void {
  for (const element of scope.querySelectorAll<HTMLElement>('[data-tex]')) {
    if (element.dataset['rendered'] === 'true') {
      continue;
    }
    const tex = element.dataset['tex'] ?? '';
    if (!tex.trim()) {
      continue;
    }
    try {
      katex.render(tex, element, {
        displayMode: element.classList.contains('math-display'),
        output: 'mathml',
        throwOnError: false,
        strict: 'ignore',
      });
      element.dataset['rendered'] = 'true';
    } catch {
      // 解析失败时保留 `<code>` 形态的原文，不影响阅读
      element.textContent = tex;
    }
  }
}
