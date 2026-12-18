//! TOTP（RFC 6238）与 Base32。
//!
//! 算法固定为 HMAC-SHA1、6 位、30 秒，允许前后各 1 个时间步。
//! SHA1 与 HMAC 写在本文件里，避免再引入一个只为这一个用途的加密 crate。

use sha2::{Digest, Sha256};

/// 生成 20 字节的 TOTP 密钥。
#[must_use]
pub fn random_secret() -> [u8; 20] {
    crate::auth::codec::random_bytes()
}

/// 当前时间的验证码，以及前后一个窗口。
#[must_use]
pub fn accept(secret: &[u8], code: &str, now_unix: u64) -> bool {
    let code = code.trim();
    if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    let Ok(presented) = code.parse::<u32>() else {
        return false;
    };
    let step = now_unix / 30;
    let mut matched = false;
    for counter in step.saturating_sub(1)..=step.saturating_add(1) {
        matched |= crate::auth::codec::constant_time_eq(
            &hotp(secret, counter).to_be_bytes(),
            &presented.to_be_bytes(),
        );
    }
    matched
}

/// 构造 otpauth URI。密钥以 Base32 放入查询串。
#[must_use]
pub fn otpauth_uri(issuer: &str, account: &str, secret: &[u8]) -> String {
    let secret_b32 = crate::auth::codec::to_base32(secret);
    format!(
        "otpauth://totp/{}:{}?secret={}&issuer={}&algorithm=SHA1&digits=6&period=30",
        url_escape(issuer),
        url_escape(account),
        secret_b32,
        url_escape(issuer),
    )
}

/// HOTP 的 6 位动态码。
#[must_use]
pub fn hotp(secret: &[u8], counter: u64) -> u32 {
    let mac = hmac_sha1(secret, &counter.to_be_bytes());
    let offset = (mac[19] & 0x0f) as usize;
    let bin = u32::from_be_bytes([
        mac[offset] & 0x7f,
        mac[offset + 1],
        mac[offset + 2],
        mac[offset + 3],
    ]);
    bin % 1_000_000
}

fn hmac_sha1(key: &[u8], message: &[u8]) -> [u8; 20] {
    let mut key_block = [0u8; 64];
    if key.len() > 64 {
        key_block[..20].copy_from_slice(&sha1(key));
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }
    let mut inner = Vec::with_capacity(64 + message.len());
    inner.extend_from_slice(&ipad);
    inner.extend_from_slice(message);
    let inner_hash = sha1(&inner);
    let mut outer = Vec::with_capacity(84);
    outer.extend_from_slice(&opad);
    outer.extend_from_slice(&inner_hash);
    sha1(&outer)
}

#[allow(clippy::needless_range_loop)]
fn sha1(message: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let bit_len = (message.len() as u64) * 8;
    let mut data = message.to_vec();
    data.push(0x80);
    while (data.len() % 64) != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in data.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(chunk[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4]));
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let mut a = h[0];
        let mut b = h[1];
        let mut c = h[2];
        let mut d = h[3];
        let mut e = h[4];
        for i in 0..80 {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(w[i]);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn url_escape(raw: &str) -> String {
    let mut out = String::new();
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// 用 HMAC-SHA256 封存一段短密钥。格式是 hex(nonce || ciphertext || tag)。
#[must_use]
pub fn seal(key_material: &[u8], plaintext: &[u8]) -> String {
    let nonce: [u8; 16] = crate::auth::codec::random_bytes();
    let key = Sha256::digest(key_material);
    let mut cipher = plaintext.to_vec();
    apply_keystream(&key, &nonce, &mut cipher);
    let mut tagged = Vec::with_capacity(16 + cipher.len());
    tagged.extend_from_slice(&nonce);
    tagged.extend_from_slice(&cipher);
    let tag = hmac_sha256(&key, &tagged);
    tagged.extend_from_slice(&tag);
    hex_encode(&tagged)
}

/// 打开 [`seal`] 的结果。校验失败返回 `None`。
#[must_use]
pub fn open(key_material: &[u8], token: &str) -> Option<Vec<u8>> {
    let raw = hex_decode(token)?;
    if raw.len() < 16 + 32 {
        return None;
    }
    let (body, tag) = raw.split_at(raw.len() - 32);
    let key = Sha256::digest(key_material);
    let expected = hmac_sha256(&key, body);
    if !constant_eq(&expected, tag) {
        return None;
    }
    let (nonce, cipher) = body.split_at(16);
    let mut plain = cipher.to_vec();
    apply_keystream(&key, nonce, &mut plain);
    Some(plain)
}

fn apply_keystream(key: &[u8], nonce: &[u8], data: &mut [u8]) {
    let mut counter = 0u32;
    let mut offset = 0;
    while offset < data.len() {
        let mut msg = Vec::with_capacity(nonce.len() + 4);
        msg.extend_from_slice(nonce);
        msg.extend_from_slice(&counter.to_be_bytes());
        let block = hmac_sha256(key, &msg);
        let take = (data.len() - offset).min(block.len());
        for i in 0..take {
            data[offset + i] ^= block[i];
        }
        offset += take;
        counter += 1;
    }
}

pub(crate) fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut key_block = [0u8; 64];
    if key.len() > 64 {
        let hashed = Sha256::digest(key);
        key_block[..32].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(message);
    let inner_hash = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let out = outer.finalize();
    let mut bytes = [0u8; 32];
    bytes.copy_from_slice(&out);
    bytes
}

fn constant_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right) {
        diff |= a ^ b;
    }
    diff == 0
}

fn hex_encode(data: &[u8]) -> String {
    const HEX: &[u8] = b"0123456789abcdef";
    let mut out = String::with_capacity(data.len() * 2);
    for byte in data {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn hex_decode(raw: &str) -> Option<Vec<u8>> {
    if !raw.len().is_multiple_of(2) {
        return None;
    }
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(raw.len() / 2);
    let mut i = 0;
    while i < bytes.len() {
        let hi = hex_val(bytes[i])?;
        let lo = hex_val(bytes[i + 1])?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Some(out)
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6238_sha1_vector_at_59_seconds() {
        // RFC 6238 附录 B：8 位码 94287082，取低 6 位是 287082。
        let secret = b"12345678901234567890";
        assert_eq!(hotp(secret, 59 / 30), 287_082);
    }

    #[test]
    fn seal_round_trips_and_rejects_tampering() {
        let key = b"test-key-material";
        let token = seal(key, b"totp-secret");
        assert_eq!(
            open(key, &token).as_deref(),
            Some(b"totp-secret".as_slice())
        );
        assert!(open(b"other-key", &token).is_none());
        let mut tampered = token.clone();
        let last = tampered.pop().expect("nonempty sealed token");
        tampered.push(if last == '0' { '1' } else { '0' });
        assert!(open(key, &tampered).is_none());
    }
}
