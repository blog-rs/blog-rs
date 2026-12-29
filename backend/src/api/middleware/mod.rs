//! HTTP 中间件。
//!
//! 每个中间件都必须显式处理失败路径，不依赖框架默认的 500 文本响应，
//! 以保证所有错误都符合 RFC 9457。

use crate::error::AppError;
use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use std::time::Duration;

pub mod auth;

/// 请求处理超时中间件。
///
/// 超时返回 `504 Gateway Timeout` 的 Problem Details，而不是让连接悬空。
pub async fn timeout(State(duration): State<Duration>, request: Request, next: Next) -> Response {
    match tokio::time::timeout(duration, next.run(request)).await {
        Ok(response) => response,
        Err(_elapsed) => {
            tracing::warn!(
                timeout_ms = duration.as_millis(),
                "request timed out; aborted"
            );
            AppError::GatewayTimeout.into_response()
        }
    }
}

mod observe;
pub(crate) use observe::observe;

mod exploit;
pub use exploit::*;

mod origin;
pub use origin::*;

mod response_headers;
pub use response_headers::*;

mod ci;
mod rate_limit;
pub use rate_limit::*;

mod second_factor;
pub use second_factor::*;

#[cfg(test)]
mod tests;
