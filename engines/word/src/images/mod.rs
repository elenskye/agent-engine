//! 图片（1.2.0 第 11 期，设计稿 §12.5，`decisions/0021`）：列出（`list`，`word_outline` 的 `images`）和改（`edit`：
//! 换、插、删，`word_image`）。核对在 `check`（另一条路：读回列表、包里的关系和内容类型）。
//!
//! - **算图片的**：DrawingML 的 `pic:pic`（嵌入式 `wp:inline`、浮动 `wp:anchor`，组合、画布里的也列）和旧式
//!   VML 的 `v:imagedata`（在 `w:pict` 里、不在 `w:object` 里）。`mc:Fallback` 里的兼容副本不算。形状、图表、SmartArt、
//!   OLE 嵌入对象（含 MathType 公式）不算，只数个数。
//! - **顺序**（`index`）：按「读」列部件的顺序：正文（含表格、文本框）、脚注、尾注、页眉页脚（按分节，一个部件一次）、
//!   批注；部件里按文档顺序。
//! - **格式和像素**：读文件头（`probe`），不引图像库：PNG、JPEG（JFIF / EXIF 的分辨率）、GIF、BMP 给像素；EMF、WMF、
//!   SVG、TIFF、WebP 这些只认格式。能写进文档的只有 PNG、JPEG、GIF（`image_ext`，`create` 也用它）。

use std::collections::{BTreeMap, HashMap, HashSet};

use roxmltree::Node;
use serde::Serialize;

use crate::document::Document;
use crate::outline;
use crate::package::{Package, relationships};
use crate::patch;
use crate::read::{Container, Para, Reading};
use crate::{NS_A, NS_R, NS_V, NS_W, Result};

pub(crate) mod check;
pub mod edit;

pub use edit::{Fit, ImageApplied, ImageDone, ImageOp, OpKind, apply};

pub(crate) const NS_PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
pub(crate) const NS_WP: &str =
    "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
pub(crate) const NS_MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
const NS_C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const NS_DGM: &str = "http://schemas.openxmlformats.org/drawingml/2006/diagram";

/// 1 厘米是多少 EMU
pub const EMU_PER_CM: f64 = 360_000.0;
/// 1 英寸是多少 EMU
pub const EMU_PER_INCH: f64 = 914_400.0;

// ---------- 认图片文件 ----------

/// 能写进文档的图片格式（从字节认）：png、jpeg、gif；别的是 None
pub fn image_ext(b: &[u8]) -> Option<&'static str> {
    match probe(b).format {
        f @ ("png" | "jpeg" | "gif") => Some(f),
        _ => None,
    }
}

/// 写进文档的图片格式的内容类型
pub(crate) fn content_type_of(ext: &str) -> &'static str {
    match ext {
        "png" => "image/png",
        "gif" => "image/gif",
        _ => "image/jpeg",
    }
}

/// 读文件头认出来的图片
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Probe {
    /// png、jpeg、gif、bmp、tiff、emf、wmf、svg、webp、heic、wdp；认不出是空字符串
    pub format: &'static str,
    /// 像素（宽、高）；读得出才有
    pub pixels: Option<(u32, u32)>,
    /// 每英寸点数（横、竖）；文件里写了才有（JPEG 只写了比例的不算）
    pub dpi: Option<(f64, f64)>,
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn le16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// 认图片：格式、像素、分辨率。坏文件、认不出的给空格式，不报错
pub fn probe(b: &[u8]) -> Probe {
    let none = |format| Probe {
        format,
        pixels: None,
        dpi: None,
    };
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        return png(b);
    }
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return jpeg(b);
    }
    if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        let px = le16(b, 6)
            .zip(le16(b, 8))
            .map(|(w, h)| (w as u32, h as u32));
        return Probe {
            format: "gif",
            pixels: px.filter(|p| p.0 > 0 && p.1 > 0),
            dpi: None,
        };
    }
    if b.starts_with(b"BM") && b.len() > 46 {
        let w = le32(b, 18).map(|x| x as i32);
        let h = le32(b, 22).map(|x| (x as i32).unsigned_abs() as i32);
        let ppm = le32(b, 38).zip(le32(b, 42));
        return Probe {
            format: "bmp",
            pixels: w
                .zip(h)
                .filter(|(w, h)| *w > 0 && *h > 0)
                .map(|(w, h)| (w as u32, h as u32)),
            dpi: ppm
                .filter(|(x, y)| *x > 0 && *y > 0)
                .map(|(x, y)| (x as f64 * 0.0254, y as f64 * 0.0254)),
        };
    }
    if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") {
        return none("tiff");
    }
    if b.starts_with(b"II\xBC") {
        return none("wdp");
    }
    if b.len() >= 44 && b.starts_with(&[1, 0, 0, 0]) && &b[40..44] == b" EMF" {
        return none("emf");
    }
    if b.starts_with(&[0xD7, 0xCD, 0xC6, 0x9A])
        || b.starts_with(&[1, 0, 9, 0])
        || b.starts_with(&[2, 0, 9, 0])
    {
        return none("wmf");
    }
    if b.len() >= 12 && b.starts_with(b"RIFF") && &b[8..12] == b"WEBP" {
        return none("webp");
    }
    if b.len() >= 12 && &b[4..8] == b"ftyp" && matches!(&b[8..12], b"heic" | b"heix" | b"mif1") {
        return none("heic");
    }
    let head = String::from_utf8_lossy(&b[..b.len().min(2048)]).to_ascii_lowercase();
    let t = head.trim_start_matches('\u{feff}').trim_start();
    if t.starts_with("<svg") || (t.starts_with("<?xml") && t.contains("<svg")) {
        return none("svg");
    }
    none("")
}

