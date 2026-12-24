//! 按文件头认格式、读宽高、方向、帧数、透明、位深、DPI（`docs/design.md` §1）：纯 Rust，不解码。
//!
//! - 每处读取都查边界：截断、坏的文件头报 `NotImage` / `DecodeFailed`，不 panic。
//! - 解码前先 [`Probe::check_limits`]：文件头写的宽高超 §3 的上限就拒，不分配像素。
//! - 顺带记下 EXIF、ICC、XMP 在文件里的位置（`Blocks`），`meta` 照它读，不再走一遍文件。
//! - HEIC、AVIF 读 `ispe`、`clap`（宽高，裁过的以 `clap` 为准）、`irot`/`imir`（折算成方向标记；都没有时
//!   才看 EXIF）、`pixi`（位深）、`colr`、`auxC`（透明）；帧数 = 不是缩略图、不是辅助图、不是网格分块、没隐藏的图像项数。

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

impl Format {
    /// 给人看的叫法：`JPEG`、`WebP`、`HEIC`……
    pub fn label(self) -> &'static str {
        match self {
            Format::Jpeg => "JPEG",
            Format::Png => "PNG",
            Format::Gif => "GIF",
            Format::Webp => "WebP",
            Format::Tiff => "TIFF",
            Format::Bmp => "BMP",
            Format::Heic => "HEIC",
            Format::Avif => "AVIF",
            Format::Svg => "SVG",
        }
    }
}

/// 按文件头点得出名的东西：能处理的图片，和 Office 文档里会碰到、本引擎不处理的几种。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// 能处理的图片。
    Image(Format),
    Emf,
    Wmf,
    /// Windows Media Photo（JPEG XR）。
    Wdp,
    Pdf,
}

impl Kind {
    /// 小写名：图片照 [`Format::name`]，别的是 `emf`、`wmf`、`wdp`、`pdf`。
    pub fn name(self) -> &'static str {
        match self {
            Kind::Image(f) => f.name(),
            Kind::Emf => "emf",
            Kind::Wmf => "wmf",
            Kind::Wdp => "wdp",
            Kind::Pdf => "pdf",
        }
    }

    /// 给人看的叫法：图片照 [`Format::label`]，别的是 `EMF`、`WMF`、`WDP`、`PDF`。
    pub fn label(self) -> &'static str {
        match self {
            Kind::Image(f) => f.label(),
            Kind::Emf => "EMF",
            Kind::Wmf => "WMF",
            Kind::Wdp => "WDP",
            Kind::Pdf => "PDF",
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
    pub xmp: Vec<Range<usize>>,
    pub heif_exif: Vec<Range<usize>>,
    pub heif_xmp: Vec<Vec<Range<usize>>>,
    pub extended_xmp: bool,
    pub extended_xmp_ranges: Vec<Range<usize>>,
    pub malformed_heif: bool,
    pub srgb: Option<u8>,
    pub duplicate_exif: Vec<Range<usize>>,
    pub duplicate_heif_exif: Vec<Vec<Range<usize>>>,
    pub text: Vec<([u8; 4], Range<usize>)>,
    pub comments: Vec<Range<usize>>,
    pub app13: Vec<Range<usize>>,
    pub c2pa: Vec<Range<usize>>,
    pub malformed_at: Option<usize>,
    /// HEIC、AVIF 只写了 `nclx` 时的色域代码（ITU-T H.273 的 colour_primaries）。
    pub cicp_primaries: Option<u16>,
    /// PNG 的 `cICP`（色域、传递函数、矩阵、全范围）。
    pub png_cicp: Option<[u8; 4]>,
    /// APNG 的 IDAT 只是封面，不算动画的一帧（第一个 fcTL 在它后面）。
    pub apng_cover: bool,
    /// HEIC、AVIF 裁切前编码的宽高；没有 `clap` 是 `None`。上限按它算。
    pub coded_size: Option<(u32, u32)>,
}

/// GIF 里 XMP 应用扩展块的开头。
const GIF_XMP: &[u8] = b"\x21\xff\x0bXMP DataXMP";

/// 图像数据写没写全，不解码能看出来的那些。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(all(feature = "codecs", feature = "svg")), allow(dead_code))]
pub(crate) enum Structure {
    Whole,
    /// 有图像数据，但没写到结尾（没有 EOI、IEND……）：能解就解开重新编码，不原样交。
    Open,
    /// 没有图像数据。
    Broken,
}

