//! 文件头已记下的位置只取一次；每个元数据块限量，解压和拼接的一份文件合计限量，解析不了记 note。

use crate::limits::MAX_METADATA_BYTES as MAX;
use crate::sniff::{self, ExifAt, Format, IccAt, Probe};
use crate::{Cancel, Error};
use std::{
    borrow::Cow,
    io::{Cursor, Read},
};

use super::aigc::{self, Comment, Mark};
use super::{c2pa, exif, xmp};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextBlock {
    pub kind: [u8; 4],
    pub key: String,
    /// 原 PNG 块（长度、类型、数据、CRC）。
    pub raw: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct Extracted {
    pub exif: Option<Vec<u8>>,
    pub whole_tiff: bool,
    pub(crate) exif_summary: Option<super::ExifSummary>,
    pub xmp: Vec<String>,
    pub(crate) embedded_xmp: Vec<String>,
    pub(crate) invalid_embedded_xmp: bool,
    pub extended_xmp: bool,
    pub icc: Option<Vec<u8>>,
    pub srgb: Option<u8>,
    /// PNG 的 `cICP`；有它时 ICC、`sRGB` 都不作数。
    pub(crate) cicp: Option<[u8; 4]>,
    pub text: Vec<TextBlock>,
    pub comments: Vec<Vec<u8>>,
    pub app13: Vec<Vec<u8>>,
    pub aigc: Vec<Mark>,
    pub c2pa: Option<c2pa::Credential>,
    pub notes: Vec<String>,
    pub(crate) unreadable: Vec<String>,
    pub(crate) unreadable_marker: bool,
    /// `Raw profile type …` 文字块、APP13 里有标识：带不走的，整理时要删这些块就得停。
    pub(crate) buried_block: bool,
    /// 同上，EXIF 里的 IPTC、Photoshop 块。
    pub(crate) buried_exif: bool,
}

impl Extracted {
    pub(crate) fn unreadable(&mut self, name: &str, raw: &[u8]) {
        self.lost(name, possible_marker(raw), raw.len() > MAX);
    }

    /// 记一块没读成的。`marker`：里面有、或说不准有没有标识，整理时不能丢也不能留。
    fn lost(&mut self, name: &str, marker: bool, over: bool) {
        let label = format!("{name}（读不懂）");
        let reason = if marker {
            "疑似 AIGC 标识，不能确认完整"
        } else {
            "整理时不搬"
        };
        let limit = if over { "超过 16 MB，" } else { "" };
        self.notes.push(format!("{label}，{limit}{reason}"));
        if name != "扩展 XMP" && !self.unreadable.contains(&label) {
            self.unreadable.push(label);
        }
        self.unreadable_marker |= marker;
    }

    pub fn present(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        if self.exif.is_some() {
            v.push("EXIF");
        }
        if !self.xmp.is_empty() || !self.embedded_xmp.is_empty() {
            v.push("XMP");
        }
        if self.extended_xmp {
            v.push("扩展 XMP");
        }
        if self.icc.is_some() {
            v.push("ICC");
        }
        if !self.text.is_empty() {
            v.push("PNG 文字块");
        }
        if !self.comments.is_empty() {
            v.push("JPEG 注释");
        }
        if !self.app13.is_empty() {
            v.push("APP13");
        }
        if !self.aigc.is_empty() {
            v.push("AIGC");
        }
        if self.c2pa.is_some() {
            v.push("C2PA");
        }
        v
    }
}

/// 原字节里有没有标识的影子；UTF-16 写的也认。
pub(crate) fn possible_marker(raw: &[u8]) -> bool {
    [b"tc260.org.cn".as_slice(), b"AIGC"].iter().any(|needle| {
        raw.windows(needle.len())
            .any(|w| w.eq_ignore_ascii_case(needle))
            || raw.windows(needle.len() * 2 - 1).any(|w| {
                w[1] == 0
                    && w.iter().enumerate().all(|(i, c)| {
                        if i % 2 == 0 {
                            c.eq_ignore_ascii_case(&needle[i / 2])
                        } else {
                            *c == 0
                        }
                    })
            })
    })
}

/// 要丢的一份 XMP 里有没有标识的影子；读得懂的，只声明了命名空间、没写标识的不算。
fn xmp_marker(raw: &[u8]) -> bool {
    match xmp::packet(raw).filter(|xml| xmp::aigc_values(xml).is_ok()) {
        Some(xml) => possible_marker(xml.replace(xmp::AIGC, "").as_bytes()),
        None => possible_marker(raw),
    }
}

/// ImageMagick 的 `Raw profile type …`（ICC 除外）里有没有标识。内容是十六进制，前面有名字、长度两行；
/// 不管这两行怎么写，把十六进制的字都收下来，错开半个字节的两种读法都看。
fn profile_marker(content: &[u8]) -> bool {
    let digits: Vec<u8> = content
        .iter()
        .filter_map(|&c| char::from(c).to_digit(16).map(|d| d as u8))
        .collect();
    let decode = |digits: &[u8]| -> Vec<u8> {
        let (pairs, _) = digits.as_chunks::<2>();
        pairs.iter().map(|[hi, lo]| hi << 4 | lo).collect()
    };
    aigc::shaped(content)
        || aigc::shaped(&decode(&digits))
        || aigc::shaped(&decode(digits.get(1..).unwrap_or(&[])))
}

/// Photoshop 的资源大了会拆在几段 APP13 里，接起来再看。
fn app13_marker(segments: &[Vec<u8>]) -> bool {
    let joined: Vec<u8> = segments
        .iter()
        .flat_map(|s| s.strip_prefix(b"Photoshop 3.0\0").unwrap_or(s))
        .copied()
        .collect();
    aigc::shaped(&joined)
}

/// 一份文件里解压、拼接元数据的总额度：每块各自不超还不够，很多小块能一起撑爆内存。
pub(crate) struct Budget<'a> {
    left: usize,
    cancel: &'a Cancel,
}

