use super::*;

const SECRET: &[u8] = b"a-test-secret-that-is-long-enough-32";

fn issuer(ttl: Duration) -> TokenIssuer {
    TokenIssuer::new(SECRET, ttl, "blog-backend", "blog-frontend").expect("issuer")
}

#[test]
fn round_trip() {
    let iss = issuer(Duration::from_secs(900));
    let (token, claims) = iss.issue("user-123", "author", 7).unwrap();
    let parsed = iss.verify(&token).unwrap();

    assert_eq!(parsed, claims);
    assert_eq!(parsed.sub, "user-123");
    assert_eq!(parsed.grp, "author");
    assert_eq!(parsed.sv, 7);
    assert_eq!(parsed.iss, "blog-backend");
    assert_eq!(parsed.aud, "blog-frontend");
    assert_eq!(parsed.exp - parsed.iat, 900);
    assert!(!parsed.jti.is_empty(), "jti 不能为空");
}

#[test]
fn legacy_token_without_session_version_reads_as_zero() {
    let now = get_current_timestamp() as i64;
    let payload = serde_json::json!({
        "sub": "user-legacy",
        "grp": "reader",
        "jti": "legacy-jti",
        "iat": now,
        "exp": now + 60,
        "iss": "blog-backend",
        "aud": "blog-frontend",
    });
    let token = encode(
        &Header::new(Algorithm::HS256),
        &payload,
        &EncodingKey::from_secret(SECRET),
    )
    .unwrap();
    let parsed = issuer(Duration::from_secs(900)).verify(&token).unwrap();
    assert_eq!(parsed.sv, 0);
}

#[test]
fn ttl_over_limit_is_rejected() {
    // 规格书：access token 有效期 ≤ 15 分钟
    let err = TokenIssuer::new(SECRET, Duration::from_secs(901), "i", "a").unwrap_err();
    assert!(matches!(err, TokenError::TtlTooLong { .. }));
    // 边界值 900 秒可用
    assert!(TokenIssuer::new(SECRET, Duration::from_secs(900), "i", "a").is_ok());
}

#[test]
fn short_secret_is_rejected() {
    let err = TokenIssuer::new(b"too-short", Duration::from_secs(60), "i", "a").unwrap_err();
    assert!(matches!(err, TokenError::SecretTooShort(9)));
}

#[test]
fn tampered_signature_is_rejected() {
    let iss = issuer(Duration::from_secs(900));
    let (token, _) = iss.issue("user-1", "reader", 0).unwrap();

    // 改掉签名部分的**第一个**字符。
    // 注意不能改最后一个字符：base64url 无填充时末位字符含被丢弃的填充位，
    // 改成某些值会解码出完全相同的字节，于是"篡改"其实没发生，测试会假通过。
    let mut parts: Vec<&str> = token.split('.').collect();
    assert_eq!(parts.len(), 3, "JWT 应当是三段式");
    let tampered_signature = {
        let sig = parts[2];
        let mut chars: Vec<char> = sig.chars().collect();
        chars[0] = if chars[0] == 'A' { 'B' } else { 'A' };
        chars.into_iter().collect::<String>()
    };
    parts[2] = &tampered_signature;
    let tampered = parts.join(".");

    let err = iss.verify(&tampered).unwrap_err();
    assert!(matches!(
        err,
        TokenError::Rejected {
            kind: TokenRejection::InvalidSignature
        }
    ));
}

#[test]
fn token_signed_with_another_secret_is_rejected() {
    let a = TokenIssuer::new(
        b"secret-number-one-that-is-long-enough",
        Duration::from_secs(60),
        "i",
        "a",
    )
    .unwrap();
    let b = TokenIssuer::new(
        b"secret-number-two-that-is-long-enough",
        Duration::from_secs(60),
        "i",
        "a",
    )
    .unwrap();

    let (token, _) = a.issue("u", "reader", 0).unwrap();
    assert!(b.verify(&token).is_err());
}

/// 算法混淆攻击：把 header 改成 `alg: none` 并把签名清空。
/// 这是 JWT 最经典的漏洞，必须被拒。
#[test]
fn alg_none_is_rejected() {
    use jsonwebtoken::dangerous::insecure_decode;

    let iss = issuer(Duration::from_secs(900));
    let (token, _) = iss.issue("user-1", "reader", 0).unwrap();

    // 取原始 claims 重新拼一个 alg=none 的令牌
    let claims = insecure_decode::<AccessClaims>(&token).unwrap().claims;
    let header = serde_json::json!({ "alg": "none", "typ": "JWT" });
    let encode_b64 = |bytes: &[u8]| base64url(bytes);
    let header_b64 = encode_b64(header.to_string().as_bytes());
    let payload_b64 = encode_b64(serde_json::to_string(&claims).unwrap().as_bytes());
    let none_token = format!("{header_b64}.{payload_b64}.");

    let err = iss.verify(&none_token).unwrap_err();
    assert!(
        matches!(err, TokenError::Rejected { .. }),
        "alg=none 的令牌竟然通过了校验: {err:?}"
    );
}

