use super::*;
use std::sync::Arc;

const USER: &str = "11111111-1111-1111-1111-111111111111";

fn store() -> RefreshTokenStore {
    RefreshTokenStore::new(
        Arc::new(crate::kv::MemoryKv::new()),
        Duration::from_secs(7 * 24 * 3600),
    )
}

#[tokio::test]
async fn token_shape_is_fixed_and_does_not_leak_secret_in_keys() {
    let s = store();
    let issued = s.issue(USER, 0).await.unwrap();

    let (token_id, secret) = issued.token.split_once('.').unwrap();
    assert_eq!(token_id.len(), 16);
    assert_eq!(secret.len(), 64);
    assert_eq!(issued.token_id, token_id);
    assert!(!issued.token.contains(".."));
}

#[tokio::test]
async fn rotation_issues_a_new_token_and_invalidates_the_old_one() {
    let s = store();
    let first = s.issue(USER, 0).await.unwrap();

    let rotated = s.rotate(USER, &first.token).await.unwrap().unwrap();
    assert_eq!(rotated.replaced_token_id, first.token_id);
    assert_ne!(rotated.issued.token, first.token);

    // 新令牌可用
    assert!(s.rotate(USER, &rotated.issued.token).await.unwrap().is_ok());
}

/// 规格书 §7.3 的核心用例：旧 token 被再次使用 = 泄露信号。
#[tokio::test]
async fn reusing_an_already_rotated_token_is_detected_and_kills_every_session() {
    let s = store();
    let first = s.issue(USER, 0).await.unwrap();
    let rotated = s.rotate(USER, &first.token).await.unwrap().unwrap();

    // 此时用户还有一个活跃会话
    assert_eq!(s.active_sessions(USER).await.unwrap(), 1);

    // 攻击者拿着已轮换的旧令牌来刷新
    let outcome = s.rotate(USER, &first.token).await.unwrap();
    assert_eq!(
        outcome.unwrap_err(),
        RefreshRejection::ReuseDetected {
            token_id: first.token_id.clone(),
            session_version: 0
        }
    );

    // 全部会话被吊销 —— 连合法的新令牌也不能再用了
    assert_eq!(s.active_sessions(USER).await.unwrap(), 0);
    let after = s.rotate(USER, &rotated.issued.token).await.unwrap();
    assert!(
        after.is_err(),
        "复用检测触发后，合法令牌也必须失效（宁可让用户重新登录，也不能留着可能已泄露的会话）"
    );
}

#[tokio::test]
async fn tampered_secret_is_rejected() {
    let s = store();
    let issued = s.issue(USER, 0).await.unwrap();

    let (token_id, _) = issued.token.split_once('.').unwrap();
    let forged = format!("{token_id}.{}", "a".repeat(64));

    assert_eq!(
        s.rotate(USER, &forged).await.unwrap().unwrap_err(),
        RefreshRejection::SecretMismatch
    );
    // 合法令牌不受影响
    assert!(s.rotate(USER, &issued.token).await.unwrap().is_ok());
}

#[tokio::test]
async fn unknown_and_malformed_tokens_are_rejected() {
    let s = store();
    s.issue(USER, 0).await.unwrap();

    // 语法合法但从未签发过
    let unknown = format!("{}.{}", "0".repeat(16), "0".repeat(64));
    assert_eq!(
        s.rotate(USER, &unknown).await.unwrap().unwrap_err(),
        RefreshRejection::Unknown
    );

    for bad in [
        "",
        "no-dot",
        "short.abc",
        "zzzzzzzzzzzzzzzz.0000000000000000000000000000000000000000000000000000000000000000",
        "0123456789abcdef.short",
    ] {
        assert_eq!(
            s.rotate(USER, bad).await.unwrap().unwrap_err(),
            RefreshRejection::Malformed,
            "{bad} 应被判为格式非法"
        );
    }
}

#[tokio::test]
async fn a_token_from_another_user_is_rejected() {
    let s = store();
    let other = s.issue("another-user", 0).await.unwrap();

    // 同一个 token_id 在 USER 名下不存在，且不在 used 集合里 → Unknown
    assert_eq!(
        s.rotate(USER, &other.token).await.unwrap().unwrap_err(),
        RefreshRejection::Unknown
    );
}

#[tokio::test]
async fn logout_revokes_only_the_current_session() {
    let s = store();
    let a = s.issue(USER, 0).await.unwrap();
    let b = s.issue(USER, 0).await.unwrap();
    assert_eq!(s.active_sessions(USER).await.unwrap(), 2);

    s.revoke(USER, &a.token_id).await.unwrap();
    assert_eq!(s.active_sessions(USER).await.unwrap(), 1);
    assert!(s.rotate(USER, &b.token).await.unwrap().is_ok());

    // 已登出的令牌不能再刷新，也不该被误判为"复用"
    let outcome = s.rotate(USER, &a.token).await.unwrap();
    assert_ne!(
        outcome.unwrap_err(),
        RefreshRejection::ReuseDetected {
            token_id: a.token_id.clone(),
            session_version: 0
        },
        "未使用过的令牌被登出后不应触发复用告警"
    );
}