/// 块里的内容：读全了，或只看到一截（流坏了、额度用完）。
enum Content<'a> {
    Whole(Cow<'a, [u8]>),
    Cut { seen: Vec<u8>, over: bool },
    Bad,
}

impl<'a> Budget<'a> {
    pub(crate) fn new(cancel: &'a Cancel) -> Self {
        Self { left: MAX, cancel }
    }

    /// 用掉的额度不还：一串解压炸弹每个都重来一遍也很慢。
    fn inflate(&mut self, data: &[u8]) -> Content<'static> {
        let mut out = Vec::new();
        let mut reader = flate2::read::ZlibDecoder::new(data);
        let mut buf = [0; 64 * 1024];
        loop {
            if self.cancel.check().is_err() {
                return Content::Cut {
                    seen: out,
                    over: false,
                };
            }
            match reader.read(&mut buf) {
                Ok(0) => return Content::Whole(out.into()),
                Ok(n) if n > self.left => {
                    out.extend_from_slice(&buf[..self.left]);
                    self.left = 0;
                    return Content::Cut {
                        seen: out,
                        over: true,
                    };
                }
                Ok(n) => {
                    self.left -= n;
                    out.extend_from_slice(&buf[..n]);
                }
                Err(_) => {
                    return Content::Cut {
                        seen: out,
                        over: false,
                    };
                }
            }
        }
    }

    fn joined(&mut self, bytes: &[u8], ranges: &[std::ops::Range<usize>]) -> Option<Vec<u8>> {
        let size = ranges
            .iter()
            .try_fold(0usize, |sum, r| sum.checked_add(r.len()))?;
        if size == 0 || size > self.left {
            return None;
        }
        self.left -= size;
        let mut out = Vec::with_capacity(size);
        for r in ranges {
            out.extend_from_slice(bytes.get(r.clone())?);
        }
        Some(out)
    }
}

fn valid_crc(bytes: &[u8], r: &std::ops::Range<usize>) -> bool {
    if let Some(data) = r
        .start
        .checked_sub(4)
        .and_then(|start| bytes.get(start..r.end))
        && let Some(expected) = bytes.get(r.end..r.end + 4)
    {
        let mut crc = flate2::Crc::new();
        crc.update(data);
        return crc.sum().to_be_bytes() == expected;
    }
    false
}

fn key_and_rest(b: &[u8]) -> Option<(&[u8], &[u8])> {
    let end = b.iter().position(|&c| c == 0)?;
    Some((&b[..end], &b[end + 1..]))
}

