//! 访问令牌（JWT，HS256）。
//!
//! 规格书 §7.3 的硬性要求，逐条对应到实现：
//!
//! | 要求 | 实现 |
//! |---|---|
//! | 必须校验 `alg`，拒绝 `none` 与算法混淆 | `Validation::new(Algorithm::HS256)` 只接受 HS256；测试里手工构造 `alg: none` 的令牌断言被拒 |
//! | 必须校验 `exp` | `validate_exp = true` + `exp` 进 `required_spec_claims` |
//! | 必须校验 `iat` | `iat` 进 `required_spec_claims`（并断言不在未来太远） |
//! | 必须校验 `iss` / `aud` | `set_issuer` / `set_audience` + `validate_aud = true` |
//! | 密钥从环境变量/密钥文件读取，禁止硬编码 | [`TokenIssuer::new`] 只接受传入的字节，密钥加载在配置层 |
//! | 密钥长度不足时启动失败 | [`TokenIssuer::new`] 校验 ≥ 32 字节 |
//! | access token 有效期 ≤ 15 分钟 | [`TokenIssuer::new`] 拒绝超过 900 秒的配置 |

use std::time::Duration;

use jsonwebtoken::{
    Algorithm, DecodingKey, EncodingKey, Header, Validation, decode, encode, get_current_timestamp,
};
use serde::{Deserialize, Serialize};

use super::codec;

/// HS256 密钥的最小长度（256 bit）。低于此长度直接拒绝，而不是"给出警告继续跑"。
pub const MIN_SECRET_LEN: usize = 32;

/// access token 有效期上限，规格书要求 ≤ 15 分钟。
pub const MAX_TTL: Duration = Duration::from_secs(15 * 60);

/// 校验 `iat` 时容忍的时钟漂移（秒），与 `Validation::leeway` 保持一致。
const IAT_LEEWAY_SECS: i64 = 5;

/// 访问令牌的声明。
///
/// 字段名刻意用短名（`grp` / `jti`），因为 JWT 会随每个请求发送。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccessClaims {
    /// 主体：用户 id（UUID 字符串）。
    pub sub: String,
    /// 用户组 key。放在令牌里是为了让鉴权中间件在**不查库**的情况下也能做粗粒度判断；
    /// 精细权限仍然要查（因为角色/覆盖可能变化）。
    pub grp: String,
    /// 会话版本。与 `users.session_version` 不一致时令牌立即失效。
    ///
    /// New tokens always include this claim. Older tokens issued before the
    /// claim was introduced deserialize as version 0 so a rolling deployment
    /// does not invalidate every session unless its version was actually bumped.
    #[serde(default)]
    pub sv: i64,
    /// 令牌唯一 id，用于日志关联与"按 jti 吊销"。
    pub jti: String,
    /// 签发时间（Unix 秒）。
    pub iat: i64,
    /// 过期时间（Unix 秒）。
    pub exp: i64,
    /// 签发者。
    pub iss: String,
    /// 受众。
    pub aud: String,
}

/// 令牌错误。
#[derive(Debug, thiserror::Error)]
pub enum TokenError {
    /// 密钥长度不足（配置错误，应在启动阶段就暴露）。
    #[error("JWT secret must be at least {MIN_SECRET_LEN} bytes, got {0}")]
    SecretTooShort(usize),
    /// 有效期超过上限。
    #[error("access token TTL must not exceed {max_secs} seconds, got {actual_secs}")]
    TtlTooLong {
        /// 允许的上限（秒）。
        max_secs: u64,
        /// 配置的实际值（秒）。
        actual_secs: u64,
    },
    /// 签发失败。
    #[error("failed to issue token")]
    Issue,
    /// 校验失败。**不携带 jsonwebtoken 的原始错误**，避免把内部细节泄露到响应里；
    /// 细分原因在 `kind` 里给出，供日志使用。
    #[error("token rejected: {kind}")]
    Rejected {
        /// 粗粒度原因。
        kind: TokenRejection,
    },
}

/// 令牌被拒的粗粒度原因（可安全写日志）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenRejection {
    /// 签名或格式非法。
    InvalidSignature,
    /// 已过期。
    Expired,
    /// 尚未生效（`iat` 在未来）。
    NotYetValid,
    /// 其他（issuer/audience/必需声明缺失等）。
    Invalid,
}

impl std::fmt::Display for TokenRejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl TokenRejection {
    /// 写日志用的短名。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidSignature => "invalid_signature",
            Self::Expired => "expired",
            Self::NotYetValid => "not_yet_valid",
            Self::Invalid => "invalid",
        }
    }
}

/// 访问令牌签发/校验器。
pub struct TokenIssuer {
    encoding: EncodingKey,
    decoding: DecodingKey,
    validation: Validation,
    ttl_secs: u64,
    issuer: String,
    audience: String,
}