fn png(b: &[u8]) -> Probe {
    let pixels = be32(b, 16)
        .zip(be32(b, 20))
        .filter(|(w, h)| *w > 0 && *h > 0);
    let mut dpi = None;
    let mut at = 8;
    while let Some(len) = be32(b, at) {
        let ty = b.get(at + 4..at + 8).unwrap_or(&[]);
        if ty == b"IDAT" || ty == b"IEND" {
            break;
        }
        if ty == b"pHYs" && len >= 9 {
            let x = be32(b, at + 8).unwrap_or(0);
            let y = be32(b, at + 12).unwrap_or(0);
            if b.get(at + 16) == Some(&1) && x > 0 && y > 0 {
                dpi = Some((x as f64 * 0.0254, y as f64 * 0.0254));
            }
        }
        at += 12 + len as usize;
    }
    Probe {
        format: "png",
        pixels,
        dpi,
    }
}

fn jpeg(b: &[u8]) -> Probe {
    let mut pixels = None;
    let (mut jfif, mut exif) = (None, None);
    let mut at = 2;
    while at + 4 <= b.len() {
        if b[at] != 0xFF {
            break;
        }
        let marker = b[at + 1];
        if marker == 0xFF {
            at += 1;
            continue;
        }
        if marker == 0xD8 || (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
            at += 2;
            continue;
        }
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        let Some(len) = be16(b, at + 2).map(|l| l as usize) else {
            break;
        };
        let seg = b.get(at + 4..(at + 2 + len).min(b.len())).unwrap_or(&[]);
        match marker {
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
                if let (Some(h), Some(w)) = (be16(seg, 1), be16(seg, 3))
                    && w > 0
                    && h > 0
                {
                    pixels = Some((w as u32, h as u32));
                }
            }
            0xE0 if seg.starts_with(b"JFIF\0") && seg.len() >= 12 => {
                let unit = seg[7];
                let (x, y) = (
                    be16(seg, 8).unwrap_or(0) as f64,
                    be16(seg, 10).unwrap_or(0) as f64,
                );
                if x > 0.0 && y > 0.0 {
                    jfif = match unit {
                        1 => Some((x, y)),
                        2 => Some((x * 2.54, y * 2.54)),
                        _ => None,
                    };
                }
            }
            0xE1 if seg.starts_with(b"Exif\0\0") => exif = exif_dpi(&seg[6..]),
            _ => {}
        }
        at += 2 + len;
    }
    Probe {
        format: "jpeg",
        pixels,
        dpi: jfif.or(exif),
    }
}

/// EXIF（TIFF 头）IFD0 里的 XResolution、YResolution、ResolutionUnit
fn exif_dpi(t: &[u8]) -> Option<(f64, f64)> {
    let little = t.starts_with(b"II");
    let u16_at = |at: usize| if little { le16(t, at) } else { be16(t, at) };
    let u32_at = |at: usize| if little { le32(t, at) } else { be32(t, at) };
    let ifd = u32_at(4)? as usize;
    let n = u16_at(ifd)? as usize;
    let (mut x, mut y, mut unit) = (None, None, 2u16);
    for i in 0..n.min(200) {
        let e = ifd + 2 + i * 12;
        let tag = u16_at(e)?;
        let rational = |e: usize| -> Option<f64> {
            let off = u32_at(e + 8)? as usize;
            let (a, b) = (u32_at(off)?, u32_at(off + 4)?);
            (a > 0 && b > 0).then(|| a as f64 / b as f64)
        };
        match tag {
            0x011A => x = rational(e),
            0x011B => y = rational(e),
            0x0128 => unit = u16_at(e + 8)?,
            _ => {}
        }
    }
    let k = match unit {
        2 => 1.0,
        3 => 2.54,
        _ => return None,
    };
    Some((x? * k, y? * k))
}