fn itxt<'a>(rest: &'a [u8], budget: &mut Budget<'_>) -> Content<'a> {
    let parts = || {
        let flag = *rest.first()?;
        if rest.get(1) != Some(&0) {
            return None;
        }
        let (_, r) = key_and_rest(rest.get(2..)?)?;
        let (_, r) = key_and_rest(r)?;
        Some((flag, r))
    };
    match parts() {
        Some((0, r)) => Content::Whole(Cow::Borrowed(r)),
        Some((1, r)) => budget.inflate(r),
        _ => Content::Bad,
    }
}

fn text_content<'a>(kind: [u8; 4], rest: &'a [u8], budget: &mut Budget<'_>) -> Content<'a> {
    match &kind {
        b"tEXt" => Content::Whole(Cow::Borrowed(rest)),
        b"zTXt" if rest.first() == Some(&0) => budget.inflate(&rest[1..]),
        b"iTXt" => itxt(rest, budget),
        _ => Content::Bad,
    }
}

/// `tEXt`、`zTXt` 是 Latin-1，`iTXt` 是 UTF-8。
fn text_string(kind: [u8; 4], content: &[u8]) -> Option<String> {
    if &kind == b"iTXt" {
        std::str::from_utf8(content).ok().map(str::to_owned)
    } else {
        Some(content.iter().map(|&c| char::from(c)).collect())
    }
}

pub(crate) fn icc_bytes(
    bytes: &[u8],
    probe: &Probe,
    budget: &mut Budget<'_>,
) -> Result<Option<Vec<u8>>, String> {
    let bad = || "ICC 结构坏了或超过 16 MB，没读".to_string();
    match &probe.blocks.icc {
        IccAt::None => Ok(None),
        IccAt::Ranges(rs) => {
            if rs.iter().map(|r| r.len()).sum::<usize>() > MAX {
                return Err(bad());
            }
            let mut data = Vec::new();
            for r in rs {
                data.extend_from_slice(bytes.get(r.clone()).ok_or_else(bad)?);
            }
            Ok(Some(data))
        }
        IccAt::PngChunk(r) => {
            let chunk = bytes.get(r.clone()).ok_or_else(bad)?;
            let (_, rest) = key_and_rest(
                chunk
                    .get(8..chunk.len().checked_sub(4).ok_or_else(bad)?)
                    .ok_or_else(bad)?,
            )
            .ok_or_else(bad)?;
            if rest.first() != Some(&0) {
                return Err(bad());
            }
            match budget.inflate(&rest[1..]) {
                Content::Whole(icc) => Ok(Some(icc.into_owned())),
                _ => Err(bad()),
            }
        }
    }
}

/// JPEG 的扩展 XMP，按 GUID 分组、照偏移拼。`Err` 是拼不齐的（缺段、重叠、总长不一、超限），里面是看得到的字。
pub(crate) fn extended_xmp(bytes: &[u8], probe: &Probe) -> Vec<Result<Vec<u8>, Vec<u8>>> {
    let word = |raw: &[u8], at: usize| {
        u32::from_be_bytes([raw[at], raw[at + 1], raw[at + 2], raw[at + 3]]) as usize
    };
    let mut out = Vec::new();
    // GUID → （总长、偏移、内容）
    type Part<'a> = (usize, usize, &'a [u8]);
    let mut groups = std::collections::BTreeMap::<&[u8], Vec<Part<'_>>>::new();
    for r in &probe.blocks.extended_xmp_ranges {
        let raw = &bytes[r.clone()];
        if raw.len() < 40 {
            out.push(Err(raw.to_vec()));
            continue;
        }
        groups
            .entry(&raw[..32])
            .or_default()
            .push((word(raw, 32), word(raw, 36), &raw[40..]));
    }
    for (_, mut parts) in groups {
        parts.sort_by_key(|(_, offset, _)| *offset);
        let total = parts[0].0;
        let mut joined = Vec::new();
        let mut whole = total <= MAX;
        for (size, offset, part) in parts {
            whole &= size == total && offset == joined.len();
            // 重叠的只接没有的那截，标识不会被接断
            let seen = joined.len().saturating_sub(offset).min(part.len());
            joined.extend_from_slice(&part[seen..]);
        }
        whole &= joined.len() == total;
        out.push(if whole { Ok(joined) } else { Err(joined) });
    }
    out
}

