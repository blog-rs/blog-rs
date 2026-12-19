//! 只读图片头，拿到宽高和真实类型。
//!
//! 不解码像素，避免把解压炸弹放进进程。认不出来就拒绝，而不是相信客户端声明的 MIME。

/// 从文件头识别的图片。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageInfo {
    /// `image/png` 等。
    pub mime: &'static str,
    /// 像素宽。
    pub width: u32,
    /// 像素高。
    pub height: u32,
}

/// 识别 PNG / JPEG / GIF / WebP。
#[must_use]
pub fn sniff(bytes: &[u8]) -> Option<ImageInfo> {
    if let Some(info) = sniff_png(bytes) {
        return Some(info);
    }
    if let Some(info) = sniff_gif(bytes) {
        return Some(info);
    }
    if let Some(info) = sniff_jpeg(bytes) {
        return Some(info);
    }
    sniff_webp(bytes)
}

fn sniff_png(bytes: &[u8]) -> Option<ImageInfo> {
    const SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < 24 || !bytes.starts_with(SIG) || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    positive(width, height).map(|(width, height)| ImageInfo {
        mime: "image/png",
        width,
        height,
    })
}

fn sniff_gif(bytes: &[u8]) -> Option<ImageInfo> {
    if bytes.len() < 10 || !(bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return None;
    }
    let width = u16::from_le_bytes(bytes[6..8].try_into().ok()?) as u32;
    let height = u16::from_le_bytes(bytes[8..10].try_into().ok()?) as u32;
    positive(width, height).map(|(width, height)| ImageInfo {
        mime: "image/gif",
        width,
        height,
    })
}

fn sniff_jpeg(bytes: &[u8]) -> Option<ImageInfo> {
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut i = 2;
    while i + 9 < bytes.len() {
        if bytes[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = bytes[i + 1];
        // SOF0 / SOF1 / SOF2
        if (0xC0..=0xC2).contains(&marker) {
            let height = u16::from_be_bytes(bytes[i + 5..i + 7].try_into().ok()?) as u32;
            let width = u16::from_be_bytes(bytes[i + 7..i + 9].try_into().ok()?) as u32;
            return positive(width, height).map(|(width, height)| ImageInfo {
                mime: "image/jpeg",
                width,
                height,
            });
        }
        if (0xD0..=0xD9).contains(&marker) {
            i += 2;
            continue;
        }
        let len = u16::from_be_bytes(bytes[i + 2..i + 4].try_into().ok()?) as usize;
        if len < 2 {
            break;
        }
        i += 2 + len;
    }
    None
}

fn sniff_webp(bytes: &[u8]) -> Option<ImageInfo> {
    if bytes.len() < 30 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return None;
    }
    if &bytes[12..16] == b"VP8X" {
        let width = 1 + u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0]);
        let height = 1 + u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0]);
        return positive(width, height).map(|(width, height)| ImageInfo {
            mime: "image/webp",
            width,
            height,
        });
    }
    if &bytes[12..16] == b"VP8 " {
        // 有损 VP8：尺寸在帧头，起始于 chunk 数据偏移 10 附近的 0x9d 0x01 0x2a
        let chunk = &bytes[20..];
        if let Some(pos) = chunk.windows(3).position(|w| w == [0x9d, 0x01, 0x2a])
            && chunk.len() >= pos + 7
        {
            let width =
                u16::from_le_bytes(chunk[pos + 3..pos + 5].try_into().ok()?) as u32 & 0x3FFF;
            let height =
                u16::from_le_bytes(chunk[pos + 5..pos + 7].try_into().ok()?) as u32 & 0x3FFF;
            return positive(width, height).map(|(width, height)| ImageInfo {
                mime: "image/webp",
                width,
                height,
            });
        }
    }
    if &bytes[12..16] == b"VP8L" {
        let b0 = bytes[21];
        let b1 = bytes[22];
        let b2 = bytes[23];
        let b3 = bytes[24];
        let b4 = bytes[25];
        let width = 1 + (u32::from(b0) | (u32::from(b1) << 8) | (u32::from(b2 & 0x0F) << 16));
        let height = 1 + ((u32::from(b2) >> 4) | (u32::from(b3) << 4) | (u32::from(b4) << 12));
        return positive(width, height).map(|(width, height)| ImageInfo {
            mime: "image/webp",
            width,
            height,
        });
    }
    None
}

fn positive(width: u32, height: u32) -> Option<(u32, u32)> {
    if width == 0 || height == 0 {
        None
    } else {
        Some((width, height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_png_ihdr() {
        let mut png = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&32u32.to_be_bytes());
        png.extend_from_slice(&16u32.to_be_bytes());
        let info = sniff(&png).expect("png");
        assert_eq!(info.mime, "image/png");
        assert_eq!((info.width, info.height), (32, 16));
    }

    #[test]
    fn jpeg_skips_restart_markers_and_rejects_truncated_frames() {
        let bytes = [0xff, 0xd8, 0xff, 0xd0, 0xff, 0xc2, 0, 8, 8, 0, 16, 0, 32, 1];
        let info = sniff(&bytes).expect("progressive jpeg");
        assert_eq!((info.width, info.height), (32, 16));
        assert!(sniff(&bytes[..12]).is_none());
    }

    #[test]
    fn extended_webp_requires_a_complete_header() {
        let mut bytes = [0; 30];
        bytes[..4].copy_from_slice(b"RIFF");
        bytes[8..16].copy_from_slice(b"WEBPVP8X");
        bytes[24] = 31;
        bytes[27] = 15;
        assert!(sniff(&bytes[..29]).is_none());
        let info = sniff(&bytes).expect("extended webp");
        assert_eq!((info.width, info.height), (32, 16));
    }

    #[test]
    fn rejects_unknown_bytes() {
        assert!(sniff(b"not an image").is_none());
    }

    #[test]
    fn reads_gif_logical_screen() {
        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&8u16.to_le_bytes());
        gif.extend_from_slice(&4u16.to_le_bytes());
        let info = sniff(&gif).expect("gif");
        assert_eq!((info.width, info.height), (8, 4));
    }
}
