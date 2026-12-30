//! 请求/响应 DTO。
//!
//! 约定：
//! - DTO 是**对外契约**，与领域模型解耦；领域模型的变化不应直接改变 API 形状。
//! - 每个 DTO 都派生 [`utoipa::ToSchema`]，`openapi.json` 由这些定义生成，
//!   因此**文档与实现同源**，不存在手写文档与代码漂移的问题。
//! - 这里不出现任何数据库类型（`sqlx` 的 `FromRow` 结构体在 `repo` 层）。
//!
//! 注意：本文件里的 `///` 文档注释会被 utoipa 直接用作 OpenAPI 的 `description`，
//! 属于**对外输出**，因此一律英文（运行时输出不做 i18n）。
//! 普通代码注释（`//`）不受此约束。

pub mod auth;
pub(crate) mod responses;

use serde::Serialize;
use utoipa::ToSchema;

/// Availability of a single dependency: `up` or `down`.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum DependencyState {
    /// The dependency is reachable.
    Up,
    /// The dependency is not reachable.
    Down,
}

impl DependencyState {
    /// 由布尔可用性转换。
    #[must_use]
    pub const fn from_up(up: bool) -> Self {
        if up { Self::Up } else { Self::Down }
    }
}

/// Per-dependency status reported by `/readyz`.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
pub struct Dependencies {
    /// PostgreSQL status.
    pub postgresql: DependencyState,
    /// Valkey status.
    pub valkey: DependencyState,
}

/// `data` payload of `GET /healthz`.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
pub struct HealthData {
    /// Always `ok`.
    pub status: &'static str,
}

/// `data` payload of `GET /readyz`.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
pub struct ReadinessData {
    /// Always `ready`.
    pub status: &'static str,
    /// Per-dependency status.
    pub dependencies: Dependencies,
    /// Seconds since the process started.
    pub uptime_secs: u64,
}
