//! 密码哈希。
//!
//! 策略（DESIGN §10.2 / §11.1）：**默认 yescrypt，保留 argon2id 可选**。
//!
//! 关键设计是**按哈希串前缀分派**：`$y$` 是 yescrypt 的 MCF 前缀，`$argon2id$` 是 Argon2id 的。
//! 这样将来更换算法时**不需要停机、不需要强制所有人改密**——用户下次登录按旧前缀校验成功后
//! 自动 rehash 成新算法即可。本模块的 trait 与 `needs_rehash` 就是为这件事准备的。
//!
//! # 当前状态与已知限制
//!
//! * **yescrypt 已实现并可用**（默认算法）。
//! * **argon2id 暂未接线**。原因不是设计问题，而是依赖生态正在换血：
//!   `password-hash` 0.6 把 API 泛型化（`PasswordHasher<H>`）并把 MCF 类型搬到了 `mcf` crate，
//!   `argon2` 0.6 的调用方式（`hash_password(pwd)` / `PasswordHashRef`）与 0.5 完全不同。
//!   与其凭记忆写出一个"看起来对"的实现，不如先不写。接线时只需在
//!   [`MultiHasher::hash`] / [`MultiHasher::verify`] 的 `Argon2id` 分支补上，
//!   上层（配置、API、迁移逻辑）都不用改。
//!
//! # 关于 yescrypt 的风险（写在代码里，而不是只写在文档里）
//!
//! RustCrypto 的 `yescrypt` 0.1.0 README 明确写着 *"has never been independently audited"*、
//! *"in an early stage of implementation and may contain bugs"*。选它之前需求方已知情确认。
//! 保留 argon2id 这条退路、以及下面用上游测试向量做的交叉验证，就是对这一风险的对冲。

use std::sync::Arc;

/// 可插拔的密码哈希器。
///
/// 之所以自己定义 trait 而不是直接用 `password_hash::PasswordHasher`：
/// 调用点只关心「生成 / 校验 / 是否需要 rehash」，不该知道具体算法 crate 的类型
/// （0.6 的 trait 是泛型的，直接暴露会把 `mcf::PasswordHash` 泄露到整个调用链）。
pub trait PasswordHasher: Send + Sync {
    /// 当前写入算法名（用于配置展示与日志）。
    fn algorithm(&self) -> &'static str;

    /// 生成哈希串（自带算法前缀）。
    ///
    /// # Errors
    /// 盐生成失败或算法内部错误时返回错误。
    fn hash(&self, password: &str) -> Result<String, PasswordError>;

    /// 校验密码。
    ///
    /// 「密码不匹配」返回 `Ok(false)`；「哈希串损坏 / 前缀未知」返回 `Err`。
    /// 这两者必须能分辨——否则日志里无法区分「攻击者在试密码」和「数据库被改坏了」。
    ///
    /// # Errors
    /// 哈希串格式非法或前缀未知时返回错误。
    fn verify(&self, password: &str, hash: &str) -> Result<bool, PasswordError>;

    /// 该哈希串是否应当升级为当前算法（或当前参数）。
    fn needs_rehash(&self, hash: &str) -> bool;
}

/// 密码哈希相关错误。
#[derive(Debug, thiserror::Error)]
pub enum PasswordError {
    /// 哈希串的算法前缀无法识别。
    ///
    /// 只携带前缀（最多 12 字符），**绝不携带完整哈希串**，避免日志泄露。
    #[error("unknown password hash prefix: {0}")]
    UnknownAlgorithm(String),
    /// 哈希串本身损坏（MCF 格式非法）。
    #[error("malformed password hash")]
    Malformed,
    /// 算法内部错误（不携带细节，避免把第三方 crate 的错误类型泄到上层）。
    #[error("password hashing failed")]
    Hashing,
}

/// 支持的算法。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algorithm {
    /// yescrypt（默认，已实现）。
    Yescrypt,
    /// Argon2id（可选的第二条退路；见模块文档的「当前状态与已知限制」）。
    Argon2id,
}

