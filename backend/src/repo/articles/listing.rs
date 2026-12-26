use jiff::Timestamp;
use sqlx::PgPool;

use super::{ArticlePage, ArticleRow, ArticleSort, Cursor, ListFilter, row_to_article};
use crate::repo::{RepoError, map_sqlx};

fn substring_pattern(query: &str) -> String {
    let mut pattern = String::with_capacity(query.len() + 2);
    pattern.push('%');
    for ch in query.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(ch);
    }
    pattern.push('%');
    pattern
}

/// 列表查询（游标分页）。
///
/// # Errors
/// 数据库错误。
pub async fn list(
    pool: &PgPool,
    filter: &ListFilter,
    sort: ArticleSort,
    cursor: Option<Cursor>,
    page_size: i64,
) -> Result<ArticlePage, RepoError> {
    // 多取一条用于判断"是否还有下一页"，返回时丢掉
    let limit = page_size + 1;

    let pattern = filter.query.as_deref().map(substring_pattern);
    let after = cursor.and_then(|c| {
        Timestamp::from_microsecond(c.key)
            .ok()
            .map(jiff_sqlx::Timestamp::from)
    });
    let rows = match sort {
        ArticleSort::PublishedAtDesc => {
            sqlx::query(
                r"
                SELECT id, slug::text AS slug, title, summary, NULL::text AS content_md, reading_minutes, locale, category_id, author_id,
                       status::text AS status, published_at, publish_at, view_count, allow_comment,
                       require_comment_approval, created_at, updated_at
                FROM articles
                WHERE deleted_at IS NULL
                  AND ( ($1::uuid IS NOT NULL AND author_id <> $1::uuid)
                        OR (status = 'published' AND published_at <= now())
                        OR ($2::uuid IS NOT NULL AND author_id = $2::uuid) )
                  AND ($3::text IS NULL OR status::text = $3::text)
                  AND ($4::uuid IS NULL OR author_id = $4::uuid)
                  AND ($5::uuid IS NULL OR category_id = $5::uuid)
                  AND ($6::text IS NULL OR title ILIKE $6::text ESCAPE E'\\'
                                        OR content_md ILIKE $6::text ESCAPE E'\\')
                  AND ($7::timestamptz IS NULL
                       OR (COALESCE(published_at, created_at), id)
                          < ($7::timestamptz, $8::uuid))
                ORDER BY COALESCE(published_at, created_at) DESC, id DESC
                LIMIT $9
                ",
            )
            .bind(filter.unpublished_other_than)
            .bind(filter.unpublished_author)
            .bind(filter.status.as_deref())
            .bind(filter.author_id)
            .bind(filter.category_id)
            .bind(&pattern)
            .bind(after)
            .bind(cursor.map(|c| c.id))
            .bind(limit)
            .fetch_all(pool)
            .await
        }
        ArticleSort::CreatedAtDesc => {
            sqlx::query(
                r"
                SELECT id, slug::text AS slug, title, summary, NULL::text AS content_md, reading_minutes, locale, category_id, author_id,
                       status::text AS status, published_at, publish_at, view_count, allow_comment,
                       require_comment_approval, created_at, updated_at
                FROM articles
                WHERE deleted_at IS NULL
                  AND ( ($1::uuid IS NOT NULL AND author_id <> $1::uuid)
                        OR (status = 'published' AND published_at <= now())
                        OR ($2::uuid IS NOT NULL AND author_id = $2::uuid) )
                  AND ($3::text IS NULL OR status::text = $3::text)
                  AND ($4::uuid IS NULL OR author_id = $4::uuid)
                  AND ($5::uuid IS NULL OR category_id = $5::uuid)
                  AND ($6::text IS NULL OR title ILIKE $6::text ESCAPE E'\\'
                                        OR content_md ILIKE $6::text ESCAPE E'\\')
                  AND ($7::timestamptz IS NULL
                       OR (created_at, id) < ($7::timestamptz, $8::uuid))
                ORDER BY created_at DESC, id DESC
                LIMIT $9
                ",
            )
            .bind(filter.unpublished_other_than)
            .bind(filter.unpublished_author)
            .bind(filter.status.as_deref())
            .bind(filter.author_id)
            .bind(filter.category_id)
            .bind(&pattern)
            .bind(after)
            .bind(cursor.map(|c| c.id))
            .bind(limit)
            .fetch_all(pool)
            .await
        }
        ArticleSort::UpdatedAtDesc => {
            sqlx::query(
                r"
                SELECT id, slug::text AS slug, title, summary, NULL::text AS content_md, reading_minutes, locale, category_id, author_id,
                       status::text AS status, published_at, publish_at, view_count, allow_comment,
                       require_comment_approval, created_at, updated_at
                FROM articles
                WHERE deleted_at IS NULL
                  AND ( ($1::uuid IS NOT NULL AND author_id <> $1::uuid)
                        OR (status = 'published' AND published_at <= now())
                        OR ($2::uuid IS NOT NULL AND author_id = $2::uuid) )
                  AND ($3::text IS NULL OR status::text = $3::text)
                  AND ($4::uuid IS NULL OR author_id = $4::uuid)
                  AND ($5::uuid IS NULL OR category_id = $5::uuid)
                  AND ($6::text IS NULL OR title ILIKE $6::text ESCAPE E'\\'
                                        OR content_md ILIKE $6::text ESCAPE E'\\')
                  AND ($7::timestamptz IS NULL
                       OR (updated_at, id) < ($7::timestamptz, $8::uuid))
                ORDER BY updated_at DESC, id DESC
                LIMIT $9
                ",
            )
            .bind(filter.unpublished_other_than)
            .bind(filter.unpublished_author)
            .bind(filter.status.as_deref())
            .bind(filter.author_id)
            .bind(filter.category_id)
            .bind(&pattern)
            .bind(after)
            .bind(cursor.map(|c| c.id))
            .bind(limit)
            .fetch_all(pool)
            .await
        }
        ArticleSort::ViewCountDesc => {
            sqlx::query(
                r"
                SELECT id, slug::text AS slug, title, summary, NULL::text AS content_md, reading_minutes, locale, category_id, author_id,
                       status::text AS status, published_at, publish_at, view_count, allow_comment,
                       require_comment_approval, created_at, updated_at
                FROM articles
                WHERE deleted_at IS NULL
                  AND ( ($1::uuid IS NOT NULL AND author_id <> $1::uuid)
                        OR (status = 'published' AND published_at <= now())
                        OR ($2::uuid IS NOT NULL AND author_id = $2::uuid) )
                  AND ($3::text IS NULL OR status::text = $3::text)
                  AND ($4::uuid IS NULL OR author_id = $4::uuid)
                  AND ($5::uuid IS NULL OR category_id = $5::uuid)
                  AND ($6::text IS NULL OR title ILIKE $6::text ESCAPE E'\\'
                                        OR content_md ILIKE $6::text ESCAPE E'\\')
                  AND ($7::bigint IS NULL OR (view_count, id) < ($7::bigint, $8::uuid))
                ORDER BY view_count DESC, id DESC
                LIMIT $9
                ",
            )
            .bind(filter.unpublished_other_than)
            .bind(filter.unpublished_author)
            .bind(filter.status.as_deref())
            .bind(filter.author_id)
            .bind(filter.category_id)
            .bind(&pattern)
            .bind(cursor.map(|c| c.key))
            .bind(cursor.map(|c| c.id))
            .bind(limit)
            .fetch_all(pool)
            .await
        }
    }
    .map_err(map_sqlx)?;

    let mut items: Vec<ArticleRow> = rows.iter().map(row_to_article).collect();

    let next_cursor = if items.len() as i64 > page_size {
        items.truncate(page_size as usize);
        items.last().map(|last| {
            let key = match sort {
                ArticleSort::PublishedAtDesc => last
                    .published_at
                    .unwrap_or(last.created_at)
                    .to_jiff()
                    .as_microsecond(),
                ArticleSort::CreatedAtDesc => last.created_at.to_jiff().as_microsecond(),
                ArticleSort::UpdatedAtDesc => last.updated_at.to_jiff().as_microsecond(),
                ArticleSort::ViewCountDesc => last.view_count,
            };
            Cursor { key, id: last.id }.encode()
        })
    } else {
        None
    };

    Ok(ArticlePage { items, next_cursor })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substring_pattern_escapes_postgres_pattern_metacharacters() {
        assert_eq!(substring_pattern(r"50%_off\sale"), r"%50\%\_off\\sale%");
    }
}
