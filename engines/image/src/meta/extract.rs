//! 文件头已记下的位置只取一次；每个元数据块限量，解析不了记 note。

use crate::limits::MAX_METADATA_BYTES as MAX;
use crate::sniff::{ExifAt, Format, IccAt, Probe};
use std::{
    borrow::Cow,
    io::{Cursor, Read},
};

use super::{aigc::Mark, c2pa, exif, xmp};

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
    pub text: Vec<TextBlock>,
    pub comments: Vec<Vec<u8>>,
    pub app13: Vec<Vec<u8>>,
    pub aigc: Vec<Mark>,
    pub c2pa: Option<c2pa::Credential>,
    pub notes: Vec<String>,
    pub(crate) unreadable: Vec<String>,
    pub(crate) unreadable_marker: bool,
}

impl Extracted {
    pub(crate) fn unreadable(&mut self, name: &str, raw: &[u8]) {
        let label = format!("{name}（读不懂）");
        let marker = possible_marker(raw);
        let reason = if marker {
            "疑似 AIGC 标识，不能确认完整"
        } else {
            "整理时不搬"
        };
        let limit = if raw.len() > MAX {
            "超过 16 MB，"
        } else {
            ""
        };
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

pub(crate) fn possible_marker(raw: &[u8]) -> bool {
    [b"tc260.org.cn".as_slice(), b"AIGC"].iter().any(|needle| {
        raw.windows(needle.len())
            .any(|w| w.eq_ignore_ascii_case(needle))
    })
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

fn inflate(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(data)
        .take((MAX + 1) as u64)
        .read_to_end(&mut out)
        .ok()?;
    (out.len() <= MAX).then_some(out)
}

fn key_and_rest(b: &[u8]) -> Option<(&[u8], &[u8])> {
    let end = b.iter().position(|&c| c == 0)?;
    Some((&b[..end], &b[end + 1..]))
}

fn itxt_bytes(rest: &[u8]) -> Option<Cow<'_, [u8]>> {
    let flag = *rest.first()?;
    if rest.get(1) != Some(&0) {
        return None;
    }
    let (_, r) = key_and_rest(rest.get(2..)?)?;
    let (_, r) = key_and_rest(r)?;
    match flag {
        0 => Some(Cow::Borrowed(r)),
        1 => inflate(r).map(Cow::Owned),
        _ => None,
    }
}

pub fn text_value(kind: [u8; 4], data: &[u8]) -> Option<String> {
    let (_, rest) = key_and_rest(data)?;
    match &kind {
        b"tEXt" => Some(rest.iter().map(|&c| char::from(c)).collect()),
        b"zTXt" if rest.first() == Some(&0) => {
            Some(inflate(&rest[1..])?.into_iter().map(char::from).collect())
        }
        b"iTXt" => std::str::from_utf8(&itxt_bytes(rest)?)
            .ok()
            .map(str::to_owned),
        _ => None,
    }
}

pub(crate) fn icc_bytes(bytes: &[u8], probe: &Probe) -> Result<Option<Vec<u8>>, String> {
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
            Ok(Some(inflate(&rest[1..]).ok_or_else(bad)?))
        }
    }
}

fn joined(bytes: &[u8], ranges: &[std::ops::Range<usize>]) -> Option<Vec<u8>> {
    let size = ranges
        .iter()
        .try_fold(0usize, |sum, r| sum.checked_add(r.len()))?;
    if size == 0 || size > MAX {
        return None;
    }
    let mut out = Vec::with_capacity(size);
    for r in ranges {
        out.extend_from_slice(bytes.get(r.clone())?);
    }
    Some(out)
}

