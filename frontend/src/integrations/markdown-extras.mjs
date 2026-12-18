import {writeFile} from 'node:fs/promises';
import {clearExtrasCss, extrasCss} from '../lib/markdown/extras-css.mjs';

const filename = 'markdown-extras.css';

/** @returns {import('astro').AstroIntegration} */
export function markdownExtras() {
  return {
    name: 'markdown-extras',
    hooks: {
      'astro:build:start': () => clearExtrasCss(),
      'astro:build:done': async ({dir}) => {
        await writeFile(new URL(filename, dir), extrasCss());
      },
      'astro:server:setup': ({server}) => {
        clearExtrasCss();
        server.middlewares.use(`/${filename}`, (_request, response) => {
          response.setHeader('Content-Type', 'text/css; charset=utf-8');
          response.setHeader('Cache-Control', 'no-store');
          response.end(extrasCss());
        });
      },
    },
  };
}
