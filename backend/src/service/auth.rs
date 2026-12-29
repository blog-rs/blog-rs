//! 认证服务：把仓储、密码哈希、令牌、KV 编排成用例。
//!
//! 事务边界与审计都定在这一层：**业务写入与审计写入必须在同一个事务里**
//! （规格书 §4.4.8：审计写入失败时整个业务事务回滚）。这也是为什么本模块
//! 接收的是 `Repo`（内含连接池）而不是散装依赖。

mod access;
mod csrf;
mod login;
mod refresh;
mod registration;
mod sessions;
mod setup;

#[cfg(test)]
mod tests;

pub(crate) use registration::validate_registration;
pub use registration::{MAX_PASSWORD_BYTES, MIN_PASSWORD_LEN, USERNAME_PATTERN_DESC};

use std::{sync::Arc, time::Duration};

use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::{
    auth::{
        bootstrap::BootstrapTokenStore,
        password::PasswordHasher,
        session::{RefreshRejection, RefreshTokenStore},
        token::TokenIssuer,
    },
    kv::{KvError, KvStore},
    perm::Principal,
    repo::{self, Repo, RepoError},
};

pub(crate) struct SetupInput<'a> {
    pub(crate) token: &'a str,
    pub(crate) username: &'a str,
    pub(crate) email: &'a str,
    pub(crate) password: &'a str,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct SetupOutcome {
    pub(crate) user_id: Uuid,
    pub(crate) username: String,
    pub(crate) group: String,
}

const PASSWORD_WORKERS: usize = 2;
const LOGIN_WINDOW: Duration = Duration::from_secs(900);
/// 同一账号在**同一来源 IP** 上允许的连续失败次数。
const LOGIN_FAILURES_PER_SOURCE: i64 = 10;
/// 同一账号在窗口内的总失败上限（挡住换 IP 的分布式撞库）。
///
/// 账号级上限刻意比来源级宽松：否则任何人只要知道用户名，
/// 发 10 个错误密码就能把对方锁 15 分钟（定向拒绝服务）。
const LOGIN_FAILURES_PER_ACCOUNT: i64 = 50;
const CHALLENGE_TTL: Duration = Duration::from_secs(300);
const CHALLENGE_ATTEMPTS: u8 = 5;

/// 服务层错误。
#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    /// 站点已经初始化过了（`/setup` 永久 410）。
    #[error("site is already initialised")]
    AlreadyInitialised,
    /// A concurrent bootstrap completed after this request was authenticated.
    #[error("another request completed setup first")]
    SetupRace,
    /// bootstrap token 无效。
    #[error("invalid bootstrap token")]
    InvalidBootstrapToken,
    /// 用户名或邮箱已被占用。
    #[error("username or email already taken")]
    Conflict,
    /// 字段校验失败。`field` 是出错的字段名，`message` 是英文提示。
    #[error("validation failed on {field}: {message}")]
    Validation {
        /// 字段名。
        field: &'static str,
        /// 英文提示。
        message: String,
    },
    /// 用户名或密码错误。**刻意不区分**两者，避免泄露账号是否存在。
    #[error("invalid username or password")]
    InvalidCredentials,
    /// 账号被封禁（未到期或永久）。
    #[error("account is banned")]
    AccountBanned {
        /// 解封时间；`None` 表示永久封禁。
        until: Option<jiff_sqlx::Timestamp>,
        /// 封禁原因。
        reason: Option<String>,
    },
    /// 刷新令牌被拒。
    #[error("refresh token rejected: {0}")]
    RefreshRejected(RefreshRejection),
    /// 内部错误。真实原因只进日志。
    #[error("internal error: {0}")]
    Internal(String),
    /// 登录失败次数过多。
    #[error("too many login attempts")]
    RateLimited,
    /// All password workers are busy.
    #[error("password workers are busy")]
    PasswordBusy,
    /// The second-factor challenge is expired, exhausted, or already consumed.
    #[error("two-factor challenge expired")]
    ChallengeExpired,
    /// 注册关闭。
    #[error("registration is closed")]
    RegistrationClosed,
    /// 邮件通道没配。
    #[error("email delivery is not configured")]
    EmailNotConfigured,
}

impl From<RepoError> for AuthError {
    fn from(error: RepoError) -> Self {
        if error.is_conflict() {
            Self::Conflict
        } else {
            Self::Internal(error.to_string())
        }
    }
}

impl From<KvError> for AuthError {
    fn from(error: KvError) -> Self {
        Self::Internal(error.to_string())
    }
}

