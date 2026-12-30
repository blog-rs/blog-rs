# 个人博客前端

> **blog-rs 采用源码可用（Source Available）许可证，不是开源软件。**
> 项目采用 [MIT + NO CLAUDE 许可证（MITNC-1.0）](LICENSE)。第 2 条明确排除 Anthropic 及其关联方，因此不符合 [OSI 开源定义第 5 条](https://opensource.org/osd)。第三方组件和素材保留各自的许可证。

Astro 7、Vue 3、Tailwind CSS 4 和 TypeScript 的博客前端。构建产物可由静态服务器提供。
浏览器通过同源 API 加载公共内容；RSS 和预生成的站外确认页可直接访问。

- 设计基线：[`frontend-design.md`](https://github.com/blog-rs/docs/blob/dev/frontend/frontend-design.md)｜AI 提示词：[`frontend-ai-prompt.md`](https://github.com/blog-rs/docs/blob/dev/frontend/frontend-ai-prompt.md)
- 接口契约（后端副本）：[`API.md`](API.md)、[`openapi.json`](openapi.json)
- [网关设计](https://github.com/blog-rs/docs/blob/dev/frontend/gateway-design.md)｜[Helm 部署和本地 k3s 验证](https://github.com/blog-rs/helm-charts/blob/dev/charts/blog/README.md)

> ⚠️ **先读这两节**：[环境要求](#环境要求很重要)（Node 的选择会直接决定能否构建）、
> [与设计文档的偏离](#与设计文档的偏离必读)。后者列出的是与设计文档**不一致但经过论证**的地方。

---

## 交付范围

| 阶段 | 内容 | 状态 |
|---|---|---|
| ① | 工程骨架：Astro/Tailwind/TS/ESLint 配置、i18n、布局、样式系统、亮暗模式 | ✅ |
| ② | API 客户端：`apiFetch`、单飞刷新、CSRF、游标分页、`problem.type` 映射 | ✅ |
| ③ | 公共站点：首页/列表/详情/分类/独立页/归档/搜索/RSS/sitemap/404 + 浏览器端 Markdown 渲染 | ✅ |
| ④ | 管理后台第一批：登录 + 2FA、文章编辑与定时发布、评论审批 | ✅ |
| ⑤ | 管理后台第二批：媒体、分类、页面、用户与权限、设置、审计、个人资料 | ✅ |
| ⑥ | SEO / 可访问性 / 性能收敛 + CI + 体积预算 | ✅ |

页面数量随公开内容、分页和外链确认页增长，构建日志会报告总数。首屏和延迟加载的体积可用 `pnpm check:budgets` 查看。

---

## 环境要求（很重要）

| 项 | 要求 | 说明 |
|---|---|---|
| Node | **系统安装的 Node ≥ 22**（本机实测 v26.10.0 / v24 皆可） | 见下方警告 |
| pnpm | 10+（本机实测 11.7.0） | 也可用 `corepack enable pnpm` |
| 包源 | `https://registry.npmmirror.com`（已写入 `.npmrc`） | 不要改回 npmjs |

### ⚠️ 不要用 DSH 自带的那个 Node 跑构建

`~/.dsh/dsh-runtimes/.../node/bin/node` 是**带 Team ID 的硬运行时签名**，
它无法 `dlopen` 只有 ad-hoc（linker-signed）签名的原生模块，会报：

```
Cannot find module '@rolldown/binding-darwin-arm64'
Error: Cannot find native binding
```

Astro 7 使用 rolldown-vite，lightningcss 也是原生模块，因此构建、测试、Lint 都必须用
**系统 Node**。把系统 Node 放到 PATH 最前面即可：

```bash
export PATH=/opt/homebrew/bin:$PATH      # macOS Homebrew
node -v                                   # 确认不是 ~/.dsh 里的那个
```

（这只影响本机的开发环境；CI 上用标准 `actions/setup-node` 没有这个问题。）

### 安装依赖

```bash
pnpm install                # 首次可能较慢：镜像对大体积原生二进制约 10–30 KB/s
```

`.npmrc` 里已经做了两处必要设置，**不要删**：

- `cache-dir` / `state-dir` / `store-dir` 指向仓库内（`.pnpm-cache` 等）：
  受限沙箱里 `~/Library/Caches/pnpm` 不可写，否则每次安装都要重下 200–300 秒一份的 packument，
  且 `--offline` 永远不可用；
- `fetch-timeout=1800000`：镜像对 4.6 MB 的 packument（astro、tailwindcss）需要约 65 秒，
  默认 60 秒超时会让整次安装被中止。

---

## 快速开始

```bash
# 在 frontend/ 下运行。终端 A 启动 mock API，供公共站和后台读取
pnpm mock:api

# 终端 B 启动 Astro。fixtures 用于构建期取数，浏览器请求 /api 时由 Astro 代理到 mock
BLOG_DATA_SOURCE=fixtures BLOG_ENV=dev pnpm dev
# 后台入口 http://localhost:4321/admin/login
#   账号：admin / admin-password（无 2FA）、twofa / twofa-password（验证码 123456）、
#         reader / reader-password（权限受限）

# 构建纯静态产物
BLOG_DATA_SOURCE=fixtures BLOG_ENV=ci pnpm build      # → dist/
pnpm check:budgets                                    # 体积预算

# 停止占用 4321 的 dev 服务后，以同一 origin 提供静态文件和 API
node scripts/mock-api-server.mjs --static dist --port 4321
```

### 一键自检

```bash
pnpm verify      # lint → typecheck → test → build → 体积预算
pnpm e2e         # Playwright：公共站 + 后台 + axe（需要先 pnpm build）
```

---

## 环境变量

完整清单见 [`.env.example`](.env.example)。生产构建**必填**的两个：

| 变量 | 作用 |
|---|---|
| `BLOG_SITE_URL` | 站点对外地址（canonical / hreflang / OG / sitemap / RSS） |
| `BLOG_API_ORIGIN` | 构建期抓取的绝对地址（同源部署时也可用 `BLOG_SITE_URL`） |

关键闸门：

| 变量 | 默认 | 行为 |
|---|---|---|
| `BLOG_DATA_SOURCE` | `api` | `fixtures` 必须显式开启；`api` 抓不到后端 → **构建失败**（绝不产出空站点） |
| `BLOG_ENV` | `dev` | `dev` \| `ci` \| `prod` |
| `BLOG_FIXTURES_MAX_ENV` | `ci` | `fixtures` 在更高环境级别下**直接抛错**，防止样例数据发上线 |
| `BLOG_CI_TOKEN` | 未配置 | 构建进程专用的 64 位十六进制随机凭证。启用时须显式设置 `BLOG_API_ORIGIN`。参见[配额配置](../README.md#自动构建的独立读取配额) |
| `BLOG_ALLOW_EMPTY_SITE` | `false` | 默认拒绝构建「0 文章 + 0 页面」的空站点 |

---

## 常用命令

| 命令 | 说明 |
|---|---|
| `pnpm dev` | 开发服务器（`/api` 代理到 `BLOG_DEV_API_PROXY`） |
| `pnpm build` | 产出纯静态 `dist/` |
| `pnpm preview` | Astro 预览服务器（仅本地检查用） |
| `pnpm typecheck` | `astro check` **+** `vue-tsc --noEmit`（见下方说明） |
| `pnpm lint` | ESLint 9 flat config（`.astro` / `.vue` / `.ts`） |
| `pnpm format` | Prettier（含 `prettier-plugin-astro`） |
| `pnpm test` | Vitest 单测（含 §7 的 5 条不可跳过用例） |
| `pnpm e2e` | Playwright + axe |
| `pnpm check:budgets` | 体积预算（gzip，超标即失败） |
| `pnpm check:api-copy` | 校验 `API.md` / `openapi.json` 与后端逐字节一致（`--update` 重新复制） |
| `pnpm gen:api-types` | 由 `openapi.json` 重新生成 `src/lib/api/schema.gen.ts` |
| `pnpm mock:api` | 启动 mock 后端（`--api-only` / `--static dist`） |

---

## 目录结构（实际）

```
frontend/
├── astro.config.mjs            # 静态输出、i18n、Tailwind、/api 代理、assetsInlineLimit=0
├── eslint.config.js            # ESLint 9 flat config
├── playwright.config.ts        # E2E：静态产物 + 同源 mock 后端
├── vitest.config.ts            # 单测（TZ 固定为 UTC）
├── fixtures/                   # 样例数据（公共站与 mock 后端共用同一份）
├── scripts/
│   ├── mock-api-server.mjs     # 按 API.md 实现的 mock 后端（Cookie/CSRF/游标/refresh 轮换）
│   ├── check-budgets.mjs       # 体积预算
│   └── check-api-copy.mjs      # 契约副本一致性
├── src/
│   ├── pages/                  # [...language] 生成根路径和 /en/*，后台独立
│   │   └── admin/[...section].astro   # 后台所有入口的 HTML 壳
│   ├── layouts/                # BaseLayout / BlogLayout / AdminLayout
│   ├── components/             # 展示组件（服务端渲染、零 JS）+ views/（页面级组合）
│   ├── scripts/                # 公共页的渐进增强脚本（主题切换、搜索）
│   ├── islands/admin/          # Vue 3 后台 SPA
│   ├── lib/
│   │   ├── api/                # apiFetch、单飞刷新、CSRF、游标、契约类型
│   │   ├── admin/              # 后台路由表
│   │   ├── config/             # 构建期环境解析
│   │   ├── content/            # 内容源（api / fixtures）、构建期分页枚举
│   │   ├── datetime/           # *_local 优先的时间渲染
│   │   ├── format/             # 阅读时长
│   │   ├── markdown/           # 构建期渲染 + 白名单清洗；后台预览渲染器
│   │   ├── pages/              # 路由层的数据加载
│   │   └── problem/            # problem.type → i18n key
│   ├── i18n/                   # locales.ts（无 JSON）+ zh-CN/en 四个命名空间
│   └── styles/global.css       # Tailwind 4 CSS-first + 设计令牌 + prose
├── tests/                      # Vitest
├── e2e/                        # Playwright（public / admin）
└── .github/workflows/          # ci.yml（质量门禁）+ rebuild.yml（真实后端定时/事件重建）
```

---

## 架构上的关键决策

### 1. CSP 是硬约束，它反过来决定了「公共页不用岛屿」

网关注入的 CSP 是 `script-src 'self'`（[`gateway-design.md`](https://github.com/blog-rs/docs/blob/dev/frontend/gateway-design.md) §5，**不含 `'unsafe-inline'`**，也没有 hash 白名单）。
而 Astro 的 `client:*` 岛屿会把注水运行时**内联**进 HTML —— 在生产会被浏览器直接拦掉。

因此：

- 公共页的交互（主题切换、搜索）改为 **Astro 处理的 `<script>`**，它们会被打包成
  `/_astro/*.js` 外部文件，首屏资源受体积预算约束；
- 后台 SPA 同样用「处理的 `<script>` + 手动 `createApp().mount()`」挂载，
  **不使用任何 `client:*` 指令**；
- `astro.config.mjs` 里显式设置 `vite.build.assetsInlineLimit: 0` 与
  `build.inlineStylesheets: 'never'`：Astro 默认会把 < 4 KB 的脚本内联、小样式表内联成
  `<style>`，这两者都会被 `script-src`/`style-src 'self'` 拦掉；
- 公共页端到端测试检查外部脚本与样式。

### 2. 正文、图表和站外链接

公共页面从同源 API 读取 Markdown，转义正文后渲染受支持的结构，并按内容延迟加载代码高亮、
公式和 Mermaid。评论保留纯文本、行内代码和围栏代码块。构建期仍生成 RSS 和已知站外链接的静态确认页，
静态 Markdown 管线生成的 Shiki 与 Mermaid CSS 写入 `dist/markdown-extras.css`。

文章使用作者设置的正文语言。canonical 指向该语言的文章路径，界面语言切换不声明译本。
运行时加载的文章和页面通过外链确认页展示白名单外目标，已生成的确认地址在关闭 JavaScript 时也可使用。

### 3. 公共路由和分页

公开内容由浏览器按路径和游标向 API 查询。网关将中文和英文公共路径分别回退到
`/app/index.html` 和 `/en/app/index.html`。留言、文章编辑和后台操作使用同源 API。

### 4. 同源部署是前提，不是可选项

页面与 `/api` 由同一个 Pingora 网关（`blog-gateway`）提供。后端的 `SameSite=Strict` Cookie 与
`Sec-Fetch-Site: same-origin` / `Origin` 校验（`browser_guard`）决定了跨域部署下登录根本不工作（设计文档 §11）。
因此前端一律使用相对路径 `/api/v1/...`，`credentials: 'same-origin'`。

### 5. 单飞刷新（single-flight）

refresh token 是一次性轮换的：并发 401 各自去 refresh 会互相作废，
触发后端的「令牌复用 = 泄露」逻辑，把该用户所有会话吊销。
[`src/lib/api/client.ts`](src/lib/api/client.ts) 里第一个 401 发起 `PUT /auth/sessions/current` 刷新、其余排队等同一个 Promise，
每个请求最多重放一次，`/auth/sessions/current` 自身 401 时不再尝试 —— 有专门测试（5 并发断言只发 1 次）。

---

## 与设计文档的偏离（必读）

| # | 设计文档写的 | 实际实现 | 原因与影响 |
|---|---|---|---|
| 1 | TypeScript **7.0.2** | **5.9.3** | TS 7 是原生（Go）编译器，npm 包里 `main` 只有 `lib/version.cjs`，**不再提供 JS 编译器 API**；`@astrojs/check`（peer `^5 \|\| ^6`）与 `typescript-eslint`（peer `<6.1.0`）都无法工作。5.9.3 是**最后一个提供 JS API 的稳定版**。等生态兼容 TS 7 后升级即可（源码层面无 7.0 专属语法）。 |
| 2 | 公共页用 Vue 岛屿（`ThemeToggle.vue`、`SearchBox.vue`） | 公共页改为**无框架的渐进增强脚本**（`src/scripts/`），Vue 只用于后台 SPA | Astro 的 `client:*` 注水运行时会被**内联**进 HTML，与 `script-src 'self'` 冲突（见上文决策 1）。 |
| 3 | `/admin/articles/{id}` | `/admin/articles/edit?slug=…` | 产物是纯静态目录，运行期的文章 id **无法在构建期枚举**，静态构建不可能为任意 id 预渲染 HTML。改用查询串后，深链接依然是「已存在的静态页 + query」，任何静态服务器都能服务。注意：列表与编辑用 **slug**（`GET/PATCH/DELETE /articles/{slug}`），发布/归档/定时统一走 `PUT /articles/{id}/status` —— 这是 API.md 的契约。 |
| 4 | 搜索页是一个 Vue 小岛 | 同一个功能，改用无框架脚本 | 同上（CSP）。功能等价：关键词进 URL、游标「加载更多」、错误文案全部走 i18n。 |
| 5 | 用真实后端验证 E2E | 用 [`scripts/mock-api-server.mjs`](scripts/mock-api-server.mjs) | Mock 提供可重置的样例账号和数据，覆盖信封、problem+json、Cookie/CSRF、游标、刷新轮换与字段校验。真实后端由后端测试和联调验证。 |
| 6 | 语法高亮（shiki，Astro 默认开，颜色写在 style 上） | 仍关闭 Astro 自带高亮；自己在构建期用 Shiki 双主题，把颜色写成 class，样式进 `/markdown-extras.css` | `style-src 'self'` 会丢掉内联 style。LaTeX 用 KaTeX 的 MathML，Mermaid 在构建期画成 SVG，主题 CSS 同样抽到这个外部文件。 |
| 7 | RSS 全文或摘要 | **摘要 + 链接**（设计文档 §17 Q8 的推荐项） | — |
| 8 | `.env` 里的 API 变量名 | `BLOG_API_ORIGIN`（抓取用绝对地址）+ `BLOG_API_BASE_PATH`（浏览器相对前缀） | Node 侧没有 origin，构建期抓取必须绝对地址；浏览器侧必须同源相对路径。两者混用会让同源假设失效。 |

设计文档里**没有做**的部分也请注意：没有 tags（后端没有这个概念，前端不得自行引入）、
没有搜索索引服务、没有评论实时推送、没有多主题皮肤。

---

## 类型检查（有一个容易踩空的坑）

`pnpm typecheck` 会跑**两个**工具，缺一不可：

```bash
astro check          # 覆盖 .astro 与 .ts
vue-tsc --noEmit     # 覆盖 .vue —— astro check 对它完全空转
```

**为什么必须两个都跑**：本工程里 `astro check` **不会检查 `.vue` 文件**
（缺少 `@vue/language-server` / `vue-tsc` 时它静默跳过），
也就是说如果只跑 `astro check`，后台那十几个 SFC 的类型安全是**没有任何关卡**的
（连故意写错类型都不会报错）。因此把 `vue-tsc` 加进了 `typecheck` 脚本与 CI。

另外 `tsconfig.json` 的 `types` 里**不能**写 `"vite/client"`：`vite` 不是直接依赖，
从项目根解析会报 TS2688；`ImportMeta.env` 等类型由 [`src/env.d.ts`](src/env.d.ts) 里的
`astro/client` 提供。

### 单测（Vitest）

**§7 的五条不可跳过用例都有专门测试**：

| 用例 | 文件 |
|---|---|
| 1. 并发 401 只触发一次 refresh | [`tests/api/single-flight.test.ts`](tests/api/single-flight.test.ts) |
| 2. CSRF 缺失必须失败且有可读提示 | [`tests/api/csrf.test.ts`](tests/api/csrf.test.ts) |
| 3. 422 字段错误映射到表单字段 | [`tests/api/problem.test.ts`](tests/api/problem.test.ts) |
| 4. i18n 缺 key 回退 + 开发模式告警 | [`tests/i18n/fallback.test.ts`](tests/i18n/fallback.test.ts) |
| 5. `*_local` 优先渲染（不双重偏移） | [`tests/datetime/local.test.ts`](tests/datetime/local.test.ts) |


此外还有：`problem.type` 映射完整性（后端新增 type 时能被发现）、游标栈边界、
语言包中英 key 一致性、**Markdown 清洗的真实恶意载荷**、后台预览渲染器的注入尝试。

时间相关的断言在 `vitest.config.ts` 里把 `TZ` 固定为 `UTC`，因此与运行机器无关。

### E2E（Playwright + axe）

打的是**真实产物**：`pnpm build` 出的 `dist/` + 同源 mock 后端。覆盖匿名浏览、
无脚本站外确认与导航、语言切换、搜索、404、登录、2FA 两阶段、发文、定时发布、
评论审批、权限感知菜单与 403 可读提示、退出登录，以及 6 个公共页 + 后台登录页的 axe 扫描
（critical/serious 违规即失败）。

```bash
pnpm exec playwright install chromium   # 首次需要（浏览器约 140 MB）
BLOG_DATA_SOURCE=fixtures BLOG_ENV=ci pnpm build && pnpm e2e
```

> 本机说明：沙箱不允许写 `~/Library/Caches`，因此配置里把浏览器目录指到
> 工作区内的 `.playwright-browsers`（`PLAYWRIGHT_BROWSERS_PATH`）。若下载太慢，
> 可以在能访问 CDN 的机器上跑。

### 体积预算

`pnpm check:budgets` 检查页面引用的样式表、入口脚本及其依赖。延迟加载预算统计各页面可以
到达的动态模块和它们的依赖，去重后排除首屏文件，包含所有可选的评论语法包。

| 指标（gzip） | 预算 |
|---|---|
| 公共页首屏 JS | ≤ 30 KB |
| 公共页首屏 CSS | ≤ 20 KB |
| 公共页延迟加载 JS | ≤ 300 KB |
| 后台首屏 JS | ≤ 250 KB |
| 后台延迟加载 JS | ≤ 60 KB |

LCP、CLS、INP 在真实部署环境测量。

### 契约副本一致性

`API.md` 与 `openapi.json` 是后端的逐字节副本，其中 OpenAPI 覆盖运维和业务端点。
`pnpm check:api-copy` 校验副本，`pnpm check:api-copy --update` 同步最新契约。
`pnpm gen:api-types` 生成 `src/lib/api/schema.gen.ts`。前端直接使用已结构化的 OpenAPI 类型，
开放 JSON 业务响应中实际读取的字段由 `src/lib/api/types.ts` 声明。

---

## 部署（交给网关）

### Docker 镜像

在仓库根目录运行 `scripts/build_images.sh`。两种模式共用 Bash、Trivy、`jq`、Python 3.9+、`sha256sum` 和 OpenSSL 3+。脚本读取进程环境变量，不自动加载 Compose 的 `.env`。使用 `--builder` 或 `BLOG_IMAGE_BUILDER` 选择模式，命令行优先。缺少依赖时构建会失败，不自动切换。

| 选项 | 额外依赖 | 通过检查后的输出 |
|---|---|---|
| `apko`（默认） | Linux AMD64 或 ARM64、Git、tar、Bubblewrap、[Melange](https://github.com/chainguard-dev/melange)、[apko](https://github.com/chainguard-dev/apko) | `artifacts/images/blog-backend.tar` 和 `blog-frontend.tar` |
| `docker` | Docker BuildKit、Buildx、Cosign | 本地镜像 `blog-backend:local` 和 `blog-frontend:local` |

```bash
# 二选一。生产发布和普通 CI 默认执行第一条。
BLOG_DATA_SOURCE=fixtures BLOG_ENV=ci ./scripts/build_images.sh
BLOG_DATA_SOURCE=fixtures BLOG_ENV=ci ./scripts/build_images.sh --builder docker
```

默认模式使用 Linux 用户命名空间。请在支持非特权 Bubblewrap 的 Linux 主机或虚拟机中运行，macOS 用户也可以选择 Docker 模式。[Melange 配方](../packaging/melange.yaml)直接在 Alpine 构建环境中编译 Rust 和 Astro，用临时密钥签署两个 APK 和索引。`0.0.2_alpha-r0` 对应应用版本 `0.0.2-alpha`。[后端](../packaging/backend.apko.yaml)和[前端](../packaging/frontend.apko.yaml)各自安装应用、证书、时区数据和 Wolfi 基础包。Trivy 直接扫描 OCI 归档。构建、扫描、ORAS 发布均不需要 Docker 客户端、守护进程或套接字。

CI 固定 Melange 0.67.0、apko 1.5.26、Trivy 0.77.0。手动运行 Image security 时可选 Docker，手动运行不会发布。用 `BLOG_IMAGE_TAG` 自定义标签，默认 `local`。用 `BLOG_IMAGE_OUTPUT` 调整归档输出目录。若选用 Compose 部署，按[快速部署](../README.md#快速部署)导入或使用本地镜像，然后执行 `docker compose up -d --no-build`。

所有真实构建都会检查空站。外链确认页只枚举公开文章正文和页面列表里的正文，按目标去重并生成中英文路径。构建不会逐篇加载评论。`rebuild.yml`、直接运行 `pnpm build` 和镜像脚本都支持独立的 CI 读取配额。

使用 `scripts/build_images.sh` 并提供 `BLOG_CI_TOKEN` 时，Docker 模式通过 BuildKit secret `blog_ci_token` 只在静态构建步骤挂载原值。使用 Melange 和 apko 时，构建机还需 Node.js 22+ 和 pnpm 10.34.9。脚本在临时目录按锁文件安装依赖，运行带凭证的 Astro 构建，检查产物中没有原值，再把生成的站点交给 Melange 打包。未配置凭证时，原有的 Melange 内部构建流程保持不变。普通 `docker compose build` 仍按匿名模式构建，部署环境仅提供摘要。

生产构建使用 `BLOG_DATA_SOURCE=api BLOG_ENV=prod`（默认值），并传入
`BLOG_SITE_URL` 和从构建容器可访问的 `BLOG_API_ORIGIN`，后者默认取站点地址。

两种模式都在构建完成后运行宿主机上的 Trivy。每次构建在
`artifacts/image-security/` 下保留 Node.js、后端 Rust 和 Pingora Rust 的
CycloneDX SBOM、镜像 ID、漏洞数据库元数据及 JSON 扫描报告。默认模式另存 apko 的 SPDX 清单、APK 摘要和临时签包公钥。脚本更新漏洞库后
扫描三个清单和两个最终镜像，并执行 `docker-cis-1.6.0` 自动检查。
Trivy 对三个清单和两个镜像保留全部漏洞记录。LOW 和 MEDIUM 在 GitHub Actions 中逐条显示为警告，允许流水线继续和 PR 合并。HIGH、CRITICAL、未知等级、扫描失败或无效报告会阻断。后端的 `audit`、`deny` 必需检查按 RustSec 的 CVSS 基础评分执行相同策略。密钥泄漏、CIS 合规、许可证和文件系统检查仍按原规则执行。

| CIS Docker | 验证证据 |
|---|---|
| 4.2 可信基础镜像 | 默认核对 Wolfi 公钥指纹和 apko 层的 diff ID。Docker 模式核对 Node.js、Rust、Distroless 摘要和运行基座层。 |
| 4.3 最小化运行环境 | 核对 Trivy 识别的 Wolfi 包名和版本，或 Distroless 的 Debian 包清单。文件系统审计同时检查运行入口和构建工具。 |
| 4.5 内容信任 | CI 核验 Melange 和 apko 的 SHA-256 与 Cosign 发布签名。apko 使用 Wolfi 公钥及本次构建的公钥验证仓库。Docker 模式使用 Cosign 验证 Distroless 发布者。 |
| 4.8 移除 setuid/setgid | 检查 OCI 单层归档或 `docker export` 中所有最终文件系统条目的权限位。 |
| 4.11 已验证的依赖包 | pnpm 引导包校验 SHA-512，应用依赖使用冻结的 pnpm 和 Cargo 锁文件。Alpine 构建依赖使用 APK 的仓库签名验证。 |
| 4.12 工件签名验证 | 主机签名并复验镜像 ID、SBOM 与扫描报告的 SHA-256 清单。报告附临时审计公钥，注册表发布需使用发布身份签名。 |

在单次构建的报告目录中复验本地审计证据：

```bash
openssl pkeyutl -verify -rawin -pubin -inkey audit.pub -in SHA256SUMS -sigfile SHA256SUMS.sig
sha256sum -c SHA256SUMS
```

默认从 `http://127.0.0.1:4321` 访问前端，后端、PostgreSQL、Valkey 均位于 Docker `internal` 网络内且默认不暴露宿主机端口。
网关以 UID 65532 运行，后端以 UID 10001 运行。后端用
`blog-backend --healthcheck` 访问自身的 `/healthz`。生产部署需为后端的
`/app/run` 提供 UID 10001 可写的持久存储，用于引导令牌、本地 JWT 密钥和媒体。

单独运行前端容器时，`BLOG_GATEWAY_UPSTREAM` 指定后端的 `host:port`，
默认 `app:8080`。HTTPS 部署由前置负载均衡器终止 TLS，网关设置
`BLOG_GATEWAY_PUBLIC_SCHEME=https`，后端通过 `BLOG_TRUSTED_PROXIES` 信任网关的
IP 或 CIDR。网关使用直连 TCP 对端作为转发 IP。生产使用额外负载均衡器时，
该地址是负载均衡器的 IP。部署验证包括 `/robots.txt`、`/sitemap-index.xml`、
中英文文章深链接，以及经网关请求的 `/api/v1/settings`。

收到 SIGTERM 后，网关预留 5 秒完成正在处理的请求，运行时清理上限另为 3 秒。容器终止宽限期应至少为 10 秒。私有 HTTP 测试站点缺少 `crypto.randomUUID()` 时，后台和评论会通过 `crypto.getRandomValues()` 生成 UUID v4 幂等键。生产使用 HTTPS，CI 凭证仍仅允许通过 HTTPS 或本机回环地址发送。

### 静态文件与路由约定

产物就是 `dist/`，没有任何 Node 运行时依赖：

```
dist/
├── app/index.html             # 中文公共路由的应用外壳
├── en/app/index.html          # 英文公共路由的应用外壳
├── out/…  en/out/…             # 站外跳转确认页
├── admin/…                    # 后台入口的 HTML 壳（noindex）
├── rss.xml  en/rss.xml  sitemap-index.xml  sitemap-0.xml  …
├── robots.txt  404.html
└── _astro/*.js|*.css          # 内容哈希，可长缓存
```

文章详情直达或刷新时，Pingora 会匿名请求同源后端的文章详情，按正文语言填充 canonical、标题、描述和 Open Graph。浏览器仍从 API 加载正文与评论。未发布或不存在的文章返回 404，后端暂不可用时返回 503。公共路由的尾斜杠会重定向到规范路径。页面和分类直达也会检查目标是否存在，缺失返回 404。已发布文章或页面的旧地址跳转至新地址，并保留语言前缀。

生产构建校验 `BLOG_SITE_URL` 与 API 的 `site.base_url` 一致。部署时给网关和后端设置相同的 `BLOG_PUBLIC_BASE_URL`，即可统一已有镜像的规范链接、robots.txt、RSS 和 sitemap。后台会将部署管理的地址显示为只读。

网关侧要点（详见 [`gateway-design.md`](https://github.com/blog-rs/docs/blob/dev/frontend/gateway-design.md)）：

- 公共路由（首页、文章、页面、分类、归档、搜索）在静态文件未命中时返回相应语言的应用外壳，保留原地址；
- 静态目录 `dist/`，`/_astro/*` 用 `Cache-Control: public, max-age=31536000, immutable`，HTML 短 TTL；
- `/api/v1/**` 反代到后端，并设置 `X-Forwarded-For` / `X-Forwarded-Proto` / `X-Real-IP`；
  **不得**改写或剥离 `Origin` / `Referer` / `Sec-Fetch-*`；
- **不要**在网关重复实现 CSRF（后端已做双提交校验）；
- 后端必须配置 `BLOG_TRUSTED_PROXIES=<网关网段>`，否则 `prod` 下会拒绝启动（退出码 2）；
- HTML 的 CSP 由网关注入，取 `script-src 'self'`、`style-src 'self'` 是**可行的**：
  本工程已保证 HTML 里没有内联 `<script>` / `<style>`（见上文决策 1）。

---

## 与后端的接口约定（前端依赖）

| 事项 | 说明 |
|---|---|
| **匿名读取** | 浏览器通过同源 API 读取公开列表、详情和评论。文章列表使用摘要和阅读分钟数，正文从详情接口获取。生产网关转发 RSS 和 sitemap 请求，由后端根据最新公开数据生成。 |
| 当前用户权限 | `GET /api/v1/users/me` 返回 `permissions` 和 `is_admin`。前端按文章（`post`）或评论（`comment`）、本人（`own`）或他人（`other`）读取十六进制操作掩码。矩阵缺失时使用只读默认值，后台管理能力另看 `is_admin`。最终授权由后端执行。 |
| 同源部署 | 前后端必须同一个 origin，否则 `SameSite=Strict` Cookie 不会被发送。 |
| 错误契约 | 后端输出英文且不做 i18n；前端按 `problem.type` 后缀映射到本地化文案，**不渲染 `detail`**。 |
| 时区 | 后端同时返回 `*_local`；前端**不再二次换算**（否则双重偏移）。表单提交前会补上本机偏移量。 |
| 标签 | 后端没有 tags，前端**没有**标签页/标签过滤。 |
| 时间字段 | `datetime-local` 的值提交前用 `datetimeLocalToRfc3339()` 补偏移；裸时间后端会 422。 |

---

## 故障排查

| 现象 | 原因与处理 |
|---|---|
| `Cannot find native binding` / `Cannot find module '@rolldown/binding-*'` | 用了 `~/.dsh` 里的 Node。改用系统 Node：`export PATH=/opt/homebrew/bin:$PATH`。 |
| `EPERM: mkdir '~/Library/Preferences/astro'` | Astro 遥测要写 HOME。设 `ASTRO_TELEMETRY_DISABLED=1`。 |
| 安装卡很久、`--offline` 报 `ERR_PNPM_NO_OFFLINE_META` | 镜像限速与缓存目录问题。确认 `.npmrc` 里的 `cache-dir` / `fetch-timeout` 还在（见[环境要求](#环境要求很重要)）。 |
| 构建报「拒绝构建：后端返回了 0 篇文章且 0 个独立页面」 | 这是**有意的保护**（设计文档 §3.2）。要么后端确实没内容（用 `BLOG_ALLOW_EMPTY_SITE=true` 显式放行），要么匿名读取被拒绝（§3.4 阻塞项），要么用 `BLOG_DATA_SOURCE=fixtures` 本地预览。 |
| 构建报「BLOG_DATA_SOURCE=fixtures 只允许在 <= ci 的环境使用」 | 防呆闸门生效了。生产构建必须 `BLOG_DATA_SOURCE=api`。 |
| 页面打开了但没有样式/主题切换没反应 | CSP 或产物异常。检查 HTML 里**不应**有内联 `<script>`/`<style>`；确认网关 CSP 是 `script-src 'self'`、`style-src 'self'`。 |
| 后台登录后立刻掉登录态 | 大概率是跨域部署（Cookie 不发送）。必须同源，见上文决策 4。 |
| `pnpm test` 报时间断言失败 | 检查 `vitest.config.ts` 里的 `env.TZ = 'UTC'` 是否被改动。 |

---

## 部署验证范围

Playwright 使用静态构建产物和同源 mock API。真实网关上的 CSP、缓存与 Core Web Vitals
取决于具体部署配置。站点使用 `public/og-default.png` 作为默认分享图片，后台编辑器提供
Markdown 源码和预览，媒体库可复制图片链接。

部署验收时，发布一篇测试文章，在新浏览器会话中分别直接打开中文和英文入口的文章地址并刷新。检查地址保留、界面语言和正文加载，再检查对应语言的 RSS 是否立即包含新文章。仓库的[重建工作流](../.github/workflows/rebuild.yml)每 30 分钟调度一次，也支持手动触发。

- 仓库配置了 `BLOG_API_ORIGIN` 或同源地址 `BLOG_SITE_URL` 时，工作流从指定站点读取内容。后端不可达、预检失败或站点为空都会使构建失败，不会改用测试数据。只有此路径可上传 `dist-production` 并调用可选的 `DEPLOY_WEBHOOK_URL`。
- 两个地址均未配置时，Actions 在独立作业中启动临时 PostgreSQL、Valkey、Axum 和 Pingora，执行迁移并写入 125 篇公开文章及一个页面。使用本次运行随机生成的 CI 凭据完成站点地址、空站、外链、抓取数量及中英文入口检查，执行相同的体积预算。此路径只上传保留一天的 `dist-test-only`，不会调用发布钩子。

站点在 `/robots.txt` 中对 [Anthropic 的三种爬虫](https://support.claude.com/en/articles/8896518-does-anthropic-crawl-data-from-the-web-and-how-can-site-owners-block-the-crawler)（`ClaudeBot`、`Claude-User`、`Claude-SearchBot`）及旧标识 `Claude-Web`、`anthropic-ai` 分别声明 `Disallow: /`。同时，Pingora 网关与后端均默认将 [Anthropic 官方爬虫 IP 列表](https://claude.com/crawling/bots.json) 中的全部网段纳入访问黑名单，对来自黑名单 IP 的所有请求直接返回 403（不依赖客户端自报 UA，也不受 `BLOG_GATEWAY_ANTI_SCRAPE=false` 影响）；可通过 `BLOG_GATEWAY_BLOCKED_IPS` / `BLOG_BLOCKED_IPS` 追加更多 IP/CIDR，前置负载均衡器场景下通过 `BLOG_GATEWAY_TRUSTED_PROXIES` 声明可信代理网段以解析真实客户端 IP。对于非黑名单 IP 但自报上述 Anthropic UA 的请求，Pingora 与后端默认允许其用 GET 或 HEAD 读取 `/robots.txt`，对其余页面、资源、API、RSS 和 Sitemap 请求返回 403。

爬虫通过 `/robots.txt` 中的 `Sitemap` 指令发现 `/sitemap-index.xml`。部署后从线上 `robots.txt` 跟进索引及其引用的 XML 文件（如 `/sitemap-0.xml`），确认都可通过网关访问，且 `<loc>` 使用对外域名。每次静态构建会列出构建时公开的文章、独立页面、分类和公共列表页。文章按正文语言列出规范 URL，使用仓库内的 Pingora 网关时，RSS 和 sitemap 请求优先转发到后端，按数据库当前公开内容生成。发布、归档和删除后无需重建，纯静态托管仍使用构建期快照。

## 真实后端浏览器回归

在隔离环境中配置可建临时数据库的 `DATABASE_URL` 和专用的 `BLOG_TEST_VALKEY_URL`，从应用仓库根目录运行以下命令。测试会自动创建随机凭证、测试账号、临时站点和本机监听端口。若已安装 Chrome，可设置 `PLAYWRIGHT_CHANNEL=chrome` 并跳过浏览器下载。

```bash
pnpm --dir frontend install --frozen-lockfile
pnpm --dir frontend exec playwright install chromium
cargo build --locked --manifest-path frontend/gateway/Cargo.toml
cd backend
cargo test --locked --features real-e2e --test permission_writes browser::real_site -- --ignored --nocapture
```

测试包括空站策略、105 篇匿名构建、125 篇带凭证的构建、独立限流、OpenAPI 响应校验、分类与搜索及归档翻页、改名后再保存、发布、旧链接和失效审核。测试服务只监听本机回环地址。请勿指定生产数据库或缓存。
