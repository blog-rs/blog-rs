use jiff_sqlx::Timestamp;
use uuid::Uuid;

use super::ArticleRow;

/// 分页游标：`(排序键, id)`。
///
/// 排序键对时间列是 Unix 微秒，对计数列就是原值——它只是用于比较，
/// 不需要有语义。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    /// 排序键。
    pub key: i64,
    /// 并列时的决胜键。
    pub id: Uuid,
}

impl Cursor {
    /// 编码为 hex 字符串。
    ///
    /// 键按 **u64 的补码形式**编码：`format!("{:x}", i64)` 输出的是补码，
    /// 而 `i64::from_str_radix` 无法解析超过 `i64::MAX` 的补码串（例如 -1 的
    /// `ffffffffffffffff`）。所以编解码必须都走 u64 再 `as i64`
    /// —— 这个不对称是测试发现的（`negative_cursor_key_round_trips`）。
    #[must_use]
    pub fn encode(&self) -> String {
        format!("{:016x}{}", self.key as u64, self.id.simple())
    }

    /// 从 hex 解码。非法输入返回 `None`（调用方应返回 422 而不是从头开始，
    /// 否则前端翻页会莫名其妙跳回第一页）。
    #[must_use]
    pub fn decode(raw: &str) -> Option<Self> {
        if raw.len() != 48 || !raw.is_ascii() {
            return None;
        }
        let (key_hex, id_hex) = raw.split_at(16);
        // 先按 u64 解析再转 i64：直接按 i64 解析会拒绝所有负数的补码形式
        let key = u64::from_str_radix(key_hex, 16).ok()? as i64;
        let id = Uuid::parse_str(id_hex).ok()?;
        Some(Self { key, id })
    }

    /// 由时间戳构造。
    #[must_use]
    pub fn from_timestamp(at: Timestamp, id: Uuid) -> Self {
        Self {
            key: at.to_jiff().as_microsecond(),
            id,
        }
    }
}

/// 排序白名单。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ArticleSort {
    /// 按首次发布时间倒序（默认）。
    #[default]
    PublishedAtDesc,
    /// 按创建时间倒序。
    CreatedAtDesc,
    /// 按更新时间倒序。后台仪表盘用它。
    UpdatedAtDesc,
    /// 按浏览量倒序。
    ViewCountDesc,
}

impl ArticleSort {
    /// API 里接受的字符串形式。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PublishedAtDesc => "published_at:desc",
            Self::CreatedAtDesc => "created_at:desc",
            Self::UpdatedAtDesc => "updated_at:desc",
            Self::ViewCountDesc => "view_count:desc",
        }
    }

    /// 解析。**只接受白名单内的精确值**，任何其它输入都返回 `None`
    /// （调用方据此返回 422；绝不把用户输入拼进 SQL）。
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "published_at:desc" => Some(Self::PublishedAtDesc),
            "created_at:desc" => Some(Self::CreatedAtDesc),
            "updated_at:desc" => Some(Self::UpdatedAtDesc),
            "view_count:desc" => Some(Self::ViewCountDesc),
            _ => None,
        }
    }
}

/// 列表过滤条件。
#[derive(Debug, Clone, Default)]
pub struct ListFilter {
    /// 仅这些状态（空表示按可见性规则决定）。
    pub status: Option<String>,
    /// 仅该作者。
    pub author_id: Option<Uuid>,
    /// 仅该分类。
    pub category_id: Option<Uuid>,
    /// 标题/正文模糊搜索。
    pub query: Option<String>,
    /// 允许查看除该用户本人以外的作者的未发布文章（other.update）。
    pub unpublished_other_than: Option<Uuid>,
    /// 只看该作者自己的未发布内容（作者预览自己的草稿）。
    pub unpublished_author: Option<Uuid>,
}

/// 一页结果。
#[derive(Debug, Clone)]
pub struct ArticlePage {
    /// 条目。
    pub items: Vec<ArticleRow>,
    /// 下一页游标；`None` 表示已到末页。
    pub next_cursor: Option<String>,
}
