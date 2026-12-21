//! 按文件头认格式、读宽高、方向、帧数、透明、位深、DPI（`docs/design.md` §1）：纯 Rust，不解码。
//!
//! - 每处读取都查边界：截断、坏的文件头报 `NotImage` / `DecodeFailed`，不 panic。
//! - 解码前先 [`Probe::check_limits`]：文件头写的宽高超 §3 的上限就拒，不分配像素。
//! - 顺带记下 EXIF、ICC、XMP 在文件里的位置（`Blocks`），`meta` 照它读，不再走一遍文件。
//! - HEIC、AVIF 读 `ispe`（宽高）、`irot`/`imir`（折算成方向标记）、`pixi`（位深）、`colr`、
//!   `auxC`（透明）；帧数 = 不是缩略图、不是辅助图、不是网格分块、没隐藏的图像项数。

use std::ops::Range;

use crate::Error;
use crate::limits::{MAX_DECODE_PIXELS, MAX_EDGE};

/// 认得的格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Jpeg,
    Png,
    Gif,
    Webp,
    Tiff,
    Bmp,
    Heic,
    Avif,
    Svg,
}

impl Format {
    /// 小写名：`jpeg`、`png`、`gif`、`webp`、`tiff`、`bmp`、`heic`、`avif`、`svg`。
    pub fn name(self) -> &'static str {
        match self {
            Format::Jpeg => "jpeg",
            Format::Png => "png",
            Format::Gif => "gif",
            Format::Webp => "webp",
            Format::Tiff => "tiff",
            Format::Bmp => "bmp",
            Format::Heic => "heic",
            Format::Avif => "avif",
            Format::Svg => "svg",
        }
    }

    /// MIME 类型。
    pub fn mime(self) -> &'static str {
        match self {
            Format::Jpeg => "image/jpeg",
            Format::Png => "image/png",
            Format::Gif => "image/gif",
            Format::Webp => "image/webp",
            Format::Tiff => "image/tiff",
            Format::Bmp => "image/bmp",
            Format::Heic => "image/heic",
            Format::Avif => "image/avif",
            Format::Svg => "image/svg+xml",
        }
    }
}

/// 颜色模型（文件头里写的，不是 ICC）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorModel {
    Rgb,
    Gray,
    /// 调色板（索引色）。
    Indexed,
    Cmyk,
    /// 文件头看不出（SVG）。
    Unknown,
}

/// 文件头读出来的东西。
#[derive(Debug, Clone, PartialEq)]
pub struct Probe {
    pub format: Format,
    /// 文件里存的宽高（转正以前）；SVG 算不出时为 `None`。
    pub raw_size: Option<(u32, u32)>,
    /// 方向标记 1–8（EXIF 的写法；HEIC、AVIF 由 `irot`/`imir` 折算）；没有就是 1。
    pub orientation: u8,
    /// 一共几帧（GIF 图像块、APNG、WebP 动图、TIFF 的 IFD、HEIC 的顶层图像项）；至少 1。
    pub frames: u32,
    /// 有没有透明通道（文件结构上的：PNG 的 alpha 或 `tRNS`、GIF 的透明色……）；看不出是 `None`。
    pub has_alpha: Option<bool>,
    /// 每个通道几位；看不出是 `None`。
    pub bit_depth: Option<u8>,
    pub color: ColorModel,
    /// 横、竖 DPI（JFIF、`pHYs`、TIFF / EXIF 的分辨率、BMP 的每米像素）；文件里没写是 `None`。
    pub dpi: Option<(f64, f64)>,
    pub(crate) blocks: Blocks,
}

/// EXIF 在哪。
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) enum ExifAt {
    #[default]
    None,
    /// 一段 TIFF 结构（JPEG APP1、PNG `eXIf`、WebP `EXIF`，已去掉 `Exif\0\0`）。
    Range(Range<usize>),
    /// 整个文件就是 TIFF。
    WholeTiff,
    /// HEIC、AVIF 里的 `Exif` 项（交给 kamadak-exif 自己找）。
    Heif,
}

/// ICC 在哪。
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) enum IccAt {
    #[default]
    None,
    /// 按顺序拼起来就是 ICC（JPEG 多段 APP2、WebP `ICCP`、TIFF 34675、HEIC `colr`）。
    Ranges(Vec<Range<usize>>),
    /// PNG 的整个 `iCCP` 块（长度到 CRC），要解压。
    PngChunk(Range<usize>),
}

impl IccAt {
    fn one(r: Range<usize>) -> Self {
        IccAt::Ranges(std::iter::once(r).collect())
    }
}

/// 元数据块在文件里的位置（`meta` 用）。
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Blocks {
    pub exif: ExifAt,
    pub icc: IccAt,
    /// XMP 合计字节（0 = 没有）。
    pub xmp_bytes: usize,
    /// HEIC、AVIF 只写了 `nclx` 时的色域代码（ITU-T H.273 的 colour_primaries）。
    pub cicp_primaries: Option<u16>,
}

impl Probe {
    /// 转正以后的宽高。
    pub fn size(&self) -> Option<(u32, u32)> {
        self.raw_size
            .map(|(w, h)| oriented_size(w, h, self.orientation))
    }

    /// 解码前的上限检查（§3）：单边 65535、5000 万像素。
    pub fn check_limits(&self) -> Result<(), Error> {
        self.check_pixels(MAX_DECODE_PIXELS)
    }

