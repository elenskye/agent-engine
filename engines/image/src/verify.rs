//! 三家 Office 引擎的独立核对共用的一段：写进文档的图对不对得上交来的那张（`docs/design.md` §9）。只读，
//! 只看两份文件本身，不用 [`crate::office`]、也不用元数据写入的代码：自己走一遍 JPEG 段、PNG 块、TIFF 目录。
//!
//! 查三件：读不出拍摄位置和设备序列号；像素数据和原图一样（重新编码的除外）；AI 生成标识一处不少。

use crate::limits::MAX_EDGE;
use crate::meta::{self, xmp};
use crate::sniff::{self, Format, Structure};
use crate::svg;

/// 部件和交来的文件是什么关系。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    /// 逐字节一样。
    Same,
    /// 只去掉了位置这类元数据，像素数据逐字节一样。
    Stripped,
    /// 重新编码过（原图不是 PNG、JPEG、GIF，要转正，没写完，超了上限）；宽高比由调用方查。
    Redone,
}

/// 位图部件 `part` 对不对得上交来的 `source`；不对的交一句原因。
pub fn bitmap(source: &[u8], part: &[u8]) -> Result<Match, String> {
    if let Some(what) = private(part) {
        return Err(format!("里还读得出{what}"));
    }
    let new = sniff::probe(part).map_err(|_| "认不出来".to_string())?;
    if new.orientation != 1 {
        return Err("还没转正".into());
    }
    if source == part {
        return Ok(Match::Same);
    }
    let of = match sniff::probe(source) {
        Ok(of) if of.format != Format::Svg => of,
        // SVG 的后备图，标识在矢量里
        _ => return Ok(Match::Redone),
    };
    let marks = |bytes: &[u8], probe| {
        let mut raw: Vec<_> = meta::extract(bytes, probe)
            .aigc
            .into_iter()
            .map(|m| m.raw)
            .collect();
        raw.sort();
        raw
    };
    if marks(source, &of) != marks(part, &new) {
        return Err("的 AI 生成标识和原图不一样".into());
    }
    let native = matches!(of.format, Format::Png | Format::Jpeg | Format::Gif);
    let whole = sniff::structure(source, &of) == Structure::Whole;
    let small = of.raw_size.is_some_and(|(w, h)| w.max(h) <= MAX_EDGE);
    if !(native && whole && small && of.orientation == 1) {
        return Ok(Match::Redone);
    }
    if new.format != of.format || pixels(source, of.format) != pixels(part, of.format) {
        return Err("的像素数据和交来的不一样".into());
    }
    let icc = |bytes: &[u8], probe| meta::extract(bytes, probe).icc;
    if of.blocks.png_cicp.is_none() && icc(source, &of) != icc(part, &new) {
        return Err("的色彩描述和交来的不一样".into());
    }
    if !suspect(source, of.format) {
        return Err("的字节不是交来的文件，原图又没有要去掉的".into());
    }
    Ok(Match::Stripped)
}

/// 矢量部件里内嵌的图也读不出位置。
pub fn vector(part: &[u8]) -> Result<(), String> {
    let inner = svg::check(part)
        .and_then(|c| svg::embedded_images(&c))
        .map_err(|e| format!("解析不了：{e}"))?;
    match inner.iter().find_map(|b| private(b)) {
        Some(what) => Err(format!("内嵌的图里还读得出{what}")),
        None => Ok(()),
    }
}

/// 一段元数据或图像数据：标记（JPEG）或块名（PNG）和内容。
type Piece<'a> = ([u8; 4], &'a [u8]);

#[derive(Default)]
struct Parts<'a> {
    pixels: Vec<Piece<'a>>,
    meta: Vec<Piece<'a>>,
    /// 结束标记之后的。
    tail: &'a [u8],
}

fn parts(bytes: &[u8], format: Format) -> Parts<'_> {
    match format {
        Format::Jpeg => jpeg(bytes),
        Format::Png => png(bytes),
        _ => gif(bytes),
    }
}

fn pixels(bytes: &[u8], format: Format) -> Vec<Piece<'_>> {
    parts(bytes, format).pixels
}

