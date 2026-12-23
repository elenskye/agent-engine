//! 三家 Office 引擎的独立核对共用的一段：写进文档的图对不对得上交来的那张（`docs/design.md` §9）。只读，
//! 只看两份文件本身，不用 [`crate::office`]、也不用元数据写入的代码：自己走一遍 JPEG 段、PNG 块、TIFF 目录，自己拼
//! 扩展 XMP；XMP 里哪些算位置也另写一份名单（[`named`]），清理那边漏了的这里还能拦下。
//!
//! 查三件：读不出拍摄位置和设备序列号；像素数据和原图一样（重新编码的除外）；AI 生成标识一处不少。

use crate::limits::{MAX_EDGE, MAX_METADATA_BYTES, MAX_XMP_ELEMENTS};
use crate::meta;
use crate::office::OfficeLimits;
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

/// 位图部件 `part` 对不对得上交来的 `source`；不对的交一句原因。没另设字节、像素上限时用，设了的用 [`bitmap_within`]。
pub fn bitmap(source: &[u8], part: &[u8]) -> Result<Match, String> {
    compare(source, part, usize::MAX, u64::MAX)
}

/// 同 [`bitmap`]，`limits` 是 [`crate::office::prepare`] 用的那份：原图超了的本来就要缩小，算 `Redone`。
pub fn bitmap_within(source: &[u8], part: &[u8], limits: &OfficeLimits) -> Result<Match, String> {
    compare(source, part, limits.max_bytes, limits.max_pixels)
}

