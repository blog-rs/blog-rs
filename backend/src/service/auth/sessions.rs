use uuid::Uuid;

use super::{AuthError, AuthService, LoginSuccess, csrf::csrf_key};
use crate::{
    perm::Principal,
    repo::{self, audit::AuditEntry, users::UserRow},
};

impl AuthService {
    /// 给已经通过第二因素的用户签发一套会话。
    ///
    /// # Errors
    /// 用户不存在或内部错误。
    pub async fn issue_session(
        &self,
        user_id: Uuid,
        ip: Option<String>,
        request_id: Option<String>,
    ) -> Result<LoginSuccess, AuthError> {
        let user = repo::users::find_by_id(self.repo.pool(), user_id)
            .await?
            .ok_or(AuthError::InvalidCredentials)?;
        self.ensure_not_banned(&user).await?;
        let principal = self.load_principal(&user).await?;
        let totp_enabled = repo::factors::load(self.repo.pool(), user.id)
            .await?
            .and_then(|row| row.totp_confirmed_at)
            .is_some();
        self.finish_login(user, principal, totp_enabled, ip, request_id)
            .await
    }

    pub(super) async fn finish_login(
        &self,
        user: UserRow,
        principal: Principal,
        totp_enabled: bool,
        ip: Option<String>,
        request_id: Option<String>,
    ) -> Result<LoginSuccess, AuthError> {
        // 登录成功写审计。登录失败**不写库**：那会给攻击者一个
        // 「无限往审计表里灌数据」的放大通道；失败只进日志流。
        self.audit_login(user.id, ip, request_id).await?;
        let success = self.issue_tokens(user, principal, totp_enabled).await?;
        repo::users::touch_last_login(self.repo.pool(), success.user.id).await?;
        Ok(success)
    }

    async fn issue_tokens(
        &self,
        user: UserRow,
        principal: Principal,
        totp_enabled: bool,
    ) -> Result<LoginSuccess, AuthError> {
        let (access_token, claims) = self
            .tokens
            .issue(&user.id.to_string(), &user.group_key, user.session_version)
            .map_err(|e| AuthError::Internal(e.to_string()))?;
        let issued = self
            .refresh
            .issue(&user.id.to_string(), user.session_version)
            .await?;
        // CSRF 绑定到 **access token 的 jti**，而不是 refresh 的 token_id。
        // 原因：refresh Cookie 的 Path 被限定在 /api/v1/auth，其它路径的请求里
        // 根本读不到它，提取器也就无法用它做绑定校验。
        let csrf_token = self.issue_csrf(&user.id.to_string(), &claims.jti).await?;
        Ok(LoginSuccess {
            user,
            principal,
            access_token,
            refresh_token: issued.token,
            csrf_token,
            expires_in: self.tokens.ttl_secs(),
            totp_enabled,
        })
    }

    async fn audit_login(
        &self,
        user_id: Uuid,
        ip: Option<String>,
        request_id: Option<String>,
    ) -> Result<(), AuthError> {
        let mut tx = self
            .repo
            .pool()
            .begin()
            .await
            .map_err(|error| AuthError::Internal(error.to_string()))?;
        repo::audit::append(
            &mut tx,
            AuditEntry {
                actor_id: Some(user_id),
                action: "auth.login",
                target_type: "user",
                target_id: Some(user_id.to_string()),
                before: None,
                after: None,
                ip,
                request_id,
            },
        )
        .await?;
        tx.commit()
            .await
            .map_err(|error| AuthError::Internal(error.to_string()))
    }

    /// Issue a fresh session for the caller after all old sessions were revoked.
    ///
    /// Unlike [`Self::issue_session`] this does not record another login or touch
    /// `last_login_at`; it is used after a password change so the current browser
    /// receives a new cookie set while every other session is invalidated.
    ///
    /// # Errors
    /// Missing/banned user or internal errors.
    pub async fn renew_session(&self, user_id: Uuid) -> Result<LoginSuccess, AuthError> {
        let user = repo::users::find_by_id(self.repo.pool(), user_id)
            .await?
            .ok_or(AuthError::InvalidCredentials)?;
        self.ensure_not_banned(&user).await?;
        let principal = self.load_principal(&user).await?;
        let totp_enabled = repo::factors::load(self.repo.pool(), user.id)
            .await?
            .and_then(|row| row.totp_confirmed_at)
            .is_some();
        self.issue_tokens(user, principal, totp_enabled).await
    }

    /// 登出当前会话。
    ///
    /// # Errors
    /// 内部错误。
    pub async fn logout(
        &self,
        user_id: &str,
        access_id: &str,
        refresh_id: Option<&str>,
    ) -> Result<(), AuthError> {
        if let Some(refresh_id) = refresh_id {
            self.refresh.revoke(user_id, refresh_id).await?;
        }
        self.kv
            .del(&csrf_key(user_id, access_id))
            .await
            .map_err(From::from)
    }

    /// 登出全部设备。递增会话版本并撤销全部 refresh token。
    ///
    /// # Errors
    /// 内部错误。
    pub async fn logout_all(&self, user_id: &str) -> Result<usize, AuthError> {
        let uuid = Uuid::parse_str(user_id)
            .map_err(|_| AuthError::Internal("malformed user id in session".to_owned()))?;
        // Bump first: it immediately invalidates access tokens and makes every
        // old refresh token fail the version check, even if the KV cleanup below
        // races with a refresh request.
        repo::users::bump_session_version(self.repo.pool(), uuid).await?;
        self.revoke_all_refresh(user_id).await
    }

    /// Revoke every refresh token for a user without touching the session version.
    ///
    /// Used after the version was already bumped inside a business transaction.
    ///
    /// # Errors
    /// Internal errors.
    pub async fn revoke_all_refresh(&self, user_id: &str) -> Result<usize, AuthError> {
        Ok(self.refresh.revoke_all(user_id).await?)
    }

    /// 由刷新令牌的 token_id 反查 user_id（刷新流程需要）。
    ///
    /// # Errors
    /// KV 读取失败时返回内部错误。
    pub async fn lookup_session_user(&self, token_id: &str) -> Result<Option<String>, AuthError> {
        Ok(self.refresh.lookup_user(token_id).await?)
    }

    /// 该用户当前活跃会话数。
    ///
    /// # Errors
    /// 内部错误。
    pub async fn active_sessions(&self, user_id: &str) -> Result<usize, AuthError> {
        Ok(self.refresh.active_sessions(user_id).await?)
    }
}