#[cfg_attr(not(all(feature = "codecs", feature = "svg")), allow(dead_code))]
impl Structure {
    /// 给人看的一句；写全了是 `None`。
    pub(crate) fn note(self) -> Option<&'static str> {
        match self {
            Structure::Whole => None,
            Structure::Open => Some("文件没写完（没有结束标记），图像可能不完整"),
            Structure::Broken => Some("没有图像数据，文件不完整"),
        }
    }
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
        self.blocks
            .coded_size
            .or(self.raw_size)
            .is_some_and(|(w, h)| u64::from(w) * u64::from(h) > MAX_DECODE_PIXELS)
    }

    fn check_pixels(&self, limit: u64) -> Result<(), Error> {
        let Some((w, h)) = self.blocks.coded_size.or(self.raw_size) else {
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

/// 点名：能处理的图片加上 EMF、WMF、WDP、PDF；都不是交 `None`。只看文件头的标记，不查文件坏没坏
/// （坏没坏、宽高、方向、DPI 用 [`probe`]）。三家 Office 引擎列图片、拒绝时说清是什么都用它。
pub fn recognize(bytes: &[u8]) -> Option<Kind> {
    let b = bytes;
    if let Some(format) = image_format(b) {
        return Some(Kind::Image(format));
    }
    if b.starts_with(&[1, 0, 0, 0]) && b.get(40..44) == Some(b" EMF") {
        return Some(Kind::Emf);
    }
    // 可放置的 WMF，或直接从 META_HEADER 起的（内存、磁盘两种）
    if b.starts_with(&[0xD7, 0xCD, 0xC6, 0x9A])
        || b.starts_with(&[1, 0, 9, 0])
        || b.starts_with(&[2, 0, 9, 0])
    {
        return Some(Kind::Wmf);
    }
    if b.starts_with(b"II\xBC") {
        return Some(Kind::Wdp);
    }
    b.starts_with(b"%PDF").then_some(Kind::Pdf)
}

/// 只认能处理的图片格式。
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

/// 查图像数据写没写全：PNG、JPEG、GIF、WebP 走一遍容器，不解码；别的格式交给解码器，算写全。
/// 结尾之后的附加数据不管。
#[cfg_attr(not(all(feature = "codecs", feature = "svg")), allow(dead_code))]
pub(crate) fn structure(bytes: &[u8], probe: &Probe) -> Structure {
    match probe.format {
        Format::Png => png_structure(bytes, probe),
        Format::Jpeg => jpeg_structure(bytes),
        Format::Gif => gif_structure(bytes),
        Format::Webp => webp_structure(bytes),
        _ => Structure::Whole,
    }
}

fn ended(data: bool, end: bool) -> Structure {
    match (data, end) {
        (false, _) => Structure::Broken,
        (true, false) => Structure::Open,
        (true, true) => Structure::Whole,
    }
}

fn png_structure(b: &[u8], probe: &Probe) -> Structure {
    let mut pos = 8usize;
    let mut data = false;
    let mut palette = probe.color != ColorModel::Indexed;
    while let (Some(len), Some(kind)) = (be32(b, pos), b.get(pos.saturating_add(4)..pos + 8)) {
        let end = pos.saturating_add(12).saturating_add(len as usize);
        if end > b.len() {
            // 截断的 IDAT 也算有数据，解得开解不开由解码器说
            data |= kind == b"IDAT" && b.len() > pos + 8;
            break;
        }
        match kind {
            b"PLTE" => palette |= len > 0,
            b"IDAT" => data |= len > 0,
            b"IEND" => return ended(data && palette, true),
            _ => {}
        }
        pos = end;
    }
    ended(data && palette, false)
}

fn jpeg_structure(b: &[u8]) -> Structure {
    let mut pos = 2usize;
    let mut data = false;
    let next = |from: usize| {
        b.get(from..)
            .and_then(|r| r.iter().position(|&c| c == 0xff))
            .map_or(b.len(), |i| from + i)
    };
    while pos < b.len() {
        pos = next(pos);
        while byte(b, pos) == Some(0xff) {
            pos += 1;
        }
        let Some(marker) = byte(b, pos) else { break };
        pos += 1;
        match marker {
            0 | 0x01 | 0xd0..=0xd8 => continue,
            0xd9 => return ended(data, true),
            _ => {}
        }
        let Some(end) = be16(b, pos).map(|n| pos + usize::from(n)) else {
            break;
        };
        if end < pos + 2 || end > b.len() {
            break;
        }
        pos = end;
        if marker == 0xda {
            // 扫描数据一直到下一个真的标记
            let start = pos;
            loop {
                pos = next(pos);
                match byte(b, pos + 1) {
                    Some(0 | 0xd0..=0xd7) => pos += 2,
                    _ => break,
                }
            }
            data |= pos > start;
        }
    }
    ended(data, false)
}

fn gif_structure(b: &[u8]) -> Structure {
    let table = |flags: u8| {
        if flags & 0x80 != 0 {
            3 * (2usize << (flags & 7))
        } else {
            0
        }
    };
    let mut pos = 13 + table(byte(b, 10).unwrap_or(0));
    let mut data = false;
    let mut cut = false;
    loop {
        let image = match byte(b, pos) {
            Some(0x3b) => return ended(data, true),
            Some(0x2c) => {
                let Some(flags) = byte(b, pos + 9) else { break };
                pos += 11 + table(flags);
                true
            }
            Some(0x21) => {
                pos += 2;
                false
            }
            _ => break,
        };
        loop {
            let Some(n) = byte(b, pos).map(usize::from) else {
                cut = true;
                break;
            };
            pos += n + 1;
            if n == 0 {
                break;
            }
            data |= image && pos <= b.len();
        }
        if cut {
            break;
        }
    }
    // 块之间夹了杂字节、结尾还在的，播放器照样放
    let tail = b.iter().rev().find(|&&c| c != 0) == Some(&0x3b);
    ended(data, tail && !cut)
}

fn webp_structure(b: &[u8]) -> Structure {
    let mut pos = 12usize;
    let mut data = false;
    while let (Some(kind), Some(len)) = (b.get(pos..pos + 4), le32(b, pos + 4)) {
        let picture = matches!(kind, b"VP8 " | b"VP8L" | b"ANMF");
        let end = (pos + 8).saturating_add(len as usize);
        if end > b.len() {
            return ended(data || picture && b.len() > pos + 8, false);
        }
        data |= picture && len > 0;
        pos = end + (len as usize & 1);
    }
    let size = le32(b, 4).map_or(0, |n| (n as usize).saturating_add(8));
    ended(data, size <= b.len())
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
            pos = b[pos..]
                .iter()
                .position(|&c| c == 0xff)
                .map_or(b.len(), |i| pos + i);
            continue;
        }
        while byte(b, pos) == Some(0xFF) {
            pos += 1;
        }
        let Some(marker) = byte(b, pos) else { break };
        pos += 1;
        if marker == 0 || marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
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
            p.blocks.malformed_at = Some(pos);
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
                } else {
                    p.blocks.duplicate_exif.push(start + 6..end);
                }
            }
            0xE1 if seg.starts_with(b"http://ns.adobe.com/xap/1.0/\0") => {
                p.blocks.xmp_bytes += seg.len();
                p.blocks
                    .xmp
                    .push(start + b"http://ns.adobe.com/xap/1.0/\0".len()..end);
            }
            0xE1 if seg.starts_with(b"http://ns.adobe.com/xmp/extension/\0") => {
                p.blocks.xmp_bytes += seg.len();
                p.blocks.extended_xmp = true;
                p.blocks
                    .extended_xmp_ranges
                    .push(start + b"http://ns.adobe.com/xmp/extension/\0".len()..end);
            }
            0xEB => p.blocks.c2pa.push(start..end),
            0xED => p.blocks.app13.push(start..end),
            0xFE => p.blocks.comments.push(start..end),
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
    let (mut animated, mut seen_data, mut palette) = (false, false, false);
    // 第一个 fcTL 前面有没有 IDAT
    let mut cover = None;
    while let (Some(len), Some(kind)) = (be32(b, pos).map(|l| l as usize), b.get(pos + 4..pos + 8))
    {
        let start = pos + 8;
        let Some(end) = start.checked_add(len) else {
            break;
        };
        if end.checked_add(4).is_none_or(|e| e > b.len()) {
            p.blocks.malformed_at = Some(pos);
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
                if let ExifAt::Range(previous) = &p.blocks.exif {
                    p.blocks.duplicate_exif.push(previous.clone());
                }
                p.blocks.exif = ExifAt::Range(tiff);
            }
            b"sRGB" if data.len() == 1 && data[0] <= 3 => p.blocks.srgb = Some(data[0]),
            b"iCCP" => p.blocks.icc = IccAt::PngChunk(pos..end + 4),
            b"iTXt" if data.starts_with(b"XML:com.adobe.xmp\0") => {
                p.blocks.xmp_bytes += data.len();
                p.blocks.xmp.push(start..end);
            }
            b"tEXt" | b"iTXt" | b"zTXt" => {
                p.blocks.text.push((kind.try_into().ok()?, start..end));
            }
            b"caBX" => p.blocks.c2pa.push(start..end),
            // 规范：在 PLTE、IDAT 之前才算，矩阵只能是 0
            b"cICP" if data.len() == 4 && data[2] == 0 && !seen_data && !palette => {
                p.blocks.png_cicp = data.try_into().ok();
            }
            b"PLTE" => palette = true,
            b"acTL" if !seen_data => {
                p.frames = be32(data, 0)?.max(1);
                animated = true;
            }
            b"IDAT" => seen_data = true,
            b"fcTL" => cover = cover.or(Some(seen_data)),
            b"IEND" => break,
            _ => {}
        }
        pos = end + 4;
    }
    p.raw_size?;
    p.blocks.apng_cover = animated && cover == Some(true);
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
    // 块之间夹了杂字节时上面会提前停，XMP 按开头另找一遍
    let mut at = 13;
    while let Some(i) = b
        .get(at..)
        .and_then(|rest| rest.windows(GIF_XMP.len()).position(|w| w == GIF_XMP))
    {
        let start = at + i + GIF_XMP.len();
        let block = start..skip_blocks(start).unwrap_or(b.len()).min(b.len());
        at = block.end;
        // 抹成空格的不算有
        if gif_packet(b, &block)
            .into_iter()
            .any(|r| b[r].iter().any(|c| !c.is_ascii_whitespace()))
        {
            p.blocks.xmp_bytes += block.len();
            p.blocks.xmp.push(block);
        }
    }
    Some(p)
}

