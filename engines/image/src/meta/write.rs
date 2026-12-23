//! 搬运计划及容器写出（设计稿 §6.3）。只改元数据时原压缩像素数据逐字节保留。

use super::{Extracted, TextBlock, aigc, c2pa, exif, extract, xmp};
use crate::{
    Error,
    sniff::{self, Format},
};
use serde_json::{Value, json};
use std::io::Write;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    Keep,
    StripLocation,
    /// 同 `StripLocation`，但 EXIF、XMP 整份不要，只留 AIGC 标识：位置单独去不干净时用（`office`）。
    #[cfg_attr(not(feature = "svg"), allow(dead_code))]
    Bare,
    StripAll,
}

impl Policy {
    pub fn parse(s: &str) -> Self {
        match s {
            "strip_location" => Self::StripLocation,
            "strip_all" => Self::StripAll,
            _ => Self::Keep,
        }
    }
}

pub struct Plan {
    pub blocks: Vec<u8>,
    pub report: Value,
    expected_c2pa: Vec<Vec<u8>>,
    policy: Policy,
    /// 要丢的附加数据里算不算有标识。
    marker: fn(&[u8]) -> bool,
}

const EXIF_HEAD: &[u8] = b"Exif\0\0";
pub(super) const XMP_HEAD: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
pub(super) const EXT_HEAD: &[u8] = b"http://ns.adobe.com/xmp/extension/\0";
const ICC_HEAD: &[u8] = b"ICC_PROFILE\0";

fn unsupported(s: &str) -> Error {
    Error::MetadataUnsupported(s.into())
}

fn verify_failed(s: &str) -> Error {
    Error::VerifyFailed(s.into())
}

fn jpeg_segment(
    output: &mut Vec<u8>,
    marker: u8,
    head: &[u8],
    payload: &[u8],
) -> Result<(), Error> {
    let len = u16::try_from(head.len() + payload.len() + 2).map_err(|_| {
        Error::TooLarge(format!(
            "{} 太大（{} 字节）",
            if marker == 0xe1 && head == EXIF_HEAD {
                "EXIF"
            } else {
                "JPEG 元数据"
            },
            head.len() + payload.len()
        ))
    })?;
    output.extend_from_slice(&[0xff, marker]);
    output.extend_from_slice(&len.to_be_bytes());
    output.extend_from_slice(head);
    output.extend_from_slice(payload);
    Ok(())
}

pub(crate) fn png_chunk(output: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    output.extend_from_slice(&(data.len() as u32).to_be_bytes());
    output.extend_from_slice(kind);
    output.extend_from_slice(data);
    let mut crc = flate2::Crc::new();
    crc.update(kind);
    crc.update(data);
    output.extend_from_slice(&crc.sum().to_be_bytes());
}

pub fn unchanged_report(source: &Extracted) -> Value {
    json!({"carried":source.present(),"dropped":[],"changed":[],
        "aigc":aigc::report(&source.aigc),
        "c2pa":source.c2pa.as_ref().map(|c|json!({"at":c.at,"bytes":c.bytes,"carried":true,
            "result":"原文件逐字节交回","verified":false,"note":"凭证原样在，未验证"})),
        "notes":source.notes})
}

pub struct Target {
    pub format: Format,
    pub width: u32,
    pub height: u32,
    pub converted_srgb: bool,
    pub pixels_changed: bool,
}

