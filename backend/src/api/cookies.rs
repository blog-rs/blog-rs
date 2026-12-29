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
//!
//! ## 名称前缀
//!
//! `Secure` 开启时 Cookie 名带前缀（见 [`CookieKind::name`]）：
//!
//! * `access_token` / `csrf_token`（Path=`/`）用 `__Host-`。浏览器只在「带 `Secure`、
//!   `Path=/`、没有 `Domain`」时接受这种 Cookie，因此兄弟子域既不能伪造也不能覆盖
//!   本站用户的会话 Cookie——没有前缀时它们可以。
//! * `refresh_token` / `2fa_challenge`（Path=`/api/v1/auth`）**不能**用 `__Host-`：
//!   前缀要求 `Path=/`，而把刷新令牌放到全站路径会让它随每个 API 请求发送，
//!   暴露面反而变大。这里用 `__Secure-`，它只要求 `Secure`，挡不住兄弟子域，
//!   但能拒绝非 HTTPS 来源写入。
//! * `Secure` 关闭（dev）时不加前缀：没有 `Secure` 属性的 `__Host-` / `__Secure-`
//!   Cookie 会被浏览器直接丢弃。
//!
//! 读写必须用**同一个**名字：读的一方按 [`CookieKind::name`] 取配置里的 `cookie_secure`，
//! 不做「带前缀的找不到就退回不带前缀」的兼容——那等于把前缀挡住的伪造又放进来。
//! 代价是改名上线后，旧名字的 Cookie 不再被识别，用户需要重新登录一次。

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

