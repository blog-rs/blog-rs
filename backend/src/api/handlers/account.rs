//! 注册、两步验证、邮箱验证、点赞与收藏。

use crate::api::cookies;
use crate::api::cookies::CookieKind;
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::auth;
use crate::auth::totp;
use crate::error::{AppError, AppResult};
use crate::repo::factors;
use axum::http::HeaderMap;

fn seal_key(state: &AppState) -> Vec<u8> {
    state.config().auth.jwt_secret.expose().as_bytes().to_vec()
}

/// Whether `code` is a currently valid TOTP code for the stored, sealed secret.
fn totp_code_matches(state: &AppState, factor: &factors::FactorRow, code: &str) -> bool {
    factor
        .totp_secret_enc
        .as_deref()
        .and_then(|sealed| totp::open(&seal_key(state), sealed))
        .is_some_and(|secret| {
            totp::accept(
                &secret,
                code,
                jiff::Timestamp::now().as_second().max(0) as u64,
            )
        })
}

fn require_verified(user: &CurrentUser) -> Result<(), AppError> {
    if user.user.email_verified_at.is_none() {
        Err(AppError::EmailVerificationRequired)
    } else {
        Ok(())
    }
}

fn challenge_cookie(headers: &HeaderMap) -> AppResult<String> {
    let raw = headers
        .get(axum::http::header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    cookies::get_cookie(raw, CookieKind::TwoFactorChallenge.name())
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