/// GIF 的 XMP 块里，XMP 的字在哪几段：Adobe 的写法是整包直接放，后面接 `01 FF FE …` 收尾；也有照普通子块
/// 一段段写的。
pub(crate) fn gif_packet(b: &[u8], block: &Range<usize>) -> Vec<Range<usize>> {
    let data = &b[block.clone()];
    if let Some(i) = data.windows(3).position(|w| w == [0x01, 0xff, 0xfe]) {
        return std::iter::once(block.start..block.start + i).collect();
    }
    let mut out = Vec::new();
    let mut at = block.start;
    while at < block.end && b[at] != 0 {
        let end = (at + 1 + usize::from(b[at])).min(block.end);
        out.push(at + 1..end);
        at = end;
    }
    out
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
        if end > b.len() {
            p.blocks.malformed_at = Some(pos);
            break;
        }
        let data = b.get(start..end)?;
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
                if let ExifAt::Range(previous) = &p.blocks.exif {
                    p.blocks.duplicate_exif.push(previous.clone());
                }
                p.blocks.exif = ExifAt::Range(tiff);
            }
            b"ICCP" => p.blocks.icc = IccAt::one(start..start + data.len()),
            b"XMP " => {
                p.blocks.xmp_bytes += data.len();
                p.blocks.xmp.push(start..end);
            }
            b"C2PA" => p.blocks.c2pa.push(start..end),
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
        p.blocks.xmp.push(r);
    }
    p.blocks.exif = ExifAt::WholeTiff;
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

