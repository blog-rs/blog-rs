# 个人博客后端 —— 容器镜像
#
# 多阶段构建：构建阶段装 Rust 工具链，运行阶段只留二进制与运行时依赖。
#
# 为什么必须在容器内编译（不能拿宿主机二进制）：
#   宿主机是 macOS，容器是 Linux，二进制不通用，必须原生交叉编译或容器内编译。
#
# 依赖来源由构建上下文里的 .cargo/config.toml 管理。
#
# 两条构建路径（同一个 Dockerfile，靠 --target 选择）：
#   * `image`           —— 默认。构建器通过 Cargo 拉取依赖，适合 CI / 生产。
#   * `image-offline`   —— 先用宿主机已下载的 crate 缓存预热，再 `--offline` 构建。
#                          适合本地迭代：国内镜像对小体积冷门 crate 会「200 但极慢」
#                          （实测 30 秒零字节），cargo 默认 low-speed-limit=10B/s +
#                          timeout=30s 会判超时重试，每次重试固定烧 30 秒，
#                          构建表现为长时间停滞。离网构建彻底绕开这个问题。
#
# 注意：`sqlx` 用的是**运行时参数化查询**（见 DESIGN.md §2.1），
#   编译期不需要数据库连接；但 `sqlx::migrate!` 会在编译期嵌入 `migrations/`，
#   所以该目录必须在构建上下文里。

# ============================================================
# 公共构建基座（两个构建器共享）
# ============================================================
FROM docker.io/library/rust:1.99-alpine@sha256:44819b27be4c97b0e4d7203bd2e02c4820f97700211b6a37fb4c246a2de59383 AS build-base

WORKDIR /src
RUN apk add --no-cache build-base cmake

# 先单独拷贝依赖描述与镜像配置，让依赖层能被缓存
COPY .cargo/config.toml .cargo/config.toml
COPY Cargo.toml Cargo.lock LICENSE ./
COPY migrations ./migrations
COPY src ./src
COPY examples ./examples
RUN mkdir -p /runtime/run

# 这两个参数用来放宽 release profile：
# `[profile.release]` 里的 `lto = "thin"` + `codegen-units = 1` 对全部依赖生效，
# 在低核/低内存的构建器上代价极大（实测 2 GB 内存会被打爆并卡死）。
# 生产镜像保持默认值即可（不要传这两个 build-arg）。
ARG CARGO_PROFILE_RELEASE_LTO=thin
ARG CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1

# ============================================================
# 构建器 A：在线（默认路径）
# ============================================================
FROM build-base AS builder

RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    CARGO_PROFILE_RELEASE_LTO="${CARGO_PROFILE_RELEASE_LTO}" \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS="${CARGO_PROFILE_RELEASE_CODEGEN_UNITS}" \
    cargo build --release --locked --bin blog-backend

# ============================================================
# 构建器 B：离线（本地/测试路径）
# 依赖上下文里的 `.cargo-cache/registry`，由 Makefile 从宿主机 cargo 缓存克隆而来。
# 该阶段只在显式 `--target image-offline` 时才会被解析，
# 因此 `.cargo-cache` 不存在也不会影响默认构建。
# ============================================================
FROM build-base AS builder-offline

COPY .cargo-cache/registry/ /usr/local/cargo/registry/

RUN CARGO_NET_OFFLINE=true \
    CARGO_PROFILE_RELEASE_LTO="${CARGO_PROFILE_RELEASE_LTO}" \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS="${CARGO_PROFILE_RELEASE_CODEGEN_UNITS}" \
    cargo build --release --locked --bin blog-backend

# 只导出编译产物，供 Melange 签包。后续运行阶段仅供本地兼容构建。
FROM scratch AS artifacts
COPY --from=builder /src/target/release/blog-backend /blog-backend
COPY LICENSE /LICENSE

# ============================================================
# 运行基座
# ============================================================
FROM gcr.io/distroless/static-debian13:nonroot@sha256:8ce6dd87e9823c5b48dcfb2c8604714ccb351ce59607327bcc4957448da279b5 AS runtime-base

LABEL org.opencontainers.image.licenses="LicenseRef-MITNC-1.0"
COPY LICENSE /usr/share/doc/blog-backend/LICENSE

# 默认 JWT 密钥、引导令牌和媒体都写入 /app/run。
COPY --from=build-base --chown=10001:10001 /runtime/ /app/
WORKDIR /app
USER 10001:10001

ENV BLOG_HTTP_BIND=0.0.0.0:8080 \
    BLOG_LOG_FORMAT=json

EXPOSE 8080
HEALTHCHECK --interval=10s --timeout=5s --retries=5 --start-period=20s \
  CMD ["/usr/local/bin/blog-backend", "--healthcheck"]

# 严格按规格书要求：进程只接受显式参数，不隐式改表结构（迁移要显式 --migrate）
ENTRYPOINT ["/usr/local/bin/blog-backend"]

# ============================================================
# 最终镜像：离线（必须放在默认目标之前，否则会变成默认目标）
# ============================================================
FROM runtime-base AS image-offline
COPY --from=builder-offline /src/target/release/blog-backend /usr/local/bin/blog-backend

# ============================================================
# 最终镜像：在线（放在最后 = Dockerfile 的默认目标）
# ============================================================
FROM runtime-base AS image
COPY --from=builder /src/target/release/blog-backend /usr/local/bin/blog-backend
