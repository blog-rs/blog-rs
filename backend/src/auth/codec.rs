//! 令牌编解码与随机数工具。
//!
//! * **十六进制**：refresh token / CSRF token 用 hex 表示（长度固定、大小写不敏感、无歧义）。
//! * **Base32（RFC 4648，无填充）**：bootstrap token 用它。规格书 §9.2 指定 Base32，
//!   因为人工转录时比 hex 短、且字母表排除了易混字符之外的歧义来源（大小写不敏感）。
//! * **随机数**：`rand::rng()` 的 `ThreadRng` 是 CSPRNG（ChaCha，由 OS 熵源播种），
//!   适合生成令牌。
//!
//! 这里刻意**没有**引入 base64 之类的依赖：hex 与 base32 都是一二十行、
//! 有明确规范且可以用测试向量验证的编码，不值得为它多背一个依赖的版本风险。

use rand::RngExt as _;
use subtle::ConstantTimeEq as _;

/// 生成 `N` 字节密码学安全随机数。
#[must_use]
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    rand::rng().fill(&mut buf[..]);
    buf
}

/// 生成一个随机令牌，返回 `(hex 表示, 原始字节)`。
///
/// hex 长度是字节数的两倍，便于做固定长度校验。
#[must_use]
pub fn random_token<const N: usize>() -> (String, [u8; N]) {
    let bytes = random_bytes::<N>();
    (to_hex(&bytes), bytes)
}

/// 字节 → 小写十六进制。
#[must_use]
pub fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// 小写十六进制 → 字节。非法输入（奇数长度或非 hex 字符）返回 `None`。
#[must_use]
pub fn from_hex(raw: &str) -> Option<Vec<u8>> {
    if !raw.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(raw.len() / 2);
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let hi = hex_value(bytes[i])?;
        let lo = hex_value(bytes[i + 1])?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Some(out)
}

const fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// RFC 4648 Base32 字母表（无填充，解码时大小写不敏感）。
const BASE32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// 字节 → Base32（RFC 4648，**不带** `=` 填充）。
#[must_use]
pub fn to_base32(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;

    for byte in bytes {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            let index = ((buffer >> bits) & 0x1f) as usize;
            out.push(BASE32_ALPHABET[index] as char);
        }
    }

    // 末尾不足 5 位的部分左侧补零后输出（不使用填充字符）
    if bits > 0 {
        let index = ((buffer << (5 - bits)) & 0x1f) as usize;
        out.push(BASE32_ALPHABET[index] as char);
    }

    out
}

/// Base32 → 字节。大小写不敏感；接受可选的 `=` 填充；非法字符返回 `None`。
#[must_use]
pub fn from_base32(raw: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(raw.len() * 5 / 8);
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;

    for ch in raw.chars() {
        if ch == '=' {
            break;
        }
        let upper = ch.to_ascii_uppercase() as u8;
        let value = BASE32_ALPHABET
            .iter()
            .position(|c| *c == upper)
            .map(|p| p as u32)?;

        buffer = (buffer << 5) | value;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xff) as u8);
        }
    }

    Some(out)
}

/// 常量时间字节比较，避免通过响应时间侧信道推断令牌内容。
///
/// 长度不同直接返回 `false`：长度本身不是秘密（令牌长度是固定的）。
#[must_use]
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    bool::from(a.ct_eq(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip() {
        let bytes = [0x00u8, 0x0f, 0x10, 0xff, 0xa5];
        let hex = to_hex(&bytes);
        assert_eq!(hex, "000f10ffa5");
        assert_eq!(from_hex(&hex).unwrap(), bytes);

        // 大小写都要能解
        assert_eq!(from_hex("000F10FFA5").unwrap(), bytes);
    }

    #[test]
    fn hex_rejects_malformed_input() {
        assert!(from_hex("abc").is_none(), "奇数长度必须被拒");
        assert!(from_hex("zz").is_none(), "非 hex 字符必须被拒");
        assert!(from_hex("0g").is_none());
        assert_eq!(from_hex("").unwrap(), Vec::<u8>::new());
    }

    /// Base32 用 RFC 4648 的官方测试向量验证。
    ///
    /// 这些向量是规范里给出的，比"自己写一遍再自己验一遍"可靠得多。
    #[test]
    fn base32_matches_rfc4648_vectors() {
        let vectors: &[(&[u8], &str)] = &[
            (b"", ""),
            (b"f", "MY"),
            (b"fo", "MZXQ"),
            (b"foo", "MZXW6"),
            (b"foob", "MZXW6YQ"),
            (b"fooba", "MZXW6YTB"),
            (b"foobar", "MZXW6YTBOI"),
        ];

        for (input, expected) in vectors {
            assert_eq!(&to_base32(input), expected, "编码 {input:?} 不符");
            assert_eq!(
                &from_base32(expected).unwrap(),
                input,
                "解码 {expected} 不符"
            );
        }
    }

    #[test]
    fn base32_is_case_insensitive_and_accepts_padding() {
        let upper = from_base32("MZXW6YTBOI").unwrap();
        let lower = from_base32("mzxw6ytboi").unwrap();
        let padded = from_base32("MZXW6YTBOI==").unwrap();
        assert_eq!(upper, b"foobar");
        assert_eq!(lower, b"foobar");
        assert_eq!(padded, b"foobar");
    }

    #[test]
    fn base32_rejects_invalid_characters() {
        // 0/1/8/9 不在 Base32 字母表里（这正是选它做人工转录令牌的原因）
        assert!(from_base32("0189").is_none());
        assert!(from_base32("MZXW6!").is_none());
    }

    #[test]
    fn random_tokens_are_unique_and_fixed_length() {
        let (a, a_bytes) = random_token::<32>();
        let (b, _) = random_token::<32>();

        assert_ne!(a, b, "两次随机令牌不应相同");
        assert_eq!(a.len(), 64);
        assert_eq!(a_bytes.len(), 32);
        assert_eq!(from_hex(&a).unwrap().len(), 32);
    }

    #[test]
    fn random_bytes_fills_the_whole_buffer() {
        // 极低概率的假阴性：全零的 32 字节数组
        let bytes = random_bytes::<32>();
        assert!(bytes.iter().any(|b| *b != 0));
    }

    #[test]
    fn constant_time_eq_matches_equality() {
        assert!(constant_time_eq(b"token", b"token"));
        assert!(!constant_time_eq(b"token", b"toke"));
        assert!(!constant_time_eq(b"token", b"toker"));
        assert!(!constant_time_eq(b"", b"x"));
        assert!(constant_time_eq(b"", b""));
    }
}