/// 图片的自然大小（EMU）：像素 ÷ DPI（没写 DPI 按 96）
pub(crate) fn natural_emu(p: &Probe) -> Option<(f64, f64)> {
    let (w, h) = p.pixels?;
    let (dx, dy) = p
        .dpi
        .filter(|(x, y)| *x >= 10.0 && *y >= 10.0 && *x <= 10_000.0 && *y <= 10_000.0)
        .unwrap_or((96.0, 96.0));
    Some((w as f64 / dx * EMU_PER_INCH, h as f64 / dy * EMU_PER_INCH))
}

// ---------- 列出 ----------

/// 文档里的一张图片（`word_outline` 的 `images` 一项）
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Image {
    /// 全文第几张，从 1 起（`word_image` 用它指图片）
    pub index: usize,
    /// 所在段落的编号：正文（含表格、文本框）用全文的编号；脚注、尾注、批注、页眉页脚里照「读」从 1 编
    pub para: usize,
    pub container: Container,
    /// 给人看的位置（「第 52 段」「表格 1 第 2 行第 1 格（第 9 段）」「第 1 节页眉」），和「读」一样
    pub label: String,
    /// `inline`（嵌入式，跟着字走）或 `floating`（浮动，环绕文字）
    pub kind: &'static str,
    pub width_cm: f64,
    pub height_cm: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pixels: Option<[u32; 2]>,
    /// png、jpeg、gif、emf、wmf、svg、tiff……；认不出、链接的外部图是空字符串
    pub format: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
    /// 外部链接的图（不在文档里），只列不改
    pub linked: bool,
    /// 媒体部件名（`word/media/image3.png`）；链接的外部图没有
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// 同一个媒体部件还有别处在用
    pub shared: bool,
    /// 紧挨着的下一段（没有就上一段）是图题：它的字
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    /// 改不了的原因（组合图形里的、旧式 VML 图片）；能改是 None
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed: Option<&'static str>,
}

/// 列出的结果
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Listing {
    pub images: Vec<Image>,
    /// 图表（`c:chart`）个数
    pub charts: usize,
    /// SmartArt 个数
    pub smartart: usize,
    /// OLE 嵌入对象个数（含 MathType 这类公式对象）
    pub objects: usize,
}

/// 图片在原文里的位置（改的时候重新解析那个部件、按这个找回节点）
#[derive(Clone, Debug)]
pub(crate) struct Spot {
    /// 所在的 XML 部件
    pub(crate) part: String,
    /// `pic:pic` 或 `v:imagedata` 在原文里的开头
    pub(crate) at: usize,
    /// 图片引用的关系 id（`r:embed` / `r:id`）
    pub(crate) rid: Option<String>,
    /// 在修订（插入、删除、移动）里
    pub(crate) revised: bool,
}

pub(crate) fn is_el(n: &Node, ns: &str, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && n.tag_name().namespace() == Some(ns)
}

pub(crate) fn in_fallback(n: Node) -> bool {
    n.ancestors().any(|a| is_el(&a, NS_MC, "Fallback"))
}

/// 一个部件里的图片节点（`pic:pic` 和单独的 `v:imagedata`），按文档顺序，不含兼容副本
pub(crate) fn picture_nodes<'a, 'i>(root: Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
    root.descendants()
        .filter(|n| {
            (is_el(n, NS_PIC, "pic")
                || (is_el(n, NS_V, "imagedata")
                    && n.ancestors().any(|a| is_el(&a, NS_W, "pict"))
                    && !n.ancestors().any(|a| is_el(&a, NS_W, "object"))))
                && !in_fallback(*n)
        })
        .collect()
}

/// 图片的框（`wp:inline` / `wp:anchor`）
pub(crate) fn frame_of<'a, 'i>(pic: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    pic.ancestors()
        .find(|a| is_el(a, NS_WP, "inline") || is_el(a, NS_WP, "anchor"))
}

/// 是框直接带的那张（`框/a:graphic/a:graphicData/pic:pic`）
pub(crate) fn direct(pic: Node) -> bool {
    let gd = pic.parent();
    let g = gd.and_then(|x| x.parent());
    let f = g.and_then(|x| x.parent());
    gd.is_some_and(|x| is_el(&x, NS_A, "graphicData"))
        && g.is_some_and(|x| is_el(&x, NS_A, "graphic"))
        && f.is_some_and(|x| is_el(&x, NS_WP, "inline") || is_el(&x, NS_WP, "anchor"))
}

pub(crate) fn blip_of<'a, 'i>(pic: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    pic.children()
        .find(|c| is_el(c, NS_PIC, "blipFill"))
        .and_then(|bf| bf.children().find(|c| is_el(c, NS_A, "blip")))
}

