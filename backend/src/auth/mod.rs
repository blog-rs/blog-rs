//! 认证：密码哈希、令牌编解码、访问令牌、刷新令牌轮换、CSRF、初始化引导。
//!
//! 本模块的分层原则：**协议与算法在这里，HTTP 与数据库在别处**。
//! 这样刷新令牌轮换、复用检测这类安全关键逻辑可以用可注入的 KV 抽象充分单测，
//! 而不必先起一套 Valkey。

pub mod bootstrap;
pub mod codec;
pub mod email;
pub mod password;
pub mod session;
pub mod token;
pub mod totp;

/// Whether an account is required to have second-factor authentication enabled.
///
/// `policy` is the configured `BLOG_2FA_POLICY`: `off`, `admins` (the default) or
/// `all`. Membership in a legacy group label is deliberately irrelevant: groups are
/// display metadata, while `is_admin` is the authoritative administrator switch.
#[must_use]
pub fn two_factor_required(policy: &str, is_admin: bool) -> bool {
    match policy {
        "off" => false,
        "all" => true,
        _ => is_admin,
    }
}

#[cfg(test)]
mod tests {
    use super::two_factor_required;

    #[test]
    fn policy_uses_the_admin_flag_not_a_group_label() {
        assert!(!two_factor_required("off", true));
        assert!(two_factor_required("admins", true));
        assert!(!two_factor_required("admins", false));
        assert!(two_factor_required("all", false));
        assert!(two_factor_required("all", true));
        // Unknown values are treated like the default ("admins") instead of
        // disabling the requirement.
        assert!(two_factor_required("typo", true));
        assert!(!two_factor_required("typo", false));
    }
}
