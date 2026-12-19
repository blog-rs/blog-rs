//! Cookie 读写。
//!
//! 刻意不引入 `cookie` crate：本项目只需要 `name=value` 的解析与
//! `Set-Cookie` 的拼装，二十行就能写完并测清楚；多一个依赖就多一份
//! 版本与供应链风险（规格书 §7.4 要求 `cargo deny` 能过）。
//!
//! 安全属性（DESIGN §10.10.1）：
//! * `access_token` / `refresh_token`：`HttpOnly`（JS 读不到）
//! * `csrf_token`：**非** HttpOnly（前端必须能读出来回填请求头）
//! * 三者都是 `SameSite=Strict`；`Secure` 由配置决定（dev 下关，否则 http://localhost 收不到）

/// 解析 `Cookie` 请求头。
///
/// 返回 `(name, value)` 列表。对畸形片段（无 `=`、空名）一律跳过——
/// 客户端发来的畸形 Cookie 不该让请求 500。
#[must_use]
pub fn parse_cookie_header(raw: &str) -> Vec<(String, String)> {
    raw.split(';')
        .filter_map(|part| {
            let (name, value) = part.split_once('=')?;
            let name = name.trim();
            if name.is_empty() {
                return None;
            }
            // value 里的引号是合法的（RFC 6265 允许），这里只做去空白
            Some((name.to_owned(), value.trim().to_owned()))
        })
        .collect()
}

/// 从 `Cookie` 头里取指定 Cookie。
#[must_use]
pub fn get_cookie(raw: &str, name: &str) -> Option<String> {
    parse_cookie_header(raw)
        .into_iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v)
}

/// Cookie 的用途，决定路径与是否 HttpOnly。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CookieKind {
    /// 访问令牌：全站路径，HttpOnly。
    AccessToken,
    /// 刷新令牌：**只**在 `/api/v1/auth` 下发送，缩小暴露面，HttpOnly。
    RefreshToken,
    /// CSRF 令牌：全站路径，**非** HttpOnly（前端要读）。
    CsrfToken,
    /// 两步验证挑战：短时 HttpOnly，只在认证路径下发送。
    TwoFactorChallenge,
}

impl CookieKind {
    /// Cookie 名。
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::AccessToken => "access_token",
            Self::RefreshToken => "refresh_token",
            Self::CsrfToken => "csrf_token",
            Self::TwoFactorChallenge => "2fa_challenge",
        }
    }

    /// `Path` 属性。
    #[must_use]
    pub const fn path(self) -> &'static str {
        match self {
            Self::AccessToken | Self::CsrfToken => "/",
            Self::RefreshToken | Self::TwoFactorChallenge => "/api/v1/auth",
        }
    }

    /// 是否 HttpOnly。
    #[must_use]
    pub const fn http_only(self) -> bool {
        match self {
            Self::AccessToken | Self::RefreshToken | Self::TwoFactorChallenge => true,
            Self::CsrfToken => false,
        }
    }
}

/// 拼装一个 `Set-Cookie` 值。
#[must_use]
pub fn set_cookie(kind: CookieKind, value: &str, max_age_secs: u64, secure: bool) -> String {
    let mut cookie = format!(
        "{}={value}; Path={}; Max-Age={max_age_secs}; SameSite=Strict",
        kind.name(),
        kind.path(),
    );
    if kind.http_only() {
        cookie.push_str("; HttpOnly");
    }
    if secure {
        cookie.push_str("; Secure");
    }
    cookie
}

/// 拼装一个「立即过期」的 `Set-Cookie`，用于登出时清除 Cookie。
#[must_use]
pub fn clear_cookie(kind: CookieKind, secure: bool) -> String {
    let mut cookie = format!(
        "{}=; Path={}; Max-Age=0; SameSite=Strict",
        kind.name(),
        kind.path()
    );
    if kind.http_only() {
        cookie.push_str("; HttpOnly");
    }
    if secure {
        cookie.push_str("; Secure");
    }
    cookie
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multiple_cookies() {
        let parsed = parse_cookie_header("a=1; b=2;csrf_token=xyz");
        assert_eq!(parsed.len(), 3);
        assert_eq!(get_cookie("a=1; b=2", "b"), Some("2".to_owned()));
        assert_eq!(get_cookie("a=1; b=2", "missing"), None);
    }

    #[test]
    fn tolerates_malformed_input() {
        // 畸形片段被跳过，而不是让请求失败
        assert!(parse_cookie_header("").is_empty());
        assert!(parse_cookie_header("no-equals").is_empty());
        assert!(parse_cookie_header("=value").is_empty());
        assert_eq!(parse_cookie_header(" ; =x; ok=1").len(), 1);
        assert_eq!(get_cookie("ok=1", "ok"), Some("1".to_owned()));
    }

    #[test]
    fn keeps_values_with_equals_signs() {
        // JWT 的 base64url 里不会出现 '='，但 Cookie 值理论上可以含 '='，
        // 因此只能按**第一个** '=' 切分
        let parsed = parse_cookie_header("token=a=b=c");
        assert_eq!(parsed, vec![("token".to_owned(), "a=b=c".to_owned())]);
    }

    #[test]
    fn access_and_refresh_are_http_only_but_csrf_is_not() {
        assert!(CookieKind::AccessToken.http_only());
        assert!(CookieKind::RefreshToken.http_only());
        assert!(
            !CookieKind::CsrfToken.http_only(),
            "CSRF token 必须能被前端 JS 读到，否则无法回填请求头"
        );
    }

    #[test]
    fn refresh_cookie_is_scoped_to_the_auth_path() {
        // 缩小暴露面：刷新令牌不该随每个请求发送
        assert_eq!(CookieKind::RefreshToken.path(), "/api/v1/auth");
        assert_eq!(CookieKind::AccessToken.path(), "/");
    }

    #[test]
    fn set_cookie_includes_all_security_attributes() {
        let cookie = set_cookie(CookieKind::AccessToken, "jwt-value", 900, true);
        assert!(cookie.starts_with("access_token=jwt-value;"));
        assert!(cookie.contains("Path=/"));
        assert!(cookie.contains("Max-Age=900"));
        assert!(cookie.contains("SameSite=Strict"));
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("Secure"));
    }

    #[test]
    fn set_cookie_omits_secure_in_dev() {
        // dev 下不能带 Secure，否则 http://localhost 根本收不到 Cookie
        let cookie = set_cookie(CookieKind::CsrfToken, "abc", 600, false);
        assert!(!cookie.contains("Secure"));
        assert!(!cookie.contains("HttpOnly"), "CSRF cookie 不应是 HttpOnly");
    }

    #[test]
    fn clear_cookie_expires_immediately() {
        let cookie = clear_cookie(CookieKind::RefreshToken, true);
        assert!(cookie.starts_with("refresh_token=;"));
        assert!(cookie.contains("Max-Age=0"));
        assert!(cookie.contains("Path=/api/v1/auth"));
    }

    #[test]
    fn cookie_name_matches_the_documented_names() {
        // 前端与文档都依赖这三个名字
        assert_eq!(CookieKind::AccessToken.name(), "access_token");
        assert_eq!(CookieKind::RefreshToken.name(), "refresh_token");
        assert_eq!(CookieKind::CsrfToken.name(), "csrf_token");
    }
}
