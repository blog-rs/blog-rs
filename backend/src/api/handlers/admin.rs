//! 设置、告警、审计、媒体、用户与角色。

use crate::api::state::AppState;
use crate::error::AppError;
use authorization::field_error;
use jiff_sqlx::Timestamp;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

mod authorization;

fn media_dir() -> PathBuf {
    std::env::var("BLOG_MEDIA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("./run/media"))
}

/// Pagination and optional filters for administrative lists.
#[derive(Debug, Deserialize)]
pub struct LimitQuery {
    page_size: Option<i64>,
    cursor: Option<String>,
    sort: Option<String>,
    resolved: Option<bool>,
}

type TimePage<Id> = (i64, Option<(Timestamp, Id)>);

impl LimitQuery {
    async fn page<Id: std::str::FromStr>(
        &self,
        state: &AppState,
    ) -> Result<TimePage<Id>, AppError> {
        if self
            .sort
            .as_deref()
            .is_some_and(|sort| sort != "created_at:desc")
        {
            return Err(field_error("sort", "must be created_at:desc"));
        }
        let limit = super::content::page_size_of(state, self.page_size).await?;
        let after = self
            .cursor
            .as_deref()
            .map(|raw| {
                let decode = || {
                    let (micros, id) = raw.split_once(':')?;
                    let at = jiff::Timestamp::from_microsecond(micros.parse().ok()?)
                        .ok()?
                        .into();
                    Some((at, id.parse().ok()?))
                };
                decode().ok_or_else(|| field_error("cursor", "invalid page cursor"))
            })
            .transpose()?;
        Ok((limit, after))
    }
}

fn finish_page<Row>(rows: &mut Vec<Row>, limit: i64, cursor: impl FnOnce(&Row) -> String) -> Value {
    let limit = usize::try_from(limit).unwrap_or(20);
    let has_more = rows.len() > limit;
    rows.truncate(limit);
    let next_cursor = rows.last().filter(|_| has_more).map(cursor);
    json!({ "page_size": limit, "next_cursor": next_cursor, "has_more": has_more })
}

mod settings;
pub use settings::*;

mod alerts;
pub use alerts::*;

mod audit;
pub use audit::*;

mod upload;
pub use upload::*;

mod media;
pub use media::*;

mod users;
pub use users::*;

mod profile;
pub use profile::*;

mod password;
pub use password::*;

mod access;
pub use access::*;

mod bans;
pub use bans::*;