pub fn extract(bytes: &[u8], probe: &Probe) -> Extracted {
    // 没有别人拿着这个取消，不会中途停
    extract_with(bytes, probe, &Cancel::new()).unwrap_or_default()
}

/// 同 [`extract`]，逐块查取消。
pub(crate) fn extract_with(
    bytes: &[u8],
    probe: &Probe,
    cancel: &Cancel,
) -> Result<Extracted, Error> {
    let b = &probe.blocks;
    let mut budget = Budget::new(cancel);
    let mut out = Extracted {
        whole_tiff: matches!(b.exif, ExifAt::WholeTiff),
        extended_xmp: b.extended_xmp,
        srgb: b.srgb,
        cicp: b.png_cicp,
        ..Default::default()
    };
    for r in &b.duplicate_exif {
        out.unreadable("EXIF（多份结构）", bytes.get(r.clone()).unwrap_or(bytes));
    }
    for ranges in &b.duplicate_heif_exif {
        cancel.check()?;
        let raw = budget.joined(bytes, ranges);
        out.unreadable("EXIF（多份结构）", raw.as_deref().unwrap_or(bytes));
    }
    if b.malformed_heif {
        out.unreadable("HEIF 元数据", bytes);
    }
    if let Some(at) = b.malformed_at {
        out.unreadable("元数据所在容器截断", &bytes[at..]);
    }
    out.exif = match &b.exif {
        ExifAt::None => None,
        ExifAt::Range(r) if r.len() <= MAX => bytes.get(r.clone()).map(|x| x.to_vec()),
        ExifAt::WholeTiff => Some(bytes.to_vec()),
        ExifAt::Heif if !b.malformed_heif => {
            if b.heif_exif.is_empty() {
                ::exif::Reader::new()
                    .read_from_container(&mut Cursor::new(bytes))
                    .ok()
                    .and_then(|e| (e.buf().len() <= MAX).then(|| e.buf().to_vec()))
            } else {
                budget.joined(bytes, &b.heif_exif).and_then(|data| {
                    let n = u32::from_be_bytes(data.get(..4)?.try_into().ok()?) as usize;
                    Some(data.get(4usize.checked_add(n)?..)?.to_vec())
                })
            }
        }
        _ => None,
    };
    if probe.has_exif() && out.exif.is_none() {
        let raw = match &b.exif {
            ExifAt::Range(r) => bytes.get(r.clone()).unwrap_or(bytes),
            _ => bytes,
        };
        out.unreadable("EXIF", raw);
    }
    if let Some(data) = &out.exif {
        out.buried_exif = match exif::photoshop(data) {
            Ok(blocks) => blocks.iter().any(|raw| aigc::shaped(raw)),
            // 整个文件就是 TIFF 的，别拿像素去碰运气
            Err(_) => !out.whole_tiff && aigc::shaped(data),
        };
    }
    if let Some(data) = out.exif.take() {
        match ::exif::Reader::new().read_raw(data.clone()) {
            Ok(e) => {
                out.exif_summary = Some(super::summary(&e, &mut out.notes));
                if let Some(raw) = exif::comment(&e) {
                    match aigc::comment("exif_user_comment", raw, &mut out.notes) {
                        Comment::Mark(mark) => out.aigc.push(mark),
                        Comment::Ordinary => {}
                        Comment::Suspicious => out.lost("EXIF UserComment", true, false),
                    }
                    out.exif = Some(data);
                } else if e
                    .get_field(::exif::Tag::UserComment, ::exif::In::PRIMARY)
                    .is_some()
                {
                    out.unreadable("EXIF UserComment", &data);
                    // 无法确认注释内容时整块不搬。
                    out.exif_summary = None;
                } else {
                    out.exif = Some(data);
                }
            }
            Err(_) => out.unreadable("EXIF", &data),
        }
    }
    if (!b.duplicate_exif.is_empty() || !b.duplicate_heif_exif.is_empty())
        && let Some(data) = out.exif.take()
    {
        out.unreadable("EXIF（多份结构）", &data);
        out.unreadable_marker |= !out.aigc.is_empty();
    }
    cancel.check()?;
    // 扩展包不搬；按 GUID 和偏移重组，防止标识跨段时漏查。
    for joined in extended_xmp(bytes, probe) {
        let (Ok(raw) | Err(raw)) = &joined;
        // 重叠的几段写得不一样时，拼的那份只留了一种，每段再各看一遍
        let marker = xmp_marker(raw)
            || joined.is_err()
                && b.extended_xmp_ranges
                    .iter()
                    .any(|r| possible_marker(&bytes[r.clone()]));
        let size = raw.len();
        out.lost("扩展 XMP", marker, size > MAX);
    }
    if !out.whole_tiff
        && let Some(data) = out.exif.as_ref()
    {
        match exif::embedded_xmp(data) {
            Ok(packets) => {
                for raw in packets {
                    if let Some(packet) = xmp::packet(&raw)
                        && let Ok(values) = xmp::aigc_values(packet)
                    {
                        for raw in values {
                            out.aigc.push(Mark::explicit("xmp", raw, &mut out.notes));
                        }
                        out.embedded_xmp.push(packet.to_string());
                    } else {
                        out.unreadable("EXIF 内嵌 XMP", &raw);
                        // 整理时从 EXIF 抽掉这条，其他字段仍可搬运。
                        out.invalid_embedded_xmp = true;
                    }
                }
            }
            Err(_) => {
                let data = out.exif.take().unwrap();
                out.unreadable("EXIF", &data);
            }
        }
    }
    let png = probe.format == Format::Png;
    let gif = probe.format == Format::Gif;
    let plain = b.xmp.iter().map(|r| (std::slice::from_ref(r), false));
    let items = b.heif_xmp.iter().filter(|_| !b.malformed_heif);
    for (ranges, item) in plain.chain(items.map(|rs| (rs.as_slice(), true))) {
        cancel.check()?;
        let raw = if item {
            budget.joined(bytes, ranges).map(Cow::Owned)
        } else if gif {
            budget
                .joined(bytes, &sniff::gif_packet(bytes, &ranges[0]))
                .map(Cow::Owned)
        } else {
            bytes.get(ranges[0].clone()).map(Cow::Borrowed)
        };
        let Some(raw) = raw else {
            out.unreadable("XMP", bytes);
            continue;
        };
        let crc_ok = !png || valid_crc(bytes, &ranges[0]);
        let content = if !png {
            Content::Whole(Cow::Borrowed(raw.as_ref()))
        } else if let Some((_, rest)) = key_and_rest(&raw) {
            itxt(rest, &mut budget)
        } else {
            Content::Bad
        };
        match content {
            Content::Whole(xml) if crc_ok && xml.len() <= MAX => {
                if let Some(packet) = xmp::packet(&xml)
                    && let Ok(values) = xmp::aigc_values(packet)
                {
                    for raw in values {
                        out.aigc.push(Mark::explicit("xmp", raw, &mut out.notes));
                    }
                    out.xmp.push(packet.to_string());
                } else {
                    out.unreadable("XMP", &xml);
                    out.unreadable_marker |= gif && possible_marker(&bytes[ranges[0].clone()]);
                }
            }
            Content::Whole(xml) => out.unreadable("XMP", &xml),
            // 压缩的只解开一截：标识可能在没看到的那截里
            Content::Cut { over, .. } => out.lost("XMP", true, over),
            Content::Bad => out.unreadable("XMP", &raw),
        }
    }
    if probe.has_xmp() && b.xmp.is_empty() && b.heif_xmp.is_empty() && !b.extended_xmp {
        out.unreadable("XMP", bytes);
    }
    cancel.check()?;
    match icc_bytes(bytes, probe, &mut budget) {
        Ok(icc) => out.icc = icc,
        Err(note) => out.notes.push(note),
    }
    for (kind, r) in &b.text {
        cancel.check()?;
        let Some(data) = bytes.get(r.clone()) else {
            out.unreadable("PNG 文字块", bytes);
            continue;
        };
        let Some((key, rest)) = key_and_rest(data).filter(|_| data.len() <= MAX) else {
            out.unreadable("PNG 文字块", data);
            continue;
        };
        let key: String = key.iter().map(|&c| char::from(c)).collect();
        let profile = profile_kind(&key);
        let content = text_content(*kind, rest, &mut budget);
        if profile.is_some() {
            out.buried_block |= match &content {
                Content::Whole(text) => profile_marker(text),
                // XMP 没解全，标识可能在后半截
                Content::Cut { seen, .. } => {
                    matches!(profile.as_deref(), Some("xmp" | "app1")) || profile_marker(seen)
                }
                Content::Bad => false,
            };
        }
        let text = match content {
            Content::Whole(text) if valid_crc(bytes, r) => text_string(*kind, &text),
            // 坏块也解开看一眼有没有标识
            Content::Whole(text) => {
                out.lost(
                    "PNG 文字块",
                    possible_marker(data) || possible_marker(&text),
                    false,
                );
                continue;
            }
            Content::Cut { seen, over } => {
                out.lost(
                    "PNG 文字块",
                    possible_marker(data) || possible_marker(&seen),
                    over,
                );
                continue;
            }
            Content::Bad => None,
        };
        match text {
            Some(raw) if key == "AIGC" => {
                out.aigc
                    .push(Mark::explicit("png_text", raw, &mut out.notes));
            }
            // XMP 只该写在 `iTXt` 里；写在别的块里也有软件读，当读不懂的 XMP
            Some(raw) if key.eq_ignore_ascii_case("XML:com.adobe.xmp") => {
                let marker = xmp_marker(raw.as_bytes());
                out.lost("XMP", marker, false);
                continue;
            }
            Some(_) => {}
            None => {
                out.unreadable("PNG 文字块", data);
                continue;
            }
        }
        if let Some(raw) = r
            .start
            .checked_sub(8)
            .and_then(|start| r.end.checked_add(4).and_then(|end| bytes.get(start..end)))
        {
            out.text.push(TextBlock {
                kind: *kind,
                key,
                raw: raw.to_vec(),
            });
        } else {
            out.unreadable("PNG 文字块", data);
        }
    }
    for (ranges, target) in [(&b.comments, &mut out.comments), (&b.app13, &mut out.app13)] {
        for r in ranges {
            if let Some(data) = bytes.get(r.clone()).filter(|r| r.len() <= MAX) {
                target.push(data.to_vec());
            } else {
                out.notes.push("JPEG 元数据超过 16 MB，没读".into());
            }
        }
    }
    out.buried_block |= app13_marker(&out.app13);
    let chunks = b
        .c2pa
        .iter()
        .filter_map(|r| bytes.get(r.clone()))
        .collect::<Vec<_>>();
    let mut rejected = Vec::new();
    out.c2pa = c2pa::extract(probe.format, &chunks, bytes, &mut out.notes, &mut rejected);
    for raw in rejected {
        out.unreadable(
            if probe.format == Format::Jpeg {
                "APP11"
            } else {
                "C2PA"
            },
            &raw,
        );
    }
    cancel.check()?;
    Ok(out)
}