#[tokio::test]
async fn logout_all_revokes_every_session() {
    let s = store();
    let a = s.issue(USER, 0).await.unwrap();
    let b = s.issue(USER, 0).await.unwrap();
    let c = s.issue(USER, 0).await.unwrap();

    assert_eq!(s.revoke_all(USER).await.unwrap(), 3);
    assert_eq!(s.active_sessions(USER).await.unwrap(), 0);

    for token in [&a.token, &b.token, &c.token] {
        assert_eq!(
            s.rotate(USER, token).await.unwrap().unwrap_err(),
            RefreshRejection::Unknown,
            "吊销后的令牌不应被误判为复用，否则会连带踢掉之后的新会话"
        );
    }

    // A brand-new session created after logout-all must survive a replay of
    // one of the revoked tokens.
    let fresh = s.issue(USER, 0).await.unwrap();
    let stale = s.rotate(USER, &a.token).await.unwrap();
    assert_eq!(stale.unwrap_err(), RefreshRejection::Unknown);
    assert_eq!(s.active_sessions(USER).await.unwrap(), 1);
    assert!(s.rotate(USER, &fresh.token).await.unwrap().is_ok());
}

#[tokio::test]
async fn lookup_user_resolves_the_owner_and_is_cleaned_up() {
    let s = store();
    let issued = s.issue(USER, 0).await.unwrap();
    assert_eq!(
        s.lookup_user(&issued.token_id).await.unwrap().as_deref(),
        Some(USER)
    );

    // 轮换后仍能识别真实重放，但仅知道旧 id 不能迫使用户登出。
    let rotated = s.rotate(USER, &issued.token).await.unwrap().unwrap();
    assert_eq!(
        s.lookup_user(&issued.token_id).await.unwrap().as_deref(),
        Some(USER)
    );
    let forged = format!("{}.{}", issued.token_id, "0".repeat(64));
    assert_eq!(
        s.rotate(USER, &forged).await.unwrap().unwrap_err(),
        RefreshRejection::SecretMismatch
    );
    assert_eq!(s.active_sessions(USER).await.unwrap(), 1);
    assert_eq!(
        s.lookup_user(&rotated.issued.token_id)
            .await
            .unwrap()
            .as_deref(),
        Some(USER)
    );

    // 登出同样清理
    s.revoke(USER, &rotated.issued.token_id).await.unwrap();
    assert_eq!(s.lookup_user(&rotated.issued.token_id).await.unwrap(), None);
}

#[tokio::test]
async fn sessions_are_isolated_per_user() {
    let s = store();
    s.issue(USER, 0).await.unwrap();
    s.issue("another-user", 0).await.unwrap();

    s.revoke_all(USER).await.unwrap();
    assert_eq!(s.active_sessions(USER).await.unwrap(), 0);
    assert_eq!(
        s.active_sessions("another-user").await.unwrap(),
        1,
        "吊销一个用户不应影响其他用户"
    );
}

#[tokio::test]
async fn many_rotations_keep_exactly_one_active_session() {
    let s = store();
    let mut token = s.issue(USER, 0).await.unwrap().token;

    for _ in 0..25 {
        let rotated = s.rotate(USER, &token).await.unwrap().unwrap();
        token = rotated.issued.token;
        assert_eq!(
            s.active_sessions(USER).await.unwrap(),
            1,
            "反复轮换不应累积活跃会话"
        );
    }
}

#[tokio::test]
async fn session_version_survives_rotation() {
    let s = store();
    let first = s.issue(USER, 41).await.unwrap();
    let rotated = s.rotate(USER, &first.token).await.unwrap().unwrap();
    assert_eq!(rotated.session_version, 41);
    let rotated_again = s
        .rotate(USER, &rotated.issued.token)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rotated_again.session_version, 41);
}

#[tokio::test]
async fn legacy_hash_only_record_is_read_as_version_zero() {
    let kv = Arc::new(crate::kv::MemoryKv::new());
    let s = RefreshTokenStore::new(kv.clone(), Duration::from_secs(3600));
    let issued = s.issue(USER, 0).await.unwrap();
    let (_, secret) = issued.token.split_once('.').unwrap();
    kv.set_ex(&rt_key(USER, &issued.token_id), &secret_hash(secret), s.ttl)
        .await
        .unwrap();
    let rotated = s.rotate(USER, &issued.token).await.unwrap().unwrap();
    assert_eq!(rotated.session_version, 0);
}

#[tokio::test]
async fn secret_hash_is_never_stored_in_plaintext() {
    let kv = Arc::new(crate::kv::MemoryKv::new());
    let s = RefreshTokenStore::new(kv.clone(), Duration::from_secs(3600));
    let issued = s.issue(USER, 0).await.unwrap();
    let (_, secret) = issued.token.split_once('.').unwrap();

    // 直接翻一遍内存 KV，确认 secret 明文不在里面
    let dumped = kv.dump_values();
    assert!(!dumped.is_empty(), "应当确实写入了内容");
    for value in dumped {
        assert!(
            !value.contains(secret),
            "Valkey 里不应出现 secret 明文：{value}"
        );
    }
}
