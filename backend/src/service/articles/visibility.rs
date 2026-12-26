use jiff::Timestamp;

use super::{Actor, ArticleError, ArticleService};
use crate::{
    perm::{Resource, Scope},
    repo::{
        self,
        articles::{ArticlePage, ArticleSort, Cursor, ListFilter},
    },
};

impl ArticleService {
    /// 按 slug 取文章，并应用可见性规则。
    ///
    /// 不可见时返回 `Ok(None)`，由 handler 转成 404 —— **不是 403**。
    ///
    /// # Errors
    /// 内部错误。
    pub async fn get_visible(
        &self,
        actor: Option<&Actor>,
        slug: &str,
    ) -> Result<Option<repo::articles::ArticleRow>, ArticleError> {
        let Some(article) = repo::articles::find_by_slug(self.repo.pool(), slug).await? else {
            return Ok(None);
        };

        let now = Timestamp::now();
        if article.is_publicly_visible(now) {
            return Ok(Some(article));
        }

        // 未发布：自己的看 own.read，他人的看 other.update，管理员直接可见
        let visible = actor.is_some_and(|actor| {
            actor
                .principal
                .can_view_non_public(Resource::Post, article.author_id)
        });

        Ok(visible.then_some(article))
    }

    /// 列表查询。
    ///
    /// 未发布内容的可见性由服务层决定，**客户端无法通过参数绕过**。
    ///
    /// # Errors
    /// 内部错误。
    pub async fn list(
        &self,
        actor: Option<&Actor>,
        mut filter: ListFilter,
        sort: ArticleSort,
        cursor: Option<Cursor>,
        page_size: i64,
    ) -> Result<ArticlePage, ArticleError> {
        let visible_scope = |scope| {
            actor
                .filter(|a| a.principal.can_view_non_public_scope(Resource::Post, scope))
                .map(|a| a.user_id)
        };
        filter.unpublished_other_than = visible_scope(Scope::Other);
        filter.unpublished_author = visible_scope(Scope::Own);

        Ok(repo::articles::list(self.repo.pool(), &filter, sort, cursor, page_size).await?)
    }

    /// 按 slug 历史查找当前 slug（供 301 使用）。
    ///
    /// # Errors
    /// 内部错误。
    pub async fn resolve_old_slug(
        &self,
        actor: Option<&Actor>,
        old_slug: &str,
    ) -> Result<Option<String>, ArticleError> {
        let Some(slug) = repo::articles::lookup_slug_history(self.repo.pool(), old_slug).await?
        else {
            return Ok(None);
        };
        Ok(self.get_visible(actor, &slug).await?.map(|row| row.slug))
    }
}