pub fn plan(
    source: &Extracted,
    source_format: Format,
    policy: Policy,
    target: &Target,
) -> Result<Plan, Error> {
    let bare = policy == Policy::Bare;
    let strip = policy == Policy::StripLocation || bare;
    let all = policy == Policy::StripAll;
    let same = source_format == target.format;
    let mut notes = source.notes.clone();
    if source.unreadable_marker {
        return Err(unsupported("有元数据无法读取，不能确认标识完整"));
    }
    if source.buried_block && (strip || all || !same)
        || source.buried_exif && (strip || all || source.whole_tiff)
    {
        return Err(unsupported(
            "要去掉的块（PNG 的 Raw profile、APP13、EXIF 里的 Photoshop 块）里有 AIGC 标识，搬不了",
        ));
    }
    // 空标识搬过去前后核对都是空，等于没核对
    if source.aigc.iter().any(|m| m.raw.trim().is_empty()) {
        return Err(unsupported("AIGC 标识是空的，不能确认完整"));
    }
    if bare && unnamed_marker(source) {
        return Err(unsupported(
            "EXIF 或 XMP 里疑似还有 AIGC 标识，不能整份去掉",
        ));
    }
    let mut changed = Vec::new();
    let mut dropped = source.unreadable.clone();
    let mut exif = if all || bare {
        if source.aigc.iter().any(|m| m.place == "exif_user_comment") {
            Some(exif::minimal_original(
                source
                    .exif
                    .as_deref()
                    .ok_or_else(|| unsupported("EXIF 不完整"))?,
            )?)
        } else {
            None
        }
    } else {
        match &source.exif {
            Some(b) => match exif::edit(b, source.whole_tiff, strip, target.width, target.height) {
                Ok(e) => Some(e),
                Err(e)
                    if extract::possible_marker(b)
                        || source.aigc.iter().any(|m| m.place == "exif_user_comment") =>
                {
                    return Err(e);
                }
                Err(_) => {
                    dropped.push("EXIF（不能安全改）".into());
                    notes.push("EXIF 结构无法安全编辑，整理时不搬".into());
                    None
                }
            },
            None => None,
        }
    };
    if !all && !bare && exif.is_some() {
        changed.push("EXIF 方向写 1、更新宽高、去掉缩略图");
    }
    if strip {
        changed.push("去掉 GPS、位置属性、序列号及厂商私有元数据");
    }
    let mut xml = if all || bare {
        let values: Vec<_> = source
            .aigc
            .iter()
            .filter(|m| m.place == "xmp")
            .map(|m| m.raw.clone())
            .collect();
        if values.is_empty() {
            None
        } else {
            Some(xmp::minimal(&values))
        }
    } else {
        if source.xmp.len() > 1 {
            return Err(unsupported("有多份主 XMP 包"));
        }
        source
            .xmp
            .first()
            .map(|s| xmp::edit(s, target.width, target.height, strip))
            .transpose()?
    };
    if !all && !bare && (strip || source.invalid_embedded_xmp || exif.is_none()) {
        for packet in &source.embedded_xmp {
            for raw in xmp::aigc_values(packet)? {
                xml = Some(match xml.as_deref() {
                    Some(s) => xmp::append(s, &raw)?,
                    None => xmp::minimal(&[raw]),
                });
            }
        }
    }
    if !all && !bare && xml.is_some() {
        changed.push("更新 XMP 方向及宽高");
    }
    if source.extended_xmp {
        notes.push("扩展 XMP 没搬".into());
    }
    let mut texts = Vec::<TextBlock>::new();
    if target.format == Format::Png {
        for t in &source.text {
            if t.key == "AIGC" || (same && !all && (!strip || !extract::location_key(&t.key))) {
                texts.push(t.clone());
            }
        }
    } else {
        // JPEG 无文字块；每一处标识换成 XMP 或 EXIF，不能覆盖已有标识。
        for m in source.aigc.iter().filter(|m| m.place == "png_text") {
            let existing = xml
                .as_deref()
                .map(xmp::aigc_values)
                .transpose()?
                .unwrap_or_default();
            if existing.is_empty() {
                xml = Some(match xml.as_deref() {
                    Some(s) => xmp::append(s, &m.raw)?,
                    None => xmp::minimal(std::slice::from_ref(&m.raw)),
                });
                changed.push("PNG AIGC 文字块搬进 XMP");
            } else if existing.iter().all(|v| v == &m.raw) {
                xml = Some(xmp::append(
                    xml.as_deref().ok_or_else(|| unsupported("XMP 不完整"))?,
                    &m.raw,
                )?);
                changed.push("PNG AIGC 文字块搬进独立 XMP 属性");
            } else {
                exif = Some(match exif.as_deref() {
                    Some(e) => exif::with_comment(e, &m.raw)?,
                    None => exif::minimal(&m.raw)?,
                });
                changed.push("PNG AIGC 文字块搬进 EXIF");
            }
        }
    }
    // 重新编码又没转色的，PNG 照带 cICP；只换元数据的，原来那块还在文件里
    let cicp = source
        .cicp
        .filter(|_| target.pixels_changed && !target.converted_srgb);
    let cicp_srgb = source
        .cicp
        .is_some_and(|c| super::is_srgb_name(&super::png_cicp_name(c)));
    // cICP 写明是 sRGB 的，旁边的 ICC 不作数，留着反而会改颜色
    let icc = if all || target.converted_srgb || cicp_srgb {
        None
    } else {
        source.icc.as_deref()
    };
    let srgb = if all || target.format != Format::Png || icc.is_some() {
        None
    } else if target.converted_srgb {
        Some(0)
    } else {
        source.srgb
    };
    // 非 Mac 上未转色时，不能去掉非 sRGB 的描述后把像素当作 sRGB。
    if all
        && !target.converted_srgb
        && source.cicp.is_none()
        && source.icc.as_deref().is_some_and(|profile| {
            super::icc_description(profile).is_none_or(|n| !super::is_srgb_name(&n))
        })
    {
        return Err(unsupported("未转成 sRGB，不能去掉 ICC"));
    }
    if target.converted_srgb && !all {
        changed.push("色彩描述改成 sRGB");
    }
    let comments = if same && !all {
        source.comments.as_slice()
    } else {
        &[]
    };
    let app13 = if same && !all && !strip {
        source.app13.as_slice()
    } else {
        &[]
    };
    let creds = source.c2pa.as_ref().filter(|c| c.movable && !all);
    let c2pa_report = source.c2pa.as_ref().map(|c| {
        let carried = creds.is_some();
        let result = if target.pixels_changed { "像素改了" } else { "只改了元数据" };
        let note = if all {
            "删掉了内容凭证"
        } else if !carried && source_format == Format::Jpeg {
            "搬不了：JPEG 凭证不完整或超过上限"
        } else if !carried {
            "搬不了：这版只支持 JPEG 来源"
        } else if strip {
            "凭证原样嵌入，可能还有位置和缩略图；凭证与内容不符，未验证"
        } else {
            "凭证原样嵌入，凭证与内容不符，未验证"
        };
        if !carried {
            notes.push(note.into());
        }
        json!({"at":c.at,"bytes":c.bytes,"carried":carried,"result":result,"verified":false,"note":note})
    });
    let mut blocks = Vec::new();
    match target.format {
        Format::Jpeg => {
            if let Some(e) = &exif {
                jpeg_segment(&mut blocks, 0xe1, EXIF_HEAD, e)?;
            }
            if let Some(x) = &xml {
                jpeg_segment(&mut blocks, 0xe1, XMP_HEAD, x.as_bytes())?;
            }
            if let Some(icc) = icc {
                let n = u8::try_from(icc.len().div_ceil(65519))
                    .map_err(|_| Error::TooLarge("ICC 太大".into()))?;
                for (i, chunk) in icc.chunks(65519).enumerate() {
                    let mut head = ICC_HEAD.to_vec();
                    head.extend_from_slice(&[(i + 1) as u8, n]);
                    jpeg_segment(&mut blocks, 0xe2, &head, chunk)?;
                }
            }
            if let Some(c) = creds {
                for (en, b) in &c.boxes {
                    let (h, _) = c2pa::header(b).ok_or_else(|| unsupported("C2PA 盒头不完整"))?;
                    for (i, chunk) in b[h..].chunks(65533 - 8 - h).enumerate() {
                        let mut head = b"JP".to_vec();
                        head.extend_from_slice(&en.to_be_bytes());
                        head.extend_from_slice(&((i + 1) as u32).to_be_bytes());
                        head.extend_from_slice(&b[..h]);
                        jpeg_segment(&mut blocks, 0xeb, &head, chunk)?;
                    }
                }
            }
            for b in app13 {
                jpeg_segment(&mut blocks, 0xed, &[], b)?;
            }
            for b in comments {
                jpeg_segment(&mut blocks, 0xfe, &[], b)?;
            }
        }
        Format::Png => {
            if let Some(cicp) = cicp {
                png_chunk(&mut blocks, b"cICP", &cicp);
            }
            if let Some(icc) = icc {
                let mut z =
                    flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
                z.write_all(icc)?;
                let mut payload = b"ICC profile\0\0".to_vec();
                payload.extend(z.finish()?);
                png_chunk(&mut blocks, b"iCCP", &payload);
            } else if let Some(intent) = srgb {
                png_chunk(&mut blocks, b"sRGB", &[intent]);
            }
            if let Some(e) = &exif {
                png_chunk(&mut blocks, b"eXIf", e);
            }
            if let Some(x) = &xml {
                let mut payload = b"XML:com.adobe.xmp\0\0\0\0\0".to_vec();
                payload.extend_from_slice(x.as_bytes());
                png_chunk(&mut blocks, b"iTXt", &payload);
            }
            for t in &texts {
                blocks.extend_from_slice(&t.raw);
            }
            if let Some(c) = creds {
                for (_, b) in &c.boxes {
                    png_chunk(&mut blocks, b"caBX", b);
                }
            }
        }
        _ => return Err(unsupported("目标格式不支持")),
    }
    let mut carried = Vec::new();
    for (name, has, kept) in [
        (
            "EXIF",
            source.exif.is_some(),
            exif.is_some() && !all && !bare,
        ),
        (
            "XMP",
            !source.xmp.is_empty(),
            xml.is_some() && !all && !bare,
        ),
        ("扩展 XMP", source.extended_xmp, false),
        ("ICC", source.icc.is_some(), icc.is_some()),
        (
            "JPEG 注释",
            !source.comments.is_empty(),
            !comments.is_empty(),
        ),
        ("APP13", !source.app13.is_empty(), !app13.is_empty()),
        ("C2PA", source.c2pa.is_some(), creds.is_some()),
        ("AIGC", !source.aigc.is_empty(), true),
    ] {
        if has {
            if kept {
                carried.push(name);
            } else {
                dropped.push(name.into());
            }
        }
    }
    if !texts.is_empty() {
        carried.push("PNG 文字块");
    }
    let lost_keys = source
        .text
        .iter()
        .filter(|t| t.key != "AIGC" && (!same || all || strip && extract::location_key(&t.key)))
        .map(|t| t.key.as_str())
        .take(20)
        .collect::<Vec<_>>();
    if !lost_keys.is_empty() {
        dropped.push(format!("PNG 文字块（{}）", lost_keys.join("、")));
    }
    if all && !source.aigc.is_empty() {
        notes.push("strip_all 仍保留每处 AIGC 隐式标识".into());
    }
    let expected_c2pa = creds
        .map(|c| c.boxes.iter().map(|(_, b)| b.clone()).collect())
        .unwrap_or_default();
    Ok(Plan {
        blocks,
        report: json!({"carried":carried,"dropped":dropped,"changed":changed,
        "aigc":aigc::report(&source.aigc),"c2pa":c2pa_report,"notes":notes}),
        expected_c2pa,
        policy,
        marker: extract::possible_marker,
    })
}

