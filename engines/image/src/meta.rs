//! 元数据（第 3 期只读，不搬；`docs/design.md` §6.1）：EXIF 摘要、ICC 描述名、XMP 有没有。
//!
//! - 位置来自 `sniff` 记下的 `Blocks`，不再走一遍文件。
//! - EXIF 交 kamadak-exif 解析；ICC 自己读 `desc` 标签（v2 的 `desc`、v4 的 `mluc`）。
//! - 每块超 `MAX_METADATA_BYTES` 就不读，在 `notes` 里说明。PNG `iCCP` 解压也限 16 MB（img-parts）。
//! - AIGC 标识、C2PA 是第 4 期的事。

use std::io::Cursor;

use exif::{In, Tag, Value};

use crate::limits::MAX_METADATA_BYTES;
use crate::sniff::{ColorModel, ExifAt, IccAt, Probe};

/// 元数据概况。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    /// EXIF 摘要；没有 EXIF（或读不了）是 `None`。
    pub exif: Option<ExifSummary>,
    /// ICC 描述名，如「Display P3」；没有 ICC 是 `None`。
    pub icc: Option<String>,
    /// 有没有 XMP。
    pub xmp: bool,
    /// 没读的、读不了的，一句一条。
    pub notes: Vec<String>,
}

/// EXIF 摘要。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExifSummary {
    /// 拍摄时间，`YYYY-MM-DD HH:MM:SS`（有时区偏移就跟在后面）；没有 `DateTimeOriginal` 时用 `DateTime`。
    pub taken: Option<String>,
    pub make: Option<String>,
    pub model: Option<String>,
    pub lens: Option<String>,
    pub gps: Option<Gps>,
    /// 有没有机身序列号。
    pub body_serial: bool,
    /// 有没有镜头序列号。
    pub lens_serial: bool,
    /// EXIF 里写的方向标记。
    pub orientation: Option<u32>,
}

/// 拍摄位置：十进制度，南纬、西经为负；海拔米，海平面以下为负。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gps {
    pub latitude: f64,
    pub longitude: f64,
    pub altitude: Option<f64>,
}

impl Metadata {
    /// 原图里有的几样（`EXIF`、`XMP`、`ICC`），`image_prep` 写「没搬」用。
    pub fn present(&self, probe: &Probe) -> Vec<&'static str> {
        let mut out = Vec::new();
        if probe.has_exif() {
            out.push("EXIF");
        }
        if probe.has_xmp() {
            out.push("XMP");
        }
        if probe.has_icc() {
            out.push("ICC");
        }
        out
    }
}

/// 读元数据概况。读不了的只记进 `notes`，不报错。
pub fn read(bytes: &[u8], probe: &Probe) -> Metadata {
    let mut meta = Metadata {
        xmp: probe.has_xmp(),
        ..Metadata::default()
    };
    if probe.blocks.xmp_bytes > MAX_METADATA_BYTES {
        meta.notes.push("XMP 超过 16 MB，没读".into());
    }
    let (icc, note) = icc_name(bytes, probe);
    meta.icc = icc;
    meta.notes.extend(note);
    let parsed = match &probe.blocks.exif {
        ExifAt::None => None,
        ExifAt::Range(r) if r.len() > MAX_METADATA_BYTES => {
            meta.notes.push("EXIF 超过 16 MB，没读".into());
            None
        }
        ExifAt::Range(r) => Some(exif::Reader::new().read_raw(bytes[r.clone()].to_vec())),
        ExifAt::WholeTiff => Some(exif::Reader::new().read_raw(bytes.to_vec())),
        ExifAt::Heif => Some(exif::Reader::new().read_from_container(&mut Cursor::new(bytes))),
    };
    match parsed {
        Some(Ok(e)) => meta.exif = Some(summary(&e)),
        Some(Err(_)) => meta.notes.push("EXIF 结构坏了，没读出来".into()),
        None => {}
    }
    meta
}