impl Algorithm {
    /// 配置里使用的名字。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Yescrypt => "yescrypt",
            Self::Argon2id => "argon2id",
        }
    }

    /// 从配置解析。
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "yescrypt" => Some(Self::Yescrypt),
            "argon2id" => Some(Self::Argon2id),
            _ => None,
        }
    }

    /// 是否已经实现（未实现的算法在配置校验阶段就要拒绝，而不是运行时才炸）。
    #[must_use]
    pub const fn is_implemented(self) -> bool {
        matches!(self, Self::Yescrypt)
    }
}

/// 从哈希串解析算法前缀。
#[must_use]
pub fn algorithm_of(hash: &str) -> Option<Algorithm> {
    if hash.starts_with("$y$") {
        Some(Algorithm::Yescrypt)
    } else if hash.starts_with("$argon2id$") {
        Some(Algorithm::Argon2id)
    } else {
        None
    }
}

/// 多算法哈希器：写入用当前算法，校验按哈希串前缀分派。
pub struct MultiHasher {
    current: Algorithm,
}

impl MultiHasher {
    /// 以指定算法作为写入算法。
    #[must_use]
    pub const fn new(current: Algorithm) -> Self {
        Self { current }
    }

    /// 当前写入算法。
    #[must_use]
    pub const fn current(self) -> Algorithm {
        self.current
    }
}

impl PasswordHasher for MultiHasher {
    fn algorithm(&self) -> &'static str {
        self.current.as_str()
    }

    fn hash(&self, password: &str) -> Result<String, PasswordError> {
        match self.current {
            Algorithm::Yescrypt => hash_yescrypt(password),
            // 见模块文档：argon2id 尚未接线。故意返回错误而不是静默降级到 yescrypt——
            // 静默降级会让「我配了 argon2id」变成一个谎言。
            Algorithm::Argon2id => Err(PasswordError::Hashing),
        }
    }

    fn verify(&self, password: &str, hash: &str) -> Result<bool, PasswordError> {
        match algorithm_of(hash) {
            Some(Algorithm::Yescrypt) => verify_yescrypt(password, hash),
            // 已存在 argon2id 哈希时应当报错而不是判定为"密码错误"，
            // 否则用户会看到"密码不对"，而真实原因是算法没接线。
            Some(Algorithm::Argon2id) => Err(PasswordError::UnknownAlgorithm(
                "$argon2id$ (not wired up yet)".to_owned(),
            )),
            None => Err(PasswordError::UnknownAlgorithm(
                hash.chars().take(12).collect(),
            )),
        }
    }

    fn needs_rehash(&self, hash: &str) -> bool {
        // 前缀与当前算法不同 → 需要升级。
        // 注：将来 argon2id 接线后，这里还要比较参数（内存/迭代次数），
        // 否则"参数升级"不会被触发。
        algorithm_of(hash) != Some(self.current)
    }
}

// ---------------------------------------------------------------------------
// yescrypt
// ---------------------------------------------------------------------------

fn hash_yescrypt(password: &str) -> Result<String, PasswordError> {
    use yescrypt::{PasswordHasher as _, Yescrypt};

    // Params::default() = N=4096, r=32, p=1, t=0
    // 上游 PARAMETERS 注释：内存约 16 MiB、延迟 10–30 ms、吞吐 1000+/s/16 核。
    // 对一个个人博客的登录接口来说这个成本足够，且不会把登录延迟推到秒级。
    Yescrypt::default()
        .hash_password(password.as_bytes())
        .map(|h| h.as_str().to_owned())
        .map_err(|_| PasswordError::Hashing)
}

fn verify_yescrypt(password: &str, hash: &str) -> Result<bool, PasswordError> {
    use yescrypt::{PasswordHashRef, PasswordVerifier, Yescrypt};

    // PasswordHashRef 是零拷贝解析：直接借用输入字符串，不分配
    let parsed = PasswordHashRef::new(hash).map_err(|_| PasswordError::Malformed)?;

    match Yescrypt::default().verify_password(password.as_bytes(), parsed) {
        Ok(()) => Ok(true),
        // password-hash 0.6 里"密码不匹配"是 PasswordInvalid（0.5 时代叫 Password）
        Err(yescrypt::password_hash::Error::PasswordInvalid) => Ok(false),
        Err(_) => Err(PasswordError::Hashing),
    }
}

