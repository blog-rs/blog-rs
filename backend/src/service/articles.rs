//! 文章服务：权限判定、状态机、审计、可见性规则。
//!
//! # 分层
//!
//! 服务层不依赖 API 层的 `CurrentUser`，而是接收一个最小的 [`Actor`]。
//! 这样服务的单元测试不需要构造 HTTP 请求，也避免「API 类型渗进业务层」。
//!
//! # 可见性
//!
//! 草稿与定时文章只有**作者本人**与持有 `article:update:any` 的人可见
//! （DESIGN §10.5）。对其他人一律返回 **404 而不是 403** —— 403 会泄露
//! 「存在一篇你还看不到的草稿」这个事实。

mod content;
mod publication;
mod validation;
mod visibility;

pub use content::{EditArticleInput, NewArticleInput};

use uuid::Uuid;

use crate::{
    perm::{Action, Decision, Principal, Resource},
    repo::{Repo, RepoError, audit::AuditEntry},
};

/// 操作者：把「谁、从哪来、哪次请求」打包，供审计使用。
#[derive(Debug, Clone)]
pub struct Actor {
    /// 用户 id。
    pub user_id: Uuid,
    /// 已解析的权限主体。
    pub principal: Principal,
    /// 客户端 IP（写审计）。
    pub ip: Option<String>,
    /// 请求 id（写审计）。
    pub request_id: Option<String>,
}

impl Actor {
    fn require_create(&self, resource: Resource) -> Result<(), ArticleError> {
        match self.principal.can_create(resource) {
            Decision::Allow => Ok(()),
            Decision::Deny(reason) => {
                tracing::warn!(
                    user_id = %self.user_id,
                    resource = %resource,
                    reason = %reason,
                    "article create permission denied"
                );
                Err(ArticleError::Forbidden)
            }
        }
    }

    fn require(&self, resource: Resource, action: Action, owner: Uuid) -> Result<(), ArticleError> {
        match self.principal.can(resource, action, owner) {
            Decision::Allow => Ok(()),
            Decision::Deny(reason) => {
                tracing::warn!(
                    user_id = %self.user_id,
                    resource = %resource,
                    action = %action,
                    reason = %reason,
                    "article permission denied"
                );
                Err(ArticleError::Forbidden)
            }
        }
    }
}

/// 文章服务错误。
#[derive(Debug, thiserror::Error)]
pub enum ArticleError {
    /// 资源不存在，**或存在但当前身份不可见**（刻意不区分）。
    #[error("article not found")]
    NotFound,
    /// 权限不足。
    #[error("forbidden")]
    Forbidden,
    /// 当前状态不允许执行该操作。
    #[error("only published articles can be archived")]
    InvalidArchive,
    /// 审核请求的前置状态已失效。
    #[error("article is not in a reviewable state")]
    InvalidReview,
    /// 待审或站点要求审批的文章不能直接发布或定时。
    #[error("article requires administrator approval")]
    ApprovalRequired,
    /// slug 已被占用。
    #[error("slug is already taken")]
    SlugTaken,
    /// 字段校验失败。
    #[error("validation failed on {field}: {message}")]
    Validation {
        /// 字段名。
        field: &'static str,
        /// 英文提示。
        message: String,
    },
    /// 内部错误（真实原因只进日志）。
    #[error("internal error: {0}")]
    Internal(String),
}

impl From<RepoError> for ArticleError {
    fn from(error: RepoError) -> Self {
        if error.is_conflict() {
            // articles 上的唯一约束只有 slug
            Self::SlugTaken
        } else {
            Self::Internal(error.to_string())
        }
    }
}

/// 文章服务。
#[derive(Debug, Clone)]
pub struct ArticleService {
    repo: Repo,
}

impl ArticleService {
    /// 新建。
    #[must_use]
    pub const fn new(repo: Repo) -> Self {
        Self { repo }
    }
}

fn audit<'a>(actor: &'a Actor, action: &'a str, id: Uuid) -> AuditEntry<'a> {
    AuditEntry {
        actor_id: Some(actor.user_id),
        action,
        target_type: "article",
        target_id: Some(id.to_string()),
        before: None,
        after: None,
        ip: actor.ip.clone(),
        request_id: actor.request_id.clone(),
    }
}
