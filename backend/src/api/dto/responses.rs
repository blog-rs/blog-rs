//! Public wire models. The timezone middleware adds the localized RFC 3339
//! fields after a handler returns and before a JSON response leaves the API.
pub(crate) use super::auth::LoginData;
use super::auth::PermissionMatrix;
pub(crate) use crate::api::json::ApiResponse;
use jiff_sqlx::Timestamp;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Serialize, ToSchema)]
pub struct PageMeta {
    #[schema(minimum = 1, maximum = 100)]
    pub page_size: i64,
    /// Opaque cursor, explicitly null on the last page.
    #[schema(required = true)]
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

#[derive(Serialize, ToSchema)]
#[schema(bound = "T: utoipa::ToSchema")]
pub struct Paged<T> {
    pub data: Vec<T>,
    pub meta: PageMeta,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ArticleState {
    Draft,
    Pending,
    Scheduled,
    Published,
    Archived,
}
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CommentApproval {
    Inherit,
    Required,
    NotRequired,
}
#[derive(Serialize, Deserialize, ToSchema)]
pub enum ContentLanguage {
    #[serde(rename = "zh-CN")]
    Chinese,
    #[serde(rename = "en")]
    English,
}
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum PageState {
    Draft,
    Published,
}
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum CommentState {
    Pending,
    Visible,
    Rejected,
}

#[derive(Serialize, ToSchema)]
pub struct CategoryRef {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
}

#[derive(Serialize, ToSchema)]
pub struct AuthorRef {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
}

/// List items contain no Markdown or per-caller edit capability.
#[derive(Serialize, ToSchema)]
pub struct ArticleSummary {
    pub id: Uuid,
    pub slug: String,
    pub title: String,
    #[schema(required = true)]
    pub summary: Option<String>,
    pub reading_minutes: i32,
    pub locale: ContentLanguage,
    pub status: ArticleState,
    #[schema(required = true)]
    pub category: Option<CategoryRef>,
    #[schema(required = true)]
    pub author: Option<AuthorRef>,
    pub view_count: i64,
    pub allow_comment: bool,
    pub require_comment_approval: CommentApproval,
    #[schema(required = true)]
    pub published_at: Option<Timestamp>,
    #[schema(required = true)]
    pub publish_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub published_at_local: Option<String>,
    pub publish_at_local: Option<String>,
    pub created_at_local: Option<String>,
    pub updated_at_local: Option<String>,
    pub timezone: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct ArticleDetail {
    #[serde(flatten)]
    pub article: ArticleSummary,
    pub content_md: String,
    /// Included on GET for the current viewer.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub can_edit: Option<bool>,
}

#[derive(Serialize, ToSchema)]
pub struct ArticleTransition {
    pub status: ArticleState,
    /// Set on a successful scheduling request.
    pub publish_at: Option<Timestamp>,
    pub publish_at_local: Option<String>,
    pub timezone: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct ViewCount {
    pub view_count: i64,
}
#[derive(Serialize, ToSchema)]
pub struct LikeResult {
    pub article_id: Uuid,
    pub liked: bool,
    pub like_count: i64,
}
#[derive(Serialize, ToSchema)]
pub struct BookmarkResult {
    pub article_id: Uuid,
    pub bookmarked: bool,
}
#[derive(Serialize, ToSchema)]
pub struct Deleted {
    pub deleted: bool,
}

#[derive(Serialize, ToSchema)]
pub struct CategoryData {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub description: String,
    #[schema(required = true)]
    pub parent_id: Option<Uuid>,
    pub article_count: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub created_at_local: Option<String>,
    pub updated_at_local: Option<String>,
    pub timezone: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct PageData {
    pub id: Uuid,
    pub slug: String,
    pub title: String,
    pub content_md: String,
    pub status: PageState,
    #[schema(required = true)]
    pub author: Option<AuthorRef>,
    #[schema(required = true)]
    pub published_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub published_at_local: Option<String>,
    pub created_at_local: Option<String>,
    pub updated_at_local: Option<String>,
    pub timezone: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct CommentData {
    pub id: Uuid,
    pub article_id: Uuid,
    #[schema(required = true)]
    pub parent_id: Option<Uuid>,
    pub depth: i16,
    pub content_md: String,
    pub status: CommentState,
    #[schema(required = true)]
    pub author: Option<AuthorRef>,
    pub created_at: Timestamp,
    pub created_at_local: Option<String>,
    pub timezone: Option<String>,
}
#[derive(Serialize, ToSchema)]
pub struct CommentTransition {
    pub id: Uuid,
    pub status: CommentState,
}

#[derive(Serialize, ToSchema)]
pub struct Registered {
    pub user_id: Uuid,
    pub group: String,
    pub email_verification_required: bool,
}
#[derive(Serialize, ToSchema)]
pub struct Sent {
    pub sent: bool,
}
#[derive(Serialize, ToSchema)]
pub struct Verified {
    pub verified: bool,
}
#[derive(Serialize, ToSchema)]
pub struct TotpEnrollment {
    pub secret: String,
    pub otpauth_uri: String,
    pub account: String,
    pub issuer: String,
}
#[derive(Serialize, ToSchema)]
pub struct RecoveryCodes {
    pub enabled: bool,
    pub recovery_codes: Vec<String>,
}
#[derive(Serialize, ToSchema)]
pub struct FactorResult {
    pub enabled: bool,
}
#[derive(Serialize, ToSchema)]
pub struct PasswordChanged {
    pub changed: bool,
}

#[derive(Serialize, ToSchema)]
pub struct BanInfo {
    pub id: Uuid,
    #[schema(required = true)]
    pub reason: Option<String>,
    pub banned_at: Timestamp,
    #[schema(required = true)]
    pub banned_until: Option<Timestamp>,
}

#[derive(Serialize, ToSchema)]
pub struct ManagedUser {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub display_name: String,
    #[schema(required = true)]
    pub avatar_url: Option<String>,
    pub bio: String,
    pub group: String,
    pub is_admin: bool,
    pub status: String,
    #[schema(required = true)]
    pub ban: Option<BanInfo>,
    pub timezone: String,
    /// Null in the list. Present on user details and updates.
    #[schema(required = true)]
    pub permissions: Option<PermissionMatrix>,
    #[schema(required = true)]
    pub email_verified_at: Option<Timestamp>,
    #[schema(required = true)]
    pub last_login_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub email_verified_at_local: Option<String>,
    pub last_login_at_local: Option<String>,
    pub created_at_local: Option<String>,
    pub render_timezone: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct GroupResult {
    pub id: Uuid,
    pub group: String,
}
#[derive(Serialize, ToSchema)]
pub struct AdminResult {
    pub id: Uuid,
    pub is_admin: bool,
}
#[derive(Serialize, ToSchema)]
pub struct PermissionsResult {
    pub id: Uuid,
    pub permissions: PermissionMatrix,
}

#[derive(Serialize, ToSchema)]
pub struct AlertData {
    pub id: i64,
    pub severity: String,
    pub kind: String,
    pub subject: String,
    pub message: String,
    pub details: serde_json::Value,
    pub created_at: Timestamp,
    #[schema(required = true)]
    pub acknowledged_at: Option<Timestamp>,
    #[schema(required = true)]
    pub acknowledged_by: Option<Uuid>,
    pub created_at_local: Option<String>,
    pub acknowledged_at_local: Option<String>,
    pub timezone: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct Acknowledgment {
    pub id: i64,
    pub acknowledged: bool,
}
#[derive(Serialize, ToSchema)]
pub struct AuditRecord {
    pub id: i64,
    #[schema(required = true)]
    pub actor_id: Option<Uuid>,
    pub action: String,
    pub target_type: String,
    #[schema(required = true)]
    pub target_id: Option<String>,
    pub before: serde_json::Value,
    pub after: serde_json::Value,
    #[schema(required = true)]
    pub ip: Option<String>,
    #[schema(required = true)]
    pub request_id: Option<String>,
    pub created_at: Timestamp,
    pub created_at_local: Option<String>,
    pub timezone: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct MediaData {
    pub id: Uuid,
    pub url: String,
    pub mime: String,
    pub size_bytes: i64,
    pub width: i32,
    pub height: i32,
    pub uploaded_by: Uuid,
    pub created_at: Timestamp,
    pub created_at_local: Option<String>,
    pub timezone: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct UploadForm {
    #[schema(value_type=String,format=Binary)]
    pub file: Vec<u8>,
}

#[derive(Serialize, ToSchema)]
#[schema(value_type=String, format=Binary)]
pub struct ImageBytes(pub Vec<u8>);

/// Public settings. Administrator-only keys may also be returned.
#[derive(Serialize, ToSchema)]
pub struct SettingsData {
    #[serde(rename = "site.title")]
    pub title: String,
    #[serde(rename = "site.description")]
    pub description: String,
    #[serde(rename = "site.base_url")]
    pub base_url: String,
    #[serde(rename = "site.default_timezone")]
    pub default_timezone: String,
    #[serde(rename = "content.default_page_size")]
    pub default_page_size: i64,
    #[serde(rename = "content.max_page_size")]
    pub max_page_size: i64,
    #[serde(rename = "content.post_requires_approval")]
    pub post_requires_approval: bool,
    #[serde(rename = "comment.moderation_enabled")]
    pub moderation_enabled: bool,
    #[serde(rename = "registration.enabled")]
    pub registration_enabled: bool,
    #[serde(rename = "registration.default_group")]
    pub default_group: String,
    #[serde(rename = "registration.require_email_verification")]
    pub require_email_verification: bool,
    #[serde(rename = "security.site_url_managed")]
    pub site_url_managed: Option<bool>,
    #[serde(rename = "csp.extra_directives")]
    pub extra_directives: serde_json::Value,
}

#[derive(Serialize, ToSchema)]
pub struct BookmarkIds {
    pub data: Vec<Uuid>,
    pub meta: PageMeta,
}