    /// 边解边缩（只在 Mac）的上限：单边 65535、2 亿像素。
    pub fn check_scaled_limits(&self) -> Result<(), Error> {
        self.check_pixels(crate::limits::MAX_SCALED_DECODE_PIXELS)
    }

    /// 大图裁切（只在 Mac）的上限：单边 65535、1 亿像素。
    pub fn check_crop_limits(&self) -> Result<(), Error> {
        self.check_pixels(crate::limits::MAX_CROP_DECODE_PIXELS)
    }

    /// 文件头写的像素数超没超 5000 万（超了只能边解边缩）。
    pub fn over_decode_limit(&self) -> bool {
        self.raw_size
            .is_some_and(|(w, h)| u64::from(w) * u64::from(h) > MAX_DECODE_PIXELS)
    }

    fn check_pixels(&self, limit: u64) -> Result<(), Error> {
        let Some((w, h)) = self.raw_size else {
            return Ok(());
        };
        if w == 0 || h == 0 {
            return Err(Error::DecodeFailed("宽或高是 0".into()));
        }
        if w > MAX_EDGE || h > MAX_EDGE {
            return Err(Error::TooLarge(format!(
                "图片 {w}×{h}，超过单边 {MAX_EDGE} 像素"
            )));
        }
        let pixels = u64::from(w) * u64::from(h);
        if pixels > limit {
            return Err(Error::TooLarge(format!(
                "图片 {w}×{h}（约 {} 万像素），超过 {} 万像素",
                pixels / 10_000,
                limit / 10_000
            )));
        }
        Ok(())
    }

    /// 文件里有没有 EXIF。
    pub fn has_exif(&self) -> bool {
        !matches!(self.blocks.exif, ExifAt::None)
    }

    /// 文件里有没有 ICC。
    pub fn has_icc(&self) -> bool {
        !matches!(self.blocks.icc, IccAt::None)
    }

    /// 文件里有没有 XMP。
    pub fn has_xmp(&self) -> bool {
        self.blocks.xmp_bytes > 0
    }
}

/// 方向标记 5–8 交换宽高。
pub fn oriented_size(w: u32, h: u32, orientation: u8) -> (u32, u32) {
    if (5..=8).contains(&orientation) {
        (h, w)
    } else {
        (w, h)
    }
}

/// 只认格式（第 6 期三家 Office 引擎用）。
pub fn image_format(bytes: &[u8]) -> Option<Format> {
    let b = bytes;
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(Format::Jpeg);
    }
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(Format::Png);
    }
    if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        return Some(Format::Gif);
    }
    if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        return Some(Format::Webp);
    }
    if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") {
        return Some(Format::Tiff);
    }
    if b.starts_with(b"BM") && b.len() >= 18 {
        return Some(Format::Bmp);
    }
    if b.len() >= 12 && &b[4..8] == b"ftyp" {
        return heif_brand(b);
    }
    if looks_like_svg(b) {
        return Some(Format::Svg);
    }
    None
}

/// 认格式并读文件头。认不出报 `NotImage`，文件头坏了报 `DecodeFailed`。
pub fn probe(bytes: &[u8]) -> Result<Probe, Error> {
    let format = image_format(bytes).ok_or(Error::NotImage)?;
    let truncated = || Error::DecodeFailed("文件头不完整".into());
    let probe = match format {
        Format::Jpeg => jpeg(bytes).ok_or_else(truncated)?,
        Format::Png => png(bytes).ok_or_else(truncated)?,
        Format::Gif => gif(bytes).ok_or_else(truncated)?,
        Format::Webp => webp(bytes).ok_or_else(truncated)?,
        Format::Tiff => tiff_file(bytes)?,
        Format::Bmp => bmp(bytes).ok_or_else(truncated)?,
        Format::Heic | Format::Avif => heif(bytes, format).ok_or_else(truncated)?,
        Format::Svg => svg(bytes),
    };
    if probe.raw_size.is_some_and(|(w, h)| w == 0 || h == 0) {
        return Err(Error::DecodeFailed("宽或高是 0".into()));
    }
    Ok(probe)
}

fn base(format: Format, w: u32, h: u32) -> Probe {
    Probe {
        format,
        raw_size: Some((w, h)),
        orientation: 1,
        frames: 1,
        has_alpha: Some(false),
        bit_depth: Some(8),
        color: ColorModel::Rgb,
        dpi: None,
        blocks: Blocks::default(),
    }
}

// ---- 读字节的小工具：越界一律 None ----

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        b.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}
fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        b.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}
fn be64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(
        b.get(at..at.checked_add(8)?)?.try_into().ok()?,
    ))
}
fn le16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        b.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}
fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}
fn le24(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at.checked_add(3)?)?;
    Some(u32::from(s[0]) | u32::from(s[1]) << 8 | u32::from(s[2]) << 16)
}
fn byte(b: &[u8], at: usize) -> Option<u8> {
    b.get(at).copied()
}

fn valid_orientation(v: u32) -> u8 {
    if (1..=8).contains(&v) { v as u8 } else { 1 }
}

// ---- JPEG ----

