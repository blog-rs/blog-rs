use jiff_sqlx::Timestamp;
use sqlx::PgConnection;
use uuid::Uuid;

use super::{Actor, ArticleError, ArticleService, audit};
use crate::{
    perm::{Action, Resource},
    repo,
};

impl ArticleService {
    /// 立即发布（幂等）。
    ///
    /// # Errors
    /// 资源不存在、权限不足，或内部错误。
    pub async fn publish(&self, actor: &Actor, id: Uuid) -> Result<(), ArticleError> {
        self.transition(actor, id, "article.published", Transition::Publish)
            .await
    }

    /// 归档（幂等）。
    ///
    /// # Errors
    /// 资源不存在、权限不足，或内部错误。
    pub async fn archive(&self, actor: &Actor, id: Uuid) -> Result<(), ArticleError> {
        self.transition(actor, id, "article.archived", Transition::Archive)
            .await
    }

    /// 设定定时发布。
    ///
    /// # Errors
    /// 资源不存在、权限不足、时间不在未来，或内部错误。
    pub async fn schedule(
        &self,
        actor: &Actor,
        id: Uuid,
        publish_at: Timestamp,
    ) -> Result<(), ArticleError> {
        let mut tx = self
            .repo
            .pool()
            .begin()
            .await
            .map_err(|e| ArticleError::Internal(e.to_string()))?;
        let (author, status) = repo::articles::lock_transition(&mut tx, id)
            .await?
            .ok_or(ArticleError::NotFound)?;
        actor.require(Resource::Post, Action::Update, author)?;
        Self::check_publication(&mut tx, actor, &status).await?;
        if !matches!(status.as_str(), "draft" | "scheduled") {
            return Err(ArticleError::Validation {
                field: "status",
                message: "only drafts and scheduled articles can be scheduled".into(),
            });
        }
        if !repo::articles::schedule(&mut tx, id, publish_at).await? {
            return Err(ArticleError::Validation {
                field: "publish_at",
                message: "must be in the future".to_owned(),
            });
        }
        repo::audit::append(
            &mut tx,
            audit(actor, "article.scheduled", id)
                .after(serde_json::json!({ "publish_at": publish_at })),
        )
        .await?;
        tx.commit()
            .await
            .map_err(|e| ArticleError::Internal(e.to_string()))?;
        Ok(())
    }

    /// Approve a pending submission or a draft, or reject a pending submission.
    /// Check the state the reviewer saw while holding the same lock as the update.
    ///
    /// # Errors
    /// Reject unauthorized, stale and invalid transitions and database failures.
    pub async fn review(
        &self,
        actor: &Actor,
        id: Uuid,
        approve: bool,
        expected: Option<&str>,
    ) -> Result<String, ArticleError> {
        if !actor.principal.is_admin {
            return Err(ArticleError::Forbidden);
        }
        let mut tx = self
            .repo
            .pool()
            .begin()
            .await
            .map_err(|e| ArticleError::Internal(e.to_string()))?;
        let (author_id, before) = repo::articles::lock_transition(&mut tx, id)
            .await?
            .ok_or(ArticleError::NotFound)?;
        if expected.is_some_and(|status| status != before) {
            return Err(ArticleError::InvalidReview);
        }
        if approve && author_id == actor.user_id {
            return Err(ArticleError::Validation {
                field: "author_id",
                message: "authors cannot approve their own article".to_owned(),
            });
        }
        let (action, updated) = if approve {
            (
                "article.approved",
                repo::articles::approve(&mut tx, id).await?,
            )
        } else {
            (
                "article.rejected",
                repo::articles::reject(&mut tx, id).await?,
            )
        };
        let status = updated.ok_or(ArticleError::InvalidReview)?;
        repo::audit::append(
            &mut tx,
            audit(actor, action, id)
                .before(serde_json::json!({ "status": before }))
                .after(serde_json::json!({ "author_id": author_id, "status": status })),
        )
        .await?;
        tx.commit()
            .await
            .map_err(|e| ArticleError::Internal(e.to_string()))?;
        Ok(status)
    }

    /// 取消定时发布。
    ///
    /// # Errors
    /// 资源不存在、权限不足，或内部错误。
    pub async fn cancel_schedule(&self, actor: &Actor, id: Uuid) -> Result<(), ArticleError> {
        let Some(article) = repo::articles::find_by_id(self.repo.pool(), id).await? else {
            return Err(ArticleError::NotFound);
        };
        actor.require(Resource::Post, Action::Update, article.author_id)?;

        let mut tx = self
            .repo
            .pool()
            .begin()
            .await
            .map_err(|e| ArticleError::Internal(e.to_string()))?;
        repo::articles::cancel_schedule(&mut tx, id).await?;
        repo::audit::append(&mut tx, audit(actor, "article.schedule_cancelled", id)).await?;
        tx.commit()
            .await
            .map_err(|e| ArticleError::Internal(e.to_string()))?;
        Ok(())
    }

    /// 调度器：发布所有到点的定时文章。
    ///
    /// # Errors
    /// 内部错误。
    pub async fn publish_due(&self) -> Result<Vec<Uuid>, ArticleError> {
        Ok(repo::articles::publish_due(self.repo.pool()).await?)
    }

    async fn check_publication(
        conn: &mut PgConnection,
        actor: &Actor,
        status: &str,
    ) -> Result<(), ArticleError> {
        if status == "pending"
            || (!actor.principal.is_admin && repo::catalog::post_requires_approval(conn).await?)
        {
            return Err(ArticleError::ApprovalRequired);
        }
        Ok(())
    }

    /// 一个状态迁移的通用骨架：查文章 → 事务内迁移 + 审计。
    async fn transition(
        &self,
        actor: &Actor,
        id: Uuid,
        action: &str,
        kind: Transition,
    ) -> Result<(), ArticleError> {
        let mut tx = self
            .repo
            .pool()
            .begin()
            .await
            .map_err(|e| ArticleError::Internal(e.to_string()))?;
        let (author, status) = repo::articles::lock_transition(&mut tx, id)
            .await?
            .ok_or(ArticleError::NotFound)?;
        actor.require(Resource::Post, Action::Update, author)?;
        match kind {
            Transition::Publish if status == "published" => return Ok(()),
            Transition::Archive if status == "archived" => return Ok(()),
            Transition::Archive if status != "published" => {
                return Err(ArticleError::InvalidArchive);
            }
            Transition::Publish => {
                Self::check_publication(&mut tx, actor, &status).await?;
                repo::articles::publish(&mut tx, id).await?;
            }
            Transition::Archive => repo::articles::archive(&mut tx, id).await?,
        }
        repo::audit::append(&mut tx, audit(actor, action, id)).await?;
        tx.commit()
            .await
            .map_err(|e| ArticleError::Internal(e.to_string()))?;
        Ok(())
    }
}

/// 发布与归档共用同一套事务骨架。
enum Transition {
    Publish,
    Archive,
}
