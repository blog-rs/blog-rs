/**
 * 主题切换（渐进增强，零依赖）。
 *
 * 为什么不用 Vue 小岛：
 * Astro 的 `client:*` 岛屿会把注水运行时**内联**进 HTML，而网关注入的 CSP 是
 * `script-src 'self'`（gateway-design.md §5，明确不写 'unsafe-inline'），
 * 内联脚本会被浏览器直接拦掉，岛屿根本无法启动。
 *
 * 改成由 Astro 处理的 `<script>`（会被打包成 `/_astro/*.js` 外部文件）之后：
 * - 公共页不含任何内联脚本，CSP 可以收到最紧；
 * - 这段代码 gzip 后不到 1 KB；
 * - 禁用 JS 时按钮不生效，但主题仍由 CSS 的 prefers-color-scheme 回退接管。
 *
 * 按钮由 SiteHeader 服务端渲染，文案来自 i18n，这里只负责行为。
 */

type ThemeMode = 'light' | 'dark' | 'system';

const STORAGE_KEY = 'blog-theme';
const MODES: ThemeMode[] = ['light', 'dark', 'system'];

function readStoredMode(): ThemeMode {
  try {
    const stored = localStorage.getItem(STORAGE_KEY);
    if (stored === 'light' || stored === 'dark' || stored === 'system') {
      return stored;
    }
  } catch {
    // 隐私模式：忽略
  }
  return 'system';
}

function applyMode(mode: ThemeMode): void {
  const root = document.documentElement;
  if (mode === 'system') {
    root.removeAttribute('data-theme');
    root.setAttribute('data-theme-mode', 'system');
    root.style.colorScheme = window.matchMedia('(prefers-color-scheme: dark)')
      .matches
      ? 'dark'
      : 'light';
  } else {
    root.setAttribute('data-theme', mode);
    root.setAttribute('data-theme-mode', mode);
    root.style.colorScheme = mode;
  }
  try {
    localStorage.setItem(STORAGE_KEY, mode);
  } catch {
    // 忽略
  }
}

function setupToggle(container: HTMLElement): void {
  const buttons = Array.from(
    container.querySelectorAll<HTMLButtonElement>('[data-theme-option]'),
  );

  const sync = (mode: ThemeMode): void => {
    for (const button of buttons) {
      const isActive = button.dataset['themeOption'] === mode;
      button.setAttribute('aria-pressed', String(isActive));
      button.classList.toggle('theme-toggle__button--active', isActive);
    }
  };

  const initial = readStoredMode();
  applyMode(initial);
  sync(initial);

  for (const button of buttons) {
    button.addEventListener('click', () => {
      const mode = button.dataset['themeOption'] as ThemeMode | undefined;
      if (!mode || !MODES.includes(mode)) {
        return;
      }
      applyMode(mode);
      sync(mode);
    });
  }

  // 「跟随系统」时，系统主题变化要实时生效。
  window
    .matchMedia('(prefers-color-scheme: dark)')
    .addEventListener('change', () => {
      if (readStoredMode() === 'system') {
        applyMode('system');
      }
    });
}

for (const container of document.querySelectorAll<HTMLElement>(
  '[data-theme-toggle]',
)) {
  setupToggle(container);
}
