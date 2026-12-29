use uuid::Uuid;

use super::{
    AuthError, AuthService, CHALLENGE_ATTEMPTS, CHALLENGE_TTL, LOGIN_FAILURES_PER_ACCOUNT,
    LOGIN_FAILURES_PER_SOURCE, LOGIN_WINDOW, LoginOutcome, challenge_key,
    registration::validate_username,
};
use crate::{auth::two_factor_required, kv::KvStore, repo};

/// 一个语法合法但永远无法匹配的哈希串。
///
/// 用于「用户不存在」时也走一遍哈希校验，让响应时间与「用户存在但密码错」接近，
/// 避免通过计时侧信道枚举账号。
pub(super) const DUMMY_HASH: &str =
    "$y$jD5.7$LdJMENpBABJJ3hIHjB1Bi.$HboGM6qPrsK.StKYGt6KErmUYtioHreJd98oIugoNB6";

impl AuthService {
    /// 登录。
    ///
    /// # Errors
    /// 用户名或密码错误、账号被禁用，或内部错误。
    pub async fn login(
        &self,
        username: &str,
        password: &str,
        ip: Option<String>,
        request_id: Option<String>,
        two_factor_policy: &str,
    ) -> Result<LoginOutcome, AuthError> {
        if validate_username(username).is_err() {
            return Err(AuthError::InvalidCredentials);
        }
        // 失败计数分两级：账号级（防分布式撞库）与「账号 + 来源 IP」级（防单点爆破）。
        // 只按账号计数的话，任何人知道用户名就能把对方锁 15 分钟；
        // 只按来源计数的话，换 IP 就能继续试。两级同时生效。
        let keys = LoginAttemptKeys::new(username, ip.as_deref());
        self.check_login_limits(&keys).await?;

        let user = repo::users::find_by_username(self.repo.pool(), username).await?;

        // 用户不存在时也要走一次哈希校验，让响应时间与"用户存在但密码错"接近，
        // 避免通过计时侧信道枚举账号。
        let Some(user) = user else {
            self.verify_password(password, DUMMY_HASH).await?;
            keys.record_failure(self.kv.as_ref()).await?;
            return Err(AuthError::InvalidCredentials);
        };

        let verified = self.verify_password(password, &user.password_hash).await?;
        if !verified {
            keys.record_failure(self.kv.as_ref()).await?;
            return Err(AuthError::InvalidCredentials);
        }
        keys.clear(self.kv.as_ref()).await?;

        self.ensure_not_banned(&user).await?;

        // 按前缀分派校验成功后，若算法已过时则顺手升级——这是"不停机换算法"的落点。
        // 当前只有 yescrypt 一种实现，升级动作留到 argon2id 接线后启用。
        if self.hasher.needs_rehash(&user.password_hash) {
            tracing::info!(
                user_id = %user.id,
                "password hash uses an outdated algorithm; it will be upgraded on next password change"
            );
        }

        let principal = self.load_principal(&user).await?;
        let factor = repo::factors::load(self.repo.pool(), user.id).await?;
        let totp_enabled = factor
            .as_ref()
            .and_then(|row| row.totp_confirmed_at)
            .is_some();
        if totp_enabled {
            let (challenge_id, _) = crate::auth::codec::random_token::<16>();
            self.kv
                .set_ex(
                    &challenge_key(&challenge_id),
                    &format!("{}:{CHALLENGE_ATTEMPTS}", user.id),
                    CHALLENGE_TTL,
                )
                .await?;
            let mut methods = vec!["totp".to_owned(), "recovery_code".to_owned()];
            if factor.as_ref().is_some_and(|row| row.email_enabled) {
                methods.insert(1, "email".to_owned());
            }
            return Ok(LoginOutcome::TwoFactor {
                challenge_id,
                methods,
            });
        }
        let success = self
            .finish_login(user, principal, false, ip, request_id)
            .await?;
        let forced = two_factor_required(two_factor_policy, success.user.is_admin);
        if forced {
            Ok(LoginOutcome::Enrollment(success))
        } else {
            Ok(LoginOutcome::Session(success))
        }
    }