/// 框的大小（EMU）：直接带的看 `wp:extent`，组合里的看自己的 `a:xfrm/a:ext`
fn size_of(pic: Node) -> (i64, i64) {
    let num = |n: Node, k: &str| {
        n.attribute(k)
            .and_then(|v| v.trim().parse::<i64>().ok())
            .unwrap_or(0)
    };
    if direct(pic)
        && let Some(e) =
            frame_of(pic).and_then(|f| f.children().find(|c| is_el(c, NS_WP, "extent")))
    {
        return (num(e, "cx"), num(e, "cy"));
    }
    pic.descendants()
        .find(|d| is_el(d, NS_A, "ext") && d.parent().is_some_and(|p| is_el(&p, NS_A, "xfrm")))
        .map_or((0, 0), |e| (num(e, "cx"), num(e, "cy")))
}

/// VML 的 style 里的长度 → EMU（pt、in、cm、mm、px，没写单位按 px）
fn vml_len(style: &str, key: &str) -> Option<f64> {
    let v = style.split(';').find_map(|kv| {
        let (k, v) = kv.split_once(':')?;
        (k.trim().eq_ignore_ascii_case(key)).then(|| v.trim().to_ascii_lowercase())
    })?;
    let num: String = v
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect();
    let x: f64 = num.parse().ok()?;
    let unit = v[num.len()..].trim();
    let per = match unit {
        "pt" => 12_700.0,
        "in" => EMU_PER_INCH,
        "cm" => EMU_PER_CM,
        "mm" => EMU_PER_CM / 10.0,
        "pc" => 152_400.0,
        _ => 9_525.0,
    };
    Some(x * per)
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// 图题：「图 2-1 …」「Figure 3. …」这类开头，题注样式的放宽些。表题（表、Table）不算
pub(crate) fn caption_text(p: &Para) -> Option<String> {
    let t = p.plain.trim();
    if t.is_empty() || p.copy {
        return None;
    }
    if let Some((label, _)) = crate::caption::recognize(t) {
        return (crate::caption::kind_of(&label) == crate::caption::Kind::Figure)
            .then(|| t.to_string());
    }
    let style = p.style.to_lowercase();
    let styled = style == "caption" || style.contains("题注") || style.contains("图题");
    let rest = ["图", "Figure", "FIGURE", "Fig.", "Fig", "FIG."]
        .iter()
        .find_map(|k| t.strip_prefix(k))?;
    let rest = rest.trim_start_matches([' ', '\u{3000}', '\u{a0}']);
    let digits = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '－' | '–' | '—'))
        .count();
    let num: String = rest.chars().take(digits).collect();
    if !num.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let after: String = rest.chars().skip(digits).collect();
    let tail_ok = after.is_empty()
        || after.starts_with(char::is_whitespace)
        || after.starts_with(['：', ':', '\u{3000}', '.', '、']);
    if !tail_ok {
        return None;
    }
    let short = t.chars().count() <= 60 && !t.contains(['，', '。', '；']);
    (styled || short)
        .then(|| t.chars().count() <= 200)
        .filter(|ok| *ok)
        .map(|_| t.to_string())
}

/// 读出来的一串段（同一个部件里的，和部件里 `w:p` 的先后一一对应）
struct Seq<'r> {
    paras: Vec<Option<&'r Para>>,
}

/// 一个部件、它在「读」里的段
struct PartPlan<'r> {
    name: String,
    /// 正文：段落编号就是全文的；别的：这一串段
    body: bool,
    seq: Seq<'r>,
}

fn rels_target(pkg: &Package, source: &str, rid: &str) -> Option<(String, bool)> {
    relationships(pkg, &patch::rels_path(source))
        .into_iter()
        .find(|r| r.0 == rid)
        .map(|(_, _, target, mode)| {
            if mode == "External" {
                (target, true)
            } else {
                (patch::resolve_target(source, &target), false)
            }
        })
}

/// 页眉页脚部件：按分节、一个部件一次（和「读」一样的先后）
fn header_parts(pkg: &Package, main: &str, body: Node) -> Vec<String> {
    let mut sects: Vec<Node> = body
        .children()
        .filter(|c| is_el(c, NS_W, "p"))
        .filter_map(|p| {
            p.children()
                .find(|c| is_el(c, NS_W, "pPr"))
                .and_then(|pp| pp.children().find(|c| is_el(c, NS_W, "sectPr")))
        })
        .collect();
    sects.extend(body.children().find(|c| is_el(c, NS_W, "sectPr")));
    // (部件, 是页脚, 哪一种)
    let mut used: Vec<(String, bool, String)> = Vec::new();
    for s in sects {
        for r in s
            .children()
            .filter(|c| is_el(c, NS_W, "headerReference") || is_el(c, NS_W, "footerReference"))
        {
            let footer = r.tag_name().name() == "footerReference";
            let kind = match r.attribute((NS_W, "type")) {
                Some(k @ ("first" | "even")) => k.to_string(),
                _ => "default".to_string(),
            };
            let Some((part, false)) = r
                .attribute((NS_R, "id"))
                .and_then(|id| rels_target(pkg, main, id))
            else {
                continue;
            };
            if !used
                .iter()
                .any(|u| u.0 == part && u.1 == footer && u.2 == kind)
            {
                used.push((part, footer, kind));
            }
        }
    }
    used.into_iter().map(|u| u.0).collect()
}

