//! 认证提取器：把请求里的会话解析成 [`CurrentUser`]。
//!
//! 只接受 **Cookie**，不支持 `Authorization: Bearer`。这是刻意的：
//! 本项目的前端与 API 同源（pingap 同时托管静态资源与 `/api`），Cookie 方案能让
//! 令牌同时具备 `HttpOnly`（JS 读不到）与 `SameSite=Strict`（跨站请求不带）两个属性，
//! 而 Bearer 头必须由 JS 持有，等于把令牌暴露给任何一段被注入的脚本。
//!
//! 不支持 Bearer 的副作用是：用 curl/Postman 调试必须显式带 Cookie。
//! 这在 DESIGN §10.10.2 里已被列为**有意的**取舍。

use axum::{
    extract::FromRequestParts,
    http::{HeaderMap, header, request::Parts},
};

use crate::{
    api::{cookies, state::AppState},
    error::AppError,
    perm::{Action, Decision, DenyReason, Principal, Resource},
    repo::users::UserRow,
};

/// 已认证的当前用户。
#[derive(Debug, Clone)]
pub struct CurrentUser {
    /// 用户记录。
    pub user: UserRow,
    /// 已解析的权限主体。
    pub principal: Principal,
    /// 当前会话对应的令牌 id（登出/CSRF 校验需要）。
    pub token_id: String,
    ip: Option<String>,
    request_id: Option<String>,
}

impl CurrentUser {
    /// Attach the authenticated actor and request metadata to an audit event.
    pub fn audit<'a>(
        &self,
        action: &'a str,
        target: &'a str,
    ) -> crate::repo::audit::AuditEntry<'a> {
        let mut entry = crate::repo::audit::AuditEntry::new(action, target).actor(self.user.id);
        entry.ip.clone_from(&self.ip);
        entry.request_id.clone_from(&self.request_id);
        entry
    }

    fn deny(&self, reason: DenyReason, label: &str) -> AppError {
        metrics::counter!(
            "blog_permission_denials_total",
            "permission" => label.to_owned()
        )
        .increment(1);
        tracing::warn!(
            user_id = %self.user.id,
            permission = %label,
            reason = %reason,
            "permission denied"
        );
        // 无权限一律 404：不向调用方泄露资源是否存在，缩小未来漏洞的利用面。
        AppError::NotFound
    }

    fn check(&self, decision: Decision, label: &str) -> Result<(), AppError> {
        match decision {
            Decision::Allow => Ok(()),
            Decision::Deny(reason) => Err(self.deny(reason, label)),
        }
    }

    /// 要求内置管理员。后台能力（用户、设置、审计、媒体、页面、分类、审批）都用它。
    ///
    /// # Errors
    /// 非管理员返回 404（不泄露该功能是否存在）。
    pub fn require_admin(&self) -> Result<(), AppError> {
        if self.principal.is_admin {
            Ok(())
        } else {
            Err(self.deny(DenyReason::AdminRequired, "admin"))
        }
    }

    /// 按资源归属判定某个动作（`own` 或 `other`）。
    ///
    /// # Errors
    /// 无权限时返回 404。
    pub fn require(
        &self,
        resource: Resource,
        action: Action,
        owner_id: uuid::Uuid,
    ) -> Result<(), AppError> {
        let label = format!("{resource}:{action}");
        let decision = self.principal.can(resource, action, owner_id);
        self.check(decision, &label)
    }

    /// 新增资源（文章或评论）。评论还需走 [`Self::require_create_comment`]。
    ///
    /// # Errors
    /// 无权限时返回 404。
    pub fn require_create(&self, resource: Resource) -> Result<(), AppError> {
        let label = format!("{resource}:create");
        let decision = self.principal.can_create(resource);
        self.check(decision, &label)
    }

    /// 创建评论：需要 `comment.own.create`；评论他人文章或回复他人评论时，
    /// 还分别需要 `post.other.read` / `comment.other.read`。
    ///
    /// # Errors
    /// 无权限时返回 404。
    pub fn require_create_comment(
        &self,
        article_owner: uuid::Uuid,
        parent_comment_owner: Option<uuid::Uuid>,
    ) -> Result<(), AppError> {
        let decision = self
            .principal
            .can_create_comment(article_owner, parent_comment_owner);
        self.check(decision, "comment:create")
    }

    /// 校验 CSRF 双提交。
    ///
    /// 规则（DESIGN §10.10.1）：请求头 `X-CSRF-Token` 必须等于 `csrf_token` Cookie
    /// 的值，且该值要在服务端与会话绑定地存在（Valkey 里存的是它的哈希）。
    ///
    /// **必须挂在所有非幂等请求上**——只做「Cookie 与请求头相等」的裸双提交是不够的，
    /// 因为子域可以给父域写 Cookie；这里的服务端校验才能挡住那种攻击。
    ///
    /// # Errors
    /// 缺失或不匹配返回 401；KV 故障返回 500。
    pub async fn require_csrf(
        &self,
        state: &AppState,
        headers: &HeaderMap,
    ) -> Result<(), AppError> {
        let cookie_token = headers
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .and_then(|raw| {
                cookies::get_cookie(
                    raw,
                    cookies::CookieKind::CsrfToken.name(state.config().auth.cookie_secure),
                )
            })
            .ok_or_else(|| AppError::Unauthorized("Missing CSRF cookie".to_owned()))?;

        let header_token = headers
            .get("x-csrf-token")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| AppError::Unauthorized("Missing X-CSRF-Token header".to_owned()))?;

        // 先做一次裸比对，避免为明显不匹配的请求打 KV
        if !crate::auth::codec::constant_time_eq(cookie_token.as_bytes(), header_token.as_bytes()) {
            return Err(AppError::Unauthorized("CSRF token mismatch".to_owned()));
        }

        match state
            .auth()
            .verify_csrf(&self.user.id.to_string(), &self.token_id, header_token)
            .await
        {
            Ok(true) => Ok(()),
            Ok(false) => Err(AppError::Unauthorized(
                "CSRF token is not valid for this session".to_owned(),
            )),
            Err(error) => Err(AppError::Internal(anyhow::anyhow!(
                "csrf verification failed: {error}"
            ))),
        }
    }
}

