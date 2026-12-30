use crate::api::state::AppState;
use crate::error::{AppError, FieldError};
use crate::repo;
use crate::repo::catalog;
use crate::service::articles::ArticleError;
use serde_json::json;
use std::collections::HashMap;
use uuid::Uuid;

pub(super) fn approval_in(raw: &str) -> Result<String, AppError> {
    match raw {
        "inherit" => Ok("inherit".to_owned()),
        "required" | "on" => Ok("on".to_owned()),
        "not_required" | "off" => Ok("off".to_owned()),
        _ => Err(AppError::Validation(vec![FieldError {
            field: "require_comment_approval".to_owned(),
            message: "must be one of: inherit, required, not_required".to_owned(),
        }])),
    }
}

fn approval_out(raw: &str) -> &'static str {
    match raw {
        "on" => "required",
        "off" => "not_required",
        _ => "inherit",
    }
}

pub(super) fn map_article(error: ArticleError) -> AppError {
    match error {
        ArticleError::NotFound => AppError::NotFound,
        ArticleError::Forbidden => AppError::NotFound,
        ArticleError::InvalidArchive
        | ArticleError::InvalidReview
        | ArticleError::ApprovalRequired => AppError::Conflict(error.to_string()),
        ArticleError::SlugTaken => AppError::Conflict("slug is already taken".to_owned()),
        ArticleError::Validation { field, message } => AppError::Validation(vec![FieldError {
            field: field.to_owned(),
            message,
        }]),
        ArticleError::Internal(detail) => {
            tracing::error!(error = %detail, "article service failed");
            AppError::Internal(anyhow::anyhow!(detail))
        }
    }
}

pub(super) fn present_article(
    row: repo::articles::ArticleRow,
    category: Option<&serde_json::Value>,
    author: Option<serde_json::Value>,
) -> serde_json::Value {
    let mut article = json!({
        "id": row.id,
        "slug": row.slug,
        "title": row.title,
        "summary": row.summary,
        "reading_minutes": row.reading_minutes,
        "locale": row.locale,
        "status": row.status,
        "category": category,
        "author": author,
        "view_count": row.view_count,
        "allow_comment": row.allow_comment,
        "require_comment_approval": approval_out(&row.require_comment_approval),
        "published_at": row.published_at,
        "publish_at": row.publish_at,
        "created_at": row.created_at,
        "updated_at": row.updated_at,
    });
    if let Some(markdown) = row.content_md {
        article["content_md"] = json!(markdown);
    }
    article
}

pub(super) async fn present_articles(
    state: &AppState,
    rows: Vec<repo::articles::ArticleRow>,
) -> Result<Vec<serde_json::Value>, AppError> {
    let author_ids: Vec<Uuid> = rows.iter().map(|row| row.author_id).collect();
    let category_ids: Vec<Uuid> = rows.iter().filter_map(|row| row.category_id).collect();
    let (authors, categories) = tokio::try_join!(
        catalog::authors_by_ids(state.db(), &author_ids),
        catalog::category_refs(state.db(), &category_ids),
    )
    .map_err(|error| AppError::Internal(error.into()))?;
    let authors: HashMap<_, _> = authors
        .into_iter()
        .map(|author| (author.id, author))
        .collect();
    let categories: HashMap<_, _> = categories.into_iter().collect();
    Ok(rows
        .into_iter()
        .map(|row| {
            let category = row.category_id.as_ref().and_then(|id| categories.get(id));
            let author = authors.get(&row.author_id).map(|author| {
                json!({
                    "id": author.id,
                    "username": author.username,
                    "display_name": author.display_name,
                    "avatar_url": author.avatar_url,
                })
            });
            present_article(row, category, author)
        })
        .collect())
}