/// 用新的元数据替换 PNG 块或 JPEG 段。其他字节（含扫描数据）照抄。
pub fn replace(bytes: &[u8], format: Format, blocks: &[u8]) -> Result<Vec<u8>, Error> {
    replace_blocks(
        bytes,
        format,
        blocks,
        false,
        extract::possible_marker,
        &mut Vec::new(),
    )
}

fn replace_blocks(
    bytes: &[u8],
    format: Format,
    blocks: &[u8],
    strip: bool,
    marker: fn(&[u8]) -> bool,
    dropped: &mut Vec<String>,
) -> Result<Vec<u8>, Error> {
    let mut discard = |name: String, raw: &[u8]| -> Result<(), Error> {
        if marker(raw) {
            return Err(unsupported("附加数据疑似含 AIGC 标识，不能确认完整"));
        }
        dropped.push(name);
        Ok(())
    };
    let bad = || unsupported("容器元数据边界不完整");
    let mut out = Vec::with_capacity(bytes.len() + blocks.len());
    match format {
        Format::Png => {
            out.extend_from_slice(bytes.get(..8).ok_or_else(bad)?);
            let mut pos = 8;
            // 计划自己带 cICP 时（总在最前）不留文件里那块
            let own_cicp = blocks.get(4..8) == Some(b"cICP");
            while pos < bytes.len() {
                let len = u32::from_be_bytes(
                    bytes
                        .get(pos..pos + 4)
                        .ok_or_else(bad)?
                        .try_into()
                        .map_err(|_| bad())?,
                ) as usize;
                let end = pos.checked_add(12 + len).ok_or_else(bad)?;
                let chunk = bytes.get(pos..end).ok_or_else(bad)?;
                let kind = &chunk[4..8];
                if !matches!(
                    kind,
                    b"eXIf" | b"iCCP" | b"sRGB" | b"tEXt" | b"iTXt" | b"zTXt" | b"caBX"
                ) && !(own_cicp && kind == b"cICP")
                {
                    if strip && !png_display(kind) {
                        discard(format!("PNG {}", String::from_utf8_lossy(kind)), chunk)?;
                    } else {
                        out.extend_from_slice(chunk);
                    }
                }
                if kind == b"IHDR" {
                    out.extend_from_slice(blocks);
                }
                pos = end;
                if kind == b"IEND" {
                    if strip && pos < bytes.len() {
                        discard(
                            format!("IEND 之后的 {} 字节", bytes.len() - pos),
                            &bytes[pos..],
                        )?;
                    } else {
                        out.extend_from_slice(&bytes[pos..]);
                    }
                    break;
                }
            }
        }
        Format::Jpeg => {
            out.extend_from_slice(bytes.get(..2).ok_or_else(bad)?);
            let mut pos = 2;
            let mut inserted = false;
            let mut scanning = false;
            while pos < bytes.len() {
                let start = pos;
                if bytes[pos] != 0xff {
                    pos = bytes[pos..]
                        .iter()
                        .position(|&c| c == 0xff)
                        .map_or(bytes.len(), |i| pos + i);
                    if strip && !scanning {
                        discard(
                            format!("JPEG 段间的 {} 字节", pos - start),
                            &bytes[start..pos],
                        )?;
                    } else {
                        out.extend_from_slice(&bytes[start..pos]);
                    }
                    continue;
                }
                while bytes.get(pos) == Some(&0xff) {
                    pos += 1;
                }
                let marker = *bytes.get(pos).ok_or_else(bad)?;
                pos += 1;
                if marker == 0 || marker == 0x01 || (0xd0..=0xd8).contains(&marker) {
                    if strip && !(scanning && (marker == 0 || (0xd0..=0xd7).contains(&marker))) {
                        discard(format!("JPEG FF{marker:02X}"), &bytes[start..pos])?;
                    } else {
                        out.extend_from_slice(&bytes[start..pos]);
                    }
                    continue;
                }
                scanning = marker == 0xda;
                if marker == 0xd9 {
                    if !inserted {
                        out.extend_from_slice(blocks);
                    }
                    out.extend_from_slice(&bytes[start..pos]);
                    if strip && pos < bytes.len() {
                        discard(
                            format!("EOI 之后的 {} 字节（附加图像）", bytes.len() - pos),
                            &bytes[pos..],
                        )?;
                    } else {
                        out.extend_from_slice(&bytes[pos..]);
                    }
                    break;
                }
                let n = u16::from_be_bytes(
                    bytes
                        .get(pos..pos + 2)
                        .ok_or_else(bad)?
                        .try_into()
                        .map_err(|_| bad())?,
                ) as usize;
                if n < 2 {
                    return Err(bad());
                }
                let end = pos.checked_add(n).ok_or_else(bad)?;
                let payload = bytes.get(pos + 2..end).ok_or_else(bad)?;
                let meta = match marker {
                    0xe1 => [EXIF_HEAD, XMP_HEAD, EXT_HEAD]
                        .iter()
                        .any(|h| payload.starts_with(h)),
                    0xe2 => payload.starts_with(ICC_HEAD),
                    0xeb | 0xed | 0xfe => true,
                    _ => false,
                };
                if !meta {
                    if strip && !jpeg_display(marker, payload) {
                        let name = if marker == 0xe2 && payload.starts_with(b"MPF\0") {
                            "APP2 MPF".into()
                        } else if (0xe0..=0xef).contains(&marker) {
                            format!("APP{}", marker - 0xe0)
                        } else {
                            format!("JPEG FF{marker:02X}")
                        };
                        discard(name, payload)?;
                        pos = end;
                        continue;
                    }
                    if !inserted && marker != 0xe0 {
                        out.extend_from_slice(blocks);
                        inserted = true;
                    }
                    out.extend_from_slice(&bytes[start..end]);
                }
                pos = end;
            }
        }
        _ => return Err(bad()),
    }
    Ok(out)
}

