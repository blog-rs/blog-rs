//! 针对**真实 Valkey** 的 KV 实现验证。
//!
//! 为什么需要它：`MemoryKv` 是我们自己写的测试替身，它与 Valkey 的语义差异
//! 恰恰是单元测试**证明不了**的东西（Lua 原子性、PTTL 语义、SMEMBERS 行为、
//! `query_async` 的类型映射）。这一层只能打真的。
//!
//! 运行方式（默认被 `#[ignore]`，因为它依赖外部服务）：
//!
//! ```sh
//! make db-up
//! BLOG_TEST_VALKEY_URL=redis://127.0.0.1:6379/0 cargo test --test valkey_kv -- --ignored
//! ```
//!
//! 或者用 `make test-integration`（已把环境变量准备好）。
//!
//! 设计取舍：这里用 `#[ignore]` 而不是"没配环境变量就静默跳过"。
//! 静默跳过会让 CI 里"测试全绿"变成假象；`#[ignore]` 至少会在输出里
//! 明确显示有多少用例被跳过。而且下面有一个**守卫测试**：
//! 只要有人用 `--ignored` 跑却没有配环境变量，它会直接失败，
//! 从而杜绝"以为跑了其实没跑"。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{sync::Arc, time::Duration};

use blog_backend::{
    auth::session::{RefreshRejection, RefreshTokenStore},
    kv::{KvStore, MemoryKv, RedisKv},
};
use uuid::Uuid;

fn valkey_url() -> Option<String> {
    std::env::var("BLOG_TEST_VALKEY_URL")
        .or_else(|_| std::env::var("BLOG_VALKEY_URL"))
        .ok()
        .filter(|v| !v.trim().is_empty())
}

async fn redis_kv() -> RedisKv {
    let url = valkey_url().unwrap_or_else(|| {
        panic!(
            "缺少 BLOG_TEST_VALKEY_URL。请先 `make db-up`，然后：\n  \
             BLOG_TEST_VALKEY_URL=redis://127.0.0.1:6379/0 cargo test --test valkey_kv -- --ignored"
        )
    });
    let client = redis::Client::open(url).expect("valkey url");
    let conn = redis::aio::ConnectionManager::new(client)
        .await
        .expect("connect valkey");
    RedisKv::new(conn)
}

/// 每次测试用独立的键前缀，避免并行测试互相干扰。
fn prefix() -> String {
    format!("test:{}", Uuid::new_v4())
}

#[tokio::test]
#[ignore = "需要真实 Valkey；用 make test-integration 运行"]
async fn compare_exchange_preserves_expiry_and_take_is_atomic() {
    let kv = redis_kv().await;
    let key = format!("{}:attempts", prefix());
    kv.set_ex(&key, "5", Duration::from_millis(300))
        .await
        .unwrap();
    assert!(!kv.compare_exchange(&key, "6", "5").await.unwrap());
    let (first, second) = tokio::join!(
        kv.compare_exchange(&key, "5", "4"),
        kv.compare_exchange(&key, "5", "4")
    );
    assert_eq!(
        usize::from(first.unwrap()) + usize::from(second.unwrap()),
        1
    );
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(kv.get(&key).await.unwrap(), None);

    kv.set_ex(&key, "verified", Duration::from_secs(30))
        .await
        .unwrap();
    let (first, second) = tokio::join!(kv.take(&key), kv.take(&key));
    let mut taken = [first.unwrap(), second.unwrap()].into_iter().flatten();
    assert_eq!(taken.next().as_deref(), Some("verified"));
    assert_eq!(taken.next(), None);
}

// ===========================================================================
// 守卫：用 --ignored 跑却没配环境变量时必须失败，而不是静默通过
// ===========================================================================

#[tokio::test]
#[ignore = "需要真实 Valkey；用 make test-integration 运行"]
async fn guard_environment_is_configured() {
    assert!(
        valkey_url().is_some(),
        "用 --ignored 运行集成测试时必须提供 BLOG_TEST_VALKEY_URL"
    );
}

// ===========================================================================
// 基础操作：与 MemoryKv 逐一对照
// ===========================================================================

#[tokio::test]
#[ignore = "需要真实 Valkey；用 make test-integration 运行"]
async fn get_set_del_round_trip() {
    let kv = redis_kv().await;
    let key = format!("{}:basic", prefix());

    assert_eq!(kv.get(&key).await.unwrap(), None, "不存在的键应返回 None");

    kv.set_ex(&key, "hello", Duration::from_secs(60))
        .await
        .unwrap();
    assert_eq!(kv.get(&key).await.unwrap(), Some("hello".to_owned()));

    kv.del(&key).await.unwrap();
    assert_eq!(kv.get(&key).await.unwrap(), None);
}

