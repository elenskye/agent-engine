//! 认图片的格式和像素：只看文件头，不看扩展名（`docs/decisions/0016`）。PNG、JPEG、GIF 收；SVG、TIFF、BMP、
//! WebP、HEIC、PDF、EMF、WMF 点名拒绝；别的都认不出。核对另有一份（`verify/images.rs`）。

/// 认出来的样子。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Probe {
    /// 收的格式：`png`、`jpeg`、`gif`，宽、高（像素）。
    Image(&'static str, u32, u32),
    /// 认得出、不收的（`SVG`、`TIFF` 这类的叫法）。
    Named(&'static str),
    Unknown,
}

fn be16(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?])))
}

fn le16(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from(u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?])))
}

fn be32(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

/// JPEG：`FF D8` 起逐段跳，取第一个帧头（`SOF0`–`SOF15`，不含 `C4`、`C8`、`CC`）的高、宽；先碰到 `SOS` 算坏的。
fn jpeg(b: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2;
    loop {
        if *b.get(i)? != 0xFF {
            return None;
        }
        while *b.get(i)? == 0xFF {
            i += 1;
        }
        let m = *b.get(i)?;
        i += 1;
        if m == 0x01 || (0xD0..=0xD7).contains(&m) {
            continue;
        }
        if m == 0xD9 || m == 0xDA {
            return None;
        }
        let len = be16(b, i)? as usize;
        if (0xC0..=0xCF).contains(&m) && !matches!(m, 0xC4 | 0xC8 | 0xCC) {
            return Some((be16(b, i + 5)?, be16(b, i + 3)?));
        }
        if len < 2 {
            return None;
        }
        i += len;
    }
}

pub(crate) fn probe(b: &[u8]) -> Probe {
    if b.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return match (b.get(12..16), be32(b, 16), be32(b, 20)) {
            (Some(b"IHDR"), Some(w), Some(h)) => Probe::Image("png", w, h),
            _ => Probe::Unknown,
        };
    }
    if b.starts_with(&[0xFF, 0xD8]) {
        return match jpeg(b) {
            Some((w, h)) => Probe::Image("jpeg", w, h),
            None => Probe::Unknown,
        };
    }
    if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        return match (le16(b, 6), le16(b, 8)) {
            (Some(w), Some(h)) => Probe::Image("gif", w, h),
            _ => Probe::Unknown,
        };
    }
    let text = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b);
    let start = text
        .iter()
        .position(|c| !c.is_ascii_whitespace())
        .unwrap_or(text.len());
    let text = &text[start..];
    if text.starts_with(b"<svg") || text.starts_with(b"<?xml") {
        return Probe::Named("SVG");
    }
    if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") {
        return Probe::Named("TIFF");
    }
    if b.starts_with(b"BM") {
        return Probe::Named("BMP");
    }
    if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        return Probe::Named("WebP");
    }
    if matches!(
        b.get(4..12),
        Some(b"ftypheic" | b"ftypheif" | b"ftypmif1" | b"ftypheix")
    ) {
        return Probe::Named("HEIC");
    }
    if b.starts_with(b"%PDF") {
        return Probe::Named("PDF");
    }
    if b.starts_with(&[1, 0, 0, 0]) && b.get(40..44) == Some(b" EMF") {
        return Probe::Named("EMF");
    }
    if b.starts_with(&[0xD7, 0xCD, 0xC6, 0x9A]) {
        return Probe::Named("WMF");
    }
    Probe::Unknown
}

/// 收的格式的内容类型。
pub(crate) fn content_type(format: &str) -> &'static str {
    match format {
        "png" => "image/png",
        "gif" => "image/gif",
        _ => "image/jpeg",
    }
}

#[cfg(all(test, feature = "samples"))]
mod tests {
    use super::*;
    use crate::samples;

    #[test]
    fn samples_are_told_apart_by_their_headers() {
        assert_eq!(probe(&samples::logo_png()), Probe::Image("png", 120, 40));
        assert_eq!(probe(&samples::photo_jpeg()), Probe::Image("jpeg", 64, 32));
        assert_eq!(probe(&samples::dot_gif()), Probe::Image("gif", 16, 16));
        let others: Vec<Probe> = samples::other_images()
            .iter()
            .map(|(_, b)| probe(b))
            .collect();
        assert_eq!(
            others,
            [Probe::Named("SVG"), Probe::Named("TIFF"), Probe::Unknown]
        );
        assert_eq!(probe(&[0xFF, 0xD8, 0xFF, 0xDA, 0, 2]), Probe::Unknown);
    }
}