/// `ftyp` 里的主品牌和兼容品牌。
fn heif_brands(b: &[u8]) -> impl Iterator<Item = &[u8]> {
    let size = be32(b, 0).unwrap_or(0) as usize;
    let end = size.min(b.len()).min(4096);
    b.get(8..12).into_iter().chain(
        b.get(16..end)
            .unwrap_or(&[])
            .as_chunks::<4>()
            .0
            .iter()
            .map(|x| &x[..]),
    )
}

/// `Exif` 项：4 字节的偏移，后面是 TIFF。
fn heif_exif_orientation(b: &[u8], ranges: &[Range<usize>]) -> Option<u8> {
    let size: usize = ranges.iter().map(|r| r.len()).sum();
    if size > crate::limits::MAX_METADATA_BYTES {
        return None;
    }
    let mut data = Vec::with_capacity(size);
    for r in ranges {
        data.extend_from_slice(b.get(r.clone())?);
    }
    let start = 4usize.checked_add(be32(&data, 0)? as usize)?;
    exif_basics(data.get(start..)?).map(|e| e.orientation)
}

/// `clap` 的宽高（分数，四舍五入，和系统一致）；写得不合法是 `None`。
fn clean_aperture(data: &[u8]) -> Option<(u32, u32)> {
    let side = |at: usize| {
        let (n, d) = (be32(data, at)?, be32(data, at + 4)?);
        let v = (f64::from(n) / f64::from(d)).round();
        (d != 0 && v >= 1.0 && v <= f64::from(u32::MAX)).then_some(v as u32)
    };
    Some((side(0)?, side(8)?))
}

