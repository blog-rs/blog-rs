// @ts-check
import {defineConfig} from 'astro/config';
import vue from '@astrojs/vue';
import tailwindcss from '@tailwindcss/vite';
import {fileURLToPath} from 'node:url';

import {resolveDevProxy, resolveSiteUrl} from './src/lib/config/build-env.mjs';
import {markdownExtras} from './src/integrations/markdown-extras.mjs';

const dompurifyShim = fileURLToPath(
  new URL('./src/lib/markdown/dompurify-shim.mjs', import.meta.url),
);

const site = resolveSiteUrl();
const devProxy = resolveDevProxy();

/**
 * Astro 配置。
 *
 * 关键约束（来自 frontend-design.md §3、§10、§11）：
 * - `output: 'static'`：构建产物是纯静态目录，不依赖 Node 运行时；
 * - 公共内容从同源 API 加载，后台通过 Vue 挂载；
 * - 不做 SSR：`/api` 由网关同源反代，构建期抓取在 Node 里完成；
 * - 不引用第三方 CDN 或在线字体。顶部导航的图标字体由本站提供（CSP 由网关注入）。
 */
export default defineConfig({
  site,
  output: 'static',

  // URL 尾斜杠交给网关处理，构建侧两者都能匹配。
  trailingSlash: 'ignore',

  build: {
    // 目录形式输出（/articles/foo/index.html），任何静态服务器都能直接服务。
    format: 'directory',
    // 禁止内联样式表：网关注入的 CSP 是 `style-src 'self'`（不含 'unsafe-inline'），
    // 任何 <style> 内联块都会被浏览器拦掉，所以样式必须全部走外部文件。
    inlineStylesheets: 'never',
  },

  // 默认语言 zh-CN 不带前缀，英文走 /en/*；<html lang> 与之保持一致。
  i18n: {
    defaultLocale: 'zh-CN',
    locales: ['zh-CN', 'en'],
    routing: {
      prefixDefaultLocale: false,
      redirectToDefaultLocale: false,
    },
  },

  integrations: [markdownExtras(), vue()],

  vite: {
    plugins: [
      tailwindcss(),
      {
        name: 'dompurify-shim',
        enforce: 'pre',
        resolveId(source, importer) {
          if (source !== 'dompurify') {
            return null;
          }
          if (importer?.includes('dompurify-shim')) {
            return null;
          }
          if (importer?.includes('mermaid')) {
            return dompurifyShim;
          }
          return null;
        },
      },
    ],
    build: {
      // 0 = 任何脚本都不内联。
      // Astro 默认会把小于 4 KB 的页面脚本内联成 <script>…</script>，
      // 而 CSP 是 `script-src 'self'`（gateway-design.md §5 明确不写 'unsafe-inline'），
      // 内联脚本会被直接拦掉，交互会整体失效。
      assetsInlineLimit: 0,
    },
    resolve: {
      alias: {
        '@': fileURLToPath(new URL('./src', import.meta.url)),
      },
    },
    ssr: {
      // Dev SSR must run Mermaid through the DOMPurify adapter.
      noExternal: ['mermaid'],
      external: ['shiki', 'katex', 'jsdom'],
    },
    environments: {
      // Astro builds static routes in a separate Vite environment.
      prerender: {
        resolve: {
          noExternal: ['mermaid'],
          external: ['shiki', 'katex', 'jsdom'],
        },
      },
    },
    server: {
      // 开发期把 /api 代理到 mock 或真实后端，保证与生产同源的行为一致。
      proxy: {
        '/api': {
          target: devProxy,
          changeOrigin: false,
        },
      },
    },
  },

  // 开发工具条会注入额外脚本，与 CSP 收紧的目标冲突，关闭。
  devToolbar: {enabled: false},
});