fn jpeg(b: &[u8]) -> Parts<'_> {
    let mut out = Parts::default();
    let mut at = 2;
    while let Some(skip) = b.get(at..).and_then(|r| r.iter().position(|&c| c == 0xff)) {
        at += skip;
        while b.get(at) == Some(&0xff) {
            at += 1;
        }
        let Some(&marker) = b.get(at) else { break };
        at += 1;
        match marker {
            0x00 | 0x01 | 0xd0..=0xd8 => continue,
            0xd9 => {
                out.tail = &b[at..];
                break;
            }
            _ => {}
        }
        let Some(len) = b
            .get(at..at + 2)
            .map(|l| usize::from(l[0]) << 8 | usize::from(l[1]))
            .filter(|&n| n >= 2)
        else {
            break;
        };
        let Some(body) = b.get(at + 2..at + len) else {
            break;
        };
        at += len;
        let piece = ([marker, 0, 0, 0], body);
        match marker {
            0xc8 => out.meta.push(piece),
            0xc0..=0xcf | 0xdb | 0xdd => out.pixels.push(piece),
            0xe0 if body.starts_with(b"JFIF\0") => out.pixels.push(piece),
            0xee if body.starts_with(b"Adobe") => out.pixels.push(piece),
            0xda => {
                out.pixels.push(piece);
                // 扫描数据到下一个真标记为止
                let start = at;
                while at < b.len() {
                    if b[at] == 0xff && !matches!(b.get(at + 1), Some(0x00 | 0xd0..=0xd7) | None) {
                        break;
                    }
                    at += 1;
                }
                out.pixels.push(([0; 4], &b[start..at]));
            }
            _ => out.meta.push(piece),
        }
    }
    out
}

fn png(b: &[u8]) -> Parts<'_> {
    let mut out = Parts::default();
    let mut at = 8;
    while let Some(head) = b.get(at..at + 8) {
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let kind = [head[4], head[5], head[6], head[7]];
        let Some(body) = b.get(at + 8..at + 8 + len) else {
            break;
        };
        at += 12 + len;
        let shown = kind[0].is_ascii_uppercase()
            || [
                b"tRNS", b"gAMA", b"cHRM", b"sBIT", b"pHYs", b"bKGD", b"cICP", b"mDCV", b"cLLI",
                b"acTL", b"fcTL", b"fdAT",
            ]
            .contains(&&kind);
        if shown {
            out.pixels.push((kind, body));
        } else {
            out.meta.push((kind, body));
        }
        if &kind == b"IEND" {
            out.tail = b.get(at..).unwrap_or(&[]);
            break;
        }
    }
    out
}

/// GIF 只有 XMP 那块可以变，别的都算图像。
fn gif(b: &[u8]) -> Parts<'_> {
    let mut out = Parts::default();
    let head = b"XMP DataXMP";
    let mut rest = b;
    while let Some(at) = find(rest, head) {
        let (before, packet) = rest.split_at(at + head.len());
        let end = find(packet, b"\x01\xff\xfe").unwrap_or(packet.len());
        out.pixels.push(([0; 4], before));
        out.meta.push((*b"XMP ", &packet[..end]));
        rest = &packet[end..];
    }
    out.pixels.push(([0; 4], rest));
    out
}

fn find(b: &[u8], needle: &[u8]) -> Option<usize> {
    b.windows(needle.len()).position(|w| w == needle)
}

const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const EXTENDED: &[u8] = b"http://ns.adobe.com/xmp/extension/\0";

const PLACE: &str = "拍摄位置";
const SERIAL: &str = "设备序列号或厂商私有信息";

/// 读得出位置、序列号吗；是哪一样。C2PA 凭证改不得，里面的不查（插的时候已经说明）。
fn private(bytes: &[u8]) -> Option<&'static str> {
    let format = sniff::image_format(bytes)?;
    if !matches!(format, Format::Jpeg | Format::Png | Format::Gif) {
        return None;
    }
    let parts = parts(bytes, format);
    for (kind, body) in &parts.meta {
        let found = match (format, kind) {
            (Format::Jpeg, [0xe1, ..]) => {
                if let Some(tiff) = body.strip_prefix(b"Exif\0\0") {
                    exif(tiff)
                } else {
                    packet(body)
                }
            }
            (Format::Jpeg, [0xed, ..]) => iptc(body).then_some(PLACE),
            (Format::Png, b"eXIf") => exif(body),
            (Format::Png, b"iTXt" | b"tEXt" | b"zTXt") => text(body),
            (Format::Gif, _) => packet(body),
            _ => None,
        };
        if found.is_some() {
            return found;
        }
    }
    // 附加图像、没认出来的块里另有一份 EXIF
    let others = parts
        .meta
        .iter()
        .filter(|(kind, _)| !matches!(kind, [0xe1 | 0xeb, ..] | b"eXIf" | b"caBX"));
    for body in others.map(|(_, body)| *body).chain([parts.tail]) {
        if let Some(at) = find(body, b"Exif\0\0")
            && let Some(what) = exif(&body[at + 6..])
        {
            return Some(what);
        }
    }
    None
}

