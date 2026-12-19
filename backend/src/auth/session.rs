//! 刷新令牌：一次性轮换 + 复用检测 + 全量登出。
//!
//! 这是本项目里**最容易被写错**的安全逻辑，因此把存储抽象成 [`KvStore`]，
//! 让轮换/复用检测/吊销这类状态机可以用内存实现充分单测，而不用先起 Valkey。
//!
//! # 令牌格式
//!
//! ```text
//! token = "<token_id>.<secret>"
//!   token_id = 16 个 hex 字符（8 字节随机）
//!   secret   = 64 个 hex 字符（32 字节随机）
//! ```
//!
//! **为什么把 token_id 与 secret 分开**：如果像常见做法那样直接拿令牌的前缀当 key，
//! 那么能读到 Valkey 的人就拿到了令牌的一部分比特。分开之后，Valkey 里只有
//! `token_id` 与 `sha256(secret)`，**不泄露 secret 的任何比特**。
//!
//! # 复用检测
//!
//! 旧令牌一旦被用过就写入 `auth:rt_used:<user>:<token_id>`（TTL 与原令牌相同）。
//! 之后任何人再拿同一个完整令牌 来刷新，就是**令牌泄露**的信号：
//! 立刻吊销该用户的**全部**会话并写审计，而不是只拒绝这一次。

use std::time::Duration;

use sha2::{Digest, Sha256};

use super::codec;
use crate::kv::{KvError, KvStore, RotationOutcome, SessionRotation};

// ---------------------------------------------------------------------------
// 键名
// ---------------------------------------------------------------------------

fn rt_key(user_id: &str, token_id: &str) -> String {
    format!("auth:rt:{user_id}:{token_id}")
}

fn rt_used_key(user_id: &str, token_id: &str) -> String {
    format!("auth:rt_used:{user_id}:{token_id}")
}

fn sessions_key(user_id: &str) -> String {
    format!("auth:sessions:{user_id}")
}

/// 反向索引：token_id → user_id。
///
/// 为什么需要它：刷新令牌的键是 `auth:rt:<user_id>:<token_id>`，
/// 而刷新请求只带来令牌本身——没有这个索引就**无法从 token_id 反查用户**。
/// 放在 Valkey 而不是把 user_id 编进令牌里：令牌里不该出现可被客户端解读的标识。
fn rt_owner_key(token_id: &str) -> String {
    format!("auth:rt_owner:{token_id}")
}

/// `sha256(secret)` 的 hex 表示。存哈希而不是明文 secret。
fn secret_hash(secret: &str) -> String {
    codec::to_hex(&Sha256::digest(secret.as_bytes()))
}

// ---------------------------------------------------------------------------
// 令牌
// ---------------------------------------------------------------------------

/// 一个新签发的刷新令牌。
#[derive(Debug, Clone)]
pub struct IssuedRefreshToken {
    /// 交给客户端的完整令牌（`<token_id>.<secret>`）。
    pub token: String,
    /// 令牌 id（Valkey key 的一部分，也会写审计）。
    pub token_id: String,
    /// 有效期。
    pub ttl: Duration,
}

/// 轮换成功后的结果。
#[derive(Debug, Clone)]
pub struct Rotated {
    /// 新的刷新令牌。
    pub issued: IssuedRefreshToken,
    /// 被替换掉的旧令牌 id（写审计用）。
    pub replaced_token_id: String,
    /// 该令牌签发时用户的会话版本。调用方必须与数据库中的当前版本比较。
    pub session_version: i64,
}

/// 刷新失败的原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefreshRejection {
    /// 令牌格式非法。
    Malformed,
    /// 找不到该 token_id 对应会话（已登出 / 已轮换 / 伪造）。
    Unknown,
    /// secret 与记录不符（伪造或篡改）。
    SecretMismatch,
    /// **检测到已使用过的令牌被再次提交** —— 视为令牌泄露。
    ReuseDetected {
        /// 被复用的 token_id。
        token_id: String,
        /// Only invalidate access tokens in the compromised generation.
        session_version: i64,
    },
    /// 令牌签发后用户会话版本被递增（改密、封禁或登出全部）。
    SessionRevoked,
}

