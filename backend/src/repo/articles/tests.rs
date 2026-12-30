use super::*;

#[test]
fn cursor_round_trips() {
    let id = Uuid::new_v4();
    let cursor = Cursor {
        key: 1_700_000_000_123_456,
        id,
    };
    let encoded = cursor.encode();
    assert_eq!(encoded.len(), 48, "16 位 hex 键 + 32 位简单 uuid");
    assert_eq!(Cursor::decode(&encoded), Some(cursor));
}

#[test]
fn cursor_from_timestamp_uses_micros() {
    let at = jiff::Timestamp::new(1_700_000_000, 123_456_000).unwrap();
    let id = Uuid::new_v4();
    let cursor = Cursor::from_timestamp(at.into(), id);
    assert_eq!(cursor.key, at.as_microsecond());
    assert_eq!(Cursor::decode(&cursor.encode()), Some(cursor));
}

#[test]
fn cursor_rejects_malformed_input_instead_of_silently_restarting() {
    // 关键性质：畸形游标必须返回 None 让上层报 422。
    // 如果这里静默接受，前端翻页会莫名其妙跳回第一页 —— 那种 bug 极难排查。
    for bad in [
        "",
        "short",
        &"a".repeat(47),
        &"a".repeat(49),
        &format!("{}界{}", "a".repeat(15), "a".repeat(30)),
        // 长度对但 uuid 部分不是合法 uuid
        &format!("{:016x}{}", 1i64, "z".repeat(32)),
        // 长度对但键部分不是合法 hex
        &format!("{}00000000000000000000000000000000", "g".repeat(16)),
    ] {
        assert!(Cursor::decode(bad).is_none(), "{bad} 不该被接受");
    }
}

#[test]
fn negative_cursor_key_round_trips() {
    // 排序键在 view_count 场景不会是负数，但时间戳在 1970 之前会是；
    // 编码必须能处理负数，否则将来加时间范围过滤时会静默出错
    let cursor = Cursor {
        key: -1,
        id: Uuid::new_v4(),
    };
    assert_eq!(Cursor::decode(&cursor.encode()), Some(cursor));
}

#[test]
fn sort_only_accepts_the_whitelist() {
    // 排序白名单：任何白名单之外的输入都必须被拒（上层返回 422）。
    // 这是"禁止把排序字段拼进 SQL"的第一道闸门。
    for allowed in [
        "published_at:desc",
        "created_at:desc",
        "updated_at:desc",
        "view_count:desc",
    ] {
        let parsed = ArticleSort::parse(allowed).unwrap();
        assert_eq!(parsed.as_str(), allowed, "往返必须一致");
    }
    for rejected in [
        "",
        "id",
        "published_at",
        "published_at asc",
        "published_at:desc; DROP TABLE users",
        "1",
        "view_count:desc, (SELECT 1)",
        "PUBLISHED_AT:DESC",
    ] {
        assert!(
            ArticleSort::parse(rejected).is_none(),
            "{rejected} 不该被接受"
        );
    }
    assert_eq!(ArticleSort::default(), ArticleSort::PublishedAtDesc);
}

#[test]
fn visibility_follows_the_state_machine() {
    let now = jiff::Timestamp::now();
    let mut article = ArticleRow {
        id: Uuid::new_v4(),
        slug: "s".into(),
        title: "t".into(),
        summary: None,
        content_md: Some(String::new()),
        reading_minutes: 1,
        locale: "zh-CN".to_owned(),
        category_id: None,
        author_id: Uuid::new_v4(),
        status: "draft".into(),
        published_at: None,
        publish_at: None,
        view_count: 0,
        allow_comment: true,
        require_comment_approval: "inherit".into(),
        created_at: now.into(),
        updated_at: now.into(),
        read_at: now.into(),
    };

    // 草稿：不可见
    assert!(!article.is_publicly_visible());
    assert!(article.is_unpublished());

    // 已发布且时间已到：可见
    article.status = "published".into();
    article.published_at = Some((now - jiff::SignedDuration::from_mins(1)).into());
    assert!(article.is_publicly_visible());
    assert!(!article.is_unpublished());

    // 已发布但发布时间在未来（数据异常）：不可见
    article.published_at = Some((now + jiff::SignedDuration::from_mins(1)).into());
    assert!(!article.is_publicly_visible());

    // 定时且已到点：**可见** —— 调度器可能有几十秒延迟，
    // 不能因为调度没跑就让文章"消失"
    article.status = "scheduled".into();
    article.published_at = None;
    article.publish_at = Some((now - jiff::SignedDuration::from_secs(1)).into());
    assert!(article.is_publicly_visible());
    assert!(article.is_unpublished());

    // 定时但未到点：不可见
    article.publish_at = Some((now + jiff::SignedDuration::from_hours(1)).into());
    assert!(!article.is_publicly_visible());

    // 已归档：公开可见性由 published_at 决定（保留原发布时间）
    article.status = "archived".into();
    article.publish_at = None;
    article.published_at = Some((now - jiff::SignedDuration::from_hours(24)).into());
    assert!(!article.is_publicly_visible(), "归档内容不再公开可见");
}