fn compare(source: &[u8], part: &[u8], max_bytes: usize, max_pixels: u64) -> Result<Match, String> {
    if let Some(what) = private(part) {
        return Err(format!("里还读得出{what}"));
    }
    let new = sniff::probe(part).map_err(|_| "认不出来".to_string())?;
    if new.orientation != 1 {
        return Err("还没转正".into());
    }
    let area = |size: Option<(u32, u32)>| size.map(|(w, h)| u64::from(w) * u64::from(h));
    let within = |bytes: &[u8], size| {
        bytes.len() <= max_bytes && area(size).is_some_and(|n| n <= max_pixels)
    };
    if !within(part, new.raw_size) {
        return Err("超过了上限".into());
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
    if marks(source, &of) != marks(part, &new) || buried(source, &of) != buried(part, &new) {
        return Err("的 AI 生成标识和原图不一样".into());
    }
    let native = matches!(of.format, Format::Png | Format::Jpeg | Format::Gif);
    let whole = sniff::structure(source, &of) == Structure::Whole;
    let small =
        of.raw_size.is_some_and(|(w, h)| w.max(h) <= MAX_EDGE) && within(source, of.raw_size);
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
    /// GIF 的 XMP，一块一份。
    xmp: Vec<Vec<u8>>,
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

/// GIF 只有 XMP 的字可以变，别的（含子块的长度）都算图像。
fn gif(b: &[u8]) -> Parts<'_> {
    let mut out = Parts::default();
    let head = b"XMP DataXMP";
    let mut rest = b;
    while let Some(at) = find(rest, head) {
        let (before, data) = rest.split_at(at + head.len());
        out.pixels.push(([0; 4], before));
        // 顺着子块的长度走到头；字拆在各块里的一路拼起来
        let (mut end, mut text) = (0, Vec::new());
        let mut sizes = Vec::new();
        while let Some(&n) = data.get(end).filter(|&&n| n != 0) {
            let next = (end + 1 + usize::from(n)).min(data.len());
            sizes.push(&data[end..=end]);
            text.extend_from_slice(&data[end + 1..next]);
            end = next;
        }
        if let Some(whole) = find(&data[..end], b"\x01\xff\xfe") {
            // 整包直接放的，到收尾为止
            out.xmp.push(data[..whole].to_vec());
            rest = &data[whole..];
        } else {
            out.pixels
                .extend(sizes.into_iter().map(|size| ([0; 4], size)));
            out.xmp.push(text);
            rest = &data[end..];
        }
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
const UNREADABLE: &str = "读不懂的 XMP，说不准有没有拍摄位置";

/// 读得出位置、序列号吗；是哪一样。C2PA 凭证改不得，里面的不查（插的时候已经说明）。
fn private(bytes: &[u8]) -> Option<&'static str> {
    let format = sniff::image_format(bytes)?;
    if !matches!(format, Format::Jpeg | Format::Png | Format::Gif) {
        return None;
    }
    let parts = parts(bytes, format);
    if let Some(what) = parts.xmp.iter().find_map(|raw| packet(raw)) {
        return Some(what);
    }
    let mut extensions = Vec::new();
    for (kind, body) in &parts.meta {
        let found = match (format, kind) {
            (Format::Jpeg, [0xe1, ..]) => {
                if let Some(tiff) = body.strip_prefix(b"Exif\0\0") {
                    exif(tiff)
                } else if let Some(xml) = body.strip_prefix(XMP) {
                    packet(xml)
                } else if let Some(piece) = body.strip_prefix(EXTENDED) {
                    extensions.push(piece);
                    None
                } else {
                    let place = [b"GPSLatitude".as_slice(), b"GPSLongitude"];
                    place
                        .iter()
                        .any(|n| find(body, n).is_some())
                        .then_some(PLACE)
                }
            }
            (Format::Jpeg, [0xed, ..]) => iptc(body).then_some(PLACE),
            (Format::Png, b"eXIf") => exif(body),
            (Format::Png, b"iTXt" | b"tEXt" | b"zTXt") => text(kind, body),
            _ => None,
        };
        if found.is_some() {
            return found;
        }
    }
    if let Some(what) = extended(&extensions) {
        return Some(what);
    }
    // 附加图像、没认出来的块里另有一份 EXIF、XMP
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
        if find(body, EXTENDED).is_some() {
            return Some(UNREADABLE);
        }
        let mut rest = body;
        while let Some(at) = find(rest, XMP) {
            // 段长在前两个字节里，连它自己算
            let len = at
                .checked_sub(2)
                .map_or(0, |n| usize::from(rest[n]) << 8 | usize::from(rest[n + 1]));
            let start = at + XMP.len();
            let xml = rest.get(start..(at + len).saturating_sub(2));
            let what = xml.map_or(Some(UNREADABLE), packet);
            if what.is_some() {
                return what;
            }
            rest = &rest[start..];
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
            [0xe1, ..] => !body.starts_with(XMP) && broken(body),
            [0xed, ..] => true,
            b"eXIf" => broken(body),
            // 写错块的 XMP
            b"iTXt" | b"tEXt" | b"zTXt" => {
                body.get(..XMP_KEY.len())
                    .is_some_and(|key| key.eq_ignore_ascii_case(XMP_KEY))
                    && !(kind == b"iTXt" && body.starts_with(XMP_KEY))
            }
            _ => false,
        })
        || parts.meta.iter().filter(|(k, b)| holds_exif(k, b)).count() > 1
}

fn holds_exif(kind: &[u8; 4], body: &[u8]) -> bool {
    kind == b"eXIf" || kind[0] == 0xe1 && body.starts_with(b"Exif\0\0")
}

/// EXIF（或不认得的 APP1）整块读不懂：说不准里面有没有。
fn broken(body: &[u8]) -> bool {
    let tiff = body.strip_prefix(b"Exif\0\0").unwrap_or(body);
    ::exif::Reader::new().read_raw(tiff.to_vec()).is_err()
}

/// 一份 XMP 里还读得出什么；解析不了的说不准，也算。
fn packet(raw: &[u8]) -> Option<&'static str> {
    if raw.iter().all(|&c| c == 0 || c.is_ascii_whitespace()) {
        return None;
    }
    let xml = raw
        .iter()
        .position(|&c| c == b'<')
        .zip(raw.iter().rposition(|&c| c == b'>'))
        .and_then(|(from, to)| std::str::from_utf8(raw.get(from..=to)?).ok());
    let Some(Ok(doc)) = xml.map(roxmltree::Document::parse) else {
        return Some(UNREADABLE);
    };
    let elements = || doc.descendants().filter(roxmltree::Node::is_element);
    if elements().count() > MAX_XMP_ELEMENTS {
        return Some(UNREADABLE);
    }
    elements().find_map(|n| {
        let tag = n.tag_name();
        named(tag.namespace(), tag.name())
            .or_else(|| n.attributes().find_map(|a| named(a.namespace(), a.name())))
    })
}

/// 属性名说的是不是位置、序列号。照名字认，不分大小写；城市、国家这类常用词只看 IPTC、Photoshop 的。
fn named(ns: Option<&str>, name: &str) -> Option<&'static str> {
    let ns = ns.unwrap_or("").to_ascii_lowercase();
    let name = name.to_ascii_lowercase();
    let press = ns.contains("iptc") || ns.contains("photoshop");
    match name.as_str() {
        "locationshown" | "locationcreated" | "countrycode" | "countryname" | "provincestate"
        | "sublocation" => Some(PLACE),
        "city" | "state" | "country" | "location" | "worldregion" if press => Some(PLACE),
        "thumbnails" if ns.ends_with("/xap/1.0/") => Some("缩略图"),
        n if n.starts_with("gps") => Some(PLACE),
        n if n.ends_with("serialnumber") || n.ends_with("ownername") => Some(SERIAL),
        _ => None,
    }
}

