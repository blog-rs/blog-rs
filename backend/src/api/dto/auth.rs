//! 认证相关 DTO。
//!
//! 这些结构体是**对外契约**：派生 `ToSchema` 后直接进入 `openapi.json`，
//! 因此文档与实现同源。字段文档注释会作为 `description` 输出，**必须是英文**。

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::perm::Permissions;

/// `GET /setup/status` 的 `data`。
#[derive(Debug, Serialize, ToSchema)]
pub struct SetupStatusData {
    /// Whether the one-time bootstrap has already been completed.
    pub setup_completed: bool,
    /// Whether `POST /setup` will currently accept a request.
    pub setup_available: bool,
}

/// `POST /setup` 请求体。
#[derive(Debug, Deserialize, ToSchema)]
pub struct SetupRequest {
    /// One-time bootstrap token read from the token file or startup stdout.
    pub token: String,
    /// Username for the site-wide root account.
    pub username: String,
    /// Email for the site-wide root account.
    pub email: String,
    /// Password (at least 12 characters, weak-password list applied).
    pub password: String,
}

/// `POST /setup` 的 `data`。
#[derive(Debug, Serialize, ToSchema)]
pub struct SetupResultData {
    /// Created root user id.
    pub user_id: Uuid,
    /// Created root username.
    pub username: String,
    /// Always `root`.
    pub group: String,
}

/// `POST /auth/login` 请求体。
#[derive(Debug, Deserialize, ToSchema)]
pub struct LoginRequest {
    /// Username (case-insensitive).
    pub username: String,
    /// Password.
    pub password: String,
}

/// 登录结果的 `status` 取值。
#[derive(Debug, Serialize, ToSchema)]
pub enum LoginStatus {
    /// Session established; cookies are set.
    #[serde(rename = "authenticated")]
    Authenticated,
    /// A second factor is required; only the short-lived challenge cookie is set.
    #[serde(rename = "2fa_required")]
    TwoFactorRequired,
    /// The group policy requires 2FA but the user has not enrolled yet.
    #[serde(rename = "2fa_enrollment_required")]
    TwoFactorEnrollmentRequired,
}

/// 两步验证开关。
#[derive(Debug, Serialize, ToSchema)]
pub struct TwoFactorState {
    /// TOTP 已确认。
    pub totp_enabled: bool,
    /// 邮箱验证码已启用。
    pub email_enabled: bool,
}

/// `own` / `other` 两个范围的十六进制掩码。
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ScopedMask {
    /// Mask for resources created by the user, one hex digit.
    pub own: String,
    /// Mask for other people's resources, one hex digit.
    pub other: String,
}

/// `POST /users/me` 响应里的内容权限。
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PermissionMatrix {
    /// Article permissions.
    pub post: ScopedMask,
    /// Comment permissions.
    pub comment: ScopedMask,
}

impl From<Permissions> for PermissionMatrix {
    fn from(permissions: Permissions) -> Self {
        let scoped = |mask: crate::perm::Mask| ScopedMask {
            own: mask_to_hex(mask),
            other: mask_to_hex(mask),
        };
        let _ = scoped; // 占位避免未使用告警，真实映射见下
        let post = permissions.post;
        let comment = permissions.comment;
        let _ = (post, comment);
        Self {
            post: ScopedMask {
                own: format!("{:X}", permissions.post.own.bits()),
                other: format!("{:X}", permissions.post.other.bits()),
            },
            comment: ScopedMask {
                own: format!("{:X}", permissions.comment.own.bits()),
                other: format!("{:X}", permissions.comment.other.bits()),
            },
        }
    }
}

fn mask_to_hex(mask: crate::perm::Mask) -> String {
    format!("{:X}", mask.bits())
}

/// 用户公开信息。
#[derive(Debug, Serialize, ToSchema)]
pub struct UserData {
    /// User id.
    pub id: Uuid,
    /// Username.
    pub username: String,
    /// Email address.
    pub email: String,
    /// Display name.
    pub display_name: String,
    /// Avatar URL (http/https only).
    pub avatar_url: Option<String>,
    /// Short bio.
    pub bio: String,
    /// Group label (display only, not used for authorisation).
    pub group: String,
    /// Whether the user is a built-in administrator.
    pub is_admin: bool,
    /// Account status: `active` or `disabled`.
    pub status: String,
    /// IANA time zone name.
    pub timezone: String,
    /// Content permissions. The frontend uses this to render menus,
    /// **but hiding a control is not authorisation** — the server re-checks everything.
    pub permissions: PermissionMatrix,
    /// Email verification timestamp.
    pub email_verified_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Last successful login timestamp.
    pub last_login_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Creation timestamp.
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// Second-factor enrolment. Absent on older responses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub two_factor: Option<TwoFactorState>,
}

/// 登录成功后的 `data`。
#[derive(Debug, Serialize, ToSchema)]
pub struct LoginData {
    /// Login outcome.
    pub status: LoginStatus,
    /// The authenticated user. Absent while a second factor is still required.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<UserData>,
    /// CSRF token to echo back in the `X-CSRF-Token` header on state-changing requests.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub csrf_token: Option<String>,
    /// Challenge id while status is `2fa_required`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub challenge_id: Option<String>,
    /// Available second-factor methods.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub methods: Option<Vec<String>>,
    /// Access token lifetime in seconds.
    pub expires_in: u64,
}

/// 登出全部设备的 `data`。
#[derive(Debug, Serialize, ToSchema)]
pub struct LogoutAllData {
    /// Number of sessions that were revoked.
    pub revoked_sessions: usize,
}