/// [`possible_marker`] 的严一点的版本，查要丢的附加图像、附加视频这种大段二进制用：标识照平台的写法：`tc260.org.cn`，或大写 `AIGC` 后面跟着引号、冒号这类。
/// 几 MB 的压缩数据里凑巧有四个字母的不算。
#[cfg(feature = "svg")]
pub(crate) fn likely_marker(raw: &[u8]) -> bool {
    raw.windows(12)
        .any(|w| w.eq_ignore_ascii_case(b"tc260.org.cn"))
        || raw.windows(7).any(|w| w == b"A\0I\0G\0C")
        || raw.windows(5).any(|w| {
            w.starts_with(b"AIGC")
                && matches!(w[4], b'"' | b'\'' | b'\\' | b':' | b'=' | b'>' | b'{' | 0)
        })
}

/// `Raw profile type …` 存的是哪一种，小写；ICC 不算。
fn profile_kind(key: &str) -> Option<String> {
    let key = key.to_ascii_lowercase();
    let kind = key.strip_prefix("raw profile type ")?;
    (!matches!(kind, "icc" | "icm")).then(|| kind.to_string())
}

pub fn location_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    // ImageMagick 把整份 EXIF、XMP、IPTC 写成十六进制放在这种键里
    if key.starts_with("raw profile type ") {
        return profile_kind(&key).is_some();
    }
    [
        "gps",
        "location",
        "city",
        "country",
        "province",
        ":state",
        "latitude",
        "longitude",
        "serialnumber",
        "ownername",
    ]
    .iter()
    .any(|s| key.contains(s))
}
