//! 安全的 JSON 序列化。
//!
//! 规格书 §7.2 第 3 条：JSON 响应必须转义 `<` `>` `&` `U+2028` `U+2029`，
//! 防止把 JSON 直接嵌入 HTML（`<script>` 上下文）时逃逸。
//!
//! `serde_json` 默认**不**转义这几个字符，因此这里在序列化之后做一次字符替换。
//! 这样做是安全的：JSON 的语法字符集合（`{}[]:,"`、数字、`true/false/null`）中
//! 不包含这 5 个字符，所以它们只可能出现在字符串字面量内部。

use axum::response::{IntoResponse, Response};
use serde::Serialize;

/// 把序列化后的 JSON 文本中的危险字符转义为 `\uXXXX`。
#[must_use]
pub fn escape_json_for_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            other => out.push(other),
        }
    }
    out
}

/// 统一的成功响应包装：`{ "data": ..., "meta": {...} }`。
///
/// 同时派生 [`utoipa::ToSchema`]，因此 `openapi.json` 里的响应形状与运行时序列化结构
/// 来自同一处定义（泛型 schema 名为 `ApiResponse_<T>`）。
///
/// 字段文档注释会进入 OpenAPI `description`，属于对外输出，因此用英文。
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[schema(bound = "T: utoipa::ToSchema")]
pub struct ApiResponse<T>
where
    T: Serialize,
{
    /// Business payload of this response.
    pub data: T,
    /// Pagination and other metadata. Always present (`{}` when empty) so clients never need an `Option` check.
    #[schema(value_type=Object)]
    pub meta: serde_json::Value,
}

impl<T> ApiResponse<T>
where
    T: Serialize,
{
    /// 构造一个不带 meta 的响应。
    pub fn new(data: T) -> Self {
        Self {
            data,
            meta: serde_json::Value::Object(serde_json::Map::new()),
        }
    }

    /// 构造一个带 meta 的响应（如游标分页）。
    pub fn with_meta(data: T, meta: serde_json::Value) -> Self {
        Self { data, meta }
    }
}

/// 包装任意可序列化值，输出经过 HTML 转义的 `application/json; charset=utf-8`。
///
/// 所有 handler 都应通过它返回 JSON，而不是直接用 [`axum::Json`]。
#[derive(Debug)]
pub struct SafeJson<T>(pub T);

impl<T> IntoResponse for SafeJson<T>
where
    T: Serialize,
{
    fn into_response(self) -> Response {
        if super::timezone::capture()
            && let Ok(value) = serde_json::to_value(&self.0)
        {
            let mut response = (
                [(
                    axum::http::header::CONTENT_TYPE,
                    "application/json; charset=utf-8",
                )],
                (),
            )
                .into_response();
            response
                .extensions_mut()
                .insert(super::timezone::Payload(value));
            return response;
        }
        match serde_json::to_string(&self.0) {
            Ok(serialized) => {
                let body = escape_json_for_html(&serialized);
                (
                    [(
                        axum::http::header::CONTENT_TYPE,
                        "application/json; charset=utf-8",
                    )],
                    body,
                )
                    .into_response()
            }
            Err(error) => {
                // 序列化失败只可能是编程错误（例如 map 的非字符串 key），
                // 绝不能把细节返回给客户端。
                tracing::error!(error = %error, "response serialization failed");
                crate::error::AppError::Internal(anyhow::anyhow!("response serialization failed"))
                    .into_response()
            }
        }
    }
}

/// 语法糖：`SafeJson(ApiResponse::new(payload))`。
pub fn ok<T>(data: T) -> SafeJson<ApiResponse<T>>
where
    T: Serialize,
{
    SafeJson(ApiResponse::new(data))
}

/// 语法糖：带 meta 的成功响应。
pub fn ok_with_meta<T>(data: T, meta: serde_json::Value) -> SafeJson<ApiResponse<T>>
where
    T: Serialize,
{
    SafeJson(ApiResponse::with_meta(data, meta))
}

/// 直接序列化一个 `serde_json::Value`（内部已构造好 `data`/`meta` 时使用）。
pub fn raw(value: serde_json::Value) -> SafeJson<serde_json::Value> {
    SafeJson(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_html_metacharacters() {
        let escaped = escape_json_for_html(r#"{"t":"<script>alert(1)</script>","a":"a&b"}"#);
        assert!(!escaped.contains('<'));
        assert!(!escaped.contains('>'));
        assert!(!escaped.contains('&'));
        assert!(escaped.contains("\\u003cscript\\u003e"));
        assert!(escaped.contains("a\\u0026b"));
    }

    #[test]
    fn escapes_line_and_paragraph_separators() {
        let escaped = escape_json_for_html("a\u{2028}b\u{2029}c");
        assert_eq!(escaped, "a\\u2028b\\u2029c");
    }

    #[test]
    fn safe_json_round_trips_as_valid_json() {
        let payload = serde_json::json!({ "title": "<img src=x onerror=alert(1)>" });
        let rendered = escape_json_for_html(&serde_json::to_string(&payload).unwrap());
        let parsed: serde_json::Value = serde_json::from_str(&rendered).unwrap();
        assert_eq!(parsed["title"], "<img src=x onerror=alert(1)>");
    }
}
