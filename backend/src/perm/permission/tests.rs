use super::*;

fn mask(raw: &str) -> Mask {
    Mask::parse_hex(raw).expect("valid mask")
}

fn permissions(
    post_own: &str,
    post_other: &str,
    comment_own: &str,
    comment_other: &str,
) -> Permissions {
    Permissions {
        post: Scoped {
            own: mask(post_own),
            other: mask(post_other),
        },
        comment: Scoped {
            own: mask(comment_own),
            other: mask(comment_other),
        },
    }
}

fn user(id: u128) -> Uuid {
    Uuid::from_u128(id)
}

#[test]
fn parses_single_hex_digit_case_insensitively() {
    assert_eq!(mask("1"), Mask::READ);
    assert_eq!(mask("3"), Mask(3));
    assert_eq!(mask("7"), Mask(7));
    assert_eq!(mask("f"), Mask::ALL);
    assert_eq!(mask("F").to_hex(), "F");
    assert_eq!(Mask::NONE.to_hex(), "0");
}

#[test]
fn rejects_invalid_masks() {
    for raw in ["", "10", "G", "-1", "1.0", " 1 2 "] {
        assert!(Mask::parse_hex(raw).is_none(), "{raw:?} 不应被接受");
    }
}

#[test]
fn serializes_as_uppercase_hex_and_rejects_unknown_keys() {
    let parsed: Permissions = serde_json::from_str(
        r#"{"post":{"own":"f","other":"1"},"comment":{"own":"3","other":"1"}}"#,
    )
    .expect("valid permissions");
    assert_eq!(parsed.post.own, Mask::ALL);
    let json = serde_json::to_string(&parsed).expect("serialize");
    assert!(json.contains("\"own\":\"F\""));
    assert!(json.contains("\"own\":\"3\""));

    let typo = serde_json::from_str::<Permissions>(
        r#"{"post":{"own":"F","other":"1"},"media":{"own":"F","other":"F"}}"#,
    );
    assert!(typo.is_err(), "未知资源键应被拒绝");

    let bad = serde_json::from_str::<Permissions>(
        r#"{"post":{"own":"10","other":"1"},"comment":{"own":"F","other":"1"}}"#,
    );
    assert!(bad.is_err(), "超过 F 的掩码应被拒绝");
}

#[test]
fn own_and_other_scopes_are_separate() {
    let principal = Principal::new(user(1), false, permissions("F", "1", "F", "1"));

    assert_eq!(
        principal.can(Resource::Post, Action::Delete, user(1)),
        Decision::Allow
    );
    assert!(
        principal
            .can(Resource::Post, Action::Delete, user(2))
            .is_deny()
    );
    assert_eq!(
        principal.can(Resource::Post, Action::Read, user(2)),
        Decision::Allow
    );
}

#[test]
fn create_requires_own_create_bit() {
    let reader = Principal::new(user(1), false, Permissions::read_only());
    assert!(reader.can_create(Resource::Post).is_deny());
    assert!(reader.can_create(Resource::Comment).is_deny());

    let commenter = Principal::new(user(1), false, permissions("1", "1", "3", "1"));
    assert!(commenter.can_create(Resource::Post).is_deny());
    assert_eq!(commenter.can_create(Resource::Comment), Decision::Allow);
}

#[test]
fn commenting_others_content_requires_other_read() {
    // 能建评论，但读不到他人文章 → 拒绝
    let blind = Principal::new(user(1), false, permissions("1", "0", "3", "0"));
    assert!(blind.can_create_comment(user(2), None).is_deny());

    // 能读他人文章 → 允许评论
    let reader = Principal::new(user(1), false, permissions("1", "1", "3", "0"));
    assert_eq!(reader.can_create_comment(user(2), None), Decision::Allow);

    // 回复他人评论还要求 comment:other 的读位
    assert!(reader.can_create_comment(user(2), Some(user(3))).is_deny());
    let with_reply = Principal::new(user(1), false, permissions("1", "1", "3", "1"));
    assert_eq!(
        with_reply.can_create_comment(user(2), Some(user(3))),
        Decision::Allow
    );

    // 自己的文章/自己的评论不需要 other 读位
    assert_eq!(
        blind.can_create_comment(user(1), Some(user(1))),
        Decision::Allow
    );
}

#[test]
fn admin_bypasses_content_bits() {
    let admin = Principal::new(user(1), true, Permissions::default());
    assert_eq!(
        admin.can(Resource::Post, Action::Delete, user(2)),
        Decision::Allow
    );
    assert_eq!(
        admin.can_create_comment(user(2), Some(user(3))),
        Decision::Allow
    );
    assert!(admin.can_view_non_public(Resource::Post, user(2)));
}

#[test]
fn only_editors_can_read_other_unpublished_posts() {
    let reader = Principal::new(user(1), false, Permissions::read_only());
    assert!(reader.can_view_non_public(Resource::Post, user(1)));
    assert!(!reader.can_view_non_public(Resource::Post, user(2)));
    let editor = Principal::new(user(1), false, permissions("1", "4", "1", "1"));
    assert!(editor.can_view_non_public(Resource::Post, user(2)));

    let blind = Principal::new(user(1), false, permissions("0", "0", "0", "0"));
    assert!(!blind.can_view_non_public(Resource::Post, user(1)));
    assert!(!blind.can_view_non_public(Resource::Post, user(2)));
}
