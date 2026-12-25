//! 统一错误模型：RFC 9457 Problem Details。
//!
//! 设计要点：
//! - 对外只暴露稳定的 `type` / `title` / `status` / `detail`，**绝不**回显 SQL、栈帧或内部路径；
//! - 内部错误（数据库、上游依赖）在服务端以 `tracing::error!` 记录，对客户端一律 500 + 通用文案；
//! - 所有错误响应体都经过 [`crate::api::json::escape_json_for_html`] 处理，
//!   转义 `<` `>` `&` `U+2028` `U+2029`（规格书 §7.2 第 3 条）。

use axum::{
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use jiff_sqlx::Timestamp;

/// Problem Details 的媒体类型。
pub const PROBLEM_JSON: &str = "application/problem+json";

/// 字段级校验错误。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
pub struct FieldError {
    /// 出错的字段（JSON Pointer 或字段名）。
    pub field: String,
    /// 人类可读的原因。
    pub message: String,
}

/// RFC 9457 响应体。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
pub struct ProblemDetails {
    /// 问题类型的稳定标识 URI。
    #[serde(rename = "type")]
    pub type_uri: String,
    /// 简短、稳定、人类可读的标题。
    pub title: String,
    /// HTTP 状态码。
    pub status: u16,
    /// 本次问题的具体说明。
    pub detail: String,
    /// 出错的具体请求路径。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    /// 字段级错误列表（仅校验类错误携带）。
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub errors: Vec<FieldError>,
    /// 封禁截止时间（仅 `account-banned` 携带；缺省表示永久封禁）。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub banned_until: Option<String>,
    /// 封禁原因（仅 `account-banned` 携带）。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ban_reason: Option<String>,
}

/// 问题类型 URI 前缀。
const TYPE_PREFIX: &str = "https://blog-backend.local/problems/";

impl ProblemDetails {
    /// 构造一个 Problem Details。
    #[must_use]
    pub fn new(status: StatusCode, slug: &str, title: &str, detail: impl Into<String>) -> Self {
        Self {
            type_uri: format!("{TYPE_PREFIX}{slug}"),
            title: title.to_owned(),
            status: status.as_u16(),
            detail: detail.into(),
            instance: None,
            errors: Vec::new(),
            banned_until: None,
            ban_reason: None,
        }
    }
}

/// 应用统一错误类型。
///
/// `Display` 文案用于**日志输出**，因此同样是英文（运行时输出不做 i18n）。
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    /// 400：请求语义非法。
    #[error("bad request: {0}")]
    BadRequest(String),
    /// 401：未认证或凭据无效。
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    /// 403：已认证但无权执行；`reason` 会写入审计日志。
    #[error("forbidden: {reason}")]
    Forbidden {
        /// 拒绝原因（可记录，用于审计）。
        reason: String,
    },
    /// 404：资源不存在（**也包括"存在但当前主体不可见"**，避免泄露存在性）。
    #[error("resource not found")]
    NotFound,
    /// 405：方法不允许。
    #[error("method not allowed")]
    MethodNotAllowed,
    /// 409：并发冲突。
    #[error("conflict: {0}")]
    Conflict(String),
    /// 410：资源曾经存在且永久不可用（例如已完成初始化后的 `/setup`）。
    #[error("gone: {0}")]
    Gone(String),
    /// 413：请求体过大。
    #[error("payload too large: {0}")]
    PayloadTooLarge(String),
    /// 415：媒体类型不受支持。
    #[error("unsupported media type: {0}")]
    UnsupportedMediaType(String),
    /// 422：字段校验失败。
    #[error("validation failed")]
    Validation(Vec<FieldError>),
    /// 403：必须先验证邮箱。
    #[error("email verification required")]
    EmailVerificationRequired,
    /// 403：必须先登记两步验证。
    #[error("two-factor enrollment required")]
    TwoFactorEnrollmentRequired,
    /// 403：账号已被封禁（携带解封时间与原因，供封禁页展示）。
    #[error("account banned")]
    AccountBanned {
        /// 解封时间；`None` 表示永久封禁。
        until: Option<Timestamp>,
        /// 封禁原因。
        reason: Option<String>,
    },
    /// 429：触发限流。
    #[error("rate limited")]
    RateLimited {
        /// 建议的重试等待秒数。
        retry_after_secs: u64,
    },
    /// 504：处理超时。
    #[error("gateway timeout")]
    GatewayTimeout,
    /// 503：依赖未就绪或站点未初始化。
    #[error("service unavailable: {0}")]
    ServiceUnavailable(String),
    /// 500：内部错误。`detail` 字段**不会**返回给客户端。
    #[error("internal error: {0}")]
    Internal(#[from] anyhow::Error),
}

/// Simple request failures carry only a public explanation and no extra fields.
struct RequestProblem<'a> {
    status: StatusCode,
    slug: &'static str,
    title: &'static str,
    detail: &'a str,
}

