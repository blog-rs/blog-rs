// @vitest-environment jsdom
import {expect, it, vi} from 'vitest';
import {enhanceMermaid} from '@/lib/markdown/mermaid-client';

vi.mock('mermaid', () => ({
  default: {
    initialize: vi.fn(),
    render: async () => ({
      svg: '<svg xmlns="http://www.w3.org/2000/svg" onload="bad()"><foreignObject><div><span>Label</span><img src="x"/></div></foreignObject><image href="x"/></svg>',
    }),
  },
}));

it('keeps diagram labels without loading embedded HTML or SVG images', async () => {
  const scope = document.createElement('div');
  scope.innerHTML =
    '<figure data-mermaid-source="graph"><div class="mermaid-slot"></div></figure>';
  await enhanceMermaid(scope);
  expect(scope.querySelector('svg')?.textContent).toContain('Label');
  expect(scope.querySelector('img, image, [onload]')).toBeNull();
});
