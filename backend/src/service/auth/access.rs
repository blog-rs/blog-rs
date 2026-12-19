use uuid::Uuid;

use super::{AuthError, AuthService};
use crate::{perm::Principal, repo};

impl AuthService {
    /// 封禁检查：到期的封禁自动清理并按正常账号放行。
    pub(super) async fn ensure_not_banned(
        &self,
        user: &repo::users::UserRow,
    ) -> Result<(), AuthError> {
        if user.status != "banned" {
            return Ok(());
        }
        if repo::users::clear_expired_ban(self.repo.pool(), user.id).await? {
            return Ok(());
        }
        Err(AuthError::AccountBanned {
            until: user.ban.as_ref().and_then(|ban| ban.banned_until),
            reason: user.ban.as_ref().and_then(|ban| ban.reason.clone()),
        })
    }

    /// 解析用户的最终权限主体。
    ///
    /// # Errors
    /// 数据库错误。
    pub async fn load_principal(
        &self,
        user: &repo::users::UserRow,
    ) -> Result<Principal, AuthError> {
        let Some((_, principal)) =
            repo::users::find_with_permissions(self.repo.pool(), user.id).await?
        else {
            return Err(AuthError::Internal(format!(
                "user disappeared while loading principal: {}",
                user.id
            )));
        };
        Ok(principal)
    }

    /// 校验访问令牌。
    ///
    /// # Errors
    /// 令牌被拒时返回 [`AuthError::InvalidCredentials`]（不细分原因，避免泄露）。
    pub fn verify_access_token(
        &self,
        token: &str,
    ) -> Result<crate::auth::token::AccessClaims, AuthError> {
        self.tokens
            .verify(token)
            .map_err(|_| AuthError::InvalidCredentials)
    }

    /// 按 id 取用户。
    ///
    /// # Errors
    /// 数据库错误。
    pub async fn find_user(&self, id: Uuid) -> Result<Option<repo::users::UserRow>, AuthError> {
        Ok(repo::users::find_by_id(self.repo.pool(), id).await?)
    }
}
