use super::*;

/// 每个测试用独立的临时目录，避免并行测试互相干扰。
fn temp_store(rotate_every: Duration) -> (BootstrapTokenStore, PathBuf) {
    let dir = std::env::temp_dir().join(format!("blog-bootstrap-test-{}", uuid::Uuid::new_v4()));
    let path = dir.join("bootstrap-token");
    (
        BootstrapTokenStore::new(path.clone(), rotate_every, false),
        dir,
    )
}

#[test]
fn generated_token_is_base32_and_encodes_32_bytes() {
    let token = BootstrapTokenStore::generate();

    // 32 字节 → ceil(32*8/5) = 52 个 Base32 字符
    assert_eq!(token.len(), 52, "令牌长度不符: {token}");
    assert!(
        token
            .chars()
            .all(|c| c.is_ascii_uppercase() || ('2'..='7').contains(&c)),
        "令牌含非 Base32 字符: {token}"
    );

    // 解码回来必须恰好 32 字节（规格书要求 32 字节 CSPRNG）
    let decoded = codec::from_base32(&token).expect("base32 解码");
    assert_eq!(decoded.len(), TOKEN_BYTES);
}

#[test]
fn tokens_are_unique() {
    let a = BootstrapTokenStore::generate();
    let b = BootstrapTokenStore::generate();
    assert_ne!(a, b);
}

#[test]
fn rotate_writes_file_with_0600_permissions() {
    let (store, dir) = temp_store(Duration::from_secs(300));
    let token = store.rotate().expect("rotate");

    let written = read_token_file(store.token_file()).expect("read back");
    assert_eq!(written, token, "文件内容应与当前令牌一致");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(store.token_file())
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "令牌文件权限必须是 0600，实际是 {mode:o}");
    }

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn verify_accepts_only_the_current_token() {
    let (store, dir) = temp_store(Duration::from_secs(300));

    // 还没轮转过 → 任何令牌都不通过
    assert!(!store.verify("anything"));

    let first = store.rotate().unwrap();
    assert!(store.verify(&first));

    let second = store.rotate().unwrap();
    assert_ne!(first, second);
    assert!(store.verify(&second), "新令牌应有效");
    assert!(
        !store.verify(&first),
        "轮转后旧令牌必须**立即**失效（规格书 §9.2）"
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn expired_round_is_rejected_even_without_rotation() {
    // 用较宽裕的短周期：既不依赖后台任务，又避免并发测试拖慢调度导致误判过期
    let (store, dir) = temp_store(Duration::from_millis(500));
    let token = store.rotate().unwrap();
    assert!(store.verify(&token));

    std::thread::sleep(Duration::from_millis(600));
    assert!(
        !store.verify(&token),
        "超过轮转周期后，即使轮转任务没跑，旧令牌也必须失效"
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn complete_invalidates_token_and_removes_file() {
    let (store, dir) = temp_store(Duration::from_secs(300));
    let token = store.rotate().unwrap();
    assert!(store.token_file().exists());

    store.complete().expect("complete");

    assert!(store.is_completed());
    assert!(!store.token_file().exists(), "完成后应删除令牌文件");
    assert!(!store.verify(&token), "完成后令牌必须永久失效");
    assert!(store.current().is_none());

    assert!(
        store.rotate().is_err(),
        "a late tick must not issue a fresh token"
    );
    assert!(!store.token_file().exists());

    // 重复 complete 是幂等的（文件已不在）
    assert!(store.complete().is_ok());

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn write_creates_missing_parent_directory() {
    let dir = std::env::temp_dir().join(format!("blog-bootstrap-nested-{}", uuid::Uuid::new_v4()));
    let path = dir.join("a").join("b").join("token");

    write_token_file(&path, "TOKEN").expect("write into nested dir");
    assert_eq!(read_token_file(&path).unwrap(), "TOKEN");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn write_leaves_no_temp_file_behind() {
    let (store, dir) = temp_store(Duration::from_secs(300));
    store.rotate().unwrap();

    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".tmp."))
        .collect();

    assert!(
        leftovers.is_empty(),
        "原子写不应留下临时文件: {leftovers:?}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn write_is_atomic_within_the_same_directory() {
    // 原子性依赖"临时文件与目标在同一目录"，这样 rename 才是同一文件系统的原子操作。
    // 这里通过"目标目录里没有跨目录残留"来间接断言这一点。
    let (store, dir) = temp_store(Duration::from_secs(300));
    store.rotate().unwrap();

    let entries: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        entries,
        vec!["bootstrap-token".to_owned()],
        "目录里应只有令牌文件"
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn background_rotation_keeps_file_fresh_and_stops_on_completion() {
    let dir = std::env::temp_dir().join(format!("blog-bootstrap-bg-{}", uuid::Uuid::new_v4()));
    let path = dir.join("bootstrap-token");
    let store = Arc::new(BootstrapTokenStore::new(
        path,
        Duration::from_millis(60),
        false,
    ));

    let handle = spawn_rotation(Arc::clone(&store));

    // 等首轮写完
    tokio::time::sleep(Duration::from_millis(40)).await;
    let first = read_token_file(store.token_file()).expect("first round written");

    // 等到至少轮转过一次
    tokio::time::sleep(Duration::from_millis(120)).await;
    let second = read_token_file(store.token_file()).expect("rotated");
    assert_ne!(first, second, "后台任务应完成轮转并刷新文件");

    // 完成初始化后任务应自行退出
    store.complete().expect("complete");
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(handle.is_finished(), "初始化完成后轮转任务应退出");
    assert!(!store.token_file().exists());

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn debug_output_does_not_leak_the_token() {
    let (store, dir) = temp_store(Duration::from_secs(300));
    let token = store.rotate().unwrap();
    let rendered = format!("{store:?}");
    assert!(!rendered.contains(&token), "Debug 输出泄露了令牌");
    assert!(rendered.contains("has_active_round"));

    let _ = std::fs::remove_dir_all(dir);
}