/// 匿名请求也能进来的提取器。没有 Cookie 时是 `None`，令牌无效同样视为匿名，
/// 这样公开的 GET 不会因为过期 Cookie 变成 401。账号被禁用仍然是 403。
pub struct MaybeUser(pub Option<CurrentUser>);

impl FromRequestParts<AppState> for MaybeUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        match CurrentUser::from_request_parts(parts, state).await {
            Ok(user) => Ok(Self(Some(user))),
            Err(AppError::Unauthorized(_)) => Ok(Self(None)),
            Err(other) => Err(other),
        }
    }
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let raw_cookie = parts
            .headers
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();

        let access_token = cookies::get_cookie(
            raw_cookie,
            cookies::CookieKind::AccessToken.name(state.config().auth.cookie_secure),
        )
        .ok_or_else(|| AppError::Unauthorized("Not authenticated".to_owned()))?;

        // 令牌无效/过期一律 401，具体原因只进日志（不告诉客户端"是过期还是签名错"）
        let claims = state
            .auth()
            .verify_access_token(&access_token)
            .map_err(|error| {
                tracing::debug!(error = %error, "access token rejected");
                AppError::Unauthorized("Not authenticated".to_owned())
            })?;

        let user_id = uuid::Uuid::parse_str(&claims.sub)
            .map_err(|_| AppError::Unauthorized("Not authenticated".to_owned()))?;

        let Some((user, principal)) =
            crate::repo::users::find_with_permissions(state.db(), user_id)
                .await
                .map_err(|e| AppError::Internal(anyhow::anyhow!("principal lookup failed: {e}")))?
        else {
            // 令牌有效但用户已被删除/软删除
            return Err(AppError::Unauthorized("Not authenticated".to_owned()));
        };

        if user.status == "banned" {
            // 到期封禁惰性清理后按正常账号放行；否则直接返回封禁信息。
            let cleared = crate::repo::users::clear_expired_ban(state.db(), user.id)
                .await
                .map_err(|error| AppError::Internal(anyhow::anyhow!(error)))?;
            if !cleared {
                return Err(AppError::AccountBanned {
                    until: user.ban.as_ref().and_then(|ban| ban.banned_until),
                    reason: user.ban.as_ref().and_then(|ban| ban.reason.clone()),
                });
            }
        }

        // The user's session version is compared with the JWT claim after every
        // database lookup. A password change, logout-all or ban bumps the column
        // and immediately invalidates every previously issued access token. It is
        // checked after the ban branch so a banned user still sees the ban reason.
        if claims.sv != user.session_version {
            tracing::debug!(user_id = %user.id, "access token predates a session revocation");
            return Err(AppError::Unauthorized("Not authenticated".to_owned()));
        }

        crate::api::timezone::record_user_zone(&user.timezone);

        // token_id 从 Cookie 里的 refresh 令牌拿不到（它只发往 /auth 路径），
        // 因此这里用 access token 的 jti 作为会话标识参与 CSRF 绑定。
        // CSRF 的签发也改用 jti 对应（见 AuthService::issue_csrf 的调用点）。
        let peer = parts
            .extensions
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .map(|p| p.0);
        Ok(Self {
            ip: crate::api::handlers::setup::client_ip(&parts.headers, state, peer),
            request_id: crate::api::handlers::setup::request_id(&parts.headers),
            user,
            principal,
            token_id: claims.jti,
        })
    }
}