    /// 登录前的两级失败计数检查。在查库之前执行，被限流的请求不碰数据库。
    pub(super) async fn check_login_limits(
        &self,
        keys: &LoginAttemptKeys,
    ) -> Result<(), AuthError> {
        self.check_attempt_limit(&keys.account, LOGIN_FAILURES_PER_ACCOUNT)
            .await?;
        if let Some(source) = &keys.source {
            self.check_attempt_limit(source, LOGIN_FAILURES_PER_SOURCE)
                .await?;
        }
        Ok(())
    }

    /// Retrieve the pending challenge for delivery or reserve one verification attempt.
    pub async fn pending_challenge(&self, id: &str, attempt: bool) -> Result<Uuid, AuthError> {
        let key = challenge_key(id);
        loop {
            let value = self
                .kv
                .get(&key)
                .await?
                .ok_or(AuthError::ChallengeExpired)?;
            // Preserve challenges created immediately before a rolling deployment.
            let (user_id, attempts_left) = match value.split_once(':') {
                Some((user, remaining)) => (user, remaining.parse::<u8>().unwrap_or_default()),
                None => (value.as_str(), CHALLENGE_ATTEMPTS),
            };
            if attempts_left == 0 {
                return Err(AuthError::ChallengeExpired);
            }
            let user_id = Uuid::parse_str(user_id).map_err(|_| AuthError::ChallengeExpired)?;
            if !attempt {
                return Ok(user_id);
            }
            let remaining = format!("{user_id}:{}", attempts_left - 1);
            if self.kv.compare_exchange(&key, &value, &remaining).await? {
                return Ok(user_id);
            }
        }
    }

    /// Atomically consume a verified challenge. Only one request may issue a session.
    pub async fn consume_challenge(&self, id: &str) -> Result<(), AuthError> {
        if self.kv.take(&challenge_key(id)).await?.is_none() {
            return Err(AuthError::ChallengeExpired);
        }
        Ok(())
    }
}

/// 一次登录尝试对应的失败计数键。
pub(super) struct LoginAttemptKeys {
    /// 账号级：`auth:fail:{username}`。
    pub(super) account: String,
    /// 来源级：`auth:fail:{username}:src:{ip}`；拿不到来源 IP 时为 `None`。
    pub(super) source: Option<String>,
}

impl LoginAttemptKeys {
    pub(super) fn new(username: &str, ip: Option<&str>) -> Self {
        Self {
            account: format!("auth:fail:{username}"),
            source: ip.map(|ip| format!("auth:fail:{username}:src:{ip}")),
        }
    }

    pub(super) async fn record_failure(&self, kv: &dyn KvStore) -> Result<(), AuthError> {
        kv.incr_by(&self.account, 1, LOGIN_WINDOW).await?;
        if let Some(source) = &self.source {
            kv.incr_by(source, 1, LOGIN_WINDOW).await?;
        }
        Ok(())
    }

    pub(super) async fn clear(&self, kv: &dyn KvStore) -> Result<(), AuthError> {
        kv.del(&self.account).await?;
        if let Some(source) = &self.source {
            kv.del(source).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::auth::password::PasswordHasher;

    #[test]
    fn attempt_keys_separate_account_from_source() {
        let keys = LoginAttemptKeys::new("alice", Some("203.0.113.7"));
        assert_eq!(keys.account, "auth:fail:alice");
        assert_eq!(
            keys.source.as_deref(),
            Some("auth:fail:alice:src:203.0.113.7")
        );
        assert!(LoginAttemptKeys::new("alice", None).source.is_none());
    }

    #[test]
    fn dummy_hash_is_a_parseable_yescrypt_hash() {
        // 它必须是一个语法合法的哈希串，否则"用户不存在也走一次校验"会因为
        // 解析失败而立刻返回，反而让响应时间更短、更容易被用来枚举账号
        assert!(DUMMY_HASH.starts_with("$y$"));
        assert!(
            crate::auth::password::MultiHasher::new(crate::auth::password::Algorithm::Yescrypt)
                .verify("whatever", DUMMY_HASH)
                .is_ok(),
            "占位哈希必须能被正常解析"
        );
    }
}
