use super::AuthError;

/// 密码最小长度（规格书 §7.3）。
pub const MIN_PASSWORD_LEN: usize = 12;
/// 密码最大字节数。登录与改密路径同样按这个上限拒绝超长输入，
/// 避免把任意长度的字节交给密码哈希（DoS 面）。
pub const MAX_PASSWORD_BYTES: usize = 4096;

/// 用户名规则（与数据库 CHECK 保持一致）。
pub const USERNAME_PATTERN_DESC: &str = "3-32 chars of a-z, 0-9, _ or -";

/// 用户名校验（与数据库 CHECK 一致）。
pub(super) fn validate_username(username: &str) -> Result<(), AuthError> {
    let ok = (3..=32).contains(&username.len())
        && username
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if ok {
        return Ok(());
    }
    Err(AuthError::Validation {
        field: "username",
        message: USERNAME_PATTERN_DESC.to_owned(),
    })
}

/// 邮箱校验（宽松：只做形状检查，真实性靠验证邮件）。
fn validate_email(email: &str) -> Result<(), AuthError> {
    let parts: Vec<&str> = email.split('@').collect();
    let ok = parts.len() == 2
        && !parts[0].is_empty()
        && parts[1].contains('.')
        && !email.contains(char::is_whitespace)
        && email.len() <= 254;
    if ok {
        return Ok(());
    }
    Err(AuthError::Validation {
        field: "email",
        message: "must be a valid email address".to_owned(),
    })
}

/// 密码策略（规格书 §7.3：最小长度 12 + 弱口令列表）。
pub(super) fn validate_password(password: &str) -> Result<(), AuthError> {
    if password.len() > MAX_PASSWORD_BYTES {
        return Err(AuthError::Validation {
            field: "password",
            message: format!("must be at most {MAX_PASSWORD_BYTES} bytes"),
        });
    }
    if password.chars().count() < MIN_PASSWORD_LEN {
        return Err(AuthError::Validation {
            field: "password",
            message: format!("must be at least {MIN_PASSWORD_LEN} characters"),
        });
    }

    let lowered = password.to_lowercase();
    if WEAK_PASSWORDS.iter().any(|weak| lowered.contains(weak)) {
        return Err(AuthError::Validation {
            field: "password",
            message: "is too common; choose something less guessable".to_owned(),
        });
    }

    Ok(())
}

pub(crate) fn validate_registration(
    username: &str,
    email: &str,
    password: &str,
) -> Result<(), AuthError> {
    validate_username(username)?;
    validate_email(email)?;
    validate_password(password)
}

/// 弱口令子串黑名单。
///
/// 刻意用「子串」而不是精确匹配：`password123456` 这种才是最该拦住的。
/// 真正完整的弱口令表应当外置成文件并定期更新，这里先给一个够用的基线。
const WEAK_PASSWORDS: &[&str] = &[
    "password", "passw0rd", "123456", "qwerty", "letmein", "admin", "iloveyou", "welcome",
    "monkey", "dragon", "abc123", "111111", "000000", "changeme",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn username_rules_match_the_database_check() {
        for ok in ["abc", "alice", "a-b_c", &"a".repeat(32)] {
            assert!(validate_username(ok).is_ok(), "{ok} 应当合法");
        }
        for bad in [
            "ab",                // 太短
            &"a".repeat(33),     // 太长
            "Alice",             // 大写（数据库 CHECK 只允许小写）
            "alice bob",         // 空格
            "alice@example.com", // 非法字符
            "",                  // 空
        ] {
            assert!(validate_username(bad).is_err(), "{bad} 应当被拒");
        }
    }

    #[test]
    fn email_shape_is_checked() {
        for ok in ["a@b.co", "user.name+tag@example.com"] {
            assert!(validate_email(ok).is_ok(), "{ok} 应当合法");
        }
        for bad in [
            "",
            "no-at-sign",
            "@example.com",
            "user@nodot",
            "a b@example.com",
        ] {
            assert!(validate_email(bad).is_err(), "{bad} 应当被拒");
        }
        // 超长邮箱
        let long = format!("{}@example.com", "a".repeat(250));
        assert!(validate_email(&long).is_err());
    }

    #[test]
    fn password_minimum_length_is_12() {
        assert!(validate_password("short-pass1").is_err(), "10 字符应被拒");
        assert!(validate_password("12345678901").is_err(), "11 字符应被拒");
        assert!(
            validate_password("a-perfectly-fine-passphrase").is_ok(),
            "12 字符以上且不含弱口令应通过"
        );
    }

    #[test]
    fn weak_passwords_are_rejected_even_when_long_enough() {
        // 弱口令黑名单用**子串**匹配：`password123456` 这种才是最该拦住的
        for weak in [
            "password123456",
            "MyPasswordIsLong",
            "qwertyuiop12345",
            "changeme-please",
            "admin-admin-admin",
        ] {
            let err = validate_password(weak).unwrap_err();
            assert!(
                matches!(
                    err,
                    AuthError::Validation {
                        field: "password",
                        ..
                    }
                ),
                "{weak} 应当因弱口令被拒，实际: {err:?}"
            );
        }
    }

    #[test]
    fn validation_errors_name_the_offending_field() {
        // handler 要把这些字段名映射到表单字段，所以必须准确
        assert!(matches!(
            validate_username("AB").unwrap_err(),
            AuthError::Validation {
                field: "username",
                ..
            }
        ));
        assert!(matches!(
            validate_email("nope").unwrap_err(),
            AuthError::Validation { field: "email", .. }
        ));
        assert!(matches!(
            validate_password("short").unwrap_err(),
            AuthError::Validation {
                field: "password",
                ..
            }
        ));
    }
}
