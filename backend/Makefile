# 个人博客后端 —— 开发与测试任务
#
# 数据库容器使用 Apple `container` CLI（macOS 26+）。
# 若你的机器上有 Docker，可把 CONTAINER 变量改为 `docker`。
#
# 已有 PostgreSQL 与 Valkey 在运行时，使用 make migrate，再使用 make run。
# make db-up 适用于可清空的开发环境，会删除并重建同名容器。
#
CONTAINER ?= container
PG_IMAGE  ?= docker.io/library/postgres:17-alpine
VK_IMAGE  ?= docker.io/valkey/valkey:8-alpine
PG_NAME   ?= blog-postgres
VK_NAME   ?= blog-valkey
PG_PORT   ?= 5432
VK_PORT   ?= 6379

# 测试用连接串：与 src/config 的默认值保持一致
DATABASE_URL ?= postgres://blog:blog@127.0.0.1:$(PG_PORT)/blog
VALKEY_URL   ?= redis://127.0.0.1:$(VK_PORT)/0

# 本项目把 CARGO_HOME 放在工作区内，避免沙箱/权限问题；按需覆盖即可
CARGO_HOME ?= $(CURDIR)/.cargo-home
export CARGO_HOME
export DATABASE_URL
export VALKEY_URL

.DEFAULT_GOAL := help

.PHONY: help
help: ## 显示所有可用目标
	@grep -E '^[a-zA-Z_-]+:.*?## .*$$' $(MAKEFILE_LIST) \
		| awk 'BEGIN {FS = ":.*?## "}; {printf "  \033[36m%-18s\033[0m %s\n", $$1, $$2}'

# ---------------------------------------------------------------- 容器

