import {defineConfig, devices} from '@playwright/test';

/**
 * Playwright 配置。
 *
 * 测试对象是**真实产物**：
 *   1. 先 `pnpm build` 产出 `dist/`（纯静态目录）；
 *   2. 用 `scripts/mock-api-server.mjs --static dist` 在**同一个 origin** 上
 *      同时提供静态文件与 `/api/**`（模拟生产里 Pingora 网关的同源部署）。
 *
 * 为什么必须同源：后端用 `SameSite=Strict` Cookie 并校验
 * `Origin` / `Sec-Fetch-Site: same-origin`（设计文档 §11），
 * 跨域跑测试根本登录不上，也测不出真实行为。
 *
 * 注意事项：
 * - mock 服务器有共享可变状态（创建文章、审批评论），因此串行执行（workers: 1）；
 * - 浏览器存放在工作区内的 `.playwright-browsers`（沙箱不允许写 ~/Library/Caches）。
 */
const PORT = Number(process.env['E2E_PORT'] ?? 4321);
const BASE_URL = `http://127.0.0.1:${PORT}`;

export default defineConfig({
  testDir: './e2e',
  fullyParallel: false,
  workers: 1,
  forbidOnly: Boolean(process.env['CI']),
  retries: process.env['CI'] ? 1 : 0,
  reporter: process.env['CI']
    ? [['list'], ['html', {open: 'never'}]]
    : [['list']],
  timeout: 30_000,
  expect: {timeout: 10_000},

  use: {
    baseURL: BASE_URL,
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
    locale: 'zh-CN',
    timezoneId: 'Asia/Shanghai',
  },

  projects: [
    {
      name: 'chromium',
      use: {
        ...devices['Desktop Chrome'],
        ...(process.env['PLAYWRIGHT_CHANNEL']
          ? {channel: process.env['PLAYWRIGHT_CHANNEL']}
          : {}),
      },
    },
  ],

  webServer: {
    command: `node scripts/mock-api-server.mjs --static dist --port ${PORT}`,
    url: `${BASE_URL}/healthz`,
    reuseExistingServer: false,
    timeout: 60_000,
    stdout: 'pipe',
    stderr: 'pipe',
  },
});