fn jpeg(b: &[u8]) -> Option<Probe> {
    let mut p = base(Format::Jpeg, 0, 0);
    p.raw_size = None;
    let mut icc: Vec<(u8, Range<usize>)> = Vec::new();
    let mut jfif_dpi = None;
    let mut exif_dpi = None;
    let mut adobe_transform = None;
    let mut components = 3u8;
    let mut pos = 2usize;
    while pos < b.len() {
        if b[pos] != 0xFF {
            // 段和段之间有杂字节：往后找下一个标记
            pos += 1;
            continue;
        }
        while byte(b, pos) == Some(0xFF) {
            pos += 1;
        }
        let Some(marker) = byte(b, pos) else { break };
        pos += 1;
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if marker == 0xD9 {
            break;
        }
        let Some(len) = be16(b, pos).map(usize::from) else {
            break;
        };
        let start = pos + 2;
        let end = pos + len;
        if len < 2 || end > b.len() {
            break;
        }
        let seg = &b[start..end];
        match marker {
            0xE0 if seg.starts_with(b"JFIF\0") && seg.len() >= 12 => {
                let unit = seg[7];
                let (x, y) = (be16(seg, 8)?, be16(seg, 10)?);
                if x > 0 && y > 0 {
                    let k = match unit {
                        1 => Some(1.0),
                        2 => Some(2.54),
                        _ => None,
                    };
                    jfif_dpi = k.map(|k| (f64::from(x) * k, f64::from(y) * k));
                }
            }
            0xE1 if seg.starts_with(b"Exif\0\0") => {
                if matches!(p.blocks.exif, ExifAt::None) {
                    let tiff = start + 6..end;
                    if let Some(info) = exif_basics(&b[tiff.clone()]) {
                        p.orientation = info.orientation;
                        exif_dpi = info.dpi;
                    }
                    p.blocks.exif = ExifAt::Range(tiff);
                }
            }
            0xE1 if seg.starts_with(b"http://ns.adobe.com/") => {
                p.blocks.xmp_bytes += seg.len();
            }
            0xE2 if seg.starts_with(b"ICC_PROFILE\0") && seg.len() > 14 => {
                icc.push((seg[12], start + 14..end));
            }
            0xEE if seg.starts_with(b"Adobe") && seg.len() >= 12 => {
                adobe_transform = Some(seg[11]);
            }
            0xC0..=0xCF if !matches!(marker, 0xC4 | 0xC8 | 0xCC) => {
                let precision = byte(seg, 0)?;
                let h = be16(seg, 1)?;
                let w = be16(seg, 3)?;
                components = byte(seg, 5)?;
                p.raw_size = Some((u32::from(w), u32::from(h)));
                p.bit_depth = Some(precision);
            }
            0xDA => break,
            _ => {}
        }
        pos = end;
    }
    p.raw_size?;
    p.color = match components {
        1 => ColorModel::Gray,
        4 => ColorModel::Cmyk,
        _ => {
            let _ = adobe_transform;
            ColorModel::Rgb
        }
    };
    if !icc.is_empty() {
        icc.sort_by_key(|(seq, _)| *seq);
        p.blocks.icc = IccAt::Ranges(icc.into_iter().map(|(_, r)| r).collect());
    }
    p.dpi = jfif_dpi.or(exif_dpi);
    Some(p)
}

// ---- PNG ----

fn png(b: &[u8]) -> Option<Probe> {
    let mut p = base(Format::Png, 0, 0);
    p.raw_size = None;
    let mut pos = 8usize;
    while let (Some(len), Some(kind)) = (be32(b, pos).map(|l| l as usize), b.get(pos + 4..pos + 8))
    {
        let start = pos + 8;
        let Some(end) = start.checked_add(len) else {
            break;
        };
        if end.checked_add(4).is_none_or(|e| e > b.len()) {
            break;
        }
        let data = &b[start..end];
        match kind {
            b"IHDR" => {
                let w = be32(data, 0)?;
                let h = be32(data, 4)?;
                let depth = byte(data, 8)?;
                let ctype = byte(data, 9)?;
                p.raw_size = Some((w, h));
                p.bit_depth = Some(depth);
                p.color = match ctype {
                    0 | 4 => ColorModel::Gray,
                    3 => ColorModel::Indexed,
                    _ => ColorModel::Rgb,
                };
                p.has_alpha = Some(matches!(ctype, 4 | 6));
            }
            b"tRNS" => p.has_alpha = Some(true),
            b"pHYs" if data.len() >= 9 && data[8] == 1 => {
                let x = f64::from(be32(data, 0)?) * 0.0254;
                let y = f64::from(be32(data, 4)?) * 0.0254;
                if x > 0.0 && y > 0.0 {
                    p.dpi = Some((x, y));
                }
            }
            b"eXIf" => {
                let skip = if data.starts_with(b"Exif\0\0") { 6 } else { 0 };
                let tiff = start + skip..end;
                if let Some(info) = exif_basics(&b[tiff.clone()]) {
                    p.orientation = info.orientation;
                    if p.dpi.is_none() {
                        p.dpi = info.dpi;
                    }
                }
                p.blocks.exif = ExifAt::Range(tiff);
            }
            b"iCCP" => p.blocks.icc = IccAt::PngChunk(pos..end + 4),
            b"iTXt" if data.starts_with(b"XML:com.adobe.xmp\0") => p.blocks.xmp_bytes += data.len(),
            b"acTL" => p.frames = be32(data, 0)?.max(1),
            b"IEND" => break,
            _ => {}
        }
        pos = end + 4;
    }
    p.raw_size?;
    Some(p)
}