/// 扩展 XMP：每个 GUID 照偏移放进一块总长那么大的地方，放不满、放不下的算读不懂。
fn extended(pieces: &[&[u8]]) -> Option<&'static str> {
    let mut packets = std::collections::BTreeMap::new();
    for piece in pieces {
        let Some((head, data)) = piece.split_at_checked(40) else {
            return Some(UNREADABLE);
        };
        let word = |at: usize| {
            head[at..at + 4]
                .iter()
                .fold(0usize, |n, &c| n << 8 | usize::from(c))
        };
        let (total, offset) = (word(32), word(36));
        if total > MAX_METADATA_BYTES {
            return Some(UNREADABLE);
        }
        let (whole, filled) = packets
            .entry(&head[..32])
            .or_insert_with(|| (vec![0u8; total], 0));
        match whole.get_mut(offset..offset + data.len()) {
            Some(room) => room.copy_from_slice(data),
            None => return Some(UNREADABLE),
        }
        *filled += data.len();
    }
    packets.values().find_map(|(whole, filled)| {
        if *filled == whole.len() {
            packet(whole)
        } else {
            Some(UNREADABLE)
        }
    })
}

const XMP_KEY: &[u8] = b"XML:com.adobe.xmp\0";

/// 文字块里的字，压缩的解开；读不出、超限的是 `None`。
fn content(kind: &[u8; 4], rest: &[u8]) -> Option<Vec<u8>> {
    let (packed, data) = match kind {
        b"tEXt" => (false, rest),
        b"zTXt" => (true, rest.get(1..)?),
        _ => {
            // 压缩标记、压缩方法，再是两段以 0 结尾的语言和译名
            let mut texts = rest.get(2..)?.splitn(3, |&c| c == 0);
            (rest[0] != 0, texts.nth(2)?)
        }
    };
    if !packed {
        return Some(data.to_vec());
    }
    let mut out = Vec::new();
    let limit = MAX_METADATA_BYTES as u64 + 1;
    std::io::Read::read_to_end(
        &mut std::io::Read::take(flate2::read::ZlibDecoder::new(data), limit),
        &mut out,
    )
    .ok()
    .filter(|_| out.len() <= MAX_METADATA_BYTES)?;
    Some(out)
}

fn text(kind: &[u8; 4], body: &[u8]) -> Option<&'static str> {
    let end = body.iter().position(|&c| c == 0)?;
    let key = body[..end].to_ascii_lowercase();
    let has = |names: &[&str]| names.iter().any(|n| find(&key, n.as_bytes()).is_some());
    if &key == b"xml:com.adobe.xmp" {
        return content(kind, &body[end + 1..]).map_or(Some(UNREADABLE), |xml| packet(&xml));
    }
    if has(&[
        "gps",
        "location",
        "city",
        "country",
        "province",
        ":state",
        "latitude",
        "longitude",
    ]) {
        return Some(PLACE);
    }
    // ImageMagick 存的整份 EXIF、XMP、IPTC；色彩描述不算
    let profile = has(&["raw profile type "]) && !key.ends_with(b" icc") && !key.ends_with(b" icm");
    (profile || has(&["serialnumber", "ownername"])).then_some(SERIAL)
}

/// IPTC 的 2:26、2:27 内容地点，2:90 城市、2:92 地点、2:95 省、2:100、2:101 国家。
fn iptc(body: &[u8]) -> bool {
    body.windows(5).any(|w| {
        w[..2] == [0x1c, 2]
            && matches!(w[2], 26 | 27 | 90 | 92 | 95 | 100 | 101)
            && w[3] == 0
            && w[4] > 0
    })
}

/// TIFF 目录里的一条：标签、类型、几个、值（或指针）写在哪、值按指针读是多少。
struct Tag {
    tag: u16,
    typ: u16,
    count: usize,
    at: usize,
    value: usize,
}

struct Tiff<'a> {
    t: &'a [u8],
    le: bool,
}

impl<'a> Tiff<'a> {
    fn new(t: &'a [u8]) -> Option<Self> {
        let le = match t.get(..4)? {
            b"II*\0" => true,
            b"MM\0*" => false,
            _ => return None,
        };
        Some(Self { t, le })
    }

