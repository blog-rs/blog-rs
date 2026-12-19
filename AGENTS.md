# 仓库协作指南

## 从哪里开始

- [设计和分析文档](https://github.com/blog-rs/docs) 和 [Helm Chart 与部署脚本](https://github.com/blog-rs/helm-charts) 分别在独立仓库维护。本地并列克隆时位于 `../docs/` 和 `../helm-charts/`。

- 后端为 Rust / Axum 单体服务，使用 SQLx、PostgreSQL 和 Valkey。[服务入口](backend/src/main.rs)负责依赖初始化与后台任务，[路由](backend/src/api/router.rs)组织统一的 RESTful HTTP 接口与安全防护中间件。数据库结构随 [SQL 迁移](backend/migrations)演进。
- 公共站由 Astro 输出中文和英文外壳，[浏览器入口](frontend/src/scripts/public-app.ts)按当前 URL 从同源 API 读取内容。RSS 和 Sitemap 在生产环境中由 [Pingora 网关](frontend/gateway/src/main.rs) 转发到后端实时生成。后台使用 Vue，运行和部署步骤见[前端说明](frontend/README.md)。
- 修改授权时，同时核对[后端权限定义](backend/src/perm/permission.rs)与[前端会话状态](frontend/src/islands/admin/session.ts)。文章和评论各自区分本人及他人的操作权限，管理员身份由 `is_admin` 表示。写操作由后端授权。

## 本地运行和验证

- 在 `frontend/` 运行 `pnpm install`。本地联调可在一个终端运行 `pnpm mock:api`，另一个终端运行 `BLOG_DATA_SOURCE=fixtures BLOG_ENV=dev pnpm dev`。fixtures 提供构建期数据，mock 响应浏览器的 API 请求。
- 整栈 Docker Compose 启动位于仓库根 [compose.yaml](compose.yaml)（默认仅前端网关开放端口，后端、PostgreSQL、Valkey 全内网隔离）。在 `backend/` 使用已有开发数据库前，核对连接目标。PostgreSQL 和 Valkey 就绪后可运行 `make migrate`、`make run`。Apple container 流程的 `make db-up` 会删除并重建同名容器，`make stack-up` 也会调用它。
- 后端常规测试使用 `cargo test --locked --all-targets`，网关测试使用 `cargo test --manifest-path frontend/gateway/Cargo.toml --locked --all-targets`。连接专用测试库后用 `make test-integration` 跑真实依赖测试。前端在 `frontend/` 运行 `BLOG_DATA_SOURCE=fixtures BLOG_ENV=ci pnpm verify`，构建后可运行 `pnpm e2e`。Playwright 使用 Chromium 和同源 mock API。
- 接口变化时，在 `backend/` 运行 `cargo run --locked --example dump-openapi`，并同步维护[接口文档](backend/docs/API.md)。在 `frontend/` 运行 `node scripts/check-api-copy.mjs --update`、`pnpm gen:api-types` 和 `pnpm check:api-copy`，一并检查生成文件的差异。

## 部署边界

网关提供静态文件、按语言回退到公共站外壳、执行反爬/防盗链/防 Exploit 拦截，并同源反代 `/api/v1/**` 与实时 RSS/Sitemap。无论 Kubernetes Helm（[charts/blog](https://github.com/blog-rs/helm-charts/blob/dev/charts/blog/README.md)）还是 Docker Compose，后端默认不开放对外端口也不绑定域名，且通过 `/robots.txt` 与 `X-Robots-Tag` 防止被搜索引擎收录。真实部署验收应覆盖文章深链接的直接访问与刷新。仓库内的 [CI 和重建工作流](.github/workflows)分别定义后端测试、前端测试、镜像安全扫描和静态产物重建。
