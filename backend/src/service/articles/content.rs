use sqlx::PgConnection;

use super::{
    Actor, ArticleError, ArticleService, audit,
    validation::{
        validate_approval, validate_content, validate_locale, validate_slug, validate_title,
    },
};
use crate::{
    perm::{Action, Resource},
    repo::{
        self,
        articles::{ArticleEdit, NewArticle},
    },
};
use uuid::Uuid;

/// 新建文章的输入。
#[derive(Debug, Clone)]
pub struct NewArticleInput {
    /// URL 短名。
    pub slug: String,
    /// 标题。
    pub title: String,
    /// 摘要。
    pub summary: Option<String>,
    /// Markdown 原文。
    pub content_md: String,
    /// Actual content language.
    pub locale: String,
    /// 分类。
    pub category_id: Option<Uuid>,
    /// 是否允许评论。
    pub allow_comment: bool,
    /// 评论审批三态：`inherit` / `on` / `off`。
    pub require_comment_approval: String,
}

/// 修改文章的输入。
#[derive(Debug, Clone)]
pub struct EditArticleInput {
    /// 新 slug（可选；变更会写入 slug 历史以支持 301）。
    pub slug: Option<String>,
    /// 标题。
    pub title: Option<String>,
    /// 摘要。
    pub summary: Option<Option<String>>,
    /// Markdown 原文。
    pub content_md: Option<String>,
    /// Actual content language (unchanged if omitted).
    pub locale: Option<String>,
    /// 分类。
    pub category_id: Option<Option<Uuid>>,
    /// 是否允许评论。
    pub allow_comment: Option<bool>,
    /// 评论审批三态。
    pub require_comment_approval: Option<String>,
}

impl ArticleService {
    /// 创建文章（默认草稿）。
    ///
    /// # Errors
    /// 无 `article:create` 权限、slug 冲突、字段校验失败，或内部错误。
    pub async fn create_in(
        conn: &mut PgConnection,
        actor: &Actor,
        input: NewArticleInput,
    ) -> Result<repo::articles::ArticleRow, ArticleError> {
        actor.require_create(Resource::Post)?;
        validate_slug(&input.slug)?;
        validate_title(&input.title)?;
        validate_approval(&input.require_comment_approval)?;

        validate_locale(&input.locale)?;
        validate_content(
            conn,
            input.summary.as_deref(),
            &input.content_md,
            input.category_id,
        )
        .await?;
        // 站点开启文章审批时，非管理员创建的文章进入 pending，等待管理员审批。
        let requires_approval = repo::catalog::post_requires_approval(&mut *conn).await?;
        let status = if requires_approval && !actor.principal.is_admin {
            "pending"
        } else {
            "draft"
        };
        let article = repo::articles::insert(
            conn,
            NewArticle {
                slug: &input.slug,
                title: &input.title,
                summary: input.summary.as_deref(),
                content_md: &input.content_md,
                locale: &input.locale,
                category_id: input.category_id,
                author_id: actor.user_id,
                allow_comment: input.allow_comment,
                require_comment_approval: &input.require_comment_approval,
                status,
            },
        )
        .await?;

        repo::audit::append(
            conn,
            audit(actor, "article.created", article.id).after(
                serde_json::json!({ "slug": input.slug, "title": input.title, "status": status }),
            ),
        )
        .await?;
        Ok(article)
    }

    /// 修改文章。
    ///
    /// # Errors
    /// 资源不存在、权限不足、slug 冲突、字段校验失败，或内部错误。
    pub async fn update(
        &self,
        actor: &Actor,
        slug: &str,
        input: EditArticleInput,
    ) -> Result<repo::articles::ArticleRow, ArticleError> {
        if let Some(new_slug) = &input.slug
            && new_slug != slug
        {
            validate_slug(new_slug)?;
        }
        let mut tx = self
            .repo
            .pool()
            .begin()
            .await
            .map_err(|e| ArticleError::Internal(e.to_string()))?;

        let Some(article) = repo::articles::lock_by_slug(&mut tx, slug).await? else {
            return Err(ArticleError::NotFound);
        };

        actor.require(Resource::Post, Action::Update, article.author_id)?;

        let title = input.title.as_deref().unwrap_or(&article.title);
        let content_md = input
            .content_md
            .as_deref()
            .or(article.content_md.as_deref())
            .ok_or_else(|| ArticleError::Internal("article body not loaded".into()))?;
        let summary = input
            .summary
            .as_ref()
            .unwrap_or(&article.summary)
            .as_deref();
        let category_id = input.category_id.unwrap_or(article.category_id);
        let approval = input
            .require_comment_approval
            .as_deref()
            .unwrap_or(&article.require_comment_approval);
        validate_title(title)?;
        validate_approval(approval)?;
        validate_content(&mut tx, summary, content_md, category_id).await?;
        let locale = input.locale.as_deref().unwrap_or(&article.locale);
        validate_locale(locale)?;

        let before = serde_json::json!({
            "slug": article.slug,
            "title": article.title,
            "summary": article.summary,
            "status": article.status,
        });

        repo::articles::update_content(
            &mut tx,
            article.id,
            ArticleEdit {
                title,
                summary,
                content_md,
                locale,
                category_id,
                allow_comment: input.allow_comment.unwrap_or(article.allow_comment),
                require_comment_approval: approval,
            },
        )
        .await?;

        let mut new_slug = article.slug.clone();
        if let Some(requested) = &input.slug
            && *requested != article.slug
        {
            // 旧 slug 写入历史，之后访问旧链接可以 301 而不是 404
            repo::articles::change_slug(&mut tx, article.id, &article.slug, requested).await?;
            new_slug = requested.clone();
        }

        repo::audit::append(
            &mut tx,
            audit(actor, "article.updated", article.id).after(serde_json::json!({
                "slug": new_slug,
                "title": title,
                "before": before,
            })),
        )
        .await?;

        tx.commit()
            .await
            .map_err(|e| ArticleError::Internal(e.to_string()))?;

        self.get_visible(Some(actor), &new_slug)
            .await?
            .ok_or(ArticleError::NotFound)
    }

    /// 软删除。
    ///
    /// # Errors
    /// 资源不存在、权限不足，或内部错误。
    pub async fn delete(&self, actor: &Actor, slug: &str) -> Result<(), ArticleError> {
        let Some(article) = repo::articles::find_by_slug(self.repo.pool(), slug).await? else {
            return Err(ArticleError::NotFound);
        };

        actor.require(Resource::Post, Action::Delete, article.author_id)?;

        let mut tx = self
            .repo
            .pool()
            .begin()
            .await
            .map_err(|e| ArticleError::Internal(e.to_string()))?;

        repo::articles::soft_delete(&mut tx, article.id).await?;
        repo::audit::append(
            &mut tx,
            audit(actor, "article.deleted", article.id)
                .after(serde_json::json!({ "slug": article.slug })),
        )
        .await?;
        tx.commit()
            .await
            .map_err(|e| ArticleError::Internal(e.to_string()))?;

        Ok(())
    }
}