    fn n16(&self, at: usize) -> Option<u16> {
        let b = self.t.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if self.le {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    }

    fn n32(&self, at: usize) -> Option<usize> {
        let b = self.t.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if self.le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        } as usize)
    }

    /// 目录越界的到此为止（别的软件也读不到）。
    fn tags(&self, at: usize) -> Vec<Tag> {
        (0..usize::from(self.n16(at).unwrap_or(0)))
            .map_while(|i| {
                let entry = at + 2 + i * 12;
                Some(Tag {
                    tag: self.n16(entry)?,
                    typ: self.n16(entry + 2)?,
                    count: self.n32(entry + 4)?,
                    at: entry + 8,
                    value: self.n32(entry + 8)?,
                })
            })
            .collect()
    }

    /// 主目录和它指的 Exif 目录。
    fn main_and_exif(&self) -> Option<(Vec<Tag>, Vec<Tag>)> {
        let main = self.tags(self.n32(4)?);
        let exif = self.sub(&main, 0x8769);
        Some((main, exif))
    }

    fn sub(&self, main: &[Tag], tag: u16) -> Vec<Tag> {
        main.iter()
            .filter(|t| t.tag == tag)
            .flat_map(|t| self.tags(t.value))
            .collect()
    }

    /// 值的字节；写出界的给到文件尾。
    fn bytes(&self, tag: &Tag) -> &'a [u8] {
        let one = match tag.typ {
            3 | 8 => 2,
            4 | 9 | 11 | 13 => 4,
            5 | 10 | 12 => 8,
            _ => 1,
        };
        let len = tag.count.saturating_mul(one);
        let from = if len <= 4 { tag.at } else { tag.value };
        let rest = self.t.get(from..).unwrap_or(&[]);
        &rest[..len.min(rest.len())]
    }
}

/// 走 IFD0、Exif、GPS 三个目录。
fn exif(t: &[u8]) -> Option<&'static str> {
    let tiff = Tiff::new(t)?;
    let (main, exif) = tiff.main_and_exif()?;
    if !tiff.sub(&main, 0x8825).is_empty() {
        return Some(PLACE);
    }
    // 内嵌的 XMP
    for tag in main.iter().filter(|t| t.tag == 700) {
        let what = t
            .get(tag.value..tag.value.saturating_add(tag.count))
            .map_or(Some(UNREADABLE), packet);
        if what.is_some() {
            return what;
        }
    }
    // 序列号、机主名、厂商私有块，和 IPTC、Photoshop 块
    let serial = |t: &Tag| {
        matches!(
            t.tag,
            0x927c | 0xa430 | 0xa431 | 0xa435 | 0xc62f | 0x83bb | 0x8649
        )
    };
    main.iter().chain(&exif).any(serial).then_some(SERIAL)
}

/// 去位置时整块删的东西里带着 AI 生成标识的那几块：PNG 的 `Raw profile`、APP13、EXIF 里的 IPTC 和 Photoshop 块。
fn buried(bytes: &[u8], probe: &sniff::Probe) -> Vec<Vec<u8>> {
    let mut found = Vec::new();
    let tags = |tiff: &[u8]| -> Vec<Vec<u8>> {
        let Some(t) = Tiff::new(tiff) else {
            return Vec::new();
        };
        let (main, exif) = t.main_and_exif().unwrap_or_default();
        main.iter()
            .chain(&exif)
            .filter(|tag| matches!(tag.tag, 0x83bb | 0x8649))
            .map(|tag| t.bytes(tag).to_vec())
            .collect()
    };
    match probe.format {
        Format::Jpeg => {
            let mut resources = Vec::new();
            for (kind, body) in jpeg(bytes).meta {
                if kind[0] == 0xed {
                    // 大的拆成几段，各有一个段头
                    resources
                        .extend_from_slice(body.strip_prefix(b"Photoshop 3.0\0").unwrap_or(body));
                } else if let Some(tiff) = body.strip_prefix(b"Exif\0\0") {
                    found.extend(tags(tiff));
                }
            }
            found.push(resources);
        }
        Format::Png => {
            for (kind, body) in png(bytes).meta {
                match &kind {
                    b"eXIf" => found.extend(tags(body)),
                    b"iTXt" | b"tEXt" | b"zTXt" => found.extend(raw_profile(&kind, body)),
                    _ => {}
                }
            }
        }
        Format::Gif => {}
        Format::Tiff => found.extend(tags(bytes)),
        _ => {
            let exif = meta::extract(bytes, probe).exif;
            found.extend(exif.iter().flat_map(|tiff| tags(tiff)));
        }
    }
    found.retain(|raw| speaks(raw));
    found.sort();
    found
}