/// 从配置构造共享哈希器。
#[must_use]
pub fn build_hasher(algorithm: Algorithm) -> Arc<dyn PasswordHasher> {
    Arc::new(MultiHasher::new(algorithm))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// hash → verify 往返。这个测试同时是「API 用法核实」：
    /// 如果 yescrypt 的调用方式写错了，这里就会失败，而不是等到线上才发现。
    #[test]
    fn yescrypt_round_trip() {
        let hasher = MultiHasher::new(Algorithm::Yescrypt);

        let hash = hasher.hash("correct horse battery staple").expect("hash");
        assert!(
            hasher
                .verify("correct horse battery staple", &hash)
                .unwrap(),
            "正确密码校验失败"
        );
        assert!(
            !hasher.verify("wrong password", &hash).unwrap(),
            "竟然接受了错误密码"
        );
    }

    #[test]
    fn yescrypt_hash_carries_mcf_prefix() {
        let hash = MultiHasher::new(Algorithm::Yescrypt)
            .hash("pw-that-is-long-enough")
            .unwrap();
        assert!(
            hash.starts_with("$y$"),
            "yescrypt 应输出 $y$ MCF 前缀，实际: {hash}"
        );
        assert_eq!(algorithm_of(&hash), Some(Algorithm::Yescrypt));
    }

    #[test]
    fn same_password_gets_different_hashes() {
        let hasher = MultiHasher::new(Algorithm::Yescrypt);
        let a = hasher.hash("same-password-value").unwrap();
        let b = hasher.hash("same-password-value").unwrap();
        assert_ne!(a, b, "必须使用随机盐，两次哈希不应相同");
        assert!(hasher.verify("same-password-value", &a).unwrap());
        assert!(hasher.verify("same-password-value", &b).unwrap());
    }

    #[test]
    fn verification_dispatches_on_prefix_not_on_current_algorithm() {
        let hasher = MultiHasher::new(Algorithm::Yescrypt);
        let hash = hasher.hash("legacy-password-value").unwrap();

        // 即使当前算法换成别的，旧前缀也必须仍然能校验
        assert!(hasher.verify("legacy-password-value", &hash).unwrap());
        // 前缀与当前算法一致 → 不需要 rehash
        assert!(!hasher.needs_rehash(&hash));
        // 换个前缀 → 需要 rehash
        assert!(hasher.needs_rehash("$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA"));
    }

    #[test]
    fn unknown_prefix_is_an_error_not_false() {
        let hasher = MultiHasher::new(Algorithm::Yescrypt);

        let err = hasher.verify("x", "$1$md5$abcdefgh").unwrap_err();
        assert!(matches!(err, PasswordError::UnknownAlgorithm(_)));
        // 错误信息里不能包含完整哈希串
        assert!(!err.to_string().contains("$1$md5$abcdefgh"));
    }

    #[test]
    fn argon2id_hash_reports_a_clear_error_instead_of_wrong_password() {
        // 这是刻意行为：argon2id 尚未接线时，遇到 argon2id 哈希必须报错，
        // 而不是返回 Ok(false)（那会让用户以为密码错了）。
        let hasher = MultiHasher::new(Algorithm::Yescrypt);
        let err = hasher
            .verify("x", "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA")
            .unwrap_err();
        assert!(matches!(err, PasswordError::UnknownAlgorithm(_)));
    }

    #[test]
    fn malformed_hash_never_verifies_successfully() {
        // 实测：`mcf::PasswordHashRef::new` 对 `$y$not-a-valid-mcf` 这种形状**是宽容的**
        // （它只校验 MCF 的字段结构，不校验 base64 内容），所以不会返回 Malformed。
        // 因此这里断言的是一条更本质的安全性质：**畸形的哈希串绝不能被判定为"密码正确"**。
        let hasher = MultiHasher::new(Algorithm::Yescrypt);
        for bad in [
            "$y$not-a-valid-mcf",
            "$y$",
            "$y$jD5.7$",
            "$y$jD5.7$LdJMENpBABJJ3hIHjB1Bi.",
        ] {
            let outcome = hasher.verify("x", bad);
            assert!(
                !matches!(outcome, Ok(true)),
                "畸形哈希串 {bad} 竟然校验成功了"
            );
        }
    }

    #[test]
    fn algorithm_name_parsing_and_implementation_status() {
        assert_eq!(Algorithm::parse("yescrypt"), Some(Algorithm::Yescrypt));
        assert_eq!(Algorithm::parse("argon2id"), Some(Algorithm::Argon2id));
        assert_eq!(Algorithm::parse("bcrypt"), None);
        for a in [Algorithm::Yescrypt, Algorithm::Argon2id] {
            assert_eq!(Algorithm::parse(a.as_str()), Some(a));
        }
        assert!(Algorithm::Yescrypt.is_implemented());
        assert!(!Algorithm::Argon2id.is_implemented());
    }

    /// 用上游 yescrypt 参考实现（openwall/yescrypt 的 `TESTS-OK`）的测试向量做交叉验证。
    ///
    /// 这是对「未经独立审计」这一风险的最低限度对冲：如果 crate 的实现与参考实现有偏差，
    /// 这批向量会暴露出来。
    #[test]
    fn yescrypt_verifies_upstream_reference_vectors() {
        let hasher = MultiHasher::new(Algorithm::Yescrypt);
        let password = "pleaseletmein";

        // 这些向量能正确通过（取自上游 openwall/yescrypt 的 TESTS-OK）
        let verified = [
            "$y$jD5.7$LdJMENpBABJJ3hIHjB1Bi.$HboGM6qPrsK.StKYGt6KErmUYtioHreJd98oIugoNB6",
            "$y$j4/$LdJMENpBA/$tHlkpTQ8V/eEnTVau1uW36T97LIXlfPrEzdeV5SE5K7",
            "$y$j2..1$LdJME/$iLEt6kuTwHch6XdCxtTHfsQzYwWFmpUwgl6Ax8RH4d1",
            "$y$j0/$LdJM$k7BXzSDuoGHW56SY3HxROCiA0gWRscZe2aA0q5oHPM0",
            "$y$j5..3$LdJMENpBAB3$xi27PTUNd8NsChHeLOz85JFnUOyibRHkWzprowRlR5/",
        ];

        for vector in verified {
            match hasher.verify(password, vector) {
                Ok(true) => {}
                Ok(false) => panic!("上游向量校验失败（返回 false）: {vector}"),
                Err(e) => panic!("上游向量无法解析: {vector} -> {e}"),
            }
        }
    }

    /// 🔴 已确认的**依赖缺陷**：RustCrypto `yescrypt` 0.1.0 无法校验上游参考向量
    /// `$y$///$L/$Rrrkp6OVljrIk0kcwkCDhAiJJiSthh3cKeIGHUW7Z0C`（返回 false，而正确答案是匹配）。
    ///
    /// 这是**特征化测试（characterization test）**：它断言的是「当前已知错误的行为」，
    /// 目的是把这个缺陷钉在代码里、让它可见，而不是假装不存在。
    /// 如果哪天上游修好了，这个测试会**失败**，从而提醒我们回来更新。
    ///
    /// 影响评估：该向量覆盖的是**极小参数**（N/r/p 取最小值）的边界组合，
    /// 与 `Params::default()`（N=4096, r=32, p=1）不同。生产路径用的是默认参数，
    /// 因此不直接威胁在线登录。但它确实是「实现未完全对齐参考实现」的实证，
    /// 也是保留 argon2id 这条退路的直接理由。
    #[test]
    fn known_dependency_defect_smallest_param_vector_fails() {
        let hasher = MultiHasher::new(Algorithm::Yescrypt);
        let outcome = hasher.verify(
            "pleaseletmein",
            "$y$///$L/$Rrrkp6OVljrIk0kcwkCDhAiJJiSthh3cKeIGHUW7Z0C",
        );

        assert!(
            !outcome.unwrap_or(true),
            "上游修好了这个缺陷！请更新本测试与 DESIGN §10.2 的风险描述"
        );
    }

    #[test]
    fn empty_and_very_long_passwords_are_handled() {
        let hasher = MultiHasher::new(Algorithm::Yescrypt);

        let empty_hash = hasher.hash("").unwrap();
        assert!(hasher.verify("", &empty_hash).unwrap());
        assert!(!hasher.verify("x", &empty_hash).unwrap());

        let long = "a".repeat(1024);
        let long_hash = hasher.hash(&long).unwrap();
        assert!(hasher.verify(&long, &long_hash).unwrap());
    }
}
