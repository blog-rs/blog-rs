use super::{AuthError, AuthService};

impl AuthService {
    /// 签发 CSRF token 并绑定到会话。
    ///
    /// 实现方式与 DESIGN §10.10.1 的 HMAC 方案不同：这里把 token 存进 Valkey
    /// （key 绑定 user + token_id）。取舍如下——
    /// * **优点**：可随时吊销（登出即失效），且改动 refresh 令牌时天然一起轮换；
    /// * **代价**：每次写请求多一次 KV 读取；
    /// * 安全性上不弱于 HMAC：token 依然是 32 字节 CSPRNG，且**服务端只存哈希**。
    pub(super) async fn issue_csrf(
        &self,
        user_id: &str,
        token_id: &str,
    ) -> Result<String, AuthError> {
        let (token, _) = crate::auth::codec::random_token::<32>();
        let hash = crate::auth::codec::to_hex(&sha256(token.as_bytes()));
        self.kv
            .set_ex(&csrf_key(user_id, token_id), &hash, self.refresh.ttl())
            .await?;
        Ok(token)
    }

    /// 校验 CSRF token。
    ///
    /// # Errors
    /// KV 读取失败时返回内部错误；不匹配返回 `Ok(false)`。
    pub async fn verify_csrf(
        &self,
        user_id: &str,
        token_id: &str,
        presented: &str,
    ) -> Result<bool, AuthError> {
        let Some(stored) = self.kv.get(&csrf_key(user_id, token_id)).await? else {
            return Ok(false);
        };
        let expected = crate::auth::codec::to_hex(&sha256(presented.as_bytes()));
        Ok(crate::auth::codec::constant_time_eq(
            stored.as_bytes(),
            expected.as_bytes(),
        ))
    }
}

pub(super) fn csrf_key(user_id: &str, token_id: &str) -> String {
    format!("auth:csrf:{user_id}:{token_id}")
}

fn sha256(bytes: &[u8]) -> Vec<u8> {
    use sha2::{Digest as _, Sha256};
    Sha256::digest(bytes).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csrf_key_is_scoped_to_user_and_session() {
        // 不同用户、不同会话的 key 必须互不相同，否则 CSRF token 会跨会话复用
        let a = csrf_key("user-1", "tok-a");
        let b = csrf_key("user-1", "tok-b");
        let c = csrf_key("user-2", "tok-a");
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert!(a.starts_with("auth:csrf:"));
    }
}
