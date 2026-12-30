use sqlx::PgConnection;
use uuid::Uuid;

use super::{ArticleRow, row_to_article};
use crate::repo::{RepoError, map_sqlx};

/// 新建文章的参数。
#[derive(Debug, Clone, Copy)]
pub struct NewArticle<'a> {
    /// URL 短名。
    pub slug: &'a str,
    /// 标题。
    pub title: &'a str,
    /// 摘要。
    pub summary: Option<&'a str>,
    /// Markdown 原文。
    pub content_md: &'a str,
    /// Content language.
    pub locale: &'a str,
    /// 分类。
    pub category_id: Option<Uuid>,
    /// 作者。
    pub author_id: Uuid,
    /// 是否允许评论。
    pub allow_comment: bool,
    /// 评论审批三态：`inherit` / `on` / `off`。
    pub require_comment_approval: &'a str,
    /// 初始状态：`draft`，或站点开启文章审批时的 `pending`。
    pub status: &'a str,
}

/// 更新文章内容的参数。
#[derive(Debug, Clone, Copy)]
pub struct ArticleEdit<'a> {
    /// 标题。
    pub title: &'a str,
    /// 摘要。
    pub summary: Option<&'a str>,
    /// Markdown 原文。
    pub content_md: &'a str,
    /// Content language.
    pub locale: &'a str,
    /// 分类。
    pub category_id: Option<Uuid>,
    /// 是否允许评论。
    pub allow_comment: bool,
    /// 评论审批三态。
    pub require_comment_approval: &'a str,
}

/// 插入文章。
///
/// # Errors
/// 数据库错误或 slug 冲突。
pub async fn insert(conn: &mut PgConnection, new: NewArticle<'_>) -> Result<ArticleRow, RepoError> {
    let row = sqlx::query(
        r"
        INSERT INTO articles (
            slug, title, summary, content_md, category_id, author_id,
            allow_comment, require_comment_approval, locale, status
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10::article_status)
        RETURNING id, slug::text AS slug, title, summary, content_md, reading_minutes, locale,
                  category_id, author_id, status::text AS status, published_at, publish_at,
                  view_count, allow_comment, require_comment_approval, created_at, updated_at, now() AS read_at
        ",
    )
    .bind(new.slug)
    .bind(new.title)
    .bind(new.summary)
    .bind(new.content_md)
    .bind(new.category_id)
    .bind(new.author_id)
    .bind(new.allow_comment)
    .bind(new.require_comment_approval)
    .bind(new.locale)
    .bind(new.status)
    .fetch_one(conn)
    .await
    .map_err(map_sqlx)?;
    Ok(row_to_article(&row))
}

/// 更新文章的可编辑字段。
///
/// `status` 的迁移由专门的函数负责，这里不碰它，避免绕过状态机约束。
///
/// # Errors
/// 数据库错误或 slug 冲突。
pub async fn update_content(
    conn: &mut PgConnection,
    id: Uuid,
    edit: ArticleEdit<'_>,
) -> Result<(), RepoError> {
    sqlx::query(
        r"
        UPDATE articles
        SET title = $2,
            summary = $3,
            content_md = $4,
            category_id = $5,
            allow_comment = $6,
            require_comment_approval = $7,
            locale = $8
        WHERE id = $1 AND deleted_at IS NULL
        ",
    )
    .bind(id)
    .bind(edit.title)
    .bind(edit.summary)
    .bind(edit.content_md)
    .bind(edit.category_id)
    .bind(edit.allow_comment)
    .bind(edit.require_comment_approval)
    .bind(edit.locale)
    .execute(conn)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}
