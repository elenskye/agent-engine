//! 图片：看文件头认格式、像素和拍摄方向（不看扩展名），算放在哪、裁多少。
use super::place::{Rect, turn};

pub(crate) const MAX_BYTES: usize = 20 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Probe {
    /// `png`、`jpeg`、`gif`：也是扩展名和 `image/` 后面的字。
    pub format: &'static str,
    pub width: u32,
    pub height: u32,
    /// EXIF 的拍摄方向，1 是正的。
    pub turn: u16,
}

/// 认不出、不收的交回一句原因。
pub(crate) fn probe(b: &[u8]) -> Result<Probe, String> {
    if b.len() > MAX_BYTES {
        return Err("超过 20 MB，请先缩小".into());
    }
    let le16 = |i: usize| Some(u32::from(u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?])));
    let be32 = |i: usize| Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let found = if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        (b.get(12..16) == Some(b"IHDR"))
            .then(|| Some(("png", be32(16)?, be32(20)?, 1)))
            .flatten()
    } else if b.starts_with(&[0xff, 0xd8]) {
        jpeg(b).map(|(w, h, turn)| ("jpeg", w, h, turn))
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        le16(6).zip(le16(8)).map(|(w, h)| ("gif", w, h, 1))
    } else {
        return Err(match other(b) {
            Some(name) => format!("是 {name}，只收 PNG、JPEG、GIF，请先转成 PNG"),
            None => "不是认得的图片，只收 PNG、JPEG、GIF".into(),
        });
    };
    match found {
        Some((format, width, height, turn)) if width > 0 && height > 0 => Ok(Probe {
            format,
            width,
            height,
            turn,
        }),
        _ => Err("图片坏了，读不出宽高".into()),
    }
}

fn other(b: &[u8]) -> Option<&'static str> {
    let text = b
        .strip_prefix(b"\xef\xbb\xbf")
        .unwrap_or(b)
        .trim_ascii_start();
    Some(if text.starts_with(b"<svg") || text.starts_with(b"<?xml") {
        "SVG"
    } else if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") {
        "TIFF"
    } else if b.starts_with(b"BM") {
        "BMP"
    } else if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        "WebP"
    } else if matches!(
        b.get(4..12),
        Some(b"ftypheic" | b"ftypheif" | b"ftypmif1" | b"ftypheix")
    ) {
        "HEIC"
    } else if b.starts_with(b"%PDF") {
        "PDF"
    } else {
        return None;
    })
}

/// 逐段跳到第一个帧头取宽高；拍摄方向在它之前的 `Exif` 段里。
fn jpeg(b: &[u8]) -> Option<(u32, u32, u16)> {
    let be16 = |i: usize| {
        Some(usize::from(u16::from_be_bytes([
            *b.get(i)?,
            *b.get(i + 1)?,
        ])))
    };
    let mut turn = 1;
    let mut i = 2;
    loop {
        if *b.get(i)? != 0xff {
            return None;
        }
        while *b.get(i)? == 0xff {
            i += 1;
        }
        let marker = *b.get(i)?;
        i += 1;
        match marker {
            0x01 | 0xd0..=0xd7 => continue,
            0xd9 | 0xda => return None,
            _ => {}
        }
        let len = be16(i)?;
        if len < 2 {
            return None;
        }
        if matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            return Some((be16(i + 5)? as u32, be16(i + 3)? as u32, turn));
        }
        if marker == 0xe1
            && let Some(found) = b
                .get(i + 2..i + len)
                .and_then(|s| s.strip_prefix(b"Exif\0\0"))
                .and_then(orientation)
        {
            turn = found;
        }
        i += len;
    }
}

/// TIFF 头起的第一个目录里 0x0112 的值。
fn orientation(t: &[u8]) -> Option<u16> {
    let big = match t.get(..4)? {
        b"MM\0*" => true,
        b"II*\0" => false,
        _ => return None,
    };
    let short = |i: usize| {
        let x = [*t.get(i)?, *t.get(i + 1)?];
        Some(if big {
            u16::from_be_bytes(x)
        } else {
            u16::from_le_bytes(x)
        })
    };
    let x: [u8; 4] = t.get(4..8)?.try_into().ok()?;
    let start = if big {
        u32::from_be_bytes(x)
    } else {
        u32::from_le_bytes(x)
    } as usize;
    (0..usize::from(short(start)?).min(512))
        .map(|k| start + 2 + k * 12)
        .find(|&e| short(e) == Some(0x0112))
        .and_then(|e| (short(e + 2)? == 3).then(|| short(e + 8))?)
        .filter(|v| (1..=8).contains(v))
}

/// 摆好的图：没转之前的框、要转的角度（六万分之一度）、左上右下各裁多少（十万分之一）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fitted {
    pub rect: Rect,
    pub rotation: i64,
    pub crop: [i64; 4],
}

pub(crate) fn fit(image: &Probe, area: Rect, cover: bool) -> Fitted {
    let rotation = match image.turn {
        3 => 10_800_000,
        6 => 5_400_000,
        8 => 16_200_000,
        _ => 0,
    };
    let sideways = matches!(image.turn, 6 | 8);
    let (mut w, mut h) = (f64::from(image.width), f64::from(image.height));
    if sideways {
        (w, h) = (h, w);
    }
    let (aw, ah) = (area.w as f64, area.h as f64);
    // 图比框扁是大于 1。
    let ratio = (w / h) / (aw / ah);
    let mut crop = [0; 4];
    let mut rect = area;
    if cover {
        let cut = |keep: f64| ((1.0 - keep) * 50_000.0).round() as i64;
        let (across, along) = if ratio > 1.0 {
            (cut(1.0 / ratio), 0)
        } else {
            (0, cut(ratio))
        };
        // 裁切写的是图自己的左右，躺着的图左右是转正以后的上下。
        crop = if sideways {
            [along, across, along, across]
        } else {
            [across, along, across, along]
        };
    } else {
        let (fw, fh) = if ratio > 1.0 {
            (area.w, ((aw * h / w).round() as i64).max(1))
        } else {
            (((ah * w / h).round() as i64).max(1), area.h)
        };
        rect = Rect {
            x: area.x + (area.w - fw) / 2,
            y: area.y + (area.h - fh) / 2,
            w: fw,
            h: fh,
        };
    }
    if sideways {
        rect = turn(rect);
    }
    Fitted {
        rect,
        rotation,
        crop,
    }
}
