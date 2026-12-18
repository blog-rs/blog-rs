//! 敏感字符串包装类型。
//!
//! 目的：让「日志脱敏」成为**类型系统的默认行为**而不是每个调用点的人工纪律。
//! 任何包含密码/令牌的配置项都应使用 [`Secret`]，其 `Debug` 与 `Display` 输出恒为 `***`；
//! 需要真实值时必须显式调用 [`Secret::expose`]，便于代码审计时一眼看出敏感值的流向。

use std::fmt;

/// 敏感字符串。
///
/// ```
/// use blog_backend::config::Secret;
///
/// let secret = Secret::new("postgres://user:hunter2@db:5432/blog");
/// assert_eq!(format!("{secret:?}"), "***");
/// assert!(!secret.expose_redacted().contains("hunter2"));
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// 包装一个敏感值。
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// 取出真实值。调用点必须确保不会把它写进日志或响应体。
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// 生成可安全打印的脱敏形式。
    ///
    /// - 对 URL 形式（`scheme://user:pass@host/...`）：保留 scheme/host/path，密码替换为 `***`；
    ///   若只有用户名（`user@host`）则原样保留用户名。
    /// - 其它形式：整体替换为 `***`。
    #[must_use]
    pub fn expose_redacted(&self) -> String {
        redact_url(&self.0).unwrap_or_else(|| "***".to_owned())
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

impl From<String> for Secret {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

/// 尝试把 URL 中的凭据部分脱敏；不是 URL 形态时返回 `None`。
fn redact_url(raw: &str) -> Option<String> {
    let scheme_end = raw.find("://")?;
    let after_scheme = scheme_end + 3;
    let authority_end = raw[after_scheme..]
        .find(['/', '?', '#'])
        .map_or(raw.len(), |offset| after_scheme + offset);
    let authority = &raw[after_scheme..authority_end];
    let at = authority.rfind('@')?;

    let userinfo = &authority[..at];
    let host = &authority[at + 1..];
    let masked_userinfo = match userinfo.split_once(':') {
        Some((user, _password)) => format!("{user}:***"),
        None => userinfo.to_owned(),
    };

    Some(format!(
        "{}{}@{}{}",
        &raw[..after_scheme],
        masked_userinfo,
        host,
        &raw[authority_end..]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_and_display_never_leak() {
        let secret = Secret::new("hunter2");
        assert_eq!(format!("{secret:?}"), "***");
        assert_eq!(format!("{secret}"), "***");
        assert_eq!(secret.expose(), "hunter2");
    }

    #[test]
    fn url_password_is_masked_but_host_kept() {
        let secret = Secret::new("postgres://blog:s3cret@db.internal:5432/blog?sslmode=require");
        let redacted = secret.expose_redacted();
        assert!(!redacted.contains("s3cret"));
        assert!(redacted.contains("blog:***@db.internal:5432/blog?sslmode=require"));
    }

    #[test]
    fn url_without_password_keeps_username() {
        let secret = Secret::new("redis://cache@127.0.0.1:6379/0");
        assert_eq!(secret.expose_redacted(), "redis://cache@127.0.0.1:6379/0");
    }

    #[test]
    fn non_url_value_is_fully_masked() {
        assert_eq!(Secret::new("plain-token").expose_redacted(), "***");
        assert_eq!(
            Secret::new("redis://127.0.0.1:6379/0").expose_redacted(),
            "***"
        );
    }
}