/// 列出全文的图片（`word_outline` 的 `images`）
pub fn list(doc: &Document) -> Result<Listing> {
    let reading = patch::read_all(doc)?;
    Ok(list_with(doc, &reading)?.0)
}

/// 同上，用已经读好的；另交每张图在原文里的位置
pub(crate) fn list_with(doc: &Document, reading: &Reading) -> Result<(Listing, Vec<Spot>)> {
    let pkg = doc.package();
    let main = doc.main_part().to_string();
    let main_src = pkg.get_str(&main)?;
    let main_tree = outline::parse(&main_src).map_err(|e| e.in_part(&main))?;
    let body = main_tree
        .descendants()
        .find(|n| is_el(n, NS_W, "body"))
        .ok_or_else(|| crate::Error::Missing(format!("{main} 的 body")))?;

    // 部件和它们在「读」里的段
    let mut plans: Vec<PartPlan> = vec![PartPlan {
        name: main.clone(),
        body: true,
        seq: Seq { paras: Vec::new() },
    }];
    let rels = patch::Rels::of(doc, &main);
    for (ty, default, foot) in [
        ("footnotes", "word/footnotes.xml", true),
        ("endnotes", "word/endnotes.xml", false),
    ] {
        let name = rels.by_type(ty).unwrap_or(default).to_string();
        let Ok(src) = pkg.get_str(&name) else {
            continue;
        };
        let t = outline::parse(&src).map_err(|e| e.in_part(&name))?;
        let tag = if foot { "footnote" } else { "endnote" };
        let mut paras = Vec::new();
        for note in t.descendants().filter(|n| is_el(n, NS_W, tag)) {
            let normal = note.attribute((NS_W, "type")).is_none_or(|x| x == "normal");
            let id: i64 = note
                .attribute((NS_W, "id"))
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let want = if foot {
                Container::Footnote { id }
            } else {
                Container::Endnote { id }
            };
            for (k, _) in note
                .descendants()
                .filter(|n| is_el(n, NS_W, "p"))
                .enumerate()
            {
                paras.push(
                    normal
                        .then(|| {
                            reading
                                .notes
                                .iter()
                                .find(|p| p.container == want && p.para == k + 1)
                        })
                        .flatten(),
                );
            }
        }
        // 不在脚注里的段（分隔线这类）占位，好和部件里的 w:p 一一对应
        let all = t.descendants().filter(|n| is_el(n, NS_W, "p")).count();
        let mut full: Vec<Option<&Para>> = Vec::with_capacity(all);
        let mut it = paras.into_iter();
        for p in t.descendants().filter(|n| is_el(n, NS_W, "p")) {
            let inside = p.ancestors().any(|a| is_el(&a, NS_W, tag));
            full.push(if inside { it.next().flatten() } else { None });
        }
        plans.push(PartPlan {
            name,
            body: false,
            seq: Seq { paras: full },
        });
    }
    // 页眉页脚：「读」按同样的先后列每个部件的每一段
    let mut cursor = 0;
    for name in header_parts(pkg, &main, body) {
        let Ok(src) = pkg.get_str(&name) else {
            continue;
        };
        let t = outline::parse(&src).map_err(|e| e.in_part(&name))?;
        let n = t.descendants().filter(|x| is_el(x, NS_W, "p")).count();
        let paras = (0..n)
            .map(|k| reading.headers.get(cursor + k))
            .collect::<Vec<_>>();
        cursor += n;
        plans.push(PartPlan {
            name,
            body: false,
            seq: Seq { paras },
        });
    }
    let c_name = rels
        .by_type("comments")
        .unwrap_or("word/comments.xml")
        .to_string();
    if let Ok(src) = pkg.get_str(&c_name) {
        let t = outline::parse(&src).map_err(|e| e.in_part(&c_name))?;
        let mut paras = Vec::new();
        for p in t.descendants().filter(|n| is_el(n, NS_W, "p")) {
            let c = p.ancestors().find(|a| is_el(a, NS_W, "comment"));
            let found = c.and_then(|c| {
                let id: i64 = c.attribute((NS_W, "id"))?.parse().ok()?;
                let k = c
                    .descendants()
                    .filter(|n| is_el(n, NS_W, "p"))
                    .position(|x| x.id() == p.id())?;
                reading
                    .comments
                    .iter()
                    .find(|r| r.container == Container::Comment { id } && r.para == k + 1)
            });
            paras.push(found);
        }
        plans.push(PartPlan {
            name: c_name,
            body: false,
            seq: Seq { paras },
        });
    }

    // 每个部件里的图片
    struct Raw {
        image: Image,
        spot: Spot,
        /// (部件, 关系 id)
        key: Option<(String, String)>,
    }
    let mut raws: Vec<Raw> = Vec::new();
    let mut listing = Listing::default();
    let mut seen: HashSet<String> = HashSet::new();
    for plan in &plans {
        if !seen.insert(plan.name.clone()) {
            continue;
        }
        let mut push = |image, spot, key| raws.push(Raw { image, spot, key });
        if plan.name == main {
            list_part(
                pkg,
                &plan.name,
                body,
                plan,
                reading,
                &mut listing,
                &mut push,
            );
        } else {
            let s = pkg.get_str(&plan.name)?;
            let t = outline::parse(&s).map_err(|e| e.in_part(&plan.name))?;
            list_part(
                pkg,
                &plan.name,
                t.root_element(),
                plan,
                reading,
                &mut listing,
                &mut push,
            );
        }
    }

    // 共用：同一个媒体部件被别的图片、别的关系用着
    let mut uses: HashMap<String, usize> = HashMap::new();
    let mut listed_keys: HashSet<(String, String)> = HashSet::new();
    for r in &raws {
        if let Some(p) = &r.image.part {
            *uses.entry(p.clone()).or_default() += 1;
        }
        if let Some(k) = &r.key {
            listed_keys.insert(k.clone());
        }
    }
    let mut extra: HashMap<String, usize> = HashMap::new();
    let mut used_ids: BTreeMap<String, HashSet<String>> = BTreeMap::new();
    for name in pkg.names() {
        let Some(source) = name.strip_suffix(".rels").and_then(source_of_rels) else {
            continue;
        };
        for (id, ty, target, mode) in relationships(pkg, name) {
            if mode == "External" || !(ty.ends_with("/image") || ty.ends_with("/hdphoto")) {
                continue;
            }
            let part = patch::resolve_target(&source, &target);
            if !uses.contains_key(&part) || listed_keys.contains(&(source.clone(), id.clone())) {
                continue;
            }
            let ids = used_ids.entry(source.clone()).or_insert_with(|| {
                pkg.get_str(&source)
                    .ok()
                    .and_then(|x| patch::rel_ids_used(&x).ok())
                    .unwrap_or_default()
            });
            if ids.contains(&id) {
                *extra.entry(part).or_default() += 1;
            }
        }
    }
    let mut spots = Vec::new();
    for (i, mut r) in raws.into_iter().enumerate() {
        r.image.index = i + 1;
        if let Some(p) = &r.image.part {
            r.image.shared =
                uses.get(p).copied().unwrap_or(0) + extra.get(p).copied().unwrap_or(0) > 1;
        }
        listing.images.push(r.image);
        spots.push(r.spot);
    }
    Ok((listing, spots))
}