/// 极简 base64url 编码，仅用于测试里手工拼 JWT。
fn base64url(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in input.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        }
    }
    out
}

#[test]
fn wrong_issuer_or_audience_is_rejected() {
    let claims_issuer = TokenIssuer::new(
        SECRET,
        Duration::from_secs(60),
        "someone-else",
        "blog-frontend",
    )
    .unwrap();
    let (token, _) = claims_issuer.issue("u", "reader", 0).unwrap();

    let expecting = issuer(Duration::from_secs(900));
    assert!(matches!(
        expecting.verify(&token).unwrap_err(),
        TokenError::Rejected {
            kind: TokenRejection::Invalid
        }
    ));

    let claims_audience = TokenIssuer::new(
        SECRET,
        Duration::from_secs(60),
        "blog-backend",
        "another-app",
    )
    .unwrap();
    let (token2, _) = claims_audience.issue("u", "reader", 0).unwrap();
    assert!(expecting.verify(&token2).is_err());
}

#[test]
fn expired_token_is_rejected() {
    // 直接用 jsonwebtoken 编一个已过期的令牌（TTL 无法配置为负数，所以手工构造）
    let now = get_current_timestamp() as i64;
    let claims = AccessClaims {
        sub: "u".into(),
        grp: "reader".into(),
        sv: 0,
        jti: "j".into(),
        iat: now - 1000,
        exp: now - 500,
        iss: "blog-backend".into(),
        aud: "blog-frontend".into(),
    };
    let token = encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(SECRET),
    )
    .unwrap();

    assert!(matches!(
        issuer(Duration::from_secs(900)).verify(&token).unwrap_err(),
        TokenError::Rejected {
            kind: TokenRejection::Expired
        }
    ));
}

/// `iat` 在未来的令牌必须被拒：签名、issuer、audience、exp 全部合法也不放行。
#[test]
fn token_issued_in_the_future_is_rejected() {
    let now = get_current_timestamp() as i64;
    let claims = AccessClaims {
        sub: "u".into(),
        grp: "reader".into(),
        sv: 0,
        jti: "j".into(),
        iat: now + 600,
        exp: now + 1500,
        iss: "blog-backend".into(),
        aud: "blog-frontend".into(),
    };
    let token = encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(SECRET),
    )
    .unwrap();

    assert!(matches!(
        issuer(Duration::from_secs(900)).verify(&token).unwrap_err(),
        TokenError::Rejected {
            kind: TokenRejection::NotYetValid
        }
    ));
}

/// 容忍范围内的时钟漂移（≤ 5 秒）不应当造成 401。
#[test]
fn small_clock_skew_is_tolerated() {
    let now = get_current_timestamp() as i64;
    let claims = AccessClaims {
        sub: "u".into(),
        grp: "reader".into(),
        sv: 0,
        jti: "j".into(),
        iat: now + 3,
        exp: now + 903,
        iss: "blog-backend".into(),
        aud: "blog-frontend".into(),
    };
    let token = encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(SECRET),
    )
    .unwrap();

    assert!(issuer(Duration::from_secs(900)).verify(&token).is_ok());
}

#[test]
fn missing_required_claim_is_rejected() {
    // 缺 iss/aud
    #[derive(serde::Serialize)]
    struct Partial {
        sub: String,
        iat: i64,
        exp: i64,
    }
    let now = get_current_timestamp() as i64;
    let token = encode(
        &Header::new(Algorithm::HS256),
        &Partial {
            sub: "u".into(),
            iat: now,
            exp: now + 300,
        },
        &EncodingKey::from_secret(SECRET),
    )
    .unwrap();

    assert!(issuer(Duration::from_secs(900)).verify(&token).is_err());
}

#[test]
fn garbage_input_is_rejected_without_panicking() {
    let iss = issuer(Duration::from_secs(900));
    for bad in ["", "not.a.token", "a.b.c", "...."] {
        assert!(iss.verify(bad).is_err(), "{bad} 不应通过校验");
    }
}

#[test]
fn debug_output_does_not_leak_the_secret() {
    let iss = issuer(Duration::from_secs(900));
    let rendered = format!("{iss:?}");
    assert!(!rendered.contains("a-test-secret"));
}