pub fn extract(bytes: &[u8], probe: &Probe) -> Extracted {
    let b = &probe.blocks;
    let mut out = Extracted {
        whole_tiff: matches!(b.exif, ExifAt::WholeTiff),
        extended_xmp: b.extended_xmp,
        srgb: b.srgb,
        ..Default::default()
    };
    for r in &b.duplicate_exif {
        out.unreadable("EXIF（多份结构）", bytes.get(r.clone()).unwrap_or(bytes));
    }
    for ranges in &b.duplicate_heif_exif {
        let raw = joined(bytes, ranges);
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
                joined(bytes, &b.heif_exif).and_then(|data| {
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
    if let Some(data) = out.exif.take() {
        match ::exif::Reader::new().read_raw(data.clone()) {
            Ok(e) => {
                out.exif_summary = Some(super::summary(&e));
                if let Some(raw) = exif::comment(&e) {
                    if raw.contains("\"AIGC\"") {
                        out.aigc
                            .push(Mark::explicit("exif_user_comment", raw, &mut out.notes));
                    } else {
                        out.aigc.extend(Mark::parse("exif_user_comment", raw));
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
    // 扩展包不搬；按 GUID 和偏移重组，防止标识跨段时漏查。
    let mut groups = std::collections::BTreeMap::<&[u8], Vec<(u32, &[u8])>>::new();
    for r in &b.extended_xmp_ranges {
        let raw = &bytes[r.clone()];
        if raw.len() < 40 {
            out.unreadable("扩展 XMP", raw);
            continue;
        }
        let offset = u32::from_be_bytes(raw[36..40].try_into().unwrap());
        groups
            .entry(&raw[..32])
            .or_default()
            .push((offset, &raw[40..]));
    }
    for (_, mut parts) in groups {
        parts.sort_by_key(|(offset, _)| *offset);
        let joined: Vec<u8> = parts
            .into_iter()
            .flat_map(|(_, part)| part.iter().copied())
            .collect();
        out.unreadable("扩展 XMP", &joined);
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
    let packets = b
        .xmp
        .iter()
        .map(|r| {
            if probe.format == Format::Png && !valid_crc(bytes, r) {
                return Some((Cow::Borrowed(&bytes[r.clone()]), true, false));
            }
            bytes
                .get(r.clone())
                .map(|raw| (Cow::Borrowed(raw), probe.format == Format::Png, true))
        })
        .chain(
            b.heif_xmp
                .iter()
                .filter(|_| !b.malformed_heif)
                .map(|rs| joined(bytes, rs).map(|raw| (Cow::Owned(raw), false, true))),
        );
    for packet in packets {
        let Some((raw, png, crc_ok)) = packet else {
            out.unreadable("XMP", bytes);
            continue;
        };
        let decoded = if raw.len() > MAX || !crc_ok {
            None
        } else if png {
            key_and_rest(&raw).and_then(|(_, rest)| itxt_bytes(rest))
        } else {
            Some(Cow::Borrowed(raw.as_ref()))
        };
        if let Some(xml) = decoded {
            if let Some(packet) = xmp::packet(&xml)
                && let Ok(values) = xmp::aigc_values(packet)
            {
                for raw in values {
                    out.aigc.push(Mark::explicit("xmp", raw, &mut out.notes));
                }
                out.xmp.push(packet.to_string());
                continue;
            }
            out.unreadable("XMP", &xml);
        } else {
            out.unreadable("XMP", &raw);
        }
    }
    if probe.has_xmp() && b.xmp.is_empty() && b.heif_xmp.is_empty() && !b.extended_xmp {
        out.unreadable("XMP", bytes);
    }
    match icc_bytes(bytes, probe) {
        Ok(icc) => out.icc = icc,
        Err(note) => out.notes.push(note),
    }
    for (kind, r) in &b.text {
        let Some(data) = bytes.get(r.clone()) else {
            out.unreadable("PNG 文字块", bytes);
            continue;
        };
        if data.len() > MAX || !valid_crc(bytes, r) {
            out.unreadable("PNG 文字块", data);
            continue;
        }
        let Some((key, _)) = key_and_rest(data) else {
            out.unreadable("PNG 文字块", data);
            continue;
        };
        let key: String = key.iter().map(|&c| char::from(c)).collect();
        if key == "AIGC" || *kind != *b"tEXt" {
            match text_value(*kind, data) {
                Some(raw) if key == "AIGC" => {
                    out.aigc
                        .push(Mark::explicit("png_text", raw, &mut out.notes))
                }
                Some(_) => {}
                None => {
                    out.unreadable("PNG 文字块", data);
                    continue;
                }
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
    out
}

pub fn location_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    [
        "gps",
        "location",
        "city",
        "country",
        "serialnumber",
        "ownername",
    ]
    .iter()
    .any(|s| key.contains(s))
}