fn png_display(kind: &[u8]) -> bool {
    kind.first().is_some_and(u8::is_ascii_uppercase)
        || matches!(
            kind,
            b"tRNS"
                | b"gAMA"
                | b"cHRM"
                | b"sBIT"
                | b"pHYs"
                | b"bKGD"
                | b"cICP"
                | b"mDCV"
                | b"cLLI"
                | b"acTL"
                | b"fcTL"
                | b"fdAT"
        )
}

fn jpeg_display(marker: u8, payload: &[u8]) -> bool {
    matches!(marker, 0xc0..=0xcf | 0xda | 0xdb | 0xdd) && marker != 0xc8
        || marker == 0xe0 && payload.starts_with(b"JFIF\0")
        || marker == 0xee && payload.starts_with(b"Adobe")
}

/// EXIF、XMP 里提到标识、却没有一处认出来的。
fn unnamed_marker(source: &Extracted) -> bool {
    let named = |place: &str| source.aigc.iter().any(|m| m.place == place);
    let packets = source.xmp.iter().chain(&source.embedded_xmp);
    let exif = source.exif.as_deref().is_some_and(extract::possible_marker);
    exif && !named("exif_user_comment") && !named("xmp")
        || !named("xmp")
            && packets
                .into_iter()
                .any(|x| extract::possible_marker(x.as_bytes()))
}