#[tokio::test]
#[ignore = "需要真实 Valkey；用 make test-integration 运行"]
async fn ttl_actually_expires() {
    let kv = redis_kv().await;
    let key = format!("{}:ttl", prefix());

    // 用 PX 毫秒级过期：秒级粒度太粗，短窗口（限流/CSRF 宽限）需要毫秒
    kv.set_ex(&key, "v", Duration::from_millis(200))
        .await
        .unwrap();
    assert!(kv.get(&key).await.unwrap().is_some());

    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(kv.get(&key).await.unwrap(), None, "过期后应读不到");
}

#[tokio::test]
#[ignore = "需要真实 Valkey；用 make test-integration 运行"]
async fn sets_behave_like_the_memory_implementation() {
    let kv = redis_kv().await;
    let key = format!("{}:set", prefix());

    kv.set_add(&key, "x").await.unwrap();
    kv.set_add(&key, "x").await.unwrap(); // 幂等
    kv.set_add(&key, "y").await.unwrap();

    let mut members = kv.set_members(&key).await.unwrap();
    members.sort();
    assert_eq!(members, vec!["x".to_owned(), "y".to_owned()]);

    kv.set_remove(&key, "x").await.unwrap();
    kv.set_remove(&key, "x").await.unwrap(); // 幂等
    assert_eq!(kv.set_members(&key).await.unwrap(), vec!["y".to_owned()]);

    kv.set_clear(&key).await.unwrap();
    assert!(kv.set_members(&key).await.unwrap().is_empty());
}

/// Lua 脚本的关键性质：自增与「首次设定过期」必须原子，且后续自增**不得续期**。
///
/// 如果分开写成 INCRBY + EXPIRE 两条命令，中间崩溃会让计数器永久留下；
/// 如果无条件 PEXPIRE，计数器就永远不会过期，限流窗口形同虚设。
#[tokio::test]
#[ignore = "需要真实 Valkey；用 make test-integration 运行"]
async fn incr_by_is_atomic_and_does_not_refresh_ttl() {
    let kv = redis_kv().await;
    let key = format!("{}:incr", prefix());

    assert_eq!(
        kv.incr_by(&key, 1, Duration::from_millis(300))
            .await
            .unwrap(),
        1
    );
    tokio::time::sleep(Duration::from_millis(120)).await;

    // 第二次传入很长的 TTL —— 不应生效
    assert_eq!(
        kv.incr_by(&key, 1, Duration::from_secs(3600))
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        kv.incr_by(&key, 5, Duration::from_secs(3600))
            .await
            .unwrap(),
        7
    );

    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        kv.get(&key).await.unwrap(),
        None,
        "TTL 起点必须是首次写入，后续 INCRBY 不得续期"
    );
}

#[tokio::test]
#[ignore = "需要真实 Valkey；用 make test-integration 运行"]
async fn incr_by_handles_negative_delta() {
    let kv = redis_kv().await;
    let key = format!("{}:decr", prefix());

    assert_eq!(
        kv.incr_by(&key, 10, Duration::from_secs(60)).await.unwrap(),
        10
    );
    assert_eq!(
        kv.incr_by(&key, -3, Duration::from_secs(60)).await.unwrap(),
        7
    );
}

// ===========================================================================
// 刷新令牌：在真实 Valkey 上跑完整安全流程
// ===========================================================================

#[tokio::test]
#[ignore = "需要真实 Valkey；用 make test-integration 运行"]
async fn refresh_token_flow_on_real_valkey() {
    let kv: Arc<dyn KvStore> = Arc::new(redis_kv().await);
    let store = RefreshTokenStore::new(kv, Duration::from_secs(600));
    let user = format!("test-user-{}", Uuid::new_v4());

    // 1) 签发 + 轮换
    let first = store.issue(&user, 0).await.unwrap();
    let rotated = store.rotate(&user, &first.token).await.unwrap().unwrap();
    assert_eq!(rotated.replaced_token_id, first.token_id);
    assert_eq!(store.active_sessions(&user).await.unwrap(), 1);

    // 2) 旧令牌复用 → 必须被判定为泄露，并吊销全部会话
    let reuse = store.rotate(&user, &first.token).await.unwrap();
    assert_eq!(
        reuse.unwrap_err(),
        RefreshRejection::ReuseDetected {
            token_id: first.token_id.clone(),
            session_version: 0
        }
    );
    assert_eq!(store.active_sessions(&user).await.unwrap(), 0);

    // 3) 泄露处置后，原先合法的新令牌也必须失效
    assert!(
        store
            .rotate(&user, &rotated.issued.token)
            .await
            .unwrap()
            .is_err(),
        "复用检测触发后合法令牌也必须失效"
    );
}

