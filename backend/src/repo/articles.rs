//! 文章仓储。
//!
//! # 游标分页
//!
//! 游标编码 `(排序键, id)`，用**行值比较** `(key, id) < ($1, $2)`，
//! 而不是 OFFSET —— 后者在深分页下会随页数线性变慢。
//! 游标本身用 hex 编码（不引入 base64 依赖），内容不是秘密，因此**不签名**；
//! 但解析失败一律当作"非法游标"返回 422，而不是静默从头开始。
//!
//! # 为什么排序是独立 SQL
//!
//! sqlx 0.9 的 `SqlSafeStr` 让运行时拼接 SQL 直接编译失败（第 6 轮实测），
//! 所以"白名单排序"不能靠拼字符串实现。这里的做法是：**每个白名单排序项对应一条
//! 字面量 SQL**，由 Rust 侧 `match` 选择。新增排序项 = 新增一条字面量查询，
//! 这既是约束也是保护。

mod content;
mod listing;
mod lookup;
mod pagination;
mod publication;
mod slugs;

pub use content::{ArticleEdit, NewArticle, insert, update_content};
pub use listing::list;
pub use lookup::{
    find_by_id, find_by_key, find_by_slug, lock_by_slug, public_counter, record_view,
};
pub use pagination::{ArticlePage, ArticleSort, Cursor, ListFilter};
pub use publication::{
    approve, archive, cancel_schedule, lock_transition, publish, publish_due, reject, schedule,
    soft_delete,
};
pub use slugs::{change_slug, lookup_slug_history};

use jiff_sqlx::Timestamp;
use sqlx::Row;
use uuid::Uuid;

/// 文章的持久化形态。
#[derive(Debug, Clone)]
pub struct ArticleRow {
    /// 主键。
    pub id: Uuid,
    /// URL 短名。
    pub slug: String,
    /// 标题。
    pub title: String,
    /// 摘要。
    pub summary: Option<String>,
    /// Markdown 原文（**不存渲染后的 HTML**）。
    pub content_md: Option<String>,
    /// Cached mixed-language reading estimate.
    pub reading_minutes: i32,
    /// Actual content language.
    pub locale: String,
    /// 分类 id。
    pub category_id: Option<Uuid>,
    /// 作者 id。
    pub author_id: Uuid,
    /// 状态：`draft` / `scheduled` / `published` / `archived`。
    pub status: String,
    /// 本次查询使用的数据库时间。
    pub read_at: Timestamp,
    /// 首次发布时间。
    pub published_at: Option<Timestamp>,
    /// 定时发布时间。
    pub publish_at: Option<Timestamp>,
    /// 浏览量。
    pub view_count: i64,
    /// 是否允许评论。
    pub allow_comment: bool,
    /// 评论审批三态：`inherit` / `on` / `off`。
    pub require_comment_approval: String,
    /// 创建时间。
    pub created_at: Timestamp,
    /// 更新时间。
    pub updated_at: Timestamp,
}

impl ArticleRow {
    /// 是否对**匿名访客**可见。
    ///
    /// 只有已发布**且发布时间已到**的文章可见。`scheduled` 且 `publish_at <= now()`
    /// 也算可见——调度器可能有几十秒延迟，不能因为调度没跑就让文章"消失"。
    #[must_use]
    pub fn is_publicly_visible(&self) -> bool {
        let now = self.read_at.to_jiff();
        match self.status.as_str() {
            "published" => self.published_at.is_some_and(|at| at.to_jiff() <= now),
            "scheduled" => self.publish_at.is_some_and(|at| at.to_jiff() <= now),
            _ => false,
        }
    }

    /// 是否为草稿或待发布（只有作者与管理员可见）。
    #[must_use]
    pub fn is_unpublished(&self) -> bool {
        matches!(self.status.as_str(), "draft" | "scheduled")
    }
}

fn row_to_article(row: &sqlx::postgres::PgRow) -> ArticleRow {
    ArticleRow {
        read_at: row.get("read_at"),
        id: row.get("id"),
        slug: row.get("slug"),
        title: row.get("title"),
        summary: row.get("summary"),
        content_md: row.get("content_md"),
        reading_minutes: row.get("reading_minutes"),
        locale: row.get("locale"),
        category_id: row.get("category_id"),
        author_id: row.get("author_id"),
        status: row.get("status"),
        published_at: row.get("published_at"),
        publish_at: row.get("publish_at"),
        view_count: row.get("view_count"),
        allow_comment: row.get("allow_comment"),
        require_comment_approval: row.get("require_comment_approval"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }
}

#[cfg(test)]
mod tests;
