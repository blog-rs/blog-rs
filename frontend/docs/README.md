# 文档索引

> **blog-rs 采用源码可用（Source Available）许可证，不是开源软件。**
> 项目采用 [MIT + NO CLAUDE 许可证（MITNC-1.0）](../LICENSE)。第 2 条明确排除 Anthropic 及其关联方，因此不符合 [OSI 开源定义第 5 条](https://opensource.org/osd)。第三方组件和素材保留各自的许可证。

设计文档和开发提示词维护在 [blog-rs/docs](https://github.com/blog-rs/docs/tree/dev/frontend)。接口契约副本和开发说明随前端源码维护。

| 文件 | 内容 |
|---|---|
| [`frontend-design.md`](https://github.com/blog-rs/docs/blob/dev/frontend/frontend-design.md) | 前端设计文档（技术选型、静态化架构、页面与路由、API 客户端、i18n、安全、性能预算、测试策略、验收标准） |
| [`frontend-ai-prompt.md`](https://github.com/blog-rs/docs/blob/dev/frontend/frontend-ai-prompt.md) | 前端开发 AI 提示词（角色、硬约束、分阶段计划、测试要求、DoD） |
| [`../API.md`](../API.md) | **后端接口契约副本**（人类可读，英文）。禁止手工编辑，更新方式见下 |
| [`../openapi.json`](../openapi.json) | **后端 OpenAPI 3.1 契约副本**，用于生成 TypeScript 类型 |
| [`gateway-design.md`](https://github.com/blog-rs/docs/blob/dev/frontend/gateway-design.md) | Pingora 网关、CSP 和镜像设计 |
| [`gateway-ai-prompt.md`](https://github.com/blog-rs/docs/blob/dev/frontend/gateway-ai-prompt.md) | 网关与镜像的 AI 提示词 |
| [`../README.md`](../README.md) | 工程说明：环境要求、命令、架构决策、**与设计文档的偏离**、故障排查、已知未完成项 |

## 契约副本的唯一更新方式

`API.md` 与 `openapi.json` 是 `../backend/` 的逐字节副本，CI 会校验 sha256：

```bash
pnpm check:api-copy            # 校验
pnpm check:api-copy --update   # 从后端重新复制（唯一允许的更新方式）
pnpm gen:api-types             # 由 openapi.json 重新生成 src/lib/api/schema.gen.ts
```

> 需要特别注意的是：**设计文档与提示词本身的信息已经过时的地方，以工程 README 的
> 「与设计文档的偏离」一节为准**（例如 TypeScript 版本、公共页是否使用 Vue 岛屿、
> 后台文章编辑的路由形状）。那些偏离都有明确的原因说明，不是遗漏。