// ---- GIF ----

fn gif(b: &[u8]) -> Option<Probe> {
    let w = le16(b, 6)?;
    let h = le16(b, 8)?;
    let mut p = base(Format::Gif, u32::from(w), u32::from(h));
    p.color = ColorModel::Indexed;
    let flags = byte(b, 10)?;
    let mut pos = 13usize;
    if flags & 0x80 != 0 {
        pos += 3 * (1usize << ((flags & 7) + 1));
    }
    let mut frames = 0u32;
    let mut alpha = false;
    // 跳过一串子块，交回结束后的位置
    let skip_blocks = |mut at: usize| -> Option<usize> {
        loop {
            let n = usize::from(byte(b, at)?);
            at += 1;
            if n == 0 {
                return Some(at);
            }
            at += n;
        }
    };
    loop {
        match byte(b, pos) {
            Some(0x2C) => {
                let local = byte(b, pos + 9);
                let Some(local) = local else { break };
                pos += 10;
                if local & 0x80 != 0 {
                    pos += 3 * (1usize << ((local & 7) + 1));
                }
                pos += 1; // LZW 最小码长
                frames += 1;
                match skip_blocks(pos) {
                    Some(next) => pos = next,
                    None => break,
                }
            }
            Some(0x21) => {
                let label = byte(b, pos + 1);
                if label == Some(0xF9) && byte(b, pos + 3).is_some_and(|f| f & 1 != 0) {
                    alpha = true;
                }
                match skip_blocks(pos + 2) {
                    Some(next) => pos = next,
                    None => break,
                }
            }
            _ => break,
        }
    }
    if frames == 0 {
        return None;
    }
    p.frames = frames;
    p.has_alpha = Some(alpha);
    Some(p)
}

// ---- WebP ----

fn webp(b: &[u8]) -> Option<Probe> {
    let mut p = base(Format::Webp, 0, 0);
    p.raw_size = None;
    let mut canvas = None;
    let mut frames = 0u32;
    let mut alpha = false;
    let mut pos = 12usize;
    while let (Some(kind), Some(len)) = (b.get(pos..pos + 4), le32(b, pos + 4)) {
        let start = pos + 8;
        let Some(end) = start.checked_add(len as usize) else {
            break;
        };
        let data = b.get(start..end.min(b.len()))?;
        match kind {
            b"VP8 " => {
                if data.get(3..6) == Some(&[0x9d, 0x01, 0x2a]) && p.raw_size.is_none() {
                    let w = le16(data, 6)? & 0x3fff;
                    let h = le16(data, 8)? & 0x3fff;
                    p.raw_size = Some((u32::from(w), u32::from(h)));
                }
            }
            b"VP8L" => {
                if byte(data, 0) == Some(0x2f) && p.raw_size.is_none() {
                    let bits = le32(data, 1)?;
                    p.raw_size = Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1));
                    alpha |= (bits >> 28) & 1 == 1;
                }
            }
            b"VP8X" => {
                let flags = byte(data, 0)?;
                alpha |= flags & 0x10 != 0;
                canvas = Some((le24(data, 4)? + 1, le24(data, 7)? + 1));
            }
            b"ANMF" => frames += 1,
            b"ALPH" => alpha = true,
            b"EXIF" => {
                let skip = if data.starts_with(b"Exif\0\0") { 6 } else { 0 };
                let tiff = start + skip..start + data.len();
                if let Some(info) = exif_basics(&b[tiff.clone()]) {
                    p.orientation = info.orientation;
                    p.dpi = info.dpi;
                }
                p.blocks.exif = ExifAt::Range(tiff);
            }
            b"ICCP" => p.blocks.icc = IccAt::one(start..start + data.len()),
            b"XMP " => p.blocks.xmp_bytes += data.len(),
            _ => {}
        }
        pos = end + (len as usize & 1);
    }
    if let Some(c) = canvas {
        p.raw_size = Some(c);
    }
    p.raw_size?;
    p.frames = frames.max(1);
    p.has_alpha = Some(alpha);
    Some(p)
}

// ---- TIFF（文件和 EXIF 共用） ----

const TIFF_TYPE_SIZES: [usize; 14] = [0, 1, 1, 2, 4, 8, 1, 1, 2, 4, 8, 4, 8, 4];

struct Tiff<'a> {
    b: &'a [u8],
    le: bool,
}

#[derive(Clone, Copy)]
struct Entry {
    tag: u16,
    typ: u16,
    count: u32,
    /// 值从哪个字节开始（内联的就在条目里）。
    at: usize,
}

impl<'a> Tiff<'a> {
    /// 认 TIFF 头，交回读法和第一个 IFD 的位置。
    fn new(b: &'a [u8]) -> Option<(Self, usize)> {
        let le = match b.get(..4)? {
            b"II*\0" => true,
            b"MM\0*" => false,
            _ => return None,
        };
        let t = Tiff { b, le };
        let first = t.u32(4)? as usize;
        Some((t, first))
    }

    fn u16(&self, at: usize) -> Option<u16> {
        if self.le {
            le16(self.b, at)
        } else {
            be16(self.b, at)
        }
    }