/// 照 `strip_location` 搬；去不干净、放不下时改成整份 EXIF、XMP 不要（标识仍留），再不行才报错。
#[cfg(feature = "svg")]
pub(crate) fn plan_private(
    source: &Extracted,
    source_format: Format,
    target: &Target,
) -> Result<Plan, Error> {
    match plan(source, source_format, Policy::StripLocation, target) {
        Err(Error::MetadataUnsupported(_) | Error::TooLarge(_)) => {
            plan(source, source_format, Policy::Bare, target)
        }
        done => done,
    }
    .map(|plan| Plan {
        marker: extract::likely_marker,
        ..plan
    })
}

impl Plan {
    fn strips(&self) -> bool {
        matches!(self.policy, Policy::StripLocation | Policy::Bare)
    }

    /// EXIF、XMP 整份没搬。
    #[cfg(feature = "svg")]
    pub(crate) fn bare(&self) -> bool {
        self.policy == Policy::Bare
    }

    /// 没想删、却整块没带过来的（读不懂的、改不了的），给结果里说一句；`strip_all` 本来就删，不说。
    #[cfg_attr(not(feature = "tools"), allow(dead_code))]
    pub(crate) fn lost(&self) -> Option<String> {
        if self.policy == Policy::StripAll {
            return None;
        }
        let names: Vec<_> = self.report["dropped"]
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .filter(|n| n.contains("读不懂") || n.contains("不能安全改"))
            .collect();
        (!names.is_empty()).then(|| {
            let exif = names.iter().any(|n| n.starts_with("EXIF"));
            format!(
                "没带过来：{}{}。",
                names.join("、"),
                if exif {
                    "，拍摄时间、设备这些也没了"
                } else {
                    ""
                }
            )
        })
    }