impl std::fmt::Display for RefreshRejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed => f.write_str("malformed refresh token"),
            Self::Unknown => f.write_str("unknown refresh token"),
            Self::SecretMismatch => f.write_str("refresh token secret mismatch"),
            Self::ReuseDetected { token_id, .. } => {
                write!(f, "refresh token reuse detected (token_id={token_id})")
            }
            Self::SessionRevoked => f.write_str("refresh token predates a session revocation"),
        }
    }
}

/// 刷新令牌存储。
pub struct RefreshTokenStore {
    kv: std::sync::Arc<dyn KvStore>,
    ttl: Duration,
}

impl RefreshTokenStore {
    /// 构造。`ttl` 即 refresh token 的有效期（规格书：7–30 天）。
    #[must_use]
    pub fn new(kv: std::sync::Arc<dyn KvStore>, ttl: Duration) -> Self {
        Self { kv, ttl }
    }

    /// 有效期。
    #[must_use]
    pub const fn ttl(&self) -> Duration {
        self.ttl
    }

    /// 签发一个全新的刷新令牌（登录时调用）。
    ///
    /// # Errors
    /// KV 写入失败时返回错误。
    pub async fn issue(
        &self,
        user_id: &str,
        session_version: i64,
    ) -> Result<IssuedRefreshToken, KvError> {
        let issued = self.generate();
        self.store(user_id, &issued, session_version).await?;
        Ok(issued)
    }

    /// 一次性轮换。
    ///
    /// 成功时旧令牌立即失效（并记入 used 集合），返回新令牌。
    /// 检测到复用时，会**吊销该用户全部会话**后再返回
    /// [`RefreshRejection::ReuseDetected`]。
    ///
    /// # Errors
    /// KV 操作失败时返回错误（区别于"令牌不合法"这种正常拒绝）。
    pub async fn rotate(
        &self,
        user_id: &str,
        presented: &str,
    ) -> Result<Result<Rotated, RefreshRejection>, KvError> {
        let Some((token_id, secret)) = split_token(presented) else {
            return Ok(Err(RefreshRejection::Malformed));
        };

        let key = rt_key(user_id, token_id);
        let stored = match self.kv.get(&key).await? {
            Some(record) => record,
            None => match self.kv.get(&rt_used_key(user_id, token_id)).await? {
                Some(record) => record,
                None => return Ok(Err(RefreshRejection::Unknown)),
            },
        };
        // 兼容旧的 64 位十六进制值（没有版本字段时按 0 处理）；新值带
        // `:<session_version>`，轮换时必须原样保留，交给 AuthService 与数据库比较。
        let Some((stored_hash, session_version)) = parse_stored(&stored) else {
            return Ok(Err(RefreshRejection::Unknown));
        };

        if !codec::constant_time_eq(stored_hash.as_bytes(), secret_hash(secret).as_bytes()) {
            return Ok(Err(RefreshRejection::SecretMismatch));
        }

        let issued = self.generate();
        let replacement = issued.record(session_version);
        let outcome = self
            .kv
            .rotate_session(SessionRotation {
                user: user_id,
                old_id: token_id,
                expected: &stored,
                version: session_version,
                new_id: &issued.token_id,
                replacement: &replacement,
                ttl: self.ttl,
            })
            .await?;
        Ok(match outcome {
            RotationOutcome::Rotated => Ok(Rotated {
                issued,
                replaced_token_id: token_id.to_owned(),
                session_version,
            }),
            RotationOutcome::Reused => Err(RefreshRejection::ReuseDetected {
                token_id: token_id.to_owned(),
                session_version,
            }),
            RotationOutcome::Missing => Err(RefreshRejection::Unknown),
        })
    }

    /// 吊销指定会话（登出当前设备）。
    ///
    /// # Errors
    /// KV 操作失败时返回错误。
    pub async fn revoke(&self, user_id: &str, token_id: &str) -> Result<(), KvError> {
        self.kv.del(&rt_key(user_id, token_id)).await?;
        // 与轮换一样，必须同时从会话集合与反向索引里摘掉
        self.kv.set_remove(&sessions_key(user_id), token_id).await?;
        self.kv.del(&rt_owner_key(token_id)).await
    }

