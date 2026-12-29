use sqlx::PgConnection;
use uuid::Uuid;

use super::ArticleError;
use crate::repo;

pub(super) fn validate_locale(locale: &str) -> Result<(), ArticleError> {
    match locale {
        "zh-CN" | "en" => Ok(()),
        _ => Err(ArticleError::Validation {
            field: "locale",
            message: "must be zh-CN or en".to_owned(),
        }),
    }
}

pub(super) async fn validate_content(
    conn: &mut PgConnection,
    summary: Option<&str>,
    content: &str,
    category: Option<Uuid>,
) -> Result<(), ArticleError> {
    if summary.is_some_and(|text| text.chars().count() > 500) {
        return Err(ArticleError::Validation {
            field: "summary",
            message: "maximum length is 500 characters".into(),
        });
    }
    if content.chars().count() > 500_000 {
        return Err(ArticleError::Validation {
            field: "content_md",
            message: "maximum length is 500000 characters".into(),
        });
    }
    if let Some(id) = category
        && !repo::catalog::lock_category(conn, id).await?
    {
        return Err(ArticleError::Validation {
            field: "category_id",
            message: "category does not exist".into(),
        });
    }
    Ok(())
}

/// slug 规则（与数据库 CHECK 一致）。
pub(super) fn validate_slug(slug: &str) -> Result<(), ArticleError> {
    let ok = Uuid::parse_str(slug).is_err()
        && (1..=128).contains(&slug.len())
        && slug
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && !slug.ends_with('-')
        && slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        return Ok(());
    }
    Err(ArticleError::Validation {
        field: "slug",
        message:
            "must be 1-128 chars of a-z, 0-9 or -, starting with a letter or digit and not a UUID"
                .to_owned(),
    })
}

pub(super) fn validate_title(title: &str) -> Result<(), ArticleError> {
    if (1..=200).contains(&title.chars().count()) {
        return Ok(());
    }
    Err(ArticleError::Validation {
        field: "title",
        message: "must be 1-200 characters".to_owned(),
    })
}

pub(super) fn validate_approval(value: &str) -> Result<(), ArticleError> {
    if matches!(value, "inherit" | "on" | "off") {
        return Ok(());
    }
    Err(ArticleError::Validation {
        field: "require_comment_approval",
        message: "must be one of: inherit, on, off".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_rules_match_the_database_check() {
        for ok in ["a", "hello-world", "post-2026", &"a".repeat(128)] {
            assert!(validate_slug(ok).is_ok(), "{ok} 应当合法");
        }
        for bad in [
            "",
            "-leading-dash",
            "Uppercase",
            "has space",
            "has_underscore",
            "trailing-",
            &"a".repeat(129),
            "中文",
        ] {
            assert!(validate_slug(bad).is_err(), "{bad} 应当被拒");
        }
    }

    #[test]
    fn title_length_is_bounded() {
        assert!(validate_title("t").is_ok());
        assert!(validate_title("").is_err());
        assert!(validate_title(&"x".repeat(200)).is_ok());
        assert!(validate_title(&"x".repeat(201)).is_err());
        // 按字符数而不是字节数：中文标题不该被字节长度误判
        assert!(validate_title(&"中".repeat(200)).is_ok());
    }

    #[test]
    fn approval_only_accepts_the_three_states() {
        for ok in ["inherit", "on", "off"] {
            assert!(validate_approval(ok).is_ok());
        }
        for bad in ["", "true", "INHERIT", "1"] {
            assert!(validate_approval(bad).is_err(), "{bad} 应当被拒");
        }
    }
}