fn heif_brand(b: &[u8]) -> Option<Format> {
    b.get(8..12)?;
    let brands: Vec<_> = heif_brands(b).collect();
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
            1 if end - pos < 16 => break,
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

// iloc 的文件内 extent（含 idat 构造方式）；按项顺序拼接。
type ItemLocations = Vec<(u32, Vec<Range<usize>>)>;

fn heif_locations(b: &[u8], idat: Option<Range<usize>>, file_len: usize) -> Option<ItemLocations> {
    let version = *b.first()?;
    if version > 2 {
        return None;
    }
    let sizes = *b.get(4)?;
    let base_sizes = *b.get(5)?;
    let mut at = 6usize;
    let mut read = |n: usize| -> Option<u64> {
        if n > 8 {
            return None;
        }
        let v = b.get(at..at.checked_add(n)?)?;
        at += n;
        Some(v.iter().fold(0, |a, &x| (a << 8) | u64::from(x)))
    };
    let count = read(if version < 2 { 2 } else { 4 })?;
    let mut result = Vec::new();
    let mut total = 0;
    if count > 100_000 {
        return None;
    }
    for _ in 0..count {
        let id = read(if version < 2 { 2 } else { 4 })? as u32;
        let method = if version > 0 { read(2)? & 15 } else { 0 };
        let reference = read(2)?;
        let base = read(usize::from(base_sizes >> 4))?;
        let extents = read(2)?;
        total += extents as usize;
        if total > crate::limits::MAX_HEIF_REFERENCES {
            return None;
        }
        let mut ranges = Vec::new();
        let area = match method {
            0 => Some(0..file_len),
            1 => idat.clone(),
            _ => None,
        };
        for _ in 0..extents {
            if version > 0 {
                read(usize::from(base_sizes & 15))?;
            }
            let offset = read(usize::from(sizes >> 4))?;
            let len = read(usize::from(sizes & 15))?;
            if let Some(a) = &area {
                if reference != 0 {
                    continue;
                }
                let delta = usize::try_from(base.checked_add(offset)?).ok()?;
                let start = a.start.checked_add(delta)?;
                let end = if len == 0 {
                    a.end
                } else {
                    start.checked_add(usize::try_from(len).ok()?)?
                };
                if start <= end && end <= a.end {
                    ranges.push(start..end);
                }
            }
        }
        if ranges.len() as u64 == extents && !ranges.is_empty() {
            result.push((id, ranges));
        }
    }
    Some(result)
}

fn heif(b: &[u8], mut format: Format) -> Option<Probe> {
    let top = boxes(b, 0..b.len());
    let meta = top.iter().find(|x| &x.kind == b"meta")?;
    // meta 是 FullBox：先跳过版本和标志
    let children = boxes(b, meta.body.start + 4..meta.body.end);
    let mut primary = None;
    let mut items: Vec<(u32, HeifItem)> = Vec::new();
    let mut props: Vec<Bx> = Vec::new();
    let idat = children
        .iter()
        .find(|x| &x.kind == b"idat")
        .map(|x| x.body.clone());
    let mut item_locations = Vec::new();
    let mut assoc: Vec<(u32, Vec<u16>)> = Vec::new();
    let mut refs: Vec<([u8; 4], u32, Vec<u32>)> = Vec::new();
    let mut malformed = false;
    let mut reference_count = 0usize;
    let mut found_iloc = false;
    for c in &children {
        let s = c.body.start;
        match &c.kind {
            b"iloc" => {
                if found_iloc {
                    malformed = true;
                    continue;
                }
                found_iloc = true;
                match heif_locations(b.get(c.body.clone())?, idat.clone(), b.len()) {
                    Some(locations) => item_locations = locations,
                    None => malformed = true,
                }
            }
            b"pitm" => {
                let data = &b[c.body.clone()];
                primary = match data.first() {
                    Some(0) => be16(data, 4).map(u32::from),
                    Some(1) => be32(data, 4),
                    _ => None,
                };
            }
            b"iinf" => {
                let data = &b[c.body.clone()];
                let count = match data.first() {
                    Some(0) => be16(data, 4).map(u32::from),
                    Some(_) => be32(data, 4),
                    None => None,
                };
                let Some(count) = count else {
                    malformed = true;
                    continue;
                };
                let first = if data[0] == 0 { s + 6 } else { s + 8 };
                let entries = boxes(b, first..c.body.end);
                if entries.len() != count as usize
                    || entries.last().map_or(first, |i| i.body.end) != c.body.end
                {
                    malformed = true;
                }
                for infe in entries {
                    if &infe.kind != b"infe" {
                        continue;
                    }
                    let data = &b[infe.body.clone()];
                    let Some((&version, &flags)) = data.first().zip(data.get(3)) else {
                        malformed = true;
                        continue;
                    };
                    if version < 2 {
                        continue;
                    }
                    let (id, at) = if version == 2 {
                        (be16(data, 4).map(u32::from), 6)
                    } else {
                        (be32(data, 4), 8)
                    };
                    let (Some(id), Some(kind)) = (id, data.get(at + 2..at + 6)) else {
                        malformed = true;
                        continue;
                    };
                    let mut item = HeifItem {
                        kind: kind.try_into().unwrap(),
                        hidden: flags & 1 == 1,
                        mime_xmp: false,
                    };
                    if kind == b"mime" {
                        if let Some(name_end) = cstr_end(data, at + 6, data.len())
                            && let Some(ct_end) = cstr_end(data, name_end + 1, data.len())
                        {
                            item.mime_xmp = &data[name_end + 1..ct_end] == b"application/rdf+xml";
                        } else {
                            malformed = true;
                        }
                    }
                    items.push((id, item));
                }
            }
            b"iref" => {
                let Some(&version) = b[c.body.clone()].first() else {
                    malformed = true;
                    continue;
                };
                if c.body.len() < 4 || version > 1 {
                    malformed = true;
                    continue;
                }
                let children = boxes(b, s + 4..c.body.end);
                if children.last().map_or(s + 4, |r| r.body.end) != c.body.end {
                    malformed = true;
                }
                for r in children {
                    let data = &b[r.body.clone()];
                    let w = if version == 0 { 2 } else { 4 };
                    let read_id = |at: usize| {
                        if w == 2 {
                            be16(data, at).map(u32::from)
                        } else {
                            be32(data, at)
                        }
                    };
                    let (Some(from), Some(n)) = (read_id(0), be16(data, w)) else {
                        malformed = true;
                        break;
                    };
                    reference_count += usize::from(n);
                    if reference_count > crate::limits::MAX_HEIF_REFERENCES
                        || data.len() != w + 2 + usize::from(n) * w
                    {
                        malformed = true;
                        break;
                    }
                    let to = (0..usize::from(n))
                        .filter_map(|k| read_id(w + 2 + k * w))
                        .collect();
                    refs.push((r.kind, from, to));
                }
            }
            b"iprp" => {
                for x in boxes(b, c.body.clone()) {
                    if &x.kind == b"ipco" {
                        props = boxes(b, x.body.clone());
                    } else if &x.kind == b"ipma" {
                        let data = &b[x.body.clone()];
                        let (Some(version), Some(flags), Some(count)) =
                            (byte(data, 0), be32(data, 0), be32(data, 4))
                        else {
                            malformed = true;
                            continue;
                        };
                        let mut at = 8;
                        for _ in 0..count.min(100_000) {
                            let id = if version < 1 {
                                let v = be16(data, at).map(u32::from);
                                at += 2;
                                v
                            } else {
                                let v = be32(data, at);
                                at += 4;
                                v
                            };
                            let Some(id) = id else {
                                malformed = true;
                                break;
                            };
                            let Some(n) = byte(data, at) else {
                                malformed = true;
                                break;
                            };
                            at += 1;
                            let mut list = Vec::new();
                            for _ in 0..n {
                                let index = if flags & 1 == 1 {
                                    let v = be16(data, at).map(|v| v & 0x7fff);
                                    at += 2;
                                    v
                                } else {
                                    let v = byte(data, at).map(|v| u16::from(v & 0x7f));
                                    at += 1;
                                    v
                                };
                                if let Some(i) = index {
                                    list.push(i);
                                } else {
                                    malformed = true;
                                    break;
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
    p.blocks.malformed_heif = malformed;
    let mut rotation = 0u8;
    let mut mirror: Option<u8> = None;
    let mut mirror_first = true;
    let mut clap = None;
    let main = prop_of(primary);
    // 老 iPhone 的网格图只在分块上写 `colr`，主图没有；系统照分块的算
    let tile_color = refs
        .iter()
        .find(|(k, from, _)| k == b"dimg" && *from == primary)
        .and_then(|(_, _, to)| to.first())
        .filter(|_| !main.iter().any(|x| &x.kind == b"colr"))
        .into_iter()
        .flat_map(|&id| prop_of(id))
        .filter(|x| &x.kind == b"colr");
    for x in main.iter().copied().chain(tile_color) {
        let s = x.body.start;
        let data = &b[x.body.clone()];
        match &x.kind {
            b"ispe" => p.raw_size = be32(data, 4).zip(be32(data, 8)),
            b"irot" => {
                rotation = byte(data, 0)? & 3;
                mirror_first = mirror.is_some();
            }
            b"imir" => mirror = Some(byte(data, 0)? & 1),
            b"clap" => clap = clean_aperture(data),
            b"pixi" => p.bit_depth = byte(data, 5),
            b"colr" => match data.get(..4) {
                Some(b"prof" | b"rICC") => {
                    p.blocks.icc = IccAt::one(s + 4..x.body.end);
                }
                Some(b"nclx") => p.blocks.cicp_primaries = be16(data, 4),
                _ => {}
            },
            _ => {}
        }
    }
    if let Some((w, h)) = clap
        && let Some(coded) = p.raw_size
        && w <= coded.0
        && h <= coded.1
    {
        p.blocks.coded_size = Some(coded);
        p.raw_size = Some((w, h));
    }
    // 按关联里的先后做：irot 逆时针转 90° 的倍数，imir 0 上下翻、1 左右翻（每种组合都和系统对过）
    p.orientation = match (mirror, mirror_first) {
        (None, _) => [1, 8, 3, 6],
        (Some(0), false) => [4, 5, 2, 7],
        (Some(0), true) => [4, 7, 2, 5],
        (Some(_), false) => [2, 7, 4, 5],
        (Some(_), true) => [2, 5, 4, 7],
    }[usize::from(rotation)];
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
        let metadata_primary = !is_target(b"cdsc", false, *id)
            || refs
                .iter()
                .any(|(k, from, to)| k == b"cdsc" && *from == *id && to.contains(&primary));
        if metadata_primary && item.mime_xmp {
            p.blocks.xmp_bytes += 1;
            if let Some((_, ranges)) = item_locations.iter().find(|(key, _)| key == id) {
                p.blocks.heif_xmp.push(ranges.clone());
            } else {
                p.blocks.heif_xmp.push(Vec::new());
            }
        }
        if metadata_primary && &item.kind == b"Exif" {
            if matches!(p.blocks.exif, ExifAt::Heif) {
                p.blocks
                    .duplicate_heif_exif
                    .push(p.blocks.heif_exif.clone());
                if p.blocks.heif_exif.is_empty() {
                    p.blocks.malformed_heif = true;
                }
            }
            p.blocks.exif = ExifAt::Heif;
            p.blocks.heif_exif.clear();
            if let Some((_, ranges)) = item_locations.iter().find(|(key, _)| key == id) {
                p.blocks.heif_exif = ranges.clone();
            }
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
    for x in &top {
        if &x.kind == b"uuid"
            && b.get(x.body.start..x.body.start + 16)
                == Some(&[
                    0xd8, 0xfe, 0xc3, 0xd6, 0x1b, 0x0e, 0x48, 0x3c, 0x92, 0x97, 0x58, 0x28, 0x87,
                    0x7e, 0xc4, 0x81,
                ])
        {
            p.blocks.c2pa.push(x.body.clone());
        }
    }
    // 老 iPhone 的 HEIC 没写 irot / imir，方向只在 EXIF 里，系统照它显示；写了的、带 miaf 品牌的不看 EXIF，
    // 不然会转两次
    let turned = props.iter().any(|x| matches!(&x.kind, b"irot" | b"imir"));
    if !turned && !heif_brands(b).any(|x| x == b"miaf") {
        p.orientation = heif_exif_orientation(b, &p.blocks.heif_exif).unwrap_or(1);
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

    /// 网格图的主图没写色彩时照分块的；自己写了的不看分块
    #[test]
    fn heif_grid_takes_the_color_of_its_tiles() {
        fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
            let mut out = (body.len() as u32 + 8).to_be_bytes().to_vec();
            out.extend(kind);
            out.extend(body);
            out
        }
        let file = |own_color: bool| {
            let infe = |id: u8, kind: &[u8; 4]| {
                bx(
                    b"infe",
                    &[&[2, 0, 0, 0, 0, id, 0, 0], &kind[..], &[0]].concat(),
                )
            };
            let iinf = [&[0; 4][..], &[0, 2], &infe(1, b"grid"), &infe(2, b"hvc1")].concat();
            let ispe = bx(b"ispe", &[0, 0, 0, 0, 0, 0, 0, 64, 0, 0, 0, 32]);
            let icc = bx(b"colr", b"profTILE");
            let nclx = bx(b"colr", &[b'n', b'c', b'l', b'x', 0, 1, 0, 13, 0, 6, 0x80]);
            let main: &[u8] = if own_color { &[2, 1, 3] } else { &[1, 1] };
            let ipma = [&[0, 0, 0, 0, 0, 0, 0, 2, 0, 1][..], main, &[0, 2, 1, 2]].concat();
            let iprp = [bx(b"ipco", &[ispe, icc, nclx].concat()), bx(b"ipma", &ipma)].concat();
            let dimg = bx(b"dimg", &[0, 1, 0, 1, 0, 2]);
            let meta = [
                vec![0; 4],
                bx(b"pitm", &[0, 0, 0, 0, 0, 1]),
                bx(b"iinf", &iinf),
                bx(b"iref", &[vec![0; 4], dimg].concat()),
                bx(b"iprp", &iprp),
            ]
            .concat();
            [bx(b"ftyp", b"heic\0\0\0\0mif1heic"), bx(b"meta", &meta)].concat()
        };
        let bytes = file(false);
        let p = probe(&bytes).unwrap();
        assert_eq!(p.size(), Some((64, 32)));
        let at = bytes.windows(4).position(|w| w == b"TILE").unwrap();
        assert_eq!(p.blocks.icc, IccAt::one(at..at + 4));
        let p = probe(&file(true)).unwrap();
        assert!(p.blocks.icc == IccAt::None && p.blocks.cicp_primaries == Some(1));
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
    fn names_what_office_files_carry() {
        let mut emf = vec![1, 0, 0, 0];
        emf.resize(40, 0);
        emf.extend_from_slice(b" EMF");
        for (bytes, kind, name, label) in [
            (emf.as_slice(), Kind::Emf, "emf", "EMF"),
            (&[0xD7, 0xCD, 0xC6, 0x9A, 0], Kind::Wmf, "wmf", "WMF"),
            (&[1, 0, 9, 0, 0, 3], Kind::Wmf, "wmf", "WMF"),
            (&[2, 0, 9, 0, 0, 3], Kind::Wmf, "wmf", "WMF"),
            (b"II\xBC\x01", Kind::Wdp, "wdp", "WDP"),
            (b"%PDF-1.7", Kind::Pdf, "pdf", "PDF"),
            (b"\xFF\xD8\xFF", Kind::Image(Format::Jpeg), "jpeg", "JPEG"),
            (b"<svg/>", Kind::Image(Format::Svg), "svg", "SVG"),
        ] {
            let got = recognize(bytes).unwrap();
            assert_eq!((got, got.name(), got.label()), (kind, name, label));
        }
        assert_eq!(recognize(b"hello"), None);
        assert_eq!(recognize(b"<?xml version='1.0'?><html/>"), None);
        assert_eq!(recognize(&[1, 0, 0, 0]), None);
        // 不处理的照旧不当图片
        assert_eq!(probe(b"%PDF-1.7").unwrap_err(), Error::NotImage);
    }

    /// 三家原来各自认的坏文件：标记对、宽高读不出，格式仍点得出名，`probe` 报坏了。
    #[test]
    fn broken_headers_keep_their_name() {
        for (bytes, format) in [
            (
                &b"\x89PNG\r\n\x1a\n\0\0\0\x04abcd1234\0\0\0\0"[..],
                Format::Png,
            ),
            (&[0xFF, 0xD8, 0xFF, 0xDA, 0, 2], Format::Jpeg),
            (b"GIF89a\x01", Format::Gif),
        ] {
            assert_eq!(recognize(bytes), Some(Kind::Image(format)));
            assert!(matches!(probe(bytes), Err(Error::DecodeFailed(_))));
        }
    }

    #[test]
    fn heif_orientation_table() {
        assert_eq!(oriented_size(640, 480, 6), (480, 640));
        assert_eq!(oriented_size(640, 480, 3), (640, 480));
    }
}