/// ImageMagick 的写法：空行、名字、长度，再是一行行十六进制。解不开的交原来的字。
fn raw_profile(kind: &[u8; 4], body: &[u8]) -> Option<Vec<u8>> {
    let end = body.iter().position(|&c| c == 0)?;
    let key = body[..end].to_ascii_lowercase();
    if !key.starts_with(b"raw profile type ") || key.ends_with(b" icc") || key.ends_with(b" icm") {
        return None;
    }
    let text = content(kind, &body[end + 1..])?;
    let hex = text
        .split(|&c| c == b'\n')
        .filter(|line| !line.trim_ascii().is_empty())
        .skip(2)
        .flat_map(|line| line.trim_ascii())
        .map(|&c| char::from(c).to_digit(16))
        .collect::<Option<Vec<_>>>();
    Some(match hex {
        Some(hex) if !hex.is_empty() => hex
            .chunks(2)
            .map(|pair| pair.iter().fold(0, |n, &d| n << 4 | d as u8))
            .collect(),
        _ => text,
    })
}

/// 写着 AI 生成标识：JSON 的键（`AIGC`，或 `Label` 和另一个标识字段），或 TC260 的 `AIGC` 属性、元素有值。
/// 只在正文里提到的不算。
fn speaks(raw: &[u8]) -> bool {
    let plain: Vec<u8> = raw
        .iter()
        .filter(|&&c| c != 0)
        .map(u8::to_ascii_lowercase)
        .collect();
    let fields: [&[u8]; 6] = [
        b"contentproducer",
        b"produceid",
        b"reservedcode1",
        b"contentpropagator",
        b"propagateid",
        b"reservedcode2",
    ];
    json_key(&plain, b"aigc")
        || json_key(&plain, b"label") && fields.iter().any(|name| json_key(&plain, name))
        || find(&plain, b"tc260.org.cn").is_some() && has_property(&plain)
}

/// `name` 两边是引号、后面是冒号；引号可以转义过（`\"`、`\u0022`、`&quot;`）。
fn json_key(plain: &[u8], name: &[u8]) -> bool {
    const QUOTES: [&[u8]; 10] = [
        b"\"", b"'", b"u0022", b"u0027", b"quot;", b"apos;", b"#34;", b"#39;", b"#x22;", b"#x27;",
    ];
    let mut from = 0;
    while let Some(at) = plain.get(from..).and_then(|rest| find(rest, name)) {
        let (start, end) = (from + at, from + at + name.len());
        from = end;
        if !QUOTES.iter().any(|q| plain[..start].ends_with(q)) {
            continue;
        }
        let mut rest = &plain[end..];
        while let Some(next) = [b"\\".as_slice(), b"&amp;", b"&"]
            .iter()
            .find_map(|lead| rest.strip_prefix(*lead))
        {
            rest = next;
        }
        let closed = QUOTES.iter().find_map(|q| rest.strip_prefix(*q));
        if closed.is_some_and(|rest| rest.trim_ascii_start().starts_with(b":")) {
            return true;
        }
    }
    false
}

/// 一个 `<` 切一截，看每一截开头的元素名和里面的属性。
fn has_property(plain: &[u8]) -> bool {
    let mut pieces = plain.split(|&c| c == b'<').skip(1).peekable();
    while let Some(piece) = pieces.next() {
        let name_end = piece
            .iter()
            .position(|c| c.is_ascii_whitespace() || matches!(c, b'>' | b'/'))
            .unwrap_or(piece.len());
        let (name, rest) = piece.split_at(name_end);
        if name.rsplit(|&c| c == b':').next() == Some(b"aigc") {
            let rest = rest.trim_ascii_start();
            let closes = pieces.peek().is_some_and(|next| next.starts_with(b"/"));
            let empty = rest.starts_with(b"/>")
                || closes
                    && rest
                        .strip_prefix(b">")
                        .is_some_and(|v| v.trim_ascii().is_empty());
            if !empty {
                return true;
            }
        }
        let mut rest = rest;
        while let Some(at) = find(rest, b":aigc") {
            let word = rest[..at]
                .rsplit(u8::is_ascii_whitespace)
                .next()
                .unwrap_or(&[]);
            rest = &rest[at + 5..];
            let value = rest.trim_ascii_start().strip_prefix(b"=");
            if let Some([quote @ (b'"' | b'\''), value @ ..]) = value.map(<[u8]>::trim_ascii_start)
                && word != b"xmlns"
                && value.first() != Some(quote)
            {
                return true;
            }
        }
    }
    false
}