#[tokio::test]
#[ignore = "需要真实 Valkey；用 make test-integration 运行"]
async fn logout_all_on_real_valkey() {
    let kv: Arc<dyn KvStore> = Arc::new(redis_kv().await);
    let store = RefreshTokenStore::new(kv, Duration::from_secs(600));
    let user = format!("test-user-{}", Uuid::new_v4());

    let a = store.issue(&user, 0).await.unwrap();
    let b = store.issue(&user, 0).await.unwrap();
    assert_eq!(store.active_sessions(&user).await.unwrap(), 2);

    assert_eq!(store.revoke_all(&user).await.unwrap(), 2);
    assert_eq!(store.active_sessions(&user).await.unwrap(), 0);

    for token in [&a.token, &b.token] {
        assert!(store.rotate(&user, token).await.unwrap().is_err());
    }
}

// ===========================================================================
// 行为一致性：同一组操作在 MemoryKv 与 RedisKv 上必须给出相同结果
// ===========================================================================

#[tokio::test]
#[ignore = "需要真实 Valkey；用 make test-integration 运行"]
async fn memory_and_redis_agree_on_observable_behaviour() {
    let redis = redis_kv().await;
    let memory = MemoryKv::new();
    let base = prefix();

    // ⚠️ 字符串与集合必须用**不同的键**。
    // Valkey 的键是有类型的：对字符串键执行 SADD 会报 WRONGTYPE，
    // 而 MemoryKv 把两者分开存放、不会报错。这个测试最初就是用一个键同时做两件事，
    // 才在真实 Valkey 上暴露出来——因此这里刻意分成 string_key / set_key。
    let string_key = format!("{base}:parity-string");
    let set_key = format!("{base}:parity-set");

    for kv in [&redis as &dyn KvStore, &memory as &dyn KvStore] {
        assert_eq!(kv.get(&string_key).await.unwrap(), None);
        assert!(kv.set_members(&set_key).await.unwrap().is_empty());
    }

    for kv in [&redis as &dyn KvStore, &memory as &dyn KvStore] {
        kv.set_ex(&string_key, "1", Duration::from_secs(60))
            .await
            .unwrap();
        assert_eq!(kv.get(&string_key).await.unwrap(), Some("1".to_owned()));
        assert_eq!(
            kv.incr_by(&string_key, 1, Duration::from_secs(60))
                .await
                .unwrap(),
            2
        );

        kv.set_add(&set_key, "m").await.unwrap();
        assert_eq!(
            kv.set_members(&set_key).await.unwrap(),
            vec!["m".to_owned()]
        );
        kv.set_remove(&set_key, "m").await.unwrap();
        assert!(kv.set_members(&set_key).await.unwrap().is_empty());
        kv.set_clear(&set_key).await.unwrap();

        kv.del(&string_key).await.unwrap();
        assert_eq!(kv.get(&string_key).await.unwrap(), None);
    }
}

#[tokio::test]
#[ignore = "requires Valkey"]
async fn simultaneous_rotations_issue_only_one_successor() {
    let store = Arc::new(RefreshTokenStore::new(
        Arc::new(redis_kv().await),
        Duration::from_secs(120),
    ));
    let user = prefix();
    let first = store.issue(&user, 0).await.unwrap();
    let start = Arc::new(tokio::sync::Barrier::new(20));
    let mut jobs = tokio::task::JoinSet::new();
    for _ in 0..20 {
        let (store, user, token, start) = (
            store.clone(),
            user.clone(),
            first.token.clone(),
            start.clone(),
        );
        jobs.spawn(async move {
            start.wait().await;
            store.rotate(&user, &token).await.unwrap()
        });
    }
    let mut successes = 0;
    while let Some(result) = jobs.join_next().await {
        if result.unwrap().is_ok() {
            successes += 1;
        }
    }
    assert_eq!(successes, 1);
    assert_eq!(store.active_sessions(&user).await.unwrap(), 0);
}
