//! 键值存储抽象。
//!
//! 放在 crate 根而不是 `auth` 下面，是因为它不只服务于认证：限流计数、EOL 缓存、
//! bootstrap 锁后续都要用它。让 `auth` 之外的东西去 import `auth::session::KvStore`
//! 会把依赖方向弄反。
//!
//! * [`MemoryKv`] —— 单元测试用。行为刻意对齐 Valkey：TTL 到点后读不到。
//! * [`RedisKv`] —— 生产实现，走 Valkey（RESP 协议兼容）。

mod memory;
mod valkey;

pub use memory::MemoryKv;
pub use valkey::RedisKv;

use std::{future::Future, pin::Pin, time::Duration};

/// `KvStore` 方法返回的装箱 Future。
///
/// 用显式 `BoxFuture` 而不是 `async fn in trait`：后者目前还不能让 trait 保持 `dyn` 可用，
/// 而我们需要 `Arc<dyn KvStore>` 来做依赖注入与测试替身。
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// KV 存储错误。
#[derive(Debug, thiserror::Error)]
pub enum KvError {
    /// 后端不可达或命令执行失败。
    #[error("kv backend error: {0}")]
    Backend(String),
}

/// Atomic replacement of a verified refresh record and its indexes.
pub struct SessionRotation<'a> {
    /// Session owner.
    pub user: &'a str,
    /// Token being replaced.
    pub old_id: &'a str,
    /// Verified hash and original session version.
    pub expected: &'a str,
    /// Session generation being rotated.
    pub version: i64,
    /// Successor token ID.
    pub new_id: &'a str,
    /// Successor hash and session version.
    pub replacement: &'a str,
    /// Lifetime of the successor.
    pub ttl: Duration,
}

/// A concurrent logout must never recreate a session.
pub enum RotationOutcome {
    /// Successor was installed.
    Rotated,
    /// Replay revoked the compromised generation.
    Reused,
    /// Record expired or was revoked.
    Missing,
}

/// 本项目用到的 KV 操作子集。
///
/// 刻意只定义用得到的操作，而不是暴露 redis 的全部能力：抽象面越小，
/// 内存实现与真实实现之间的行为差异越难藏。
///
/// # ⚠️ 键是**有类型**的
///
/// Valkey（以及 Redis）里一个键只能是一种类型：对字符串键执行 `SADD` 会直接
/// 报 `WRONGTYPE`。调用方必须给不同用途使用不同的键前缀，例如
/// `auth:rt:<user>:<id>`（字符串）与 `auth:sessions:<user>`（集合）。
///
/// [`MemoryKv`] 把字符串与集合存在两张表里，因此**比 Valkey 更宽容**：
/// 同一个键混用两种类型时它不会报错。这是有意的取舍（让测试替身保持简单），
/// 但也意味着**单元测试证明不了**键前缀是否冲突——这一条只能靠真实 Valkey 的
/// 集成测试（见 `tests/valkey_kv.rs`，它正是因为踩到 WRONGTYPE 才写成现在这样）。
pub trait KvStore: Send + Sync {
    /// Compare and swap a session, or revoke the replayed session generation.
    fn rotate_session<'a>(
        &'a self,
        op: SessionRotation<'a>,
    ) -> BoxFuture<'a, Result<RotationOutcome, KvError>>;

    /// 读取一个键。
    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<String>, KvError>>;

    /// Atomically remove and return a live value.
    fn take<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<String>, KvError>>;

    /// Replace a matching live value while preserving its expiry.
    fn compare_exchange<'a>(
        &'a self,
        key: &'a str,
        expected: &'a str,
        value: &'a str,
    ) -> BoxFuture<'a, Result<bool, KvError>>;

    /// 写入并设置过期时间。
    fn set_ex<'a>(
        &'a self,
        key: &'a str,
        value: &'a str,
        ttl: Duration,
    ) -> BoxFuture<'a, Result<(), KvError>>;

    /// 删除一个键。
    fn del<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<(), KvError>>;

    /// 向集合加入成员（幂等）。
    fn set_add<'a>(&'a self, key: &'a str, member: &'a str) -> BoxFuture<'a, Result<(), KvError>>;

    /// 从集合移除成员（幂等）。
    fn set_remove<'a>(
        &'a self,
        key: &'a str,
        member: &'a str,
    ) -> BoxFuture<'a, Result<(), KvError>>;

    /// 列出集合成员。
    fn set_members<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Vec<String>, KvError>>;

    /// 删除整个集合。
    fn set_clear<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<(), KvError>>;

    /// 原子自增并返回新值；键不存在时视为 0。用于限流计数。
    fn incr_by<'a>(
        &'a self,
        key: &'a str,
        delta: i64,
        ttl: Duration,
    ) -> BoxFuture<'a, Result<i64, KvError>>;
}

#[cfg(test)]
mod tests;