/// 登录成功后返回给调用方的全部凭据。
#[derive(Debug)]
pub struct LoginSuccess {
    /// 用户。
    pub user: repo::users::UserRow,
    /// 已解析的权限主体（handler 用来生成 `permissions` 列表）。
    pub principal: Principal,
    /// access token（JWT）。
    pub access_token: String,
    /// refresh token（明文只在这里出现一次，服务端只存哈希）。
    pub refresh_token: String,
    /// CSRF token（要下发给前端，供后续写操作回填）。
    pub csrf_token: String,
    /// access token 有效期（秒）。
    pub expires_in: u64,
    /// 是否已经启用 TOTP。
    pub totp_enabled: bool,
}

/// 登录的三种结果。
pub enum LoginOutcome {
    /// 直接建立会话。
    Session(LoginSuccess),
    /// 已登记两步验证，只发挑战 Cookie。
    TwoFactor {
        /// 挑战 id。
        challenge_id: String,
        /// 可用方式。
        methods: Vec<String>,
    },
    /// 策略要求两步验证但还没登记。会话已发，但只能访问绑定接口。
    Enrollment(LoginSuccess),
}

/// 认证服务。
pub struct AuthService {
    repo: Repo,
    kv: Arc<dyn KvStore>,
    hasher: Arc<dyn PasswordHasher>,
    password_workers: Arc<Semaphore>,
    tokens: TokenIssuer,
    refresh: RefreshTokenStore,
    bootstrap: Arc<BootstrapTokenStore>,
}

impl std::fmt::Debug for AuthService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthService").finish_non_exhaustive()
    }
}

impl AuthService {
    /// 组装服务。
    #[must_use]
    pub fn new(
        repo: Repo,
        kv: Arc<dyn KvStore>,
        hasher: Arc<dyn PasswordHasher>,
        tokens: TokenIssuer,
        refresh: RefreshTokenStore,
        bootstrap: Arc<BootstrapTokenStore>,
    ) -> Self {
        Self {
            repo,
            kv,
            hasher,
            password_workers: Arc::new(Semaphore::new(PASSWORD_WORKERS)),
            tokens,
            refresh,
            bootstrap,
        }
    }

    /// 校验密码。供改密使用，不写审计。
    ///
    /// # Errors
    /// 哈希串损坏时返回错误。
    pub async fn verify_password(&self, password: &str, hash: &str) -> Result<bool, AuthError> {
        // 注册时密码最长 [`MAX_PASSWORD_BYTES`]，所以更长的输入不可能匹配任何已存哈希：
        // 直接判否，不把任意长度的字节交给哈希算法。哈希是 CPU 密集的，
        // 不设上限的话一个 3 MiB 的请求体就能占住一个密码工作线程。
        if password.len() > MAX_PASSWORD_BYTES {
            return Ok(false);
        }
        let password = password.to_owned();
        let hash = hash.to_owned();
        self.password_work(move |hasher| hasher.verify(&password, &hash))
            .await
    }

    /// 生成新的密码哈希。
    ///
    /// # Errors
    /// 哈希算法失败时返回错误。
    pub async fn hash_password(&self, password: &str) -> Result<String, AuthError> {
        registration::validate_password(password)?;
        let password = password.to_owned();
        self.password_work(move |hasher| hasher.hash(&password))
            .await
    }

    async fn password_work<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&dyn PasswordHasher) -> Result<T, crate::auth::password::PasswordError>
        + Send
        + 'static,
    ) -> Result<T, AuthError> {
        let permit = Arc::clone(&self.password_workers)
            .try_acquire_owned()
            .map_err(|_| AuthError::PasswordBusy)?;
        let hasher = Arc::clone(&self.hasher);
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            operation(hasher.as_ref())
        })
        .await
        .map_err(|error| AuthError::Internal(error.to_string()))?
        .map_err(|error| AuthError::Internal(error.to_string()))
    }

    /// 读取失败计数，达到 `limit` 时拒绝。
    async fn check_attempt_limit(&self, fail_key: &str, limit: i64) -> Result<(), AuthError> {
        if self
            .kv
            .get(fail_key)
            .await?
            .and_then(|count| count.parse::<i64>().ok())
            .is_some_and(|count| count >= limit)
        {
            return Err(AuthError::RateLimited);
        }
        Ok(())
    }
}

fn challenge_key(challenge_id: &str) -> String {
    format!("auth:2fa:{challenge_id}")
}
