import {fileURLToPath} from 'node:url';
import {defineConfig} from 'vitest/config';

const dompurifyShim = fileURLToPath(
  new URL('./src/lib/markdown/dompurify-shim.mjs', import.meta.url),
);

/**
 * Vitest 配置。
 *
 * - 默认 Node 环境（大多数是纯函数/数据层测试）；
 * - 需要 DOM 的测试文件用文件头注释声明：
 *     /** @vitest-environment jsdom *\/
 * - `@` 别名与 astro.config.mjs / tsconfig.json 保持一致。
 */
export default defineConfig({
  plugins: [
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
  resolve: {
    alias: {
      '@': fileURLToPath(new URL('./src', import.meta.url)),
    },
  },
  test: {
    include: ['tests/**/*.test.ts'],
    environment: 'node',
    restoreMocks: true,
    clearMocks: true,
    server: {deps: {inline: ['mermaid']}},
    // 固定时区：时间相关的断言必须与运行机器的时区无关。
    env: {
      TZ: 'UTC',
    },
  },
});