impl std::fmt::Debug for TokenIssuer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // 绝不把密钥写进 Debug 输出
        f.debug_struct("TokenIssuer")
            .field("issuer", &self.issuer)
            .field("audience", &self.audience)
            .field("ttl_secs", &self.ttl_secs)
            .finish_non_exhaustive()
    }
}

impl TokenIssuer {
    /// 构造签发器。
    ///
    /// # Errors
    /// 密钥短于 [`MIN_SECRET_LEN`]，或有效期超过 [`MAX_TTL`] 时返回错误
    /// （配置错误，调用方应以退出码 2 结束）。
    pub fn new(
        secret: &[u8],
        ttl: Duration,
        issuer: impl Into<String>,
        audience: impl Into<String>,
    ) -> Result<Self, TokenError> {
        if secret.len() < MIN_SECRET_LEN {
            return Err(TokenError::SecretTooShort(secret.len()));
        }
        if ttl > MAX_TTL {
            return Err(TokenError::TtlTooLong {
                max_secs: MAX_TTL.as_secs(),
                actual_secs: ttl.as_secs(),
            });
        }

        let mut validation = Validation::new(Algorithm::HS256);
        validation.validate_exp = true;
        // `validate_nbf` 只管 `nbf` 声明，而本项目的令牌不带 `nbf`；
        // `iat` 是否在未来由 `TokenIssuer::verify` 自己校验（见那里的说明）。
        validation.validate_nbf = true;
        validation.validate_aud = true;
        validation.leeway = IAT_LEEWAY_SECS as u64; // 容忍 5 秒时钟漂移，避免多实例间抖动导致抖动性 401
        validation.set_required_spec_claims(&["exp", "iat", "iss", "aud", "sub"]);

        let issuer = issuer.into();
        let audience = audience.into();
        validation.set_issuer(&[issuer.as_str()]);
        validation.set_audience(&[audience.as_str()]);

        Ok(Self {
            encoding: EncodingKey::from_secret(secret),
            decoding: DecodingKey::from_secret(secret),
            validation,
            ttl_secs: ttl.as_secs(),
            issuer,
            audience,
        })
    }

    /// 令牌有效期（秒）。
    #[must_use]
    pub const fn ttl_secs(&self) -> u64 {
        self.ttl_secs
    }

    /// 签发一个访问令牌。
    ///
    /// # Errors
    /// 序列化或签名失败时返回 [`TokenError::Issue`]。
    pub fn issue(
        &self,
        user_id: &str,
        group: &str,
        session_version: i64,
    ) -> Result<(String, AccessClaims), TokenError> {
        let now = get_current_timestamp();
        let (jti, _) = codec::random_token::<16>();

        let claims = AccessClaims {
            sub: user_id.to_owned(),
            grp: group.to_owned(),
            sv: session_version,
            jti,
            iat: now as i64,
            exp: now as i64 + self.ttl_secs as i64,
            iss: self.issuer.clone(),
            aud: self.audience.clone(),
        };

        let token = encode(&Header::new(Algorithm::HS256), &claims, &self.encoding)
            .map_err(|_| TokenError::Issue)?;

        Ok((token, claims))
    }

    /// 校验并解析访问令牌。
    ///
    /// # Errors
    /// 签名、算法、`exp`、`iat`、`iss`、`aud` 任一不通过时返回
    /// [`TokenError::Rejected`]，并给出可安全记录的粗粒度原因。
    pub fn verify(&self, token: &str) -> Result<AccessClaims, TokenError> {
        let claims = decode::<AccessClaims>(token, &self.decoding, &self.validation)
            .map(|data| data.claims)
            .map_err(|error| TokenError::Rejected {
                kind: classify(&error),
            })?;
        // `required_spec_claims` 只保证 `iat` **存在**，jsonwebtoken 不会检查它的取值。
        // 这里补上：签发时间明显在未来的令牌一律拒绝。
        if claims.iat > get_current_timestamp() as i64 + IAT_LEEWAY_SECS {
            return Err(TokenError::Rejected {
                kind: TokenRejection::NotYetValid,
            });
        }
        Ok(claims)
    }
}

/// 把 jsonwebtoken 的错误归类为可安全记录的原因。
///
/// 之所以要归类而不是直接透传：jsonwebtoken 的错误文本可能包含令牌片段等细节，
/// 不适合进日志/响应。这里只保留"哪一类失败"。
fn classify(error: &jsonwebtoken::errors::Error) -> TokenRejection {
    use jsonwebtoken::errors::ErrorKind;

    match error.kind() {
        ErrorKind::ExpiredSignature => TokenRejection::Expired,
        ErrorKind::ImmatureSignature => TokenRejection::NotYetValid,
        ErrorKind::InvalidSignature
        | ErrorKind::InvalidAlgorithm
        | ErrorKind::InvalidAlgorithmName => TokenRejection::InvalidSignature,
        _ => TokenRejection::Invalid,
    }
}

#[cfg(test)]
mod tests;