/// ICC 描述名（解码时判断要不要转 sRGB 也用它）和没读成时的说明。
pub(crate) fn icc_name(bytes: &[u8], probe: &Probe) -> (Option<String>, Option<String>) {
    let too_big = || (None, Some("ICC 超过 16 MB，没读".to_string()));
    let data = match &probe.blocks.icc {
        IccAt::None => return (cicp_name(probe.blocks.cicp_primaries), None),
        IccAt::Ranges(ranges) => {
            let total: usize = ranges.iter().map(|r| r.len()).sum();
            if total > MAX_METADATA_BYTES {
                return too_big();
            }
            let mut v = Vec::with_capacity(total);
            for r in ranges {
                v.extend_from_slice(&bytes[r.clone()]);
            }
            v
        }
        IccAt::PngChunk(r) => {
            // 只拿这一块拼一份最小的 PNG 交给 img-parts 解压（它限 16 MB）
            let mut mini = b"\x89PNG\r\n\x1a\n".to_vec();
            mini.extend_from_slice(&bytes[r.clone()]);
            use img_parts::ImageICC;
            match img_parts::png::Png::from_bytes(mini.into()).map(|p| p.icc_profile()) {
                Ok(Some(icc)) => icc.to_vec(),
                Ok(None) => return too_big(),
                Err(_) => return (None, Some("ICC 结构坏了，没读出来".into())),
            }
        }
    };
    match icc_description(&data) {
        Some(name) => (Some(name), None),
        None => (
            Some(icc_space_name(&data).to_string()),
            Some("ICC 没有描述名".into()),
        ),
    }
}

/// `nclx` 的色域代码 → 名字（只认常见的几种）。
fn cicp_name(primaries: Option<u16>) -> Option<String> {
    match primaries? {
        1 => Some("sRGB".into()),
        12 => Some("Display P3".into()),
        9 => Some("BT.2020".into()),
        11 => Some("DCI-P3".into()),
        _ => None,
    }
}

/// ICC 头里的颜色空间（描述名读不出时用）。
fn icc_space_name(icc: &[u8]) -> &'static str {
    match icc.get(16..20) {
        Some(b"RGB ") => "ICC（RGB）",
        Some(b"GRAY") => "ICC（灰度）",
        Some(b"CMYK") => "ICC（CMYK）",
        _ => "ICC",
    }
}

/// ICC 的 `desc` 标签：v2 `desc`（ASCII）或 v4 `mluc`（UTF-16BE，取第一条）。
pub fn icc_description(icc: &[u8]) -> Option<String> {
    let u32_at = |at: usize| -> Option<u32> {
        Some(u32::from_be_bytes(icc.get(at..at + 4)?.try_into().ok()?))
    };
    let count = u32_at(128)? as usize;
    for i in 0..count.min(1024) {
        let e = 132 + i * 12;
        if icc.get(e..e + 4)? != b"desc" {
            continue;
        }
        let off = u32_at(e + 4)? as usize;
        let size = u32_at(e + 8)? as usize;
        let tag = icc.get(off..off.checked_add(size)?)?;
        let text = match tag.get(..4)? {
            b"desc" => {
                let n = u32::from_be_bytes(tag.get(8..12)?.try_into().ok()?) as usize;
                let raw = tag.get(12..12usize.checked_add(n)?)?;
                let raw = raw.split(|&c| c == 0).next().unwrap_or(raw);
                String::from_utf8_lossy(raw).into_owned()
            }
            b"mluc" => {
                let len = u32::from_be_bytes(tag.get(20..24)?.try_into().ok()?) as usize;
                let at = u32::from_be_bytes(tag.get(24..28)?.try_into().ok()?) as usize;
                let raw = tag.get(at..at.checked_add(len)?)?;
                let units: Vec<u16> = raw
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_be_bytes(*c))
                    .collect();
                String::from_utf16_lossy(&units)
            }
            _ => return None,
        };
        let text = text.trim_matches(|c: char| c == '\0' || c.is_whitespace());
        return (!text.is_empty()).then(|| text.to_string());
    }
    None
}

/// 描述名看起来是不是 sRGB。
pub(crate) fn is_srgb_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    // 「Linear sRGB」这类线性的不是 sRGB，要转
    (lower.contains("srgb") || lower.contains("iec61966-2")) && !lower.contains("linear")
}

/// 给人看的色彩空间：ICC 名，没有就按颜色模型。
pub fn color_space_name(probe: &Probe, meta: &Metadata) -> String {
    if let Some(icc) = &meta.icc {
        return icc.clone();
    }
    match probe.color {
        ColorModel::Gray => "灰度".into(),
        ColorModel::Cmyk => "CMYK".into(),
        ColorModel::Indexed => "sRGB（调色板）".into(),
        ColorModel::Rgb => "sRGB".into(),
        ColorModel::Unknown => "未知".into(),
    }
}

