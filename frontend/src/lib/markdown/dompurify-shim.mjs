/**
 * Mermaid 的 `import DOMPurify from 'dompurify'` 在 Node 里拿到的是工厂函数。
 * 只在 Mermaid 这条导入上换成这个垫片（见 astro / vitest 的 resolveId），
 * 垫片自己再导入真正的工厂，避免套娃。
 */
import createDOMPurify from 'dompurify';

function instance() {
  const create =
    typeof createDOMPurify === 'function'
      ? createDOMPurify
      : createDOMPurify.default;
  return create(globalThis.window ?? globalThis);
}

const api = {
  sanitize(dirty, config = {}) {
    const extraTags = Array.isArray(config.ADD_TAGS) ? config.ADD_TAGS : [];
    return instance().sanitize(dirty, {
      ...config,
      // Mermaid 把主题写在 SVG 里的 <style>。默认净化会删掉它，图就变成黑块。
      ADD_TAGS: [...new Set([...extraTags, 'style'])],
    });
  },
  addHook(...args) {
    return instance().addHook(...args);
  },
  removeHook(...args) {
    return instance().removeHook(...args);
  },
  isSupported: true,
};

export default api;
