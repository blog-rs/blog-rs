FROM docker.io/library/node:24-bookworm-slim@sha256:115c0283a4266dd3efe6c0cd3841738842d8fd66fb8b4fd2eebbaee2ff7d27b8 AS static-files

WORKDIR /src
# 固定 npm 官方发布包的 SHA-512，再离线安装，不执行依赖脚本。
RUN node --input-type=module -e '\
    import { createHash } from "node:crypto"; \
    import { writeFileSync } from "node:fs"; \
    const response = await fetch("https://registry.npmjs.org/pnpm/-/pnpm-10.34.9.tgz"); \
    if (!response.ok) throw new Error(`pnpm download failed (${response.status})`); \
    const archive = Buffer.from(await response.arrayBuffer()); \
    const integrity = createHash("sha512").update(archive).digest("base64"); \
    if (integrity !== "9JtajqD97bRLs8DB1ldQkqU8KVDZW3rRXfEfF5dId6LeOgHAfpNOmyjOcW5RwJqUlixzBtCb4uHksYqMh2L9Mg==") \
      throw new Error("pnpm tarball SHA-512 mismatch"); \
    writeFileSync("/tmp/pnpm.tgz", archive);' \
    && npm install --global --offline --ignore-scripts /tmp/pnpm.tgz \
    && rm /tmp/pnpm.tgz
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml .npmrc ./
ARG NPM_REGISTRY=https://registry.npmmirror.com
RUN --mount=type=cache,target=/src/.pnpm-store \
    pnpm install --frozen-lockfile --registry="$NPM_REGISTRY"

COPY astro.config.mjs tsconfig.json LICENSE ./
COPY fixtures/ ./fixtures/
COPY public/ ./public/
COPY src/ ./src/

ARG BLOG_DATA_SOURCE=api
ARG BLOG_ENV=prod
ARG BLOG_SITE_URL
ARG BLOG_API_ORIGIN
ARG BLOG_ALLOW_EMPTY_SITE=false
# Only the build step can read the optional BuildKit secret.
RUN --mount=type=secret,id=blog_ci_token \
    if [ -s /run/secrets/blog_ci_token ]; then \
      BLOG_CI_TOKEN="$(cat /run/secrets/blog_ci_token)" && export BLOG_CI_TOKEN; \
    fi && ASTRO_TELEMETRY_DISABLED=1 pnpm build \
    && test -f dist/sitemap-index.xml && chmod -R a+rX dist

FROM docker.io/library/rust:1.99-alpine@sha256:44819b27be4c97b0e4d7203bd2e02c4820f97700211b6a37fb4c246a2de59383 AS builder

WORKDIR /src
# Pingora 的 zlib-ng 依赖由 CMake 编译。
RUN apk add --no-cache build-base cmake

COPY LICENSE /LICENSE
COPY gateway/Cargo.toml gateway/Cargo.lock ./
COPY gateway/src/ ./src/
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    cargo build --release --locked --bin blog-gateway

FROM gcr.io/distroless/static-debian13:nonroot@sha256:8ce6dd87e9823c5b48dcfb2c8604714ccb351ce59607327bcc4957448da279b5

LABEL org.opencontainers.image.licenses="LicenseRef-MITNC-1.0"
COPY --from=builder /src/target/release/blog-gateway /usr/local/bin/blog-gateway
COPY --from=static-files /src/dist/ /var/www/blog/
USER 65532:65532

ENV BLOG_GATEWAY_BIND=0.0.0.0:8080 \
    BLOG_GATEWAY_STATIC_ROOT=/var/www/blog \
    BLOG_GATEWAY_UPSTREAM=app:8080 \
    BLOG_GATEWAY_PUBLIC_SCHEME=http
EXPOSE 8080
HEALTHCHECK --interval=10s --timeout=5s --retries=5 --start-period=10s \
  CMD ["/usr/local/bin/blog-gateway", "--healthcheck"]

ENTRYPOINT ["/usr/local/bin/blog-gateway"]
