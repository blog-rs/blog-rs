//! 显式依赖注入容器（规格书 §10：用 `AppState`，不引入重量级 DI 框架）。

use std::sync::Arc;
use std::time::Instant;

use metrics_exporter_prometheus::PrometheusHandle;
use sqlx::PgPool;

use crate::{auth::bootstrap::BootstrapTokenStore, config::Config, service::auth::AuthService};

/// 全局共享状态。所有字段均为 `Clone` 且内部使用 `Arc`/连接池，克隆成本极低。
#[derive(Clone)]
pub struct AppState {
    inner: Arc<Inner>,
}

struct Inner {
    config: Config,
    db: PgPool,
    valkey: redis::aio::ConnectionManager,
    prometheus: PrometheusHandle,
    bootstrap: Arc<BootstrapTokenStore>,
    auth: Arc<AuthService>,
    started_at: Instant,
}

impl AppState {
    /// 组装应用状态。
    pub fn new(
        config: Config,
        db: PgPool,
        valkey: redis::aio::ConnectionManager,
        prometheus: PrometheusHandle,
        bootstrap: Arc<BootstrapTokenStore>,
        auth: Arc<AuthService>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                config,
                db,
                valkey,
                prometheus,
                bootstrap,
                auth,
                started_at: Instant::now(),
            }),
        }
    }

    /// 配置（只读）。
    #[must_use]
    pub fn config(&self) -> &Config {
        &self.inner.config
    }

    /// PostgreSQL 连接池。
    #[must_use]
    pub fn db(&self) -> &PgPool {
        &self.inner.db
    }

    /// Valkey 连接管理器（内部自动重连，可克隆给并发任务使用）。
    pub fn valkey(&self) -> redis::aio::ConnectionManager {
        self.inner.valkey.clone()
    }

    /// 认证服务。
    #[must_use]
    pub fn auth(&self) -> &Arc<AuthService> {
        &self.inner.auth
    }

    /// 初始化引导令牌存储。
    #[must_use]
    pub fn bootstrap(&self) -> &Arc<BootstrapTokenStore> {
        &self.inner.bootstrap
    }

    /// 由 Valkey 连接管理器构造 KV 存储。
    #[must_use]
    pub fn kv(&self) -> crate::kv::RedisKv {
        crate::kv::RedisKv::new(self.inner.valkey.clone())
    }

    /// Prometheus 指标句柄。
    #[must_use]
    pub fn prometheus(&self) -> &PrometheusHandle {
        &self.inner.prometheus
    }

    /// 进程已运行时长（秒）。
    #[must_use]
    pub fn uptime_secs(&self) -> u64 {
        self.inner.started_at.elapsed().as_secs()
    }
}

impl std::fmt::Debug for AppState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppState")
            .field("env", &self.inner.config.app.env)
            .field("uptime_secs", &self.uptime_secs())
            .finish_non_exhaustive()
    }
}
