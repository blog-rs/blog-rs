//! 仓储层：所有 SQL 只出现在这里。
//!
//! 约定（DESIGN §2.1）：
//! * **全部使用 `sqlx` 的运行时参数绑定**，没有任何字符串拼 SQL；
//! * PG 枚举列一律用 `::text` 转换后再映射到 `String`，避免为每个枚举写一套
//!   `sqlx::Type` 映射（枚举的权威定义在 Rust 侧，数据库只负责约束）；
//! * 动态排序等无法参数化的部分由上层传白名单枚举进来，**绝不**接受原始字符串。

pub mod articles;
pub mod audit;
pub mod bootstrap;
pub mod catalog;
pub mod factors;
pub(crate) mod feeds;
pub mod idempotency;
pub mod social;
pub mod users;

use sqlx::PgPool;

/// 仓储的共享上下文。刻意很薄：它只是把连接池包一层，
/// 真正的仓储逻辑是各模块里显式接收 `&PgPool` / `&mut PgConnection` 的函数。
///
/// 这样做的原因：事务里的操作必须接收 `&mut PgConnection` 而不是 `&PgPool`，
/// 如果仓储把池藏起来，就没法在同一次事务里组合多个操作。
#[derive(Clone)]
pub struct Repo {
    pool: PgPool,
}

impl Repo {
    /// 新建。
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// 连接池。
    #[must_use]
    pub const fn pool(&self) -> &PgPool {
        &self.pool
    }
}

impl std::fmt::Debug for Repo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Repo").finish_non_exhaustive()
    }
}

/// 仓储错误。把 `sqlx` 的错误包一层，避免它扩散到 domain/service 层。
#[derive(Debug, thiserror::Error)]
pub enum RepoError {
    /// 数据库错误。**内部错误详情不会返回给客户端**，只进日志。
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),
    /// 违反了唯一约束（用户名/邮箱/root 唯一）。
    #[error("unique constraint violated: {0}")]
    Conflict(String),
}

impl RepoError {
    /// 是否是唯一约束冲突。上层据此返回 409 而不是 500。
    #[must_use]
    pub fn is_conflict(&self) -> bool {
        matches!(self, Self::Conflict(_))
            || matches!(self, Self::Database(sqlx::Error::Database(e)) if e.is_unique_violation())
    }
}

/// 调用方用 `?` 时自动识别唯一约束冲突。
pub(crate) fn map_sqlx(error: sqlx::Error) -> RepoError {
    if let sqlx::Error::Database(ref db_error) = error
        && db_error.is_unique_violation()
    {
        return RepoError::Conflict(db_error.constraint().unwrap_or("unknown").to_owned());
    }
    RepoError::Database(error)
}
