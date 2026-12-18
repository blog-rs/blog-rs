/**
 * @vitest-environment jsdom
 */
import {afterEach, describe, expect, it, vi} from 'vitest';

import {enhanceCodeCopy} from '@/scripts/code-copy';

function mountWindow(): HTMLButtonElement {
  document.body.innerHTML = `
    <div class="code-window">
      <button
        type="button"
        hidden
        data-code-copy="true"
        data-copy-label="复制"
        data-copied-label="已复制"
        aria-label="复制"
      >
        <span data-code-copy-label="true">复制</span>
      </button>
      <pre><code>echo "Hello World!"\n</code></pre>
    </div>
  `;
  const button = document.querySelector('button');
  if (!button) {
    throw new Error('button missing');
  }
  return button;
}

describe('代码块复制', () => {
  afterEach(() => {
    document.body.innerHTML = '';
    vi.useRealTimers();
  });

  it('启用按钮，并复制去掉末尾换行的代码', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: {writeText},
    });

    const button = mountWindow();
    enhanceCodeCopy();
    expect(button.hidden).toBe(false);

    button.click();
    await Promise.resolve();
    await Promise.resolve();

    expect(writeText).toHaveBeenCalledWith('echo "Hello World!"');
    expect(button.querySelector('[data-code-copy-label]')?.textContent).toBe(
      '已复制',
    );
    expect(button.getAttribute('aria-label')).toBe('已复制');
  });
});