/// `_rels/x.xml.rels` → `x.xml`（包本身的 `_rels/.rels` 交 None）
fn source_of_rels(stem: &str) -> Option<String> {
    let (dir, name) = stem.rsplit_once("_rels/")?;
    (!name.is_empty()).then(|| format!("{dir}{name}"))
}

fn list_part(
    pkg: &Package,
    name: &str,
    scope: Node,
    plan: &PartPlan,
    reading: &Reading,
    listing: &mut Listing,
    push: &mut dyn FnMut(Image, Spot, Option<(String, String)>),
) {
    // 部件里每个 w:p 的先后（正文：全文编号）
    let ps: Vec<Node> = scope
        .descendants()
        .filter(|n| is_el(n, NS_W, "p"))
        .collect();
    let index_of: HashMap<roxmltree::NodeId, usize> =
        ps.iter().enumerate().map(|(i, p)| (p.id(), i)).collect();
    for d in scope
        .descendants()
        .filter(|d| d.is_element() && !in_fallback(*d))
    {
        if is_el(&d, NS_C, "chart") {
            listing.charts += 1;
        } else if is_el(&d, NS_DGM, "relIds") {
            listing.smartart += 1;
        } else if is_el(&d, NS_W, "object") {
            listing.objects += 1;
        }
    }
    for pic in picture_nodes(scope) {
        let Some(p) = pic.ancestors().find(|a| is_el(a, NS_W, "p")) else {
            continue;
        };
        let Some(&k) = index_of.get(&p.id()) else {
            continue;
        };
        let info: Option<&Para> = if plan.body {
            reading.paras.get(k)
        } else {
            plan.seq.paras.get(k).copied().flatten()
        };
        let Some(info) = info else { continue };
        let vml = is_el(&pic, NS_V, "imagedata");
        let (rid, linked_attr) = if vml {
            (pic.attribute((NS_R, "id")).map(str::to_string), false)
        } else {
            let blip = blip_of(pic);
            let embed = blip.and_then(|b| b.attribute((NS_R, "embed")));
            let link = blip.and_then(|b| b.attribute((NS_R, "link")));
            match (embed, link) {
                (Some(e), _) if !e.is_empty() => (Some(e.to_string()), false),
                (_, Some(l)) => (Some(l.to_string()), true),
                _ => (None, false),
            }
        };
        let target = rid.as_deref().and_then(|id| rels_target(pkg, name, id));
        let linked = linked_attr || target.as_ref().is_some_and(|t| t.1);
        let part = target.filter(|t| !t.1).map(|t| t.0);
        let bytes = part.as_deref().and_then(|p| pkg.get(p));
        let pr = bytes.map(probe);
        let format = match pr.as_ref().map(|p| p.format) {
            Some(f) if !f.is_empty() => f.to_string(),
            _ => part
                .as_deref()
                .and_then(|p| p.rsplit_once('.'))
                .map(|x| x.1.to_ascii_lowercase())
                .unwrap_or_default(),
        };
        let grouped = !vml && !direct(pic);
        let (cx, cy, kind) = if vml {
            let shape = pic.parent();
            let style = shape.and_then(|s| s.attribute("style")).unwrap_or("");
            let floating = style
                .to_ascii_lowercase()
                .replace(' ', "")
                .contains("position:absolute");
            (
                vml_len(style, "width").unwrap_or(0.0) as i64,
                vml_len(style, "height").unwrap_or(0.0) as i64,
                if floating { "floating" } else { "inline" },
            )
        } else {
            let (cx, cy) = size_of(pic);
            let floating = frame_of(pic).is_some_and(|f| is_el(&f, NS_WP, "anchor"));
            (cx, cy, if floating { "floating" } else { "inline" })
        };
        let alt = if vml {
            pic.parent()
                .and_then(|s| s.attribute("alt"))
                .or_else(|| pic.attribute((NS_O, "title")))
        } else {
            frame_of(pic)
                .and_then(|f| f.children().find(|c| is_el(c, NS_WP, "docPr")))
                .and_then(|d| {
                    d.attribute("descr")
                        .filter(|x| !x.trim().is_empty())
                        .or_else(|| d.attribute("title"))
                })
        }
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(str::to_string);
        // 图题：同一个容器里紧挨着的下一段，没有就上一段
        let neighbor = |j: Option<usize>| -> Option<&Para> {
            let j = j?;
            let q: &Para = if plan.body {
                reading.paras.get(j)?
            } else {
                plan.seq.paras.get(j).copied().flatten()?
            };
            (q.container == info.container).then_some(q)
        };
        // 上一段是图题、可它上面紧挨着一段图：那是上一张图的图题
        let caption = neighbor(Some(k + 1)).and_then(caption_text).or_else(|| {
            let above = neighbor(k.checked_sub(2))
                .is_some_and(|q| q.has.iter().any(|h| h.contains("图片")));
            if above {
                None
            } else {
                neighbor(k.checked_sub(1)).and_then(caption_text)
            }
        });
        let revised = pic.ancestors().any(|a| {
            a.is_element()
                && a.tag_name().namespace() == Some(NS_W)
                && matches!(a.tag_name().name(), "ins" | "del" | "moveFrom" | "moveTo")
        });
        let fixed = if vml {
            Some("旧式（VML）图片")
        } else if grouped {
            Some("组合图形或绘图画布里的图片")
        } else {
            None
        };
        let key = rid.clone().map(|r| (name.to_string(), r));
        push(
            Image {
                index: 0,
                para: info.para,
                container: info.container.clone(),
                label: info.label.clone(),
                kind,
                width_cm: round2(cx as f64 / EMU_PER_CM),
                height_cm: round2(cy as f64 / EMU_PER_CM),
                pixels: pr.and_then(|p| p.pixels).map(|(w, h)| [w, h]),
                format: if linked { String::new() } else { format },
                alt,
                linked,
                part,
                shared: false,
                caption,
                fixed,
            },
            Spot {
                part: name.to_string(),
                at: pic.range().start,
                rid,
                revised,
            },
            key,
        );
    }
}