fn ascii(e: &exif::Exif, tag: Tag) -> Option<String> {
    let field = e.get_field(tag, In::PRIMARY)?;
    let Value::Ascii(parts) = &field.value else {
        return None;
    };
    let joined: Vec<String> = parts
        .iter()
        .map(|p| String::from_utf8_lossy(p).trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    (!joined.is_empty()).then(|| joined.join(" "))
}

fn rationals(e: &exif::Exif, tag: Tag) -> Option<Vec<f64>> {
    match &e.get_field(tag, In::PRIMARY)?.value {
        Value::Rational(v) => Some(
            v.iter()
                .filter(|r| r.denom != 0)
                .map(|r| r.to_f64())
                .collect(),
        ),
        Value::SRational(v) => Some(
            v.iter()
                .filter(|r| r.denom != 0)
                .map(|r| r.to_f64())
                .collect(),
        ),
        _ => None,
    }
}

fn coordinate(e: &exif::Exif, value: Tag, reference: Tag, negative: &str) -> Option<f64> {
    let v = rationals(e, value)?;
    let deg = v.first().copied()?
        + v.get(1).copied().unwrap_or(0.0) / 60.0
        + v.get(2).copied().unwrap_or(0.0) / 3600.0;
    let sign = match ascii(e, reference) {
        Some(r) if r.eq_ignore_ascii_case(negative) => -1.0,
        _ => 1.0,
    };
    deg.is_finite().then_some(sign * deg)
}

/// `2024:05:01 10:20:30` → `2024-05-01 10:20:30`。
fn exif_time(s: &str) -> String {
    let b = s.as_bytes();
    if b.len() >= 19 && b[4] == b':' && b[7] == b':' {
        format!("{}-{}-{}", &s[..4], &s[5..7], &s[8..])
    } else {
        s.to_string()
    }
}

fn summary(e: &exif::Exif) -> ExifSummary {
    let taken = ascii(e, Tag::DateTimeOriginal)
        .map(|t| (t, ascii(e, Tag::OffsetTimeOriginal)))
        .or_else(|| ascii(e, Tag::DateTime).map(|t| (t, ascii(e, Tag::OffsetTime))))
        .map(|(t, offset)| match offset {
            Some(o) => format!("{} {o}", exif_time(&t)),
            None => exif_time(&t),
        });
    let lat = coordinate(e, Tag::GPSLatitude, Tag::GPSLatitudeRef, "S");
    let lon = coordinate(e, Tag::GPSLongitude, Tag::GPSLongitudeRef, "W");
    let gps = lat.zip(lon).map(|(latitude, longitude)| {
        let below = e
            .get_field(Tag::GPSAltitudeRef, In::PRIMARY)
            .and_then(|f| f.value.get_uint(0))
            == Some(1);
        let altitude = rationals(e, Tag::GPSAltitude)
            .and_then(|v| v.first().copied())
            .map(|a| if below { -a } else { a });
        Gps {
            latitude,
            longitude,
            altitude,
        }
    });
    let lens = match (ascii(e, Tag::LensMake), ascii(e, Tag::LensModel)) {
        (Some(make), Some(model)) if !model.starts_with(&make) => Some(format!("{make} {model}")),
        (_, Some(model)) => Some(model),
        (make, None) => make,
    };
    ExifSummary {
        taken,
        make: ascii(e, Tag::Make),
        model: ascii(e, Tag::Model),
        lens,
        gps,
        body_serial: e.get_field(Tag::BodySerialNumber, In::PRIMARY).is_some(),
        lens_serial: e.get_field(Tag::LensSerialNumber, In::PRIMARY).is_some(),
        orientation: e
            .get_field(Tag::Orientation, In::PRIMARY)
            .and_then(|f| f.value.get_uint(0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exif_time_is_dashed() {
        assert_eq!(exif_time("2024:05:01 10:20:30"), "2024-05-01 10:20:30");
        assert_eq!(exif_time("bad"), "bad");
    }

    #[test]
    fn srgb_names() {
        assert!(is_srgb_name("sRGB IEC61966-2.1"));
        assert!(is_srgb_name("sRGB built-in"));
        assert!(!is_srgb_name("Display P3"));
    }
}