    fn u32(&self, at: usize) -> Option<u32> {
        if self.le {
            le32(self.b, at)
        } else {
            be32(self.b, at)
        }
    }

    /// 读一个 IFD：条目和下一个 IFD 的位置（0 = 没有）。
    fn ifd(&self, at: usize) -> Option<(Vec<Entry>, usize)> {
        let n = usize::from(self.u16(at)?);
        let mut entries = Vec::with_capacity(n.min(512));
        for i in 0..n {
            let e = at + 2 + i * 12;
            let tag = self.u16(e)?;
            let typ = self.u16(e + 2)?;
            let count = self.u32(e + 4)?;
            let size = TIFF_TYPE_SIZES
                .get(usize::from(typ))
                .copied()
                .unwrap_or(0)
                .checked_mul(count as usize)?;
            let at = if size <= 4 {
                e + 8
            } else {
                self.u32(e + 8)? as usize
            };
            entries.push(Entry {
                tag,
                typ,
                count,
                at,
            });
        }
        let next = self.u32(at + 2 + n * 12).unwrap_or(0) as usize;
        Some((entries, next))
    }

    /// 整数值的第一个（SHORT、LONG、BYTE）。
    fn uint(&self, e: &Entry) -> Option<u32> {
        match e.typ {
            1 | 7 => byte(self.b, e.at).map(u32::from),
            3 => self.u16(e.at).map(u32::from),
            4 | 13 => self.u32(e.at),
            _ => None,
        }
    }

    /// 第 i 个 RATIONAL。
    fn rational(&self, e: &Entry, i: usize) -> Option<f64> {
        if e.typ != 5 || i >= e.count as usize {
            return None;
        }
        let n = self.u32(e.at + i * 8)?;
        let d = self.u32(e.at + i * 8 + 4)?;
        (d != 0).then(|| f64::from(n) / f64::from(d))
    }

    /// 值占的字节范围。
    fn range(&self, e: &Entry) -> Option<Range<usize>> {
        let size = TIFF_TYPE_SIZES
            .get(usize::from(e.typ))
            .copied()?
            .checked_mul(e.count as usize)?;
        let end = e.at.checked_add(size)?;
        (end <= self.b.len()).then_some(e.at..end)
    }
}

fn find(entries: &[Entry], tag: u16) -> Option<&Entry> {
    entries.iter().find(|e| e.tag == tag)
}

fn tiff_dpi(t: &Tiff<'_>, entries: &[Entry]) -> Option<(f64, f64)> {
    let x = t.rational(find(entries, 282)?, 0)?;
    let y = t.rational(find(entries, 283)?, 0)?;
    let unit = find(entries, 296).and_then(|e| t.uint(e)).unwrap_or(2);
    let k = match unit {
        2 => 1.0,
        3 => 2.54,
        _ => return None,
    };
    (x > 0.0 && y > 0.0).then_some((x * k, y * k))
}

struct ExifBasics {
    orientation: u8,
    dpi: Option<(f64, f64)>,
}

/// EXIF 的 IFD0 里的方向和分辨率。
fn exif_basics(tiff: &[u8]) -> Option<ExifBasics> {
    let (t, first) = Tiff::new(tiff)?;
    let (entries, _) = t.ifd(first)?;
    let orientation = find(&entries, 0x0112)
        .and_then(|e| t.uint(e))
        .map_or(1, valid_orientation);
    Some(ExifBasics {
        orientation,
        dpi: tiff_dpi(&t, &entries),
    })
}

fn tiff_file(b: &[u8]) -> Result<Probe, Error> {
    let bad = || Error::DecodeFailed("TIFF 文件头不完整".into());
    let (t, first) = Tiff::new(b).ok_or_else(bad)?;
    let (entries, mut next) = t.ifd(first).ok_or_else(bad)?;
    let get = |tag| find(&entries, tag).and_then(|e| t.uint(e));
    let w = get(256).ok_or_else(bad)?;
    let h = get(257).ok_or_else(bad)?;
    let mut p = base(Format::Tiff, w, h);
    p.bit_depth = get(258).map(|d| d.min(255) as u8).or(Some(1));
    p.color = match get(262) {
        Some(0 | 1) => ColorModel::Gray,
        Some(3) => ColorModel::Indexed,
        Some(5) => ColorModel::Cmyk,
        _ => ColorModel::Rgb,
    };
    p.has_alpha = Some(find(&entries, 338).is_some());
    p.orientation = get(274).map_or(1, valid_orientation);
    p.dpi = tiff_dpi(&t, &entries);
    if let Some(r) = find(&entries, 34675).and_then(|e| t.range(e)) {
        p.blocks.icc = IccAt::one(r);
    }
    if let Some(r) = find(&entries, 700).and_then(|e| t.range(e)) {
        p.blocks.xmp_bytes = r.len();
    }
    if find(&entries, 34665).is_some() || find(&entries, 34853).is_some() {
        p.blocks.exif = ExifAt::WholeTiff;
    }
    // 数 IFD 链；防环、防太长
    let mut seen = vec![first];
    while next != 0 && seen.len() < 10_000 && !seen.contains(&next) {
        seen.push(next);
        match t.ifd(next) {
            Some((_, n)) => next = n,
            None => break,
        }
    }
    p.frames = seen.len() as u32;
    Ok(p)
}

// ---- BMP ----

