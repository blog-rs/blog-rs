// @vitest-environment jsdom
import {afterEach, expect, test, vi} from 'vitest';
import {enhanceCodeCopy} from '@/scripts/code-copy';

afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
  document.body.replaceChildren();
});

test('clipboard denial leaves code selected and provides a manual copy instruction', async () => {
  vi.stubGlobal('navigator', {
    clipboard: {writeText: vi.fn().mockRejectedValue(new Error('denied'))},
  });
  document.body.innerHTML =
    '<div class="code-window"><pre>const ok = true;</pre><button data-code-copy data-copy-label="复制" data-copied-label="已复制"><span data-code-copy-label>复制</span></button></div>';
  enhanceCodeCopy();
  const button = document.querySelector('button')!;
  button.click();
  await vi.waitFor(
    () => expect(getSelection()?.toString()).toBe('const ok = true;'),
    {timeout: 300},
  );
  expect(button.getAttribute('aria-label')).toMatch(/手动|manually/);
  expect(button.classList.contains('is-copied')).toBe(false);
});