.PHONY: db-up
db-up: ## 启动 PostgreSQL 与 Valkey 容器并等待就绪（会重建容器，数据清空）
	@$(CONTAINER) system status >/dev/null 2>&1 || $(CONTAINER) system start
	@# 只在本地缺失时才拉镜像：Apple container 没有 --pull 策略开关，
	@# 无条件 pull 会让本地开发依赖镜像仓库的可用性（实测会 connectTimeout 直接失败）。
	@for img in $(PG_IMAGE) $(VK_IMAGE); do \
		name=$${img%:*}; tag=$${img##*:}; \
		if $(CONTAINER) image list 2>/dev/null | awk '{print $$1":"$$2}' | grep -qxF "$$name:$$tag"; then \
			echo "  镜像已在本地，跳过拉取: $$name:$$tag"; \
		else \
			echo "  本地缺失，拉取: $$name:$$tag"; \
			$(CONTAINER) image pull "$$name:$$tag" || exit 1; \
		fi; \
	done
	-@$(CONTAINER) stop $(PG_NAME) >/dev/null 2>&1
	-@$(CONTAINER) stop $(VK_NAME) >/dev/null 2>&1
	-@$(CONTAINER) delete $(PG_NAME) >/dev/null 2>&1
	-@$(CONTAINER) delete $(VK_NAME) >/dev/null 2>&1
	@$(CONTAINER) run -d --name $(VK_NAME) -p $(VK_PORT):6379 $(VK_IMAGE) >/dev/null
	@$(CONTAINER) run -d --name $(PG_NAME) -p $(PG_PORT):5432 \
		-e POSTGRES_USER=blog -e POSTGRES_PASSWORD=blog -e POSTGRES_DB=blog \
		$(PG_IMAGE) >/dev/null
	@$(MAKE) --no-print-directory db-wait

.PHONY: db-wait
db-wait: ## 等待数据库端口就绪
	@printf '等待 PostgreSQL'
	@for i in $$(seq 1 60); do \
		if $(CONTAINER) logs $(PG_NAME) 2>&1 | grep -q "ready to accept connections"; then \
			printf ' 就绪\n'; exit 0; \
		fi; \
		printf '.'; sleep 1; \
	done; \
	printf ' 超时\n'; exit 1

.PHONY: db-down
db-down: ## 停止并删除数据库容器
	-@$(CONTAINER) stop $(PG_NAME)
	-@$(CONTAINER) stop $(VK_NAME)
	-@$(CONTAINER) delete $(PG_NAME)
	-@$(CONTAINER) delete $(VK_NAME)

.PHONY: db-logs
db-logs: ## 查看数据库容器日志
	@$(CONTAINER) logs $(PG_NAME) | tail -30
	@$(CONTAINER) logs $(VK_NAME) | tail -30

.PHONY: db-shell
db-shell: ## 进入数据库 psql 交互终端
	@$(CONTAINER) exec -it $(PG_NAME) psql -U blog -d blog

.PHONY: db-reset
db-reset: db-down db-up ## 重建全新数据库（清空数据）

# ---------------------------------------------------------------- 构建

.PHONY: fmt
fmt: ## 格式化
	cargo fmt --all

.PHONY: check
check: fmt ## 格式 + clippy + 单元测试（本机可完全验证）
	cargo fmt --all -- --check
	cargo clippy --all-targets -- -D warnings
	cargo test

.PHONY: test-integration
test-integration: ## 跑需要真实依赖的集成测试（用 --ignored，缺环境变量会失败而不是静默跳过）
	BLOG_TEST_VALKEY_URL=$(VALKEY_URL) BLOG_TEST_DATABASE_URL=$(DATABASE_URL) \
		cargo test --all-targets -- --ignored

.PHONY: migrate
migrate: ## 对当前数据库执行迁移
	cargo run -- --migrate

.PHONY: run
run: ## 启动服务（dev 模式）
	BLOG_ENV=dev cargo run

.PHONY: serve
serve: ## 启动服务并等待 Ctrl+C
	cargo run

# ---------------------------------------------------------------- 容器化整栈（Apple container）

# 容器访问**宿主机**的网关地址。数据库用 -p 发布到宿主机，容器通过这个地址回连，
# 比直接写数据库容器 IP 稳定（容器重建后 IP 会变，已发布端口不会）。
# 实测：container network list 的 default 子网为 192.168.64.0/24，网关即 .1
STACK_HOST_IP ?= 192.168.64.1
BACKEND_NAME  ?= blog-backend
BACKEND_IMAGE ?= blog-backend:dev

# 构建器默认只有 2 CPU / 2048 MB（`container builder` 没有 create 子命令，无法预设），
# `container build` 的 -c/-m 是唯一可调项。Rust 编译是 CPU 与内存密集型的，这两个值影响极大。
#
# 实测教训：默认 2 GB 内存下，`lto = "thin"` + `codegen-units = 1` 会把构建器内存打满，
# 进程卡在 CPU 0.4% / 内存 1.87GiB/2.00GiB / Block I/O 完全冻结——**不是慢，是卡死**。
BUILD_CPUS ?= 8
BUILD_MEM  ?= 8G
# 构建日志落盘：`container build` 的输出被管道缓冲后看不到中间过程，
# 落盘后可以 grep 出 `(registry \`rsproxy-sparse\`)` 来证明 crate 确实走的国内源。
BUILD_LOG  ?= .build.log
# `stack-up` 用哪个构建目标：默认 fast（能快速把整栈跑起来）；
# 要产出忠实于生产 profile 的镜像，用 `make stack-up STACK_BUILD=stack-build`。
STACK_BUILD ?= stack-build-fast

.PHONY: stack-build
stack-build: ## 构建后端容器镜像（忠实于生产 release profile）
	$(CONTAINER) build -c $(BUILD_CPUS) -m $(BUILD_MEM) -t $(BACKEND_IMAGE) . 2>&1 | tee $(BUILD_LOG)

.PHONY: seed-cargo-cache
seed-cargo-cache: ## 把宿主机 cargo 缓存克隆为 .cargo-cache（APFS 写时复制，秒级完成，不额外占盘）
	@test -d .cargo-home/registry || { echo "缺少 .cargo-home/registry：请先在宿主机执行 cargo fetch"; exit 1; }
	@rm -rf .cargo-cache
	@mkdir -p .cargo-cache
	@cp -Rc .cargo-home/registry .cargo-cache/registry 2>/dev/null \
		|| cp -R .cargo-home/registry .cargo-cache/registry
	@printf '  已准备 .cargo-cache（%s）\n' "$$(du -sh .cargo-cache | cut -f1)"

.PHONY: stack-build-fast
stack-build-fast: seed-cargo-cache ## 离线构建：克隆宿主机缓存 + --offline，绕开国内镜像的慢 crate 超时
	$(CONTAINER) build -c $(BUILD_CPUS) -m $(BUILD_MEM) --target image-offline \
		--build-arg CARGO_PROFILE_RELEASE_LTO=false \
		--build-arg CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 \
		-t $(BACKEND_IMAGE) . 2>&1 | tee $(BUILD_LOG)

.PHONY: stack-up
stack-up: db-up $(STACK_BUILD) stack-run ## 起数据库 + 构建 + 起后端（注意：db-up 会重建数据库）

.PHONY: stack-run
stack-run: ## 只（重新）启动后端容器，不动数据库
	-@$(CONTAINER) stop $(BACKEND_NAME) >/dev/null 2>&1
	-@$(CONTAINER) delete $(BACKEND_NAME) >/dev/null 2>&1
	@$(CONTAINER) run -d --name $(BACKEND_NAME) -p 8080:8080 \
		-e BLOG_ENV=dev \
		-e BLOG_HTTP_BIND=0.0.0.0:8080 \
		-e BLOG_LOG_FORMAT=pretty \
		-e BLOG_DATABASE_URL=postgres://blog:blog@$(STACK_HOST_IP):5432/blog \
		-e BLOG_VALKEY_URL=redis://$(STACK_HOST_IP):6379/0 \
		$(BACKEND_IMAGE) --migrate >/dev/null
	@$(MAKE) --no-print-directory stack-verify

.PHONY: stack-down
stack-down: ## 停止并删除后端容器（数据库保留）
	-@$(CONTAINER) stop $(BACKEND_NAME)
	-@$(CONTAINER) delete $(BACKEND_NAME)

.PHONY: stack-logs
stack-logs: ## 查看后端容器日志
	@$(CONTAINER) logs $(BACKEND_NAME) 2>&1 | tail -40

.PHONY: stack-verify
stack-verify: ## 校验整栈：healthz / readyz / openapi
	@printf '等待后端就绪'
	@for i in $$(seq 1 60); do \
		if curl -fsS -m 2 http://127.0.0.1:8080/healthz >/dev/null 2>&1; then printf ' 就绪\n'; break; fi; \
		printf '.'; sleep 1; \
	done
	@echo "--- /healthz ---"; curl -s -m 5 http://127.0.0.1:8080/healthz; echo
	@echo "--- /readyz  ---"; curl -s -m 5 http://127.0.0.1:8080/readyz; echo
	@echo "--- openapi   ---"; curl -s -m 5 http://127.0.0.1:8080/openapi.json | head -c 120; echo
