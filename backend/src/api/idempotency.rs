//! HTTP handling for replay-enabled content writes.

use axum::http::HeaderMap;
use serde::Serialize;
use serde_json::Value;
use sqlx::PgConnection;

use crate::{
    error::{AppError, FieldError},
    repo::idempotency::{Claim, Request},
};

pub(crate) fn key(headers: &HeaderMap) -> Result<Option<String>, AppError> {
    let values = headers.get_all("idempotency-key");
    let mut values = values.iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_none()
        && let Ok(value) = value.to_str()
        && (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b':'))
    {
        return Ok(Some(value.to_owned()));
    }
    Err(AppError::Validation(vec![FieldError {
        field: "Idempotency-Key".to_owned(),
        message: "expected one key of 1–128 ASCII letters, digits, or -_.:".to_owned(),
    }]))
}

pub(crate) fn request(
    headers: &HeaderMap,
    scope: String,
    body: &impl Serialize,
) -> Result<Option<Request>, AppError> {
    key(headers)?
        .map(|key| {
            let body =
                serde_json::to_vec(body).map_err(|error| AppError::Internal(error.into()))?;
            Ok(Request::new(scope, key, &body))
        })
        .transpose()
}

pub(crate) fn setup_request(
    headers: &HeaderMap,
    secret: &[u8],
    body: &impl Serialize,
) -> Result<Option<Request>, AppError> {
    key(headers)?
        .map(|key| {
            let mut message = b"blog:bootstrap:idempotency\0".to_vec();
            serde_json::to_writer(&mut message, &(&key, body))
                .map_err(|error| AppError::Internal(error.into()))?;
            let digest = crate::auth::totp::hmac_sha256(secret, &message);
            Ok(Request::with_digest("setup".to_owned(), key, digest))
        })
        .transpose()
}

pub(crate) async fn replay(
    request: Option<&Request>,
    tx: &mut PgConnection,
) -> Result<Option<Value>, AppError> {
    let Some(request) = request else {
        return Ok(None);
    };
    match request
        .claim(tx)
        .await
        .map_err(|error| AppError::Internal(error.into()))?
    {
        Claim::First => Ok(None),
        Claim::Replay(response) => Ok(Some(response)),
        Claim::Conflict => Err(AppError::Conflict(
            "Idempotency-Key was already used for a different request".to_owned(),
        )),
    }
}

pub(crate) async fn finish(
    request: Option<&Request>,
    tx: &mut PgConnection,
    response: &Value,
) -> Result<(), AppError> {
    if let Some(request) = request {
        request
            .finish(tx, response)
            .await
            .map_err(|error| AppError::Internal(error.into()))?;
    }
    Ok(())
}