    /// 吊销该用户的全部会话（"登出全部设备"、以及复用检测触发时）。
    ///
    /// # Errors
    /// KV 操作失败时返回错误。
    pub async fn revoke_all(&self, user_id: &str) -> Result<usize, KvError> {
        let key = sessions_key(user_id);
        let members = self.kv.set_members(&key).await?;

        for token_id in &members {
            self.kv.del(&rt_key(user_id, token_id)).await?;
            self.kv.del(&rt_owner_key(token_id)).await?;
            // Deliberately do NOT record these as "used". A used marker means
            // "this token was legitimately rotated and is now being replayed",
            // which triggers reuse detection and revokes the user's sessions.
            // A token revoked by logout/logout-all/password change was never
            // rotated; treating it as reuse would let a stale client keep
            // killing the user's newer, legitimate sessions.
        }
        self.kv.set_clear(&key).await?;

        Ok(members.len())
    }

    /// 由 token_id 反查 user_id。
    ///
    /// # Errors
    /// KV 读取失败时返回错误。
    pub async fn lookup_user(&self, token_id: &str) -> Result<Option<String>, KvError> {
        self.kv.get(&rt_owner_key(token_id)).await
    }

    /// 该用户当前活跃会话数。
    ///
    /// # Errors
    /// KV 操作失败时返回错误。
    pub async fn active_sessions(&self, user_id: &str) -> Result<usize, KvError> {
        Ok(self.kv.set_members(&sessions_key(user_id)).await?.len())
    }

    fn generate(&self) -> IssuedRefreshToken {
        let (token_id, _) = codec::random_token::<8>();
        let (secret, _) = codec::random_token::<32>();
        IssuedRefreshToken {
            token: format!("{token_id}.{secret}"),
            token_id,
            ttl: self.ttl,
        }
    }

    async fn store(
        &self,
        user_id: &str,
        issued: &IssuedRefreshToken,
        session_version: i64,
    ) -> Result<(), KvError> {
        let record = issued.record(session_version);
        self.kv
            .set_ex(&rt_key(user_id, &issued.token_id), &record, self.ttl)
            .await?;
        self.kv
            .set_add(&sessions_key(user_id), &issued.token_id)
            .await?;
        self.kv
            .set_ex(&rt_owner_key(&issued.token_id), user_id, self.ttl)
            .await?;
        Ok(())
    }
}

impl IssuedRefreshToken {
    fn record(&self, session_version: i64) -> String {
        let secret = self
            .token
            .split_once('.')
            .map(|(_, s)| s)
            .unwrap_or_default();
        format!("{}:{session_version}", secret_hash(secret))
    }
}

/// 解析刷新令牌的存储值。
///
/// 新格式是 `<sha256(secret)>:<session_version>`；升级前写入的纯哈希值按版本 0
/// 读取，以便不停机升级（这些会话在本轮部署后仍可使用，直到过期或被吊销）。
fn parse_stored(raw: &str) -> Option<(String, i64)> {
    let (hash, version) = match raw.split_once(':') {
        Some((hash, version)) => (hash, Some(version)),
        None => (raw, None),
    };
    if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let session_version = match version {
        Some(raw_version) => raw_version.parse::<i64>().ok()?,
        None => 0,
    };
    Some((hash.to_owned(), session_version))
}

/// 拆分 `<token_id>.<secret>`。
fn split_token(token: &str) -> Option<(&str, &str)> {
    let (token_id, secret) = token.split_once('.')?;
    // token_id 固定 16 个 hex 字符，secret 固定 64 个——长度不符直接判为非法，
    // 避免把畸形输入送进后面的比较逻辑
    if token_id.len() != 16 || secret.len() != 64 {
        return None;
    }
    if codec::from_hex(token_id).is_none() || codec::from_hex(secret).is_none() {
        return None;
    }
    Some((token_id, secret))
}

#[cfg(test)]
mod tests;