const NS_O: &str = "urn:schemas-microsoft-com:office:office";

/// `word_outline` 里一张图的一行：「图片 3 · 第 52 段 · 嵌入 · 12.0×8.1 cm · PNG 1600×1080 · 图 2-1 系统结构」
pub fn line(i: &Image) -> String {
    let mut parts = vec![
        format!("图片 {}", i.index),
        i.label.clone(),
        if i.kind == "inline" {
            "嵌入"
        } else {
            "浮动"
        }
        .to_string(),
        format!("{:.1}×{:.1} cm", i.width_cm, i.height_cm),
    ];
    if i.linked {
        parts.push("链接的外部图".into());
    } else {
        let mut f = i.format.to_ascii_uppercase();
        if let Some([w, h]) = i.pixels {
            f = format!("{f} {w}×{h}").trim().to_string();
        }
        if !f.is_empty() {
            parts.push(f);
        }
    }
    if i.shared {
        parts.push("和别处共用".into());
    }
    if let Some(r) = i.fixed {
        parts.push(format!("{r}，改不了"));
    }
    if let Some(c) = &i.caption {
        parts.push(outline::snippet(c, 40));
    }
    let mut s = parts.join(" · ");
    if let Some(a) = &i.alt {
        s.push_str(&format!("（替代文字「{}」）", outline::snippet(a, 30)));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 只有文件头的 PNG（probe 不看 CRC、不解压）
    fn png_head(w: u32, h: u32, ppm: Option<u32>) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
        let chunk = |b: &mut Vec<u8>, ty: &[u8], data: &[u8]| {
            b.extend((data.len() as u32).to_be_bytes());
            b.extend(ty);
            b.extend(data);
            b.extend([0, 0, 0, 0]);
        };
        let mut ihdr = w.to_be_bytes().to_vec();
        ihdr.extend(h.to_be_bytes());
        ihdr.extend([8, 2, 0, 0, 0]);
        chunk(&mut b, b"IHDR", &ihdr);
        if let Some(p) = ppm {
            let mut d = p.to_be_bytes().to_vec();
            d.extend(p.to_be_bytes());
            d.push(1);
            chunk(&mut b, b"pHYs", &d);
        }
        chunk(&mut b, b"IEND", &[]);
        b
    }

    #[test]
    fn png_header_and_density() {
        let p = probe(&png_head(160, 90, None));
        assert_eq!((p.format, p.pixels, p.dpi), ("png", Some((160, 90)), None));
        let p = probe(&png_head(300, 150, Some(11811)));
        let (x, y) = p.dpi.unwrap();
        assert!((x - 300.0).abs() < 0.1 && (y - 300.0).abs() < 0.1);
        let (w, h) = natural_emu(&p).unwrap();
        assert!((w - EMU_PER_INCH).abs() < 1000.0 && (h - EMU_PER_INCH / 2.0).abs() < 1000.0);
    }

    #[test]
    fn jpeg_density_from_jfif_or_exif() {
        // SOI、JFIF（单位 0：只有比例）、EXIF（200 dpi）、SOF0（40×20）、EOI
        let mut b = vec![0xFF, 0xD8];
        b.extend([0xFF, 0xE0, 0, 16]);
        b.extend(b"JFIF\0");
        b.extend([1, 1, 0, 0, 1, 0, 1, 0, 0]);
        let mut tiff = b"MM\0\x2a\0\0\0\x08".to_vec();
        tiff.extend([0, 3]);
        let entry = |tag: u16, ty: u16, val: u32| {
            let mut e = tag.to_be_bytes().to_vec();
            e.extend(ty.to_be_bytes());
            e.extend(1u32.to_be_bytes());
            e.extend(val.to_be_bytes());
            e
        };
        tiff.extend(entry(0x011A, 5, 50));
        tiff.extend(entry(0x011B, 5, 58));
        tiff.extend(entry(0x0128, 3, 2 << 16));
        tiff.extend([0, 0, 0, 0]);
        tiff.extend(200u32.to_be_bytes());
        tiff.extend(1u32.to_be_bytes());
        tiff.extend(200u32.to_be_bytes());
        tiff.extend(1u32.to_be_bytes());
        b.extend([0xFF, 0xE1]);
        b.extend(((tiff.len() + 8) as u16).to_be_bytes());
        b.extend(b"Exif\0\0");
        b.extend(&tiff);
        b.extend([0xFF, 0xC0, 0, 11, 8, 0, 20, 0, 40, 1, 1, 0x11, 0]);
        b.extend([0xFF, 0xD9]);
        let p = probe(&b);
        assert_eq!((p.format, p.pixels), ("jpeg", Some((40, 20))));
        assert_eq!(p.dpi, Some((200.0, 200.0)));
    }

    #[test]
    fn vml_lengths() {
        assert_eq!(vml_len("width:72pt;height:1in", "width"), Some(914_400.0));
        assert_eq!(vml_len("width:72pt;height:1in", "height"), Some(914_400.0));
        assert_eq!(vml_len("width:96", "width"), Some(914_400.0));
    }

    #[test]
    fn non_images_are_unknown() {
        assert_eq!(probe(b"hello").format, "");
        assert_eq!(probe(b"<svg xmlns='x'/>").format, "svg");
        assert_eq!(image_ext(b"<svg/>"), None);
    }
}
