//! 页面、分类、评论、设置、告警、审计、媒体、角色与用户管理。
//!
//! SQL 只出现在这里。动态排序各自是一条字面量查询，不拼接用户输入。

#![allow(missing_docs)]

mod accounts;
mod alerts;
mod audit_log;
mod categories;
mod comments;
mod media;
mod overrides;
mod pages;
mod roles;
mod settings;

pub use accounts::{
    AuthorRef, authors_by_ids, set_user_group, set_user_status, soft_delete_user, update_profile,
};
pub use alerts::{AlertRow, ack_alert, list_alerts};
pub use audit_log::{AuditFilter, AuditRow, list_audit};
pub use categories::{
    CategoryRow, category_refs, delete_category, find_category, find_category_by_slug,
    insert_category, list_categories, lock_category, update_category,
};
pub use comments::{
    CommentRow, delete_comment, find_comment, insert_comment, list_comments, list_pending_comments,
    set_comment_status,
};
pub use media::{MediaRow, delete_media, find_media, insert_media, list_media};
pub use overrides::{OverrideRow, replace_overrides, user_overrides};
pub use pages::{
    PageRow, delete_page, find_page, insert_page, list_pages, page_slug_redirect, remember_slug,
    update_page,
};
pub use roles::{RoleGrant, insert_role, replace_user_roles, user_roles};
pub use settings::{
    SettingRow, default_timezone, list_settings, moderation_enabled, pagination_limits,
    post_requires_approval, settings_for_update, update_setting,
};
