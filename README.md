# 个人博客系统（Rust / Axum + Astro / Vue + Pingora）

> **blog-rs 采用源码可用（Source Available）许可证，不是开源软件。**
> 项目采用 [MIT + NO CLAUDE 许可证（MITNC-1.0）](LICENSE)。第 2 条明确排除 Anthropic 及其关联方，因此不符合 [OSI 开源定义第 5 条](https://opensource.org/osd)。第三方组件和素材保留各自的许可证。

中英文双语个人博客系统，采用「**纯静态前端外壳 + Cloudflare Pingora 同源网关 + Rust/Axum RESTful 后端 + PostgreSQL 17 / Valkey 8**」一体化架构。支持 Kubernetes（Helm Chart）与 Docker Compose 两种开箱即用的生产/本地部署形态。

本仓库包含应用源码、镜像构建脚本与 Docker Compose 配置。另见 [设计与分析文档](https://github.com/blog-rs/docs) 和 [Helm 部署仓库](https://github.com/blog-rs/helm-charts)。

## 核心特性与安全边界

- **唯一对外入口**：无论 Docker Compose 还是 Kubernetes Helm 部署，默认仅前端 Pingora 网关对外开放端口并绑定域名；后端、PostgreSQL、Valkey 均位于内部网络，不对外暴露端口、不绑定独立域名。
- **统一 RESTful API**：全部业务接口位于 `/api/v1/**`，采用标准资源名词与 HTTP 动词，路由定义与 OpenAPI 3.1 契约同源（`utoipa-axum`），错误统一遵循 RFC 9457 Problem Details。
- **前后端 SEO 隔离**：
  - 前端提供中英文 `canonical` / `hreflang`、Open Graph / Twitter Card、文章直达服务端元数据注入、实时双语 RSS 与分片 Sitemap 及精细化 `robots.txt`；
  - 后端独立返回 `GET /robots.txt`（`Disallow: /`），除经前端代理的公开 RSS/Sitemap 外所有响应均注入 `X-Robots-Tag: noindex, nofollow, noarchive, nosnippet, noimageindex`，且生产环境默认隐藏 `/openapi.json`。
- **统一防爬、防盗链与防 Exploit**：
  - 前端 `robots.txt` 对 Anthropic 爬虫声明全站禁止抓取。网关与后端同时内置 [Anthropic 官方爬虫 IP 列表](https://claude.com/crawling/bots.json)（`ClaudeBot`、`Claude-SearchBot`、`Claude-User`）访问黑名单，并按 User-Agent 与客户端 IP 双重拦截，黑名单 IP 访问全站任意路径直接返回 403。详见[前端说明](frontend/README.md)。
  - 网关层按黑名单拦截常见漏洞扫描器与恶意爬虫/AI 抓取 UA（不对搜索引擎做白名单放行），实施按 IP 分级限流、图片/字体/媒体 Referer 防盗链、路径遍历与扫描探测路径拦截，并注入严格 CSP（零内联脚本/样式）、`Permissions-Policy`、`COOP`/`CORP` 与 HTTPS HSTS；
  - 后端层实施 `exploit_guard`、`browser_guard`（`Origin`/`Referer`/`Sec-Fetch-Site` 校验）、`HttpOnly + SameSite=Strict` Cookie 会话（`Secure` 开启时用 `__Host-` / `__Secure-` 前缀）、`X-CSRF-Token` 服务端绑定双提交、`session_version` 即时会话吊销、TOTP 两步验证、媒体防盗链与沙箱响应头、按用户 JSONB 位掩码权限（无权限统一返回 404 防枚举）。

## 快速部署

### 方式一：Docker Compose（非 Kubernetes 用户推荐）

从 `0.0.2-alpha` 起，默认使用 Melange + apko。两种[构建方式](frontend/README.md#docker-镜像)都由 Trivy 检查。以下命令使用示例数据，生产构建请指定实际 API。

**默认构建**在 Linux 上执行，无需 Docker。输出两个 OCI 归档，可直接交给支持 OCI 的工具。

```bash
BLOG_DATA_SOURCE=fixtures BLOG_ENV=ci ./scripts/build_images.sh
```

如果选择 Docker Compose 部署，在部署机上导入这两个文件。

```bash
docker load -i artifacts/images/blog-backend.tar
docker load -i artifacts/images/blog-frontend.tar
```

**Docker 构建**可在装有 Docker 的机器上直接使用，跳过上面两步。脚本使用现有 Dockerfile 构建并在检查通过后打上本地标签，无需安装 Melange 和 apko。

```bash
BLOG_DATA_SOURCE=fixtures BLOG_ENV=ci ./scripts/build_images.sh --builder docker
```

**启动服务**时复用已扫描的镜像。直接使用 `docker compose up -d --build` 仍可进行本地开发，该原生命令不会执行脚本的 Trivy 检查。

```bash
cp .env.example .env
# 按需编辑 .env 中的密码与对外站点地址（生产模式设 BLOG_ENV=prod、BLOG_DEV_MODE=false）
docker compose up -d --no-build

# 首次启动后通过前端网关完成管理员初始化（后端无需开放端口）
python3 scripts/compose_setup.py owner owner@example.org --url http://127.0.0.1:4321
```

默认仅前端网关监听 `127.0.0.1:4321`（可通过 `BLOG_FRONTEND_BIND` / `BLOG_FRONTEND_PORT` 调整），访问 `http://127.0.0.1:4321/` 与 `http://127.0.0.1:4321/admin/login`。详见 [compose.yaml](compose.yaml) 与 [.env.example](.env.example)。

### 方式二：Kubernetes Helm Chart

以下命令从应用仓库根目录开始，假设 `helm-charts` 已克隆到同级目录。首次部署前请按部署文档准备应用镜像。

```bash
cd ../helm-charts
helm lint --strict charts/blog
helm upgrade --install blog charts/blog -n blog --create-namespace --wait
python3 scripts/helm_setup.py blog blog owner owner@example.org
```

默认启用 `NetworkPolicy` 隔离后端、PostgreSQL 与 Valkey，仅开放前端 Ingress/Envoy Gateway 入口。详见 [charts/blog/README.md](https://github.com/blog-rs/helm-charts/blob/dev/charts/blog/README.md)。

## Prometheus 监控与依赖生命周期

默认关闭后端和网关的独立指标监听，业务端口不提供 `/metrics`。启用[监控配置](monitoring/README.md)后，后端将 PostgreSQL 和 Valkey 或 Redis 的生命周期快照推送给 Pushgateway。Prometheus 负责告警判定，Alertmanager 负责分组和通知。后台已移除告警入口，历史 EOL 记录保留在数据库归档中。

可选的 [Compose 监控配置](compose.monitoring.yaml)只在本机回环地址开放 Grafana，关闭遥测。监控覆盖请求耗时与错误率、依赖探测、连接池、鉴权失败、访客和 CI 的独立限流、审计与后台任务。外部通知接收端需由部署方配置。

## 自动构建的独立读取配额

普通访客和已登录的 `root` 继续使用原来的 IP 配额。公开文章、分类、页面在后端共享每个 IP 每分钟 240 次读取，一般写入每分钟 60 次。网关默认每个 IP 每分钟 300 次，文章等敏感路径另有 120 次上限。认证、注册、媒体和阅读计数仍有单独的限制，详见 [API 限流表](backend/docs/API.md#18-rate-limiting)。

需要频繁构建时，可给受信任的 CI 作业分配独立的公开内容读取配额。可以在受保护的终端生成凭证，下面的命令只输出摘要。

```bash
export BLOG_CI_TOKEN="$(openssl rand -hex 32)"
printf '%s' "$BLOG_CI_TOKEN" | shasum -a 256 | cut -d ' ' -f 1
```

1. 在构建平台的密钥管理器保存 `BLOG_CI_TOKEN` 的原值。只给抓取站点设置、空站检查和静态构建步骤提供它。构建时显式配置 `BLOG_API_ORIGIN`，使用 HTTPS。本机回环地址可使用 HTTP。
2. 把上面输出的 64 位小写摘要写入网关和后端的 `BLOG_CI_TOKEN_SHA256`。Compose 可在部署端的 `.env` 中配置摘要。Helm 对应 `ciReads.tokenSha256`。两端要同步更新和重启。
3. `BLOG_CI_READS_PER_MINUTE` 默认 1200，可选范围 1 到 60000。Helm 对应 `ciReads.perMinute`。所有使用同一凭证的任务共享后端 Valkey 计数，每个网关进程也执行该配额。给并行构建和预检留出余量。
4. 生成和保存完成后，在终端执行 `unset BLOG_CI_TOKEN`。轮换时同步替换密钥和摘要。清空服务端摘要可关闭独立配额，同时移除构建端令牌，让构建恢复普通匿名读取。

凭证只适用于无会话的公开 GET，不提供管理员权限。携带 Cookie、Authorization 或越出允许路径的请求会被拒绝。无效凭证返回 403，超限返回 429。构建会遵守 `Retry-After`，最多重试两次，单次等待上限为 65 秒。网关的请求路径检查和爬虫拦截仍然生效。原值不得放入镜像参数、部署清单、URL 或浏览器变量。

## 本地开发与文档索引

- 协作与验证命令：[AGENTS.md](AGENTS.md)
- 前端开发与体积预算：[frontend/README.md](frontend/README.md)
- 网关设计与安全策略：[frontend/gateway-design.md](https://github.com/blog-rs/docs/blob/dev/frontend/gateway-design.md)
- 后端 RESTful API 契约：[backend/docs/API.md](backend/docs/API.md)（机器可读：[backend/openapi.json](backend/openapi.json)）
- 代码分析与修复记录：[docs/code-analysis-report.md](https://github.com/blog-rs/docs/blob/dev/code-analysis-report.md)、[docs/fix-proposals.md](https://github.com/blog-rs/docs/blob/dev/fix-proposals.md)

## GHCR 发布审批

PR 只运行检查。合并到 `dev` 或 `main` 后，在 [Image security](https://github.com/blog-rs/blog-rs/actions/workflows/image-ci.yml) 核对提交与扫描结果。指定管理员选择 **Review deployments**，批准 `public-packages` 后，流水线自动发布前后端镜像及 CycloneDX 清单，并匿名校验摘要。拒绝审批会阻止推送。

版本发布使用与应用清单一致的数字版本标签。先完成同版本 Helm Release，再发布应用 Release。镜像沿用 `ghcr.io/blog-rs/blog-frontend` 和 `ghcr.io/blog-rs/blog-backend` 两个公开包。更换包名需要重新核对可见性。管理员变更时同步更新仓库环境的必需审核人。