fn bmp(b: &[u8]) -> Option<Probe> {
    let header = le32(b, 14)?;
    let (w, h, bpp, compression) = if header == 12 {
        (
            i64::from(le16(b, 18)?),
            i64::from(le16(b, 20)?),
            le16(b, 24)?,
            0,
        )
    } else {
        (
            i64::from(le32(b, 18)? as i32),
            i64::from(le32(b, 22)? as i32),
            le16(b, 28)?,
            le32(b, 30)?,
        )
    };
    let w = u32::try_from(w.unsigned_abs()).ok()?;
    let h = u32::try_from(h.unsigned_abs()).ok()?;
    let mut p = base(Format::Bmp, w, h);
    p.bit_depth = Some(match bpp {
        16 => 5,
        24 | 32 => 8,
        n => n.min(255) as u8,
    });
    p.color = if bpp <= 8 {
        ColorModel::Indexed
    } else {
        ColorModel::Rgb
    };
    // 32 位、带位域且头里有 alpha 掩码（V3 以上）才算有透明通道
    let alpha_mask = if header >= 56 { le32(b, 54) } else { None };
    p.has_alpha =
        Some(bpp == 32 && matches!(compression, 3 | 6) && alpha_mask.is_some_and(|m| m != 0));
    if header >= 40 {
        let x = le32(b, 38)?;
        let y = le32(b, 42)?;
        if x > 0 && y > 0 {
            p.dpi = Some((f64::from(x) * 0.0254, f64::from(y) * 0.0254));
        }
    }
    Some(p)
}

// ---- HEIF（HEIC、AVIF） ----

fn heif_brand(b: &[u8]) -> Option<Format> {
    let size = be32(b, 0)? as usize;
    let end = size.min(b.len()).min(4096);
    let mut brands = vec![b.get(8..12)?];
    let mut at = 16;
    while at + 4 <= end {
        brands.push(&b[at..at + 4]);
        at += 4;
    }
    let has = |names: &[&[u8; 4]]| brands.iter().any(|x| names.iter().any(|n| *x == &n[..]));
    if has(&[b"avif", b"avis"]) {
        Some(Format::Avif)
    } else if has(&[
        b"heic", b"heix", b"hevc", b"hevx", b"heim", b"heis", b"hevm", b"hevs", b"mif1", b"msf1",
    ]) {
        Some(Format::Heic)
    } else {
        None
    }
}

/// ISO BMFF 的一个盒子：类型、内容范围。
struct Bx {
    kind: [u8; 4],
    body: Range<usize>,
}

/// `range` 里的一串盒子。
fn boxes(b: &[u8], range: Range<usize>) -> Vec<Bx> {
    let mut out = Vec::new();
    let mut pos = range.start;
    let end = range.end.min(b.len());
    while pos + 8 <= end && out.len() < 100_000 {
        let Some(size) = be32(b, pos) else { break };
        let kind: [u8; 4] = b[pos + 4..pos + 8].try_into().unwrap_or_default();
        let (header, total) = match size {
            0 => (8, end - pos),
            1 => match be64(b, pos + 8) {
                Some(s) => (16, usize::try_from(s).unwrap_or(usize::MAX)),
                None => break,
            },
            s => (8, s as usize),
        };
        if total < header || pos.checked_add(total).is_none_or(|e| e > end) {
            break;
        }
        out.push(Bx {
            kind,
            body: pos + header..pos + total,
        });
        pos += total;
    }
    out
}

#[derive(Default)]
struct HeifItem {
    kind: [u8; 4],
    hidden: bool,
    mime_xmp: bool,
}

fn cstr_end(b: &[u8], at: usize, end: usize) -> Option<usize> {
    b.get(at..end)?.iter().position(|&c| c == 0).map(|i| at + i)
}

