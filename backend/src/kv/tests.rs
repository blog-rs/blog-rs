use super::*;

#[tokio::test]
async fn memory_kv_get_set_del() {
    let kv = MemoryKv::new();
    assert_eq!(kv.get("a").await.unwrap(), None);

    kv.set_ex("a", "1", Duration::from_secs(60)).await.unwrap();
    assert_eq!(kv.get("a").await.unwrap(), Some("1".to_owned()));

    kv.del("a").await.unwrap();
    assert_eq!(kv.get("a").await.unwrap(), None);
}

#[tokio::test]
async fn memory_kv_expires() {
    let kv = MemoryKv::new();
    kv.set_ex("short", "v", Duration::from_millis(30))
        .await
        .unwrap();
    assert!(kv.get("short").await.unwrap().is_some());

    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(kv.get("short").await.unwrap(), None, "过期后应读不到");
}

#[tokio::test]
async fn memory_kv_sets_are_idempotent() {
    let kv = MemoryKv::new();
    kv.set_add("s", "x").await.unwrap();
    kv.set_add("s", "x").await.unwrap();
    kv.set_add("s", "y").await.unwrap();
    assert_eq!(kv.set_members("s").await.unwrap().len(), 2);

    kv.set_remove("s", "x").await.unwrap();
    kv.set_remove("s", "x").await.unwrap(); // 幂等
    assert_eq!(kv.set_members("s").await.unwrap(), vec!["y".to_owned()]);

    kv.set_clear("s").await.unwrap();
    assert!(kv.set_members("s").await.unwrap().is_empty());
}

#[tokio::test]
async fn memory_kv_incr_by_matches_valkey_semantics() {
    let kv = MemoryKv::new();
    assert_eq!(
        kv.incr_by("c", 1, Duration::from_secs(60)).await.unwrap(),
        1
    );
    assert_eq!(
        kv.incr_by("c", 1, Duration::from_secs(60)).await.unwrap(),
        2
    );
    assert_eq!(
        kv.incr_by("c", 5, Duration::from_secs(60)).await.unwrap(),
        7
    );

    // 首次写入设定的过期时间不应被后续自增刷新。
    // 注意必须用**短 TTL** 才能验证这一点：TTL 是"从第一次写入起算"的绝对值，
    // 如果第二次自增把它重置了，键就会活得更久。
    let kv2 = MemoryKv::new();
    assert_eq!(
        kv2.incr_by("t", 1, Duration::from_millis(120))
            .await
            .unwrap(),
        1
    );
    tokio::time::sleep(Duration::from_millis(70)).await;
    // 第二次自增传入更长的 TTL，但它**不应**生效
    assert_eq!(
        kv2.incr_by("t", 1, Duration::from_secs(600)).await.unwrap(),
        2
    );
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        kv2.get("t").await.unwrap(),
        None,
        "TTL 起点应是首次写入，后续 INCRBY 不得续期"
    );
}

#[tokio::test]
async fn memory_kv_ttl_starts_at_zero_for_missing_key() {
    let kv = MemoryKv::new();
    assert_eq!(
        kv.incr_by("new", 3, Duration::from_secs(60)).await.unwrap(),
        3
    );
}