    pub fn replace(&mut self, bytes: &[u8], format: Format) -> Result<Vec<u8>, Error> {
        let mut dropped = Vec::new();
        let result = replace_blocks(
            bytes,
            format,
            &self.blocks,
            self.policy != Policy::Keep,
            self.marker,
            &mut dropped,
        )?;
        for name in dropped {
            self.report["notes"]
                .as_array_mut()
                .unwrap()
                .push(json!(format!("{name} 不搬")));
            self.report["dropped"]
                .as_array_mut()
                .unwrap()
                .push(json!(name));
        }
        Ok(result)
    }

    pub fn verify(
        &mut self,
        bytes: &[u8],
        original: &Extracted,
        format: Format,
        w: u32,
        h: u32,
    ) -> Result<(), Error> {
        let check = sniff::probe(bytes)?;
        if check.format != format || check.raw_size != Some((w, h)) || check.orientation != 1 {
            return Err(verify_failed("交回前格式、尺寸或方向核对没过"));
        }
        let observed = super::extract(bytes, &check);
        if self.policy == Policy::StripAll {
            let invalid = || Error::VerifyFailed("strip_all 元数据核对没过".into());
            if check.has_icc()
                || observed.c2pa.is_some()
                || observed.extended_xmp
                || check.blocks.malformed_at.is_some()
                || !observed.comments.is_empty()
                || !observed.app13.is_empty()
                || !observed.unreadable.is_empty()
                || !observed.embedded_xmp.is_empty()
                || observed.invalid_embedded_xmp
                || observed.text.iter().any(|t| t.key != "AIGC")
                || observed.xmp.iter().any(|x| !xmp::only_aigc(x))
            {
                return Err(invalid());
            }
            if let Some(b) = &observed.exif {
                let e = ::exif::Reader::new()
                    .read_raw(b.clone())
                    .map_err(|_| invalid())?;
                if e.fields().any(|f| f.tag != ::exif::Tag::UserComment)
                    || !observed.aigc.iter().any(|m| m.place == "exif_user_comment")
                    || exif::minimal_original(b).map_err(|_| invalid())? != *b
                {
                    return Err(invalid());
                }
            }
            let mut unknown = Vec::new();
            let replaced = replace_blocks(
                bytes,
                format,
                &self.blocks,
                true,
                extract::possible_marker,
                &mut unknown,
            )
            .map_err(|_| invalid())?;
            if !unknown.is_empty() || replaced != bytes {
                return Err(invalid());
            }
        }
        self.report["aigc"] = aigc::report(&observed.aigc);
        let mut old = original
            .aigc
            .iter()
            .map(|m| m.raw.as_str())
            .collect::<Vec<_>>();
        let mut new = observed
            .aigc
            .iter()
            .map(|m| m.raw.as_str())
            .collect::<Vec<_>>();
        old.sort_unstable();
        new.sort_unstable();
        if old != new || observed.unreadable_marker || new.iter().any(|raw| raw.trim().is_empty()) {
            return Err(verify_failed("AIGC 原文核对没过"));
        }
        let mut actual_places = observed
            .aigc
            .iter()
            .map(|m| (m.place, m.raw.as_str()))
            .collect::<Vec<_>>();
        for m in &original.aigc {
            if m.place == "png_text" && format == Format::Jpeg {
                continue;
            }
            let index = actual_places
                .iter()
                .position(|p| *p == (m.place, m.raw.as_str()))
                .ok_or_else(|| verify_failed("AIGC 位置核对没过"))?;
            actual_places.swap_remove(index);
        }
        let actual: Vec<_> = observed
            .c2pa
            .as_ref()
            .map(|c| c.boxes.iter().map(|(_, b)| b.clone()).collect())
            .unwrap_or_default();
        if actual != self.expected_c2pa {
            return Err(verify_failed("C2PA 字节核对没过"));
        }
        if let Some(b) = &observed.exif {
            let e = ::exif::Reader::new()
                .read_raw(b.clone())
                .map_err(|_| verify_failed("EXIF 核对没过"))?;
            for (tag, n) in [
                (::exif::Tag::Orientation, 1),
                (::exif::Tag::PixelXDimension, w),
                (::exif::Tag::PixelYDimension, h),
                (::exif::Tag::ImageWidth, w),
                (::exif::Tag::ImageLength, h),
            ] {
                if e.get_field(tag, ::exif::In::PRIMARY)
                    .is_some_and(|f| f.value.get_uint(0) != Some(n))
                {
                    return Err(verify_failed("EXIF 方向或尺寸核对没过"));
                }
            }
            if e.fields().any(|f| f.ifd_num != ::exif::In::PRIMARY) {
                return Err(verify_failed("EXIF 仍带缩略图 IFD"));
            }
            if self.strips() && exif::has_location(&e) {
                return Err(verify_failed("EXIF 仍带位置或序列号"));
            }
        }
        if self.strips() {
            for x in &observed.xmp {
                if xmp::has_location(x)? {
                    return Err(verify_failed("XMP 仍带位置属性"));
                }
            }
            if !observed.embedded_xmp.is_empty()
                || observed.invalid_embedded_xmp
                || observed.extended_xmp
                || !observed.app13.is_empty()
                || observed.text.iter().any(|t| extract::location_key(&t.key))
            {
                return Err(verify_failed("仍带位置类元数据"));
            }
        }
        Ok(())
    }
}
