//! HTTP 处理器。
//!
//! Utoipa 会把结构体的文档注释写入 OpenAPI。已有请求体的 Rustdoc 使用
//! `concat!` 链接对应处理器，以保持已发布的 API 描述不变。

use crate::error::AppError;

pub mod account;
pub mod admin;
pub mod auth;
pub mod content;
pub mod feeds;
pub mod health;
pub mod metrics;
pub mod setup;

/// Return a stable Problem Details body instead of exposing parser errors.
pub struct Query<T>(T);

impl<S, T> axum::extract::FromRequestParts<S> for Query<T>
where
    S: Send + Sync,
    T: serde::de::DeserializeOwned,
{
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        axum::extract::Query::<T>::from_request_parts(parts, state)
            .await
            .map(|query| Self(query.0))
            .map_err(|_| AppError::BadRequest("Invalid query parameters".into()))
    }
}

/// 把任意错误包成 500（真实原因只进日志）。
fn internal(error: impl std::error::Error + Send + Sync + 'static) -> AppError {
    AppError::Internal(anyhow::Error::new(error))
}
