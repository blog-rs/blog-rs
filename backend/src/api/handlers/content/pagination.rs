use crate::api::state::AppState;
use crate::error::{AppError, FieldError};
use crate::repo::articles::Cursor;
use crate::repo::catalog;
use jiff_sqlx::Timestamp;
use serde_json::json;
use uuid::Uuid;

pub(in crate::api::handlers) fn meta(page_size: i64, next: Option<String>) -> serde_json::Value {
    json!(crate::api::dto::responses::PageMeta {
        page_size,
        has_more: next.is_some(),
        next_cursor: next,
    })
}

pub(in crate::api::handlers) async fn page_size_of(
    state: &AppState,
    raw: Option<i64>,
) -> Result<i64, AppError> {
    if raw.is_some_and(|size| !(1..=100).contains(&size)) {
        return Err(AppError::Validation(vec![FieldError {
            field: "page_size".to_owned(),
            message: "must be between 1 and 100".to_owned(),
        }]));
    }
    let (default, maximum) = catalog::pagination_limits(state.db())
        .await
        .map_err(|e| AppError::Internal(e.into()))?;
    Ok(raw.unwrap_or(default).min(maximum))
}

pub(super) fn invalid_cursor() -> AppError {
    AppError::Validation(vec![FieldError {
        field: "cursor".to_owned(),
        message: "invalid cursor".to_owned(),
    }])
}

pub(super) fn cursor_of(raw: Option<&str>) -> Result<Option<Cursor>, AppError> {
    raw.map(|raw| Cursor::decode(raw).ok_or_else(invalid_cursor))
        .transpose()
}

pub(in crate::api::handlers) fn time_cursor(
    raw: Option<&str>,
) -> Result<Option<(Timestamp, Uuid)>, AppError> {
    cursor_of(raw)?
        .map(|cursor| {
            jiff::Timestamp::from_microsecond(cursor.key)
                .map(|time| (time.into(), cursor.id))
                .map_err(|_| invalid_cursor())
        })
        .transpose()
}

pub(super) fn page_cursor(raw: &str) -> Result<(bool, Timestamp, Uuid), AppError> {
    let (published, raw) = if let Some(raw) = raw.strip_prefix('p') {
        (true, raw)
    } else if let Some(raw) = raw.strip_prefix('d') {
        (false, raw)
    } else {
        return Err(invalid_cursor());
    };
    let (time, id) = time_cursor(Some(raw))?.ok_or_else(invalid_cursor)?;
    Ok((published, time, id))
}

pub(super) fn category_cursor(raw: &str) -> Result<(&str, Uuid), AppError> {
    let (id, name) = raw.split_once(':').ok_or_else(invalid_cursor)?;
    let id = Uuid::parse_str(id).map_err(|_| invalid_cursor())?;
    if name.is_empty() || name.len() > 256 || name.contains('\0') {
        return Err(invalid_cursor());
    }
    Ok((name, id))
}

pub(in crate::api::handlers) fn next_cursor<T>(
    rows: &mut Vec<T>,
    limit: i64,
    encode: impl FnOnce(&T) -> String,
) -> Option<String> {
    if rows.len() > limit as usize {
        rows.truncate(limit as usize);
        return rows.last().map(encode);
    }
    None
}
