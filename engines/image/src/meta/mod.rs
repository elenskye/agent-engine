//! 元数据概况及搬运（设计稿 §6）。位置来自 sniff，原块只在需要时读取。
pub mod aigc;
pub mod c2pa;
pub mod exif;
mod extract;
#[cfg(feature = "svg")]
pub(crate) mod private;
pub mod write;
pub mod xmp;
#[cfg(feature = "svg")]
pub(crate) use extract::extract_with;
pub use extract::{Extracted, TextBlock, extract};

use ::exif::{In, Tag, Value};

use crate::sniff::{ColorModel, Probe};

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
    pub aigc: Vec<aigc::Mark>,
    pub c2pa: Option<c2pa::Credential>,
    pub png_text_keys: Vec<String>,
    pub jpeg_comments: usize,
    pub app13: bool,
    pub extended_xmp: bool,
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
    let extracted = extract(bytes, probe);
    summary_from_extract(probe, &extracted)
}

pub(crate) fn summary_from_extract(probe: &Probe, extracted: &Extracted) -> Metadata {
    let mut meta = Metadata {
        xmp: probe.has_xmp() || !extracted.embedded_xmp.is_empty(),
        notes: extracted.notes.clone(),
        aigc: extracted.aigc.clone(),
        c2pa: extracted.c2pa.clone(),
        png_text_keys: extracted
            .text
            .iter()
            .filter(|b| b.key != "AIGC")
            .map(|b| b.key.clone())
            .collect(),
        jpeg_comments: extracted.comments.len(),
        app13: !extracted.app13.is_empty(),
        extended_xmp: extracted.extended_xmp,
        ..Metadata::default()
    };
    // PNG 里 cICP 比 ICC 优先
    meta.icc = extracted
        .cicp
        .map(png_cicp_name)
        .or_else(|| {
            extracted
                .icc
                .as_ref()
                .map(|data| icc_description(data).unwrap_or_else(|| icc_space_name(data).into()))
        })
        .or_else(|| cicp_name(probe.blocks.cicp_primaries));
    if extracted
        .icc
        .as_ref()
        .is_some_and(|b| icc_description(b).is_none())
    {
        meta.notes.push("ICC 没有描述名".into());
    }
    meta.exif = extracted.exif_summary.clone();
    meta
}

/// ICC 描述名（解码时判断要不要转 sRGB 也用它）和没读成时的说明。
pub(crate) fn icc_name(bytes: &[u8], probe: &Probe) -> (Option<String>, Option<String>) {
    let cancel = crate::Cancel::new();
    let data = match extract::icc_bytes(bytes, probe, &mut extract::Budget::new(&cancel)) {
        Ok(Some(data)) => data,
        Ok(None) => return (cicp_name(probe.blocks.cicp_primaries), None),
        Err(note) => return (None, Some(note)),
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

/// PNG `cICP`（色域、传递函数、矩阵、全范围）的叫法，代码照 ITU-T H.273。
pub(crate) fn png_cicp_name([primaries, transfer, _, full]: [u8; 4]) -> String {
    let unknown = format!("cICP {primaries}/{transfer}");
    let gamut = match primaries {
        1 => "Rec.709",
        9 => "BT.2020",
        11 => "DCI-P3",
        12 => "Display P3",
        _ => "",
    };
    let name = match transfer {
        _ if gamut.is_empty() => unknown,
        13 if primaries == 1 => "sRGB".into(),
        13 => gamut.into(),
        1 | 6 | 14 | 15 if matches!(primaries, 1 | 9) => gamut.into(),
        8 => format!("线性 {gamut}"),
        16 => format!("{gamut} PQ"),
        18 => format!("{gamut} HLG"),
        _ => unknown,
    };
    if full == 0 {
        format!("{name}（窄范围）")
    } else {
        name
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
    (lower.contains("srgb") || lower.contains("iec61966-2"))
        && !lower.contains("linear")
        && !lower.contains("窄范围")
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

fn ascii(e: &::exif::Exif, tag: Tag) -> Option<String> {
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

/// RATIONAL 的每一位，分母是 0 的那位是 `None`（不能抽掉，后面的会往前挪）。
fn rationals(e: &::exif::Exif, tag: Tag) -> Option<Vec<Option<f64>>> {
    match &e.get_field(tag, In::PRIMARY)?.value {
        Value::Rational(v) => Some(
            v.iter()
                .map(|r| (r.denom != 0).then(|| r.to_f64()))
                .collect(),
        ),
        Value::SRational(v) => Some(
            v.iter()
                .map(|r| (r.denom != 0).then(|| r.to_f64()))
                .collect(),
        ),
        _ => None,
    }
}

/// 度分秒恰好三位、各在范围里，方向写明了才算数。
fn coordinate(
    e: &::exif::Exif,
    value: Tag,
    reference: Tag,
    (positive, negative): (&str, &str),
    max: f64,
) -> Option<f64> {
    let v = rationals(e, value)?;
    let &[Some(deg), Some(min), Some(sec)] = v.as_slice() else {
        return None;
    };
    let whole = deg + min / 60.0 + sec / 3600.0;
    if deg < 0.0 || !(0.0..60.0).contains(&min) || !(0.0..60.0).contains(&sec) || whole > max {
        return None;
    }
    let r = ascii(e, reference)?;
    if r.eq_ignore_ascii_case(positive) {
        Some(whole)
    } else if r.eq_ignore_ascii_case(negative) {
        Some(-whole)
    } else {
        None
    }
}

/// 海拔；没写参考面按规范是海平面以上。
fn altitude(e: &::exif::Exif, notes: &mut Vec<String>) -> Option<f64> {
    let v = rationals(e, Tag::GPSAltitude)?;
    let below = e
        .get_field(Tag::GPSAltitudeRef, In::PRIMARY)
        .map_or(Some(0), |f| f.value.get_uint(0));
    let sign = match below {
        Some(0 | 2) => Some(1.0),
        Some(1 | 3) => Some(-1.0),
        _ => None,
    };
    let got = v.first().copied().flatten().zip(sign).map(|(a, s)| a * s);
    if got.is_none() {
        notes.push("海拔写得不合法，没给".into());
    }
    got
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

/// 摘要；坐标、海拔写得不合法的不给，原因记进 `notes`。
fn summary(e: &::exif::Exif, notes: &mut Vec<String>) -> ExifSummary {
    let taken = ascii(e, Tag::DateTimeOriginal)
        .map(|t| (t, ascii(e, Tag::OffsetTimeOriginal)))
        .or_else(|| ascii(e, Tag::DateTime).map(|t| (t, ascii(e, Tag::OffsetTime))))
        .map(|(t, offset)| match offset {
            Some(o) => format!("{} {o}", exif_time(&t)),
            None => exif_time(&t),
        });
    let lat = coordinate(e, Tag::GPSLatitude, Tag::GPSLatitudeRef, ("N", "S"), 90.0);
    let lon = coordinate(
        e,
        Tag::GPSLongitude,
        Tag::GPSLongitudeRef,
        ("E", "W"),
        180.0,
    );
    let gps = lat.zip(lon).map(|(latitude, longitude)| Gps {
        latitude,
        longitude,
        altitude: altitude(e, notes),
    });
    if gps.is_none()
        && [Tag::GPSLatitude, Tag::GPSLongitude]
            .iter()
            .any(|&tag| e.get_field(tag, In::PRIMARY).is_some())
    {
        notes.push("位置写得不完整或不合法（度分秒、方向），没给坐标".into());
    }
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
