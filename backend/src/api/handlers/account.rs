//! 注册、两步验证、邮箱验证、点赞与收藏。

use crate::api::cookies;
use crate::api::cookies::CookieKind;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::auth;
use crate::auth::totp;
use crate::error::{AppError, AppResult};
use crate::kv::KvStore;
use crate::repo::factors;
use axum::http::HeaderMap;
use std::time::Duration;
use uuid::Uuid;

fn seal_key(state: &AppState) -> Vec<u8> {
    state.config().auth.jwt_secret.expose().as_bytes().to_vec()
}

/// 一个 TOTP 码被接受后，在这么长时间内再次出现即视为重放。
///
/// `totp::accept` 容忍 ±1 步，所以同一个码在真实时间里最多有 90 秒可用；
/// 这段窗口内只认第一次。
const TOTP_REPLAY_WINDOW: Duration = Duration::from_secs(90);

/// Whether `code` is a currently valid TOTP code for the stored, sealed secret,
/// and consume it so the same code cannot be used twice inside its window.
///
/// 一次性使用是 TOTP 的固有短板：码本身不带序号，被偷看到一次就能在窗口内重放。
/// 邮箱验证码与恢复码本来就是一次性的，这里让 TOTP 与它们对齐。
///
/// # Errors
/// KV 不可用时返回内部错误（宁可失败也不放行未登记的码）。
async fn totp_code_matches(
    state: &AppState,
    user_id: Uuid,
    factor: &factors::FactorRow,
    code: &str,
) -> AppResult<bool> {
    let Some(secret) = factor
        .totp_secret_enc
        .as_deref()
        .and_then(|sealed| totp::open(&seal_key(state), sealed))
    else {
        return Ok(false);
    };
    if !totp::accept(
        &secret,
        code,
        jiff::Timestamp::now().as_second().max(0) as u64,
    ) {
        return Ok(false);
    }
    consume_totp(&state.kv(), user_id, code).await
}

async fn consume_totp(kv: &dyn KvStore, user_id: Uuid, code: &str) -> AppResult<bool> {
    // 键里只放码的哈希，不放码本身。
    let key = format!(
        "auth:totp-used:{user_id}:{}",
        factors::sha256_hex(code.trim())
    );
    // INCR and initial expiry are atomic. Concurrent requests across
    // instances can never both observe a previously unused code.
    let attempts = kv
        .incr_by(&key, 1, TOTP_REPLAY_WINDOW)
        .await
        .map_err(|error| AppError::Internal(error.into()))?;
    Ok(attempts == 1)
}

fn require_verified(user: &CurrentUser) -> Result<(), AppError> {
    if user.user.email_verified_at.is_none() {
        Err(AppError::EmailVerificationRequired)
    } else {
        Ok(())
    }
}

fn challenge_cookie(state: &AppState, headers: &HeaderMap) -> AppResult<String> {
    let raw = headers
        .get(axum::http::header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    cookies::get_cookie(
        raw,
        CookieKind::TwoFactorChallenge.name(state.config().auth.cookie_secure),
    )
    .ok_or_else(|| AppError::Unauthorized("Missing two-factor challenge".to_owned()))
}

fn invalid_code() -> AppError {
    AppError::Unauthorized("Invalid authentication code".to_owned())
}

fn recovery_codes() -> (Vec<String>, Vec<String>) {
    let mut codes = Vec::new();
    let mut hashes = Vec::new();
    for _ in 0..10 {
        let raw = auth::codec::to_base32(&auth::codec::random_bytes::<10>());
        hashes.push(factors::sha256_hex(&raw));
        codes.push(raw);
    }
    (codes, hashes)
}

mod registration;
pub use registration::*;

mod totp_enrollment;
pub use totp_enrollment::*;

mod totp_management;
pub use totp_management::*;

mod challenge;
pub use challenge::*;

mod email_challenge;
pub use email_challenge::*;

mod email_verification;
pub use email_verification::*;

mod reactions;
pub use reactions::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires Valkey"]
    async fn only_one_concurrent_totp_consumer_succeeds() {
        let client = redis::Client::open(std::env::var("BLOG_TEST_VALKEY_URL").unwrap()).unwrap();
        let kv = crate::kv::RedisKv::new(redis::aio::ConnectionManager::new(client).await.unwrap());
        let user = Uuid::new_v4();
        let (first, second) = tokio::join!(
            consume_totp(&kv, user, " 000123 "),
            consume_totp(&kv, user, "000123")
        );
        assert_ne!(first.unwrap(), second.unwrap());
        assert!(!consume_totp(&kv, user, "000123").await.unwrap());
        assert!(consume_totp(&kv, Uuid::new_v4(), "000123").await.unwrap());
    }
}