fn heif(b: &[u8], mut format: Format) -> Option<Probe> {
    let top = boxes(b, 0..b.len());
    let meta = top.iter().find(|x| &x.kind == b"meta")?;
    // meta 是 FullBox：先跳过版本和标志
    let children = boxes(b, meta.body.start + 4..meta.body.end);
    let mut primary = None;
    let mut items: Vec<(u32, HeifItem)> = Vec::new();
    let mut props: Vec<Bx> = Vec::new();
    let mut assoc: Vec<(u32, Vec<u16>)> = Vec::new();
    let mut refs: Vec<([u8; 4], u32, Vec<u32>)> = Vec::new();
    for c in &children {
        let s = c.body.start;
        match &c.kind {
            b"pitm" => {
                let version = byte(b, s)?;
                primary = Some(if version == 0 {
                    u32::from(be16(b, s + 4)?)
                } else {
                    be32(b, s + 4)?
                });
            }
            b"iinf" => {
                let version = byte(b, s)?;
                let first = if version == 0 { s + 6 } else { s + 8 };
                for infe in boxes(b, first..c.body.end) {
                    if &infe.kind != b"infe" {
                        continue;
                    }
                    let i = infe.body.start;
                    let version = byte(b, i)?;
                    let hidden = byte(b, i + 3)? & 1 == 1;
                    if version < 2 {
                        continue;
                    }
                    let (id, at) = if version == 2 {
                        (u32::from(be16(b, i + 4)?), i + 6)
                    } else {
                        (be32(b, i + 4)?, i + 8)
                    };
                    let kind: [u8; 4] = b.get(at + 2..at + 6)?.try_into().ok()?;
                    let mut item = HeifItem {
                        kind,
                        hidden,
                        mime_xmp: false,
                    };
                    if &kind == b"mime" {
                        // item_name\0 content_type\0
                        if let Some(name_end) = cstr_end(b, at + 6, infe.body.end) {
                            let ct_end =
                                cstr_end(b, name_end + 1, infe.body.end).unwrap_or(infe.body.end);
                            item.mime_xmp = b
                                .get(name_end + 1..ct_end)
                                .is_some_and(|ct| ct == b"application/rdf+xml");
                        }
                    }
                    items.push((id, item));
                }
            }
            b"iref" => {
                let version = byte(b, s)?;
                for r in boxes(b, s + 4..c.body.end) {
                    let mut at = r.body.start;
                    let read_id = |at: usize| {
                        if version == 0 {
                            be16(b, at).map(u32::from)
                        } else {
                            be32(b, at)
                        }
                    };
                    let w = if version == 0 { 2 } else { 4 };
                    let Some(from) = read_id(at) else { continue };
                    at += w;
                    let Some(n) = be16(b, at) else { continue };
                    at += 2;
                    let to: Vec<u32> = (0..usize::from(n))
                        .map_while(|k| read_id(at + k * w))
                        .collect();
                    refs.push((r.kind, from, to));
                }
            }
            b"iprp" => {
                for x in boxes(b, c.body.clone()) {
                    if &x.kind == b"ipco" {
                        props = boxes(b, x.body.clone());
                    } else if &x.kind == b"ipma" {
                        let s = x.body.start;
                        let version = byte(b, s)?;
                        let flags = be32(b, s)? & 0xff_ffff;
                        let count = be32(b, s + 4)?;
                        let mut at = s + 8;
                        for _ in 0..count.min(100_000) {
                            let id = if version < 1 {
                                let v = be16(b, at).map(u32::from);
                                at += 2;
                                v
                            } else {
                                let v = be32(b, at);
                                at += 4;
                                v
                            };
                            let Some(id) = id else { break };
                            let Some(n) = byte(b, at) else { break };
                            at += 1;
                            let mut list = Vec::new();
                            for _ in 0..n {
                                let index = if flags & 1 == 1 {
                                    let v = be16(b, at).map(|v| v & 0x7fff);
                                    at += 2;
                                    v
                                } else {
                                    let v = byte(b, at).map(|v| u16::from(v & 0x7f));
                                    at += 1;
                                    v
                                };
                                if let Some(i) = index {
                                    list.push(i);
                                }
                            }
                            assoc.push((id, list));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let primary = primary?;
    let prop_of = |id: u32| -> Vec<&Bx> {
        assoc
            .iter()
            .filter(|(i, _)| *i == id)
            .flat_map(|(_, list)| list.iter())
            .filter_map(|&i| props.get(usize::from(i).checked_sub(1)?))
            .collect()
    };
    let mut p = base(format, 0, 0);
    p.raw_size = None;
    let mut rotation = 0u8;
    let mut mirror: Option<u8> = None;
    for x in prop_of(primary) {
        let s = x.body.start;
        match &x.kind {
            b"ispe" => p.raw_size = Some((be32(b, s + 4)?, be32(b, s + 8)?)),
            b"irot" => rotation = byte(b, s)? & 3,
            b"imir" => mirror = Some(byte(b, s)? & 1),
            b"pixi" => p.bit_depth = byte(b, s + 5),
            b"colr" => match b.get(s..s + 4) {
                Some(b"prof" | b"rICC") => {
                    p.blocks.icc = IccAt::one(s + 4..x.body.end);
                }
                Some(b"nclx") => p.blocks.cicp_primaries = be16(b, s + 4),
                _ => {}
            },
            _ => {}
        }
    }
    // HEIF 先逆时针转 irot×90°，再按 imir 镜像（0 = 竖轴，左右翻）
    p.orientation = match (mirror, rotation) {
        (None, r) => [1, 8, 3, 6][usize::from(r)],
        (Some(0), r) => [2, 7, 4, 5][usize::from(r)],
        (Some(_), r) => [4, 5, 2, 7][usize::from(r)],
    };
    let is_target = |kind: &[u8; 4], to_side: bool, id: u32| {
        refs.iter().any(|(k, from, to)| {
            k == kind
                && if to_side {
                    to.contains(&id)
                } else {
                    *from == id
                }
        })
    };
    let mut alpha = false;
    let mut frames = 0u32;
    for (id, item) in &items {
        if &item.kind == b"av01" && *id == primary {
            format = Format::Avif;
        }
        if item.mime_xmp {
            p.blocks.xmp_bytes += 1;
        }
        if &item.kind == b"Exif" {
            p.blocks.exif = ExifAt::Heif;
        }
        let image = matches!(&item.kind, b"hvc1" | b"av01" | b"grid" | b"iden" | b"iovl");
        if !image {
            continue;
        }
        if is_target(b"auxl", false, *id) {
            // 辅助图：看是不是 alpha
            let alpha_aux = prop_of(*id).iter().any(|x| {
                &x.kind == b"auxC"
                    && b.get(x.body.start + 4..x.body.end).is_some_and(|t| {
                        let t = String::from_utf8_lossy(t);
                        t.contains("alpha") || t.contains("hevc:2015:auxid:1")
                    })
            });
            let of_primary = refs
                .iter()
                .any(|(k, from, to)| k == b"auxl" && *from == *id && to.contains(&primary));
            alpha |= alpha_aux && of_primary;
            continue;
        }
        if item.hidden || is_target(b"thmb", false, *id) || is_target(b"dimg", true, *id) {
            continue;
        }
        frames += 1;
    }
    p.format = format;
    p.frames = frames.max(1);
    p.has_alpha = Some(alpha);
    p.color = ColorModel::Rgb;
    p.raw_size?;
    Some(p)
}

// ---- SVG ----

fn looks_like_svg(b: &[u8]) -> bool {
    let head = &b[..b.len().min(4096)];
    let head = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    let start = head.iter().position(|c| !c.is_ascii_whitespace());
    let Some(start) = start else { return false };
    if head[start] != b'<' {
        return false;
    }
    let text = String::from_utf8_lossy(head);
    text.contains("<svg")
}

fn svg(b: &[u8]) -> Probe {
    let mut p = base(Format::Svg, 0, 0);
    p.raw_size = svg_size(b);
    p.has_alpha = None;
    p.bit_depth = None;
    p.color = ColorModel::Unknown;
    p
}

/// 从根元素的 `width`/`height`/`viewBox` 粗算像素尺寸（96 DPI）。
fn svg_size(b: &[u8]) -> Option<(u32, u32)> {
    let head = String::from_utf8_lossy(&b[..b.len().min(64 * 1024)]);
    let start = head.find("<svg")?;
    let rest = &head[start + 4..];
    let tag = &rest[..rest.find('>')?];
    let attr = |name: &str| -> Option<String> {
        let mut from = 0;
        while let Some(i) = tag[from..].find(name) {
            let at = from + i;
            from = at + name.len();
            let before_ok = at == 0 || tag.as_bytes()[at - 1].is_ascii_whitespace();
            let after = tag[from..].trim_start();
            if before_ok && after.starts_with('=') {
                let v = after[1..].trim_start();
                let q = v.chars().next()?;
                if q == '"' || q == '\'' {
                    let v = &v[1..];
                    return Some(v[..v.find(q)?].to_string());
                }
            }
        }
        None
    };
    let length = |s: &str| -> Option<f64> {
        let s = s.trim();
        let split = s
            .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e'))
            .unwrap_or(s.len());
        let (num, unit) = s.split_at(split);
        let n: f64 = num.parse().ok()?;
        let k = match unit.trim() {
            "" | "px" => 1.0,
            "pt" => 96.0 / 72.0,
            "pc" => 16.0,
            "mm" => 96.0 / 25.4,
            "cm" => 96.0 / 2.54,
            "in" => 96.0,
            "em" => 16.0,
            "ex" => 8.0,
            _ => return None,
        };
        let v = n * k;
        (v.is_finite() && v > 0.0).then_some(v)
    };
    let view = attr("viewBox").and_then(|v| {
        let n: Vec<f64> = v
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse().ok())
            .collect();
        (n.len() == 4 && n[2] > 0.0 && n[3] > 0.0).then(|| (n[2], n[3]))
    });
    let w = attr("width").and_then(|s| length(&s));
    let h = attr("height").and_then(|s| length(&s));
    let (w, h) = match (w, h, view) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some((vw, vh))) => (w, w * vh / vw),
        (None, Some(h), Some((vw, vh))) => (h * vw / vh, h),
        (None, None, Some(v)) => v,
        _ => return None,
    };
    let px = |v: f64| -> Option<u32> {
        let r = v.round().max(1.0);
        (r <= f64::from(u32::MAX)).then_some(r as u32)
    };
    Some((px(w)?, px(h)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncated_and_garbage_never_panic() {
        let heads: [&[u8]; 8] = [
            b"\xFF\xD8\xFF",
            b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR",
            b"GIF89a\x01",
            b"RIFF\0\0\0\0WEBPVP8X",
            b"II*\0\x08\0\0\0\xff\xff",
            b"BM\0\0\0\0\0\0\0\0\0\0\0\0\x28\0\0\0",
            b"\0\0\0\x18ftypheic\0\0\0\0mif1heic",
            b"<svg width='10'",
        ];
        for h in heads {
            for n in 0..=h.len() {
                let _ = probe(&h[..n]);
            }
        }
        assert_eq!(probe(b"hello").unwrap_err(), Error::NotImage);
    }

    #[test]
    fn svg_size_from_attributes_and_view_box() {
        let p =
            probe(br#"<svg xmlns="http://www.w3.org/2000/svg" width="2in" viewBox="0 0 100 50"/>"#)
                .unwrap();
        assert_eq!(p.raw_size, Some((192, 96)));
        let p = probe(br#"<?xml version="1.0"?><svg viewBox="0,0,30,20"></svg>"#).unwrap();
        assert_eq!(p.raw_size, Some((30, 20)));
        let p = probe(br#"<svg width="100%"></svg>"#).unwrap();
        assert_eq!(p.raw_size, None);
    }

    #[test]
    fn heif_orientation_table() {
        assert_eq!(oriented_size(640, 480, 6), (480, 640));
        assert_eq!(oriented_size(640, 480, 3), (640, 480));
    }
}
