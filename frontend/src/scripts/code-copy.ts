/**
 * 代码窗口的复制按钮。
 *
 * 按钮由构建期 Markdown 管线渲染，默认 `hidden`。
 * 这段脚本由 Astro 打包成外部文件（CSP 不允许内联脚本），
 * 只负责把按钮显示出来并写入剪贴板。禁用 JavaScript 时按钮保持隐藏。
 */

function textToCopy(window: Element): string {
  return (window.querySelector('pre')?.textContent ?? '').replace(/\n$/, '');
}

async function writeClipboard(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    const area = document.createElement('textarea');
    area.value = text;
    area.setAttribute('readonly', '');
    area.style.position = 'fixed';
    area.style.left = '-9999px';
    document.body.append(area);
    area.select();
    let ok = false;
    try {
      ok = document.execCommand('copy');
    } catch {
      // 旧浏览器拒绝 execCommand 时保持失败
    }
    area.remove();
    return ok;
  }
}

const resetTimers = new WeakMap<HTMLButtonElement, number>();

function flashCopied(button: HTMLButtonElement): void {
  const copyLabel = button.getAttribute('data-copy-label') ?? '';
  const copiedLabel = button.getAttribute('data-copied-label') ?? copyLabel;
  const label = button.querySelector('[data-code-copy-label]');
  const previous = resetTimers.get(button);
  if (previous !== undefined) {
    window.clearTimeout(previous);
  }

  if (label) {
    label.textContent = copiedLabel;
  }
  button.setAttribute('aria-label', copiedLabel);
  button.classList.add('is-copied');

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
      void writeClipboard(textToCopy(window)).then(ok => {
        if (ok) {
          flashCopied(node);
        }
      });
    });
  }
}

if (typeof document !== 'undefined') {
  enhanceCodeCopy();
}
