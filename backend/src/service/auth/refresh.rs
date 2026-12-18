use uuid::Uuid;

use super::{AuthError, AuthService, LoginSuccess};
use crate::{
    auth::session::RefreshRejection,
    repo::{self, audit::AuditEntry},
};

impl AuthService {
    /// 刷新会话（一次性轮换）。
    ///
    /// 返回新的 access/refresh/csrf 三件套。
    ///
    /// # Errors
    /// 刷新令牌被拒（含复用检测），或内部错误。
    pub async fn refresh(&self, user_id: &str, presented: &str) -> Result<LoginSuccess, AuthError> {
        let uuid = Uuid::parse_str(user_id)
            .map_err(|_| AuthError::Internal("malformed user id in session".to_owned()))?;
        let rotated = match self.refresh.rotate(user_id, presented).await? {
            Ok(rotated) => rotated,
            Err(rejection) => {
                if let RefreshRejection::ReuseDetected {
                    ref token_id,
                    session_version,
                } = rejection
                {
                    tracing::warn!(%user_id, %token_id, "refresh token reuse detected");
                    let mut tx = self
                        .repo
                        .pool()
                        .begin()
                        .await
                        .map_err(|e| AuthError::Internal(e.to_string()))?;
                    if repo::users::revoke_session_version(&mut tx, uuid, session_version).await? {
                        repo::audit::append(
                            &mut tx,
                            AuditEntry::new("auth.refresh_reuse", "session")
                                .actor(uuid)
                                .target(token_id),
                        )
                        .await?;
                    }
                    tx.commit()
                        .await
                        .map_err(|e| AuthError::Internal(e.to_string()))?;
                }
                return Err(AuthError::RefreshRejected(rejection));
            }
        };
        let Some(user) = repo::users::find_by_id(self.repo.pool(), uuid).await? else {
            self.discard_rotated_refresh(user_id, &rotated.issued.token_id)
                .await;
            return Err(AuthError::InvalidCredentials);
        };

        if user.status == "banned" {
            // 封禁未到期：连新令牌都不该发
            if let Err(error) = self.ensure_not_banned(&user).await {
                self.discard_rotated_refresh(user_id, &rotated.issued.token_id)
                    .await;
                return Err(error);
            }
        }
        if rotated.session_version != user.session_version {
            // The refresh token predates a password change, ban, or logout-all.
            // Remove the token that rotate() just stored and reject; other stale
            // tokens will be rejected by the same comparison.
            self.discard_rotated_refresh(user_id, &rotated.issued.token_id)
                .await;
            return Err(AuthError::RefreshRejected(RefreshRejection::SessionRevoked));
        }

        let principal = self.load_principal(&user).await?;
        let (access_token, claims) = self
            .tokens
            .issue(&user.id.to_string(), &user.group_key, user.session_version)
            .map_err(|e| AuthError::Internal(e.to_string()))?;
        let csrf_token = self.issue_csrf(&user.id.to_string(), &claims.jti).await?;
        let totp_enabled = repo::factors::load(self.repo.pool(), user.id)
            .await?
            .and_then(|row| row.totp_confirmed_at)
            .is_some();

        Ok(LoginSuccess {
            user,
            principal,
            access_token,
            refresh_token: rotated.issued.token,
            csrf_token,
            expires_in: self.tokens.ttl_secs(),
            totp_enabled,
        })
    }

    async fn discard_rotated_refresh(&self, user_id: &str, token_id: &str) {
        if let Err(error) = self.refresh.revoke(user_id, token_id).await {
            tracing::error!(%error, user_id, "could not revoke an unusable rotated refresh token");
        }
    }
}
