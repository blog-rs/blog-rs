/** 主题初始化：在解析阶段尽早设置 <html data-theme>，避免暗色模式闪烁（FOUC）。
 *
 * 为什么是外部文件而不是内联 <script>：
 *   CSP 要求 script-src 不含 'unsafe-inline'（见 gateway-design.md §5），
 *   设计文档 §10.1 明确要求主题初始化必须用 nonce 或外部小文件。
 *   这里选择外部小文件 + defer，代价是极少数情况下可能出现一次闪烁。
 *
 * 存储键：blog-theme = light | dark | system（默认 system）
 */
(() => {
  try {
    const stored = localStorage.getItem('blog-theme');
    const mode = stored === 'light' || stored === 'dark' ? stored : 'system';
    const dark =
      mode === 'dark' ||
      (mode === 'system' &&
        window.matchMedia &&
        window.matchMedia('(prefers-color-scheme: dark)').matches);

    // 「跟随系统」不写 data-theme，让 CSS 的 prefers-color-scheme 回退接管；
    // 只有显式选择才写死，这样禁用 JS 的用户也能得到正确的主题。
    if (mode === 'system') {
      document.documentElement.removeAttribute('data-theme');
      document.documentElement.setAttribute('data-theme-mode', 'system');
    } else {
      document.documentElement.setAttribute(
        'data-theme',
        dark ? 'dark' : 'light',
      );
      document.documentElement.setAttribute('data-theme-mode', mode);
    }

    if (dark) {
      document.documentElement.style.colorScheme = 'dark';
    } else {
      document.documentElement.style.colorScheme = 'light';
    }
  } catch (error) {
    // localStorage 被禁用时静默降级为系统主题。
  }
})();
