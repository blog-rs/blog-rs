import createDOMPurify from 'dompurify';
import {JSDOM} from 'jsdom';

// Parsing is isolated from the live rendering document. jsdom does not load resources or run scripts.
export const markupWindow = new JSDOM().window;
const sanitizer = createDOMPurify(markupWindow);
const resourceAttrs = ['style', 'href', 'xlink:href', 'src'];

export function cleanMathMarkup(markup: string): string | null {
  const clean = sanitizer.sanitize(markup, {
    USE_PROFILES: {mathMl: true},
    ADD_TAGS: ['semantics', 'annotation'],
    FORBID_ATTR: ['id', ...resourceAttrs],
  });
  return clean.startsWith('<math ') || clean.startsWith('<math>')
    ? clean
    : null;
}

export function cleanSvgMarkup(markup: string): string | null {
  const clean = sanitizer.sanitize(markup, {
    USE_PROFILES: {svg: true, svgFilters: true},
    FORBID_TAGS: [
      'style',
      'foreignObject',
      'image',
      'feImage',
      'a',
      'animate',
      'set',
    ],
    FORBID_ATTR: resourceAttrs,
  });
  return clean.startsWith('<svg ') ? clean : null;
}
