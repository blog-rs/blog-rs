//! 审计日志仓储。
//!
//! 规格书 §3 与 §4.4.8 的硬性要求：
//! * 所有权限变更、初始化、危险操作必须留痕；
//! * **审计写入失败时整个业务事务回滚**。
//!
//! 因此这里的写入函数一律接收 `&mut PgConnection`（事务连接），
//! 而不是 `&PgPool`——用类型强制「必须和业务操作在同一个事务里」。
//! 表上有 `audit_logs_append_only` 触发器拒绝 UPDATE/DELETE。

use serde_json::Value;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use super::{RepoError, map_sqlx};

/// 一条审计记录。
#[derive(Debug, Clone)]
pub struct AuditEntry<'a> {
    /// 操作者。初始化引导时还没有用户，可以是 `None`。
    pub actor_id: Option<Uuid>,
    /// 动作名，如 `bootstrap.completed`。
    pub action: &'a str,
    /// 目标类型，如 `user`。
    pub target_type: &'a str,
    /// 目标 id（字符串形式，因为不同资源的主键类型不同）。
    pub target_id: Option<String>,
    /// 变更前快照。
    pub before: Option<Value>,
    /// 变更后快照。
    pub after: Option<Value>,
    /// 客户端 IP。
    pub ip: Option<String>,
    /// 请求 id，用于与访问日志关联。
    pub request_id: Option<String>,
}

impl<'a> AuditEntry<'a> {
    /// 最简构造：只有动作与目标。
    #[must_use]
    pub const fn new(action: &'a str, target_type: &'a str) -> Self {
        Self {
            actor_id: None,
            action,
            target_type,
            target_id: None,
            before: None,
            after: None,
            ip: None,
            request_id: None,
        }
    }

    /// 设置操作者。
    #[must_use]
    pub const fn actor(mut self, actor_id: Uuid) -> Self {
        self.actor_id = Some(actor_id);
        self
    }

    /// 设置目标。
    #[must_use]
    pub fn target(mut self, target_id: impl Into<String>) -> Self {
        self.target_id = Some(target_id.into());
        self
    }

    /// 设置变更前快照。
    #[must_use]
    pub fn before(mut self, before: Value) -> Self {
        self.before = Some(before);
        self
    }

    /// 设置变更后快照。
    #[must_use]
    pub fn after(mut self, after: Value) -> Self {
        self.after = Some(after);
        self
    }

    /// 设置客户端 IP。
    ///
    /// 传 `String` 而不是 `IpAddr`：数据库列是 `inet`，非法值应当由数据库拒绝，
    /// 而不是在这里悄悄丢掉。写入失败会回滚整个事务，这正是我们要的行为。
    #[must_use]
    pub fn ip(mut self, ip: impl Into<String>) -> Self {
        self.ip = Some(ip.into());
        self
    }

    /// 设置请求 id。
    #[must_use]
    pub fn request_id(mut self, request_id: impl Into<String>) -> Self {
        self.request_id = Some(request_id.into());
        self
    }
}

fn audit_error(error: sqlx::Error) -> RepoError {
    metrics::counter!("blog_audit_write_failures_total").increment(1);
    map_sqlx(error)
}

/// 追加一条审计记录。
///
/// # Errors
/// 数据库错误。**调用方必须让整个业务事务回滚**（`?` 传递即可，
/// 因为本函数接收事务连接，事务 drop 时若不 commit 会自动回滚）。
pub async fn append(conn: &mut PgConnection, entry: AuditEntry<'_>) -> Result<(), RepoError> {
    sqlx::query(
        r"
        INSERT INTO audit_logs
            (actor_id, action, target_type, target_id, before, after, ip, request_id)
        VALUES ($1, $2, $3, $4, $5, $6, $7::inet, $8)
        ",
    )
    .bind(entry.actor_id)
    .bind(entry.action)
    .bind(entry.target_type)
    .bind(entry.target_id)
    .bind(entry.before)
    .bind(entry.after)
    .bind(entry.ip)
    .bind(entry.request_id)
    .execute(conn)
    .await
    .map_err(audit_error)?;

    Ok(())
}

/// 用连接池单独写一条审计记录。
///
/// **只在没有业务事务可依附时使用**（例如「刷新令牌复用检测」这类纯安全事件）。
/// 有业务写入的场景必须用 [`append`] 并传入事务连接——否则审计与业务可能不一致。
///
/// # Errors
/// 数据库错误。
pub async fn append_pool(pool: &PgPool, entry: AuditEntry<'_>) -> Result<(), RepoError> {
    let mut conn = pool.acquire().await.map_err(audit_error)?;
    append(&mut conn, entry).await
}
