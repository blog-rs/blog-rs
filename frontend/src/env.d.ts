/// <reference types="astro/client" />

/**
 * 全局类型补充。
 *
 * 为什么需要这个文件：
 * - `vite` 不是本工程的直接依赖（由 Astro 带入），所以在 tsconfig 的 `types` 里写
 *   `"vite/client"` 会报 TS2688（无法从项目根解析）。Astro 的 `astro/client` 才是
 *   正确的入口，它同时声明了 `ImportMeta.env`（`import.meta.env.DEV` 等）与静态资源模块。
 * - `.vue` 的类型检查由 `vue-tsc` 负责（`pnpm typecheck` 会依次跑 astro check + vue-tsc），
 *   因为 `astro check` 只覆盖 `.astro` 与 `.ts`，对 `.vue` 是完全空转的。
 */

declare namespace App {
  interface Locals {
    /** 预留：后台若将来改为 SSR，可在这里放会话信息。当前为纯静态产物，未使用。 */
    readonly requestId?: string;
  }
}
