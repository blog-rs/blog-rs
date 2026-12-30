// @vitest-environment jsdom
import {expect, it, vi} from 'vitest';
import {enhanceMermaid} from '@/lib/markdown/mermaid-client';

const RENDERED_SVG = [
  '<svg xmlns="http://www.w3.org/2000/svg" onload="bad()">',
  '<style>@import url("https://evil.example/x.css"); .node rect { fill: url(https://evil.example/pixel.png); } .edge { stroke: url(#arrowhead); }</style>',
  '<foreignObject><div style="background: url(https://evil.example/bg.png)"><span>Label</span><img src="x"/></div></foreignObject>',
  '<image href="x"/>',
  '</svg>',
].join('');

vi.mock('mermaid', () => ({
  default: {
    initialize: vi.fn(),
    render: async () => ({svg: RENDERED_SVG}),
  },
}));

function figure(): HTMLElement {
  const scope = document.createElement('div');
  scope.innerHTML =
    '<figure data-mermaid-source="graph"><div class="mermaid-slot"></div></figure>';
  return scope;
}

it('keeps diagram labels without loading embedded HTML or SVG images', async () => {
  const scope = figure();
  await enhanceMermaid(scope);
  expect(scope.querySelector('svg')?.textContent).toContain('Label');
  expect(scope.querySelector('img, image, [onload]')).toBeNull();
});

it('strips style rules that reach outside the diagram but keeps fragment references', async () => {
  const scope = figure();
  await enhanceMermaid(scope);
  const css = scope.querySelector('style')?.textContent ?? '';
  expect(css).not.toContain('@import');
  expect(css).not.toContain('evil.example');
  expect(css).toContain('url(#arrowhead)');
  const inline = scope.querySelector('[style]')?.getAttribute('style') ?? '';
  expect(inline).not.toContain('evil.example');
});