/// 原图里有没有可能要去掉的东西：有才许改动字节。
fn suspect(bytes: &[u8], format: Format) -> bool {
    let parts = parts(bytes, format);
    private(bytes).is_some()
        || !parts.tail.is_empty()
        || parts.meta.iter().any(|(kind, body)| match kind {
            [0xe1, ..] => body.starts_with(EXTENDED) || broken(body),
            [0xed, ..] => true,
            b"eXIf" => broken(body),
            b"iTXt" => body.starts_with(b"XML:com.adobe.xmp\0") && broken(body),
            _ => false,
        })
        || parts.meta.iter().filter(|(k, b)| holds_exif(k, b)).count() > 1
}

fn holds_exif(kind: &[u8; 4], body: &[u8]) -> bool {
    kind == b"eXIf" || kind[0] == 0xe1 && body.starts_with(b"Exif\0\0")
}

/// 整块读不懂：说不准里面有没有。
fn broken(body: &[u8]) -> bool {
    if let Some(xml) = body
        .strip_prefix(XMP)
        .or_else(|| body.strip_prefix(b"XML:com.adobe.xmp\0"))
    {
        // PNG 的压缩标记、语言，压缩过的读不懂
        let xml = xml.iter().position(|&c| c == b'<').map(|i| &xml[i..]);
        return xml
            .and_then(xmp::packet)
            .is_none_or(|p| xmp::has_location(p).is_err() || p.contains("GPS"));
    }
    let tiff = body.strip_prefix(b"Exif\0\0").unwrap_or(body);
    ::exif::Reader::new().read_raw(tiff.to_vec()).is_err()
}

fn packet(raw: &[u8]) -> Option<&'static str> {
    let place = |s: &[u8]| find(s, b"GPSLatitude").is_some() || find(s, b"GPSLongitude").is_some();
    let known = xmp::packet(raw).and_then(|xml| xmp::has_location(xml).ok());
    match known {
        Some(false) => None,
        Some(true) if place(raw) => Some(PLACE),
        Some(true) => Some("拍摄地点、序列号或缩略图"),
        None => place(raw).then_some(PLACE),
    }
}

fn text(body: &[u8]) -> Option<&'static str> {
    let end = body.iter().position(|&c| c == 0)?;
    let key = body[..end].to_ascii_lowercase();
    let has = |names: &[&str]| names.iter().any(|n| find(&key, n.as_bytes()).is_some());
    if &key == b"xml:com.adobe.xmp" {
        let xml = body[end..].iter().position(|&c| c == b'<')?;
        return packet(&body[end + xml..]);
    }
    if has(&["gps", "location", "city", "country"]) {
        Some(PLACE)
    } else if has(&[
        "serialnumber",
        "ownername",
        "profile type exif",
        "profile type app1",
    ]) {
        Some(SERIAL)
    } else {
        None
    }
}

/// IPTC 的 2:90 城市、2:92 地点、2:95 省、2:101 国家。
fn iptc(body: &[u8]) -> bool {
    body.windows(5)
        .any(|w| w[..2] == [0x1c, 2] && matches!(w[2], 90 | 92 | 95 | 101) && w[3] == 0 && w[4] > 0)
}

/// 走 IFD0、Exif、GPS 三个目录；目录越界的到此为止（别的软件也读不到）。
fn exif(t: &[u8]) -> Option<&'static str> {
    let le = match t.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let n16 = |at: usize| {
        let b = t.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if le {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let n32 = |at: usize| {
        let b = t.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        } as usize)
    };
    // 目录里的标签和它的值（或指针）
    let tags = |at: usize| -> Vec<(u16, usize)> {
        (0..usize::from(n16(at).unwrap_or(0)))
            .map_while(|i| {
                let entry = at + 2 + i * 12;
                Some((n16(entry)?, n32(entry + 8)?))
            })
            .collect()
    };
    let main = tags(n32(4)?);
    let sub = |tag: u16| {
        main.iter()
            .filter(|(t, _)| *t == tag)
            .flat_map(|(_, at)| tags(*at))
            .collect::<Vec<_>>()
    };
    if !sub(0x8825).is_empty() {
        return Some(PLACE);
    }
    // 内嵌的 XMP
    if main.iter().any(|(t, _)| *t == 700) && find(t, b"GPSLatitude").is_some() {
        return Some(PLACE);
    }
    let serial = |(t, _): &(u16, usize)| matches!(t, 0x927c | 0xa430 | 0xa431 | 0xa435 | 0xc62f);
    main.iter()
        .chain(&sub(0x8769))
        .any(serial)
        .then_some(SERIAL)
}
