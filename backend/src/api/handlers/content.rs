//! 文章、页面、分类、评论。
//!
//! 匿名可以读已发布内容。草稿对没有权限的人返回 404。写操作都要过 CSRF。

use super::setup::{client_ip, request_id};
use crate::api::middleware::auth::CurrentUser;
use crate::api::state::AppState;
use crate::error::{AppError, FieldError};
use crate::repo;
use crate::repo::Repo;
use crate::service::articles::{Actor, ArticleService};
use axum::Extension;
use axum::extract::ConnectInfo;
use axum::http::HeaderMap;
use std::net::SocketAddr;
use uuid::Uuid;

fn articles(state: &AppState) -> ArticleService {
    ArticleService::new(Repo::new(state.db().clone()))
}

type Peer = Option<Extension<ConnectInfo<SocketAddr>>>;

fn actor_of(user: &CurrentUser, headers: &HeaderMap, state: &AppState, peer: Peer) -> Actor {
    Actor {
        user_id: user.user.id,
        principal: user.principal.clone(),
        ip: client_ip(
            headers,
            state,
            peer.map(|Extension(ConnectInfo(peer))| peer),
        ),
        request_id: request_id(headers),
    }
}

fn slugify(title: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            dash = false;
        } else if !out.is_empty() && !dash {
            out.push('-');
            dash = true;
        }
    }
    out.truncate(128);
    if out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() && !title.trim().is_empty() {
        return format!("post-{}", Uuid::new_v4().simple());
    }
    out
}

fn content_error(error: repo::RepoError) -> AppError {
    if error.is_conflict() {
        return AppError::Conflict("slug is already taken".to_owned());
    }
    if let repo::RepoError::Database(sqlx::Error::Database(db)) = &error
        && (db.is_foreign_key_violation() || db.is_check_violation())
    {
        let field = match db.constraint() {
            Some("categories_name_len") => "name",
            Some("categories_desc_len") => "description",
            Some("pages_title_len") => "title",
            Some("pages_content_len") => "content_md",
            Some("pages_slug_format" | "categories_slug_format") => "slug",
            _ => "parent_id",
        };
        return AppError::Validation(vec![FieldError {
            field: field.into(),
            message: "invalid value or category hierarchy".into(),
        }]);
    }
    AppError::Internal(error.into())
}

async fn resolve_article<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    key: &str,
) -> Result<Option<repo::articles::ArticleRow>, AppError> {
    if let Ok(id) = Uuid::parse_str(key) {
        return repo::articles::find_by_id(executor, id)
            .await
            .map_err(|e| AppError::Internal(anyhow::anyhow!(e)));
    }
    repo::articles::find_by_slug(executor, key)
        .await
        .map_err(|e| AppError::Internal(anyhow::anyhow!(e)))
}

mod pagination;
pub(super) use pagination::{meta, next_cursor, page_size_of, time_cursor};

mod article_data;

mod article_list;
pub use article_list::*;

mod article_detail;
pub use article_detail::*;

mod article_creation;
pub use article_creation::*;

mod article_edit;
pub use article_edit::*;

mod article_status;
pub use article_status::*;

mod pages;
pub use pages::*;

mod page_changes;
pub use page_changes::*;

mod categories;
pub use categories::*;

mod category_changes;
pub use category_changes::*;

mod comments;
pub use comments::*;

mod comment_creation;
pub use comment_creation::*;

mod moderation;
pub use moderation::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::perm::Principal;
    use crate::repo::articles::Cursor;
    use jiff::Timestamp;

    #[test]
    fn derived_slugs_are_valid_for_non_latin_and_truncated_titles() {
        let first = slugify("中文页面");
        assert!(!first.is_empty());
        assert_ne!(first, slugify("另一个页面"));
        let truncated = slugify(&format!("{} abc", "x".repeat(127)));
        assert!(!truncated.ends_with('-'));
        assert_eq!(slugify("Hello, world!"), "hello-world");
    }

    #[test]
    fn timestamp_cursor_rejects_blank_cursor_and_retains_precision() {
        assert!(time_cursor(Some("")).is_err());
        let time = Timestamp::from_microsecond(1_700_000_000_123_456)
            .unwrap()
            .into();
        let id = Uuid::new_v4();
        let token = Cursor::from_timestamp(time, id).encode();
        assert_eq!(time_cursor(Some(&token)).unwrap(), Some((time, id)));
    }

    #[test]
    fn only_admins_moderate_comments() {
        use crate::perm::Permissions;

        let admin = Principal::new(Uuid::nil(), true, Permissions::default());
        let member = Principal::new(Uuid::nil(), false, Permissions::read_only());
        assert!(can_moderate_comments(&admin));
        assert!(!can_moderate_comments(&member));
    }
}