impl AppError {
    /// 构造一个 `Forbidden`，把拒绝原因作为审计素材。
    #[must_use]
    pub fn forbidden(reason: impl Into<String>) -> Self {
        Self::Forbidden {
            reason: reason.into(),
        }
    }

    const fn request_problem(&self) -> Option<RequestProblem<'_>> {
        let (status, slug, title, detail) = match self {
            Self::BadRequest(d) => (
                StatusCode::BAD_REQUEST,
                "bad-request",
                "Bad Request",
                d.as_str(),
            ),
            Self::Unauthorized(d) => (
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Unauthorized",
                d.as_str(),
            ),
            Self::Forbidden { .. } => (
                StatusCode::FORBIDDEN,
                "forbidden",
                "Forbidden",
                "The current identity is not allowed to perform this operation",
            ),
            Self::NotFound => (
                StatusCode::NOT_FOUND,
                "not-found",
                "Not Found",
                "The requested resource does not exist or is not visible to the current identity",
            ),
            Self::MethodNotAllowed => (
                StatusCode::METHOD_NOT_ALLOWED,
                "method-not-allowed",
                "Method Not Allowed",
                "This resource does not support the requested HTTP method",
            ),
            Self::Conflict(d) => (StatusCode::CONFLICT, "conflict", "Conflict", d.as_str()),
            Self::Gone(d) => (StatusCode::GONE, "gone", "Gone", d.as_str()),
            Self::PayloadTooLarge(d) => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload-too-large",
                "Payload Too Large",
                d.as_str(),
            ),
            Self::UnsupportedMediaType(d) => (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported-media-type",
                "Unsupported Media Type",
                d.as_str(),
            ),
            _ => return None,
        };
        Some(RequestProblem {
            status,
            slug,
            title,
            detail,
        })
    }

    /// 对应的 HTTP 状态码。
    #[must_use]
    pub const fn status(&self) -> StatusCode {
        if let Some(problem) = self.request_problem() {
            return problem.status;
        }
        match self {
            Self::Validation(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::EmailVerificationRequired
            | Self::TwoFactorEnrollmentRequired
            | Self::AccountBanned { .. } => StatusCode::FORBIDDEN,
            Self::RateLimited { .. } => StatusCode::TOO_MANY_REQUESTS,
            Self::GatewayTimeout => StatusCode::GATEWAY_TIMEOUT,
            Self::ServiceUnavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// 是否应在服务端以 ERROR 级别记录日志。
    ///
    /// 4xx 属于正常业务流，不记 ERROR；5xx 必须记录。
    #[must_use]
    pub fn is_server_fault(&self) -> bool {
        self.status().is_server_error()
    }

    /// 转换为客户端可见的 Problem Details。
    ///
    /// **对外文案一律英文**（`title` / `detail`），与 `docs/API.md` 的第一版语言保持一致；
    /// 中文只出现在代码注释与内部日志里。
    #[must_use]
    pub fn to_problem(&self) -> ProblemDetails {
        if let Some(problem) = self.request_problem() {
            return ProblemDetails::new(
                problem.status,
                problem.slug,
                problem.title,
                problem.detail,
            );
        }
        let status = self.status();
        match self {
            Self::EmailVerificationRequired => ProblemDetails::new(
                status,
                "email-verification-required",
                "Email verification required",
                "Verify the email address before commenting, liking, bookmarking or publishing",
            ),
            Self::TwoFactorEnrollmentRequired => ProblemDetails::new(
                status,
                "two-factor-enrollment-required",
                "Two-factor enrollment required",
                "This account must enrol a second factor before using the rest of the API",
            ),
            Self::AccountBanned { until, reason } => ProblemDetails {
                banned_until: until.map(|value| value.to_jiff().to_string()),
                ban_reason: reason.clone(),
                ..ProblemDetails::new(
                    status,
                    "account-banned",
                    "Account banned",
                    "This account has been banned; contact the site administrator",
                )
            },
            Self::Validation(errors) => ProblemDetails {
                errors: errors.clone(),
                ..ProblemDetails::new(
                    status,
                    "validation-failed",
                    "Unprocessable Entity",
                    "The request contains invalid fields; see `errors` for details",
                )
            },
            Self::RateLimited { retry_after_secs } => ProblemDetails::new(
                status,
                "rate-limited",
                "Too Many Requests",
                format!("Rate limit exceeded; retry after {retry_after_secs} seconds"),
            ),
            Self::ServiceUnavailable(detail) => {
                ProblemDetails::new(status, "service-unavailable", "Service Unavailable", detail)
            }
            Self::GatewayTimeout => ProblemDetails::new(
                status,
                "gateway-timeout",
                "Gateway Timeout",
                "The request took too long to process and was aborted; please retry later",
            ),
            // 关键：内部错误的真实原因只进日志，不进响应体。
            _ => ProblemDetails::new(
                status,
                "internal-error",
                "Internal Server Error",
                "The server failed to process the request; please retry later or contact the administrator",
            ),
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = self.status();

        if self.is_server_fault() {
            let problem = self.to_problem();
            // 真实原因（可能含 SQL 片段、连接串等）只写入服务端日志。
            tracing::error!(
                error.kind = "server_fault",
                error.problem_type = %problem.type_uri,
                error.source = %self,
                "request handling failed"
            );
        } else {
            tracing::debug!(
                error.kind = "client_fault",
                error.status = status.as_u16(),
                error.detail = %self,
                "request rejected"
            );
        }

        let problem = self.to_problem();
        let body = match serde_json::to_string(&problem) {
            Ok(serialized) => crate::api::json::escape_json_for_html(&serialized),
            Err(error) => {
                tracing::error!(%error, "problem response serialization failed");
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    [(header::CONTENT_TYPE, PROBLEM_JSON)],
                    r#"{"title":"Internal Server Error","status":500}"#,
                )
                    .into_response();
            }
        };
        let mut response = body.into_response();
        *response.status_mut() = status;
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static(PROBLEM_JSON));

        if let AppError::RateLimited { retry_after_secs } = self
            && let Ok(value) = HeaderValue::from_str(&retry_after_secs.to_string())
        {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }

        response
    }
}

/// 便于在 handler 中使用 `?` 的别名。
pub type AppResult<T> = std::result::Result<T, AppError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn problem_response_escapes_html_metacharacters() {
        let response = AppError::BadRequest("<tag>&".to_owned()).into_response();
        assert_eq!(response.headers()[header::CONTENT_TYPE], PROBLEM_JSON);
        let bytes = axum::body::to_bytes(response.into_body(), 2048)
            .await
            .unwrap();
        let body = std::str::from_utf8(&bytes).unwrap();
        assert!(body.contains("\\u003ctag\\u003e\\u0026"));
        assert_eq!(
            serde_json::from_str::<ProblemDetails>(body).unwrap().detail,
            "<tag>&"
        );
    }

    #[test]
    fn internal_error_does_not_leak_detail() {
        let error = AppError::Internal(anyhow::anyhow!(
            "relation \"users\" does not exist at /srv/app/src/repo/pg/users.rs:42"
        ));
        let problem = error.to_problem();
        let body = serde_json::to_string(&problem).unwrap();
        assert!(!body.contains("relation"));
        assert!(!body.contains("/srv/app"));
        assert_eq!(problem.status, 500);
    }

    #[test]
    fn forbidden_reason_is_not_exposed_to_client() {
        let error = AppError::forbidden("actor lacks setting:update (uid=abc)");
        let body = serde_json::to_string(&error.to_problem()).unwrap();
        assert!(!body.contains("setting:update"));
        assert!(!body.contains("uid=abc"));
    }

    #[test]
    fn problem_type_uses_https_and_slug() {
        let problem = AppError::NotFound.to_problem();
        assert_eq!(
            problem.type_uri,
            "https://blog-backend.local/problems/not-found"
        );
        assert_eq!(problem.status, 404);
    }
}
