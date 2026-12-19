// The Astro integration and its Vite renderer may load separate copies of this module.
const key = Symbol.for('blog.markdownExtrasCss');
/** @type {Map<string, string>} */
const rules = (globalThis[key] ??= new Map());

/** @param {string} name @param {string} css */
export function addExtrasCss(name, css) {
  const value = css.trim();
  if (value) {
    rules.set(name, value);
  }
}

export function clearExtrasCss() {
  rules.clear();
}

export function extrasCss() {
  return (
    [...rules.entries()]
      .sort(([left], [right]) => left.localeCompare(right))
      .map(([, css]) => css)
      .join('\n') + '\n'
  );
}
