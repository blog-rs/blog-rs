use uuid::Uuid;

use super::{
    AuthError, AuthService, CHALLENGE_ATTEMPTS, CHALLENGE_TTL, LOGIN_WINDOW, LoginOutcome,
    challenge_key, registration::validate_username,
};
use crate::{auth::two_factor_required, repo};

/// 一个语法合法但永远无法匹配的哈希串。
///
/// 用于「用户不存在」时也走一遍哈希校验，让响应时间与「用户存在但密码错」接近，
/// 避免通过计时侧信道枚举账号。
const DUMMY_HASH: &str =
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
        let fail_key = format!("auth:fail:{username}");
        self.check_attempt_limit(&fail_key).await?;

        let user = repo::users::find_by_username(self.repo.pool(), username).await?;

        // 用户不存在时也要走一次哈希校验，让响应时间与"用户存在但密码错"接近，
        // 避免通过计时侧信道枚举账号。
        let Some(user) = user else {
            self.verify_password(password, DUMMY_HASH).await?;
            self.kv.incr_by(&fail_key, 1, LOGIN_WINDOW).await?;
            return Err(AuthError::InvalidCredentials);
        };

        let verified = self.verify_password(password, &user.password_hash).await?;
        if !verified {
            self.kv.incr_by(&fail_key, 1, LOGIN_WINDOW).await?;
            return Err(AuthError::InvalidCredentials);
        }
        self.kv.del(&fail_key).await?;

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

#[cfg(test)]
mod tests {
    use super::*;

    use crate::auth::password::PasswordHasher;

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