/// 请求里是否带了该用途的 Cookie，带前缀与不带前缀的名字都算。
///
/// 只用于「这个请求是否可能已登录」这类保守判断（决定要不要 `Cache-Control: no-store`），
/// 多认一个名字最多让响应不被缓存。**认证与 CSRF 校验不调用它**：它们只认
/// [`CookieKind::name`] 给出的那一个名字。
#[must_use]
pub fn has_any(raw: &str, kind: CookieKind) -> bool {
    get_cookie(raw, kind.name(true)).is_some() || get_cookie(raw, kind.name(false)).is_some()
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
    /// Cookie 名。`secure` 为真时带 `__Host-` / `__Secure-` 前缀（见[模块文档](self)）。
    #[must_use]
    pub const fn name(self, secure: bool) -> &'static str {
        match (self, secure) {
            (Self::AccessToken, true) => "__Host-access_token",
            (Self::AccessToken, false) => "access_token",
            (Self::CsrfToken, true) => "__Host-csrf_token",
            (Self::CsrfToken, false) => "csrf_token",
            // Path 不是 `/`，用不了 `__Host-`。
            (Self::RefreshToken, true) => "__Secure-refresh_token",
            (Self::RefreshToken, false) => "refresh_token",
            (Self::TwoFactorChallenge, true) => "__Secure-2fa_challenge",
            (Self::TwoFactorChallenge, false) => "2fa_challenge",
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

fn cookie_string(
    kind: CookieKind,
    name: &str,
    value: &str,
    max_age_secs: u64,
    secure: bool,
) -> String {
    let mut cookie = format!(
        "{name}={value}; Path={}; Max-Age={max_age_secs}; SameSite=Strict",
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

/// 拼装一个 `Set-Cookie` 值。
#[must_use]
pub fn set_cookie(kind: CookieKind, value: &str, max_age_secs: u64, secure: bool) -> String {
    cookie_string(kind, kind.name(secure), value, max_age_secs, secure)
}

/// 拼装一个「立即过期」的 `Set-Cookie`，用于登出时清除 Cookie。
#[must_use]
pub fn clear_cookie(kind: CookieKind, secure: bool) -> String {
    cookie_string(kind, kind.name(secure), "", 0, secure)
}

/// 清除某个用途的全部 Cookie：当前名字，以及（启用 `Secure` 时）改名之前的不带前缀名字。
///
/// 旧名字的 Cookie 留在浏览器里不会被认作凭据，但会让前端误判「可能已登录」，
/// 从而多打一次必然 401 的 `/users/me`。签发与清除会话时都顺手把它们过期掉。
#[must_use]
pub fn clear_cookies(kind: CookieKind, secure: bool) -> Vec<String> {
    let mut out = vec![clear_cookie(kind, secure)];
    if secure {
        out.push(cookie_string(kind, kind.name(false), "", 0, secure));
    }
    out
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
        assert!(cookie.starts_with("__Host-access_token=jwt-value;"));
        assert!(cookie.contains("Path=/"));
        assert!(cookie.contains("Max-Age=900"));
        assert!(cookie.contains("SameSite=Strict"));
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("Secure"));
    }

    #[test]
    fn set_cookie_omits_secure_in_dev() {
        // dev 下不能带 Secure，否则 http://localhost 根本收不到 Cookie；
        // 名字也必须退回不带前缀的，否则浏览器会直接丢弃。
        let cookie = set_cookie(CookieKind::CsrfToken, "abc", 600, false);
        assert!(cookie.starts_with("csrf_token=abc;"));
        assert!(!cookie.contains("Secure"));
        assert!(!cookie.contains("__"), "dev 下不应带前缀");
        assert!(!cookie.contains("HttpOnly"), "CSRF cookie 不应是 HttpOnly");
    }

    #[test]
    fn clear_cookie_expires_immediately() {
        let cookie = clear_cookie(CookieKind::RefreshToken, true);
        assert!(cookie.starts_with("__Secure-refresh_token=;"));
        assert!(cookie.contains("Max-Age=0"));
        assert!(cookie.contains("Path=/api/v1/auth"));
        // 清除用的名字与写入用的名字必须一致，否则清不掉。
        assert!(cookie.starts_with(&format!("{}=", CookieKind::RefreshToken.name(true))));
    }

    #[test]
    fn cookie_name_matches_the_documented_names() {
        // 前端与文档都依赖这些名字（API.md §1.4）
        assert_eq!(CookieKind::AccessToken.name(false), "access_token");
        assert_eq!(CookieKind::RefreshToken.name(false), "refresh_token");
        assert_eq!(CookieKind::CsrfToken.name(false), "csrf_token");
        assert_eq!(CookieKind::TwoFactorChallenge.name(false), "2fa_challenge");
        assert_eq!(CookieKind::AccessToken.name(true), "__Host-access_token");
        assert_eq!(CookieKind::CsrfToken.name(true), "__Host-csrf_token");
        assert_eq!(
            CookieKind::RefreshToken.name(true),
            "__Secure-refresh_token"
        );
        assert_eq!(
            CookieKind::TwoFactorChallenge.name(true),
            "__Secure-2fa_challenge"
        );
    }

    #[test]
    fn host_prefixed_cookies_meet_the_browser_requirements() {
        // 浏览器只在「Secure + Path=/ + 无 Domain」时接受 `__Host-`；少一条就会被丢弃。
        for kind in [CookieKind::AccessToken, CookieKind::CsrfToken] {
            let cookie = set_cookie(kind, "value", 60, true);
            assert!(cookie.starts_with("__Host-"), "{cookie}");
            assert!(cookie.contains("; Secure"), "{cookie}");
            assert!(cookie.contains("; Path=/;"), "{cookie}");
            assert!(!cookie.contains("Domain="), "{cookie}");
        }
        // `__Secure-` 只要求 Secure。
        for kind in [CookieKind::RefreshToken, CookieKind::TwoFactorChallenge] {
            let cookie = set_cookie(kind, "value", 60, true);
            assert!(cookie.starts_with("__Secure-"), "{cookie}");
            assert!(cookie.contains("; Secure"), "{cookie}");
            assert!(!cookie.contains("Domain="), "{cookie}");
        }
    }

    #[test]
    fn clear_cookies_expires_the_legacy_name_only_when_secure() {
        assert_eq!(
            clear_cookies(CookieKind::CsrfToken, false),
            vec!["csrf_token=; Path=/; Max-Age=0; SameSite=Strict".to_owned()]
        );
        assert_eq!(
            clear_cookies(CookieKind::CsrfToken, true),
            vec![
                "__Host-csrf_token=; Path=/; Max-Age=0; SameSite=Strict; Secure".to_owned(),
                "csrf_token=; Path=/; Max-Age=0; SameSite=Strict; Secure".to_owned(),
            ]
        );
        let refresh = clear_cookies(CookieKind::RefreshToken, true);
        assert_eq!(refresh.len(), 2);
        assert!(refresh[1].starts_with("refresh_token=; Path=/api/v1/auth;"));
        assert!(refresh[1].contains("; HttpOnly; Secure"));
    }

    #[test]
    fn has_any_recognises_both_names_but_get_cookie_does_not() {
        let legacy = "access_token=old; csrf_token=old";
        assert!(has_any(legacy, CookieKind::AccessToken));
        assert!(has_any(legacy, CookieKind::CsrfToken));
        assert!(!has_any(legacy, CookieKind::RefreshToken));
        // 认证只认配置里那一个名字：旧名字不会被当成有效凭据。
        assert_eq!(get_cookie(legacy, CookieKind::AccessToken.name(true)), None);
        assert_eq!(
            get_cookie(legacy, CookieKind::AccessToken.name(false)).as_deref(),
            Some("old")
        );
    }
}
