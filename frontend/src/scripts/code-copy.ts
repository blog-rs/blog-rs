/**
 * 代码窗口的复制按钮。
 *
 * 按钮由构建期 Markdown 管线渲染，默认 `hidden`。
 * 这段脚本由 Astro 打包成外部文件（CSP 不允许内联脚本），
 * 只负责把按钮显示出来并写入剪贴板。禁用 JavaScript 时按钮保持隐藏。
 */

import {createTranslator, localeFromPath} from '@/i18n';

function textToCopy(window: Element): string {
  return (window.querySelector('pre')?.textContent ?? '').replace(/\n$/, '');
}

async function writeClipboard(codeWindow: Element): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(textToCopy(codeWindow));
    return true;
  } catch {
    const pre = codeWindow.querySelector('pre');
    if (pre && pre.isConnected) {
      const range = document.createRange();
      range.selectNodeContents(pre);
      const selection = window.getSelection();
      selection?.removeAllRanges();
      selection?.addRange(range);
    }
    return false;
  }
}

const resetTimers = new WeakMap<HTMLButtonElement, number>();

function flashResult(button: HTMLButtonElement, success: boolean): void {
  const copyLabel = button.getAttribute('data-copy-label') ?? '';
  const copiedLabel = success
    ? (button.getAttribute('data-copied-label') ?? copyLabel)
    : createTranslator(localeFromPath(location.pathname)).t(
        'common.copyFailed',
      );
  const label = button.querySelector('[data-code-copy-label]');
  const previous = resetTimers.get(button);
  if (previous !== undefined) {
    window.clearTimeout(previous);
  }

  if (label) {
    label.textContent = copiedLabel;
  }
  button.setAttribute('aria-label', copiedLabel);
  button.classList.toggle('is-copied', success);

  resetTimers.set(
    button,
    window.setTimeout(() => {
      if (label) {
        label.textContent = copyLabel;
      }
      button.setAttribute('aria-label', copyLabel);
      button.classList.remove('is-copied');
    }, 1600),
  );
}

/** 启用 `root` 里所有代码窗口的复制按钮。 */
export function enhanceCodeCopy(root: ParentNode = document): void {
  for (const node of root.querySelectorAll<HTMLButtonElement>(
    '[data-code-copy]',
  )) {
    if (node.dataset['codeCopyBound'] === 'true') {
      continue;
    }
    node.dataset['codeCopyBound'] = 'true';
    node.hidden = false;
    node.addEventListener('click', () => {
      const window = node.closest('.code-window');
      if (!window) {
        return;
      }
      void writeClipboard(window).then(ok => flashResult(node, ok));
    });
  }
}

if (typeof document !== 'undefined') {
  enhanceCodeCopy();
}
