//! 改图片的独立核对（另一条路：不用写的代码，读新文件）：
//!
//! - 新文件重新列出图片（`list`），和「改之前的列表 + 说好的改动」逐张比：个数、先后、在第几段、嵌入还是浮动、大小、
//!   格式、像素、替代文字；插的带图题的，紧跟的图题字对得上。
//! - 换的、插的那张（`picture`，`create` 也用）：自己从文件里找 `a:blip`、关系、部件、内容类型。读不出
//!   拍摄位置；交来的本来就能插的，部件字节和它一样，带位置的只许去掉元数据、像素数据一样（`engine_image::verify`）；
//!   转过的，位图认得出、方向是正的、宽高比和原图转正后一样；带矢量的，原图得是 SVG，矢量部件是合法的 SVG、没有
//!   脚本和外链。处理图片的结果（`office::prepare`）不拿来当证据。
//! - 包：改到的部件里每个 `r:` 属性都指得到关系；没有没人用的媒体部件和图片关系、没有缺内容类型的部件（原来就有的
//!   不算）。

use std::collections::{BTreeMap, BTreeSet};

use engine_image::sniff::{self, Format, Kind};
use engine_image::verify::Match;
use roxmltree::Node;

use super::{EMU_PER_CM, Image, NS_ASVG, SVG_EXT, Spot, blip_of, edit::OpKind, is_el, list_with};
use crate::document::Document;
use crate::package::{Package, relationships};
use crate::patch::{self, Shift};
use crate::read::Container;
use crate::verify;
use crate::verify::pkg::{open, rels_path, target_of};
use crate::{NS_A, NS_R, Result};

/// 说好的一处改动（`edit` 填）
#[derive(Clone, Debug)]
pub(crate) struct Want {
    pub(crate) op: usize,
    pub(crate) kind: OpKind,
    /// replace、delete：改之前的「图片几」
    pub(crate) index: usize,
    /// insert：插在改之前第几段后面
    pub(crate) at: usize,
    /// replace、insert：交来的哪张图、框的大小（EMU）
    pub(crate) src: String,
    pub(crate) size: (i64, i64),
    pub(crate) alt: Option<String>,
    /// insert：图题读出来的字
    pub(crate) caption: Option<String>,
    pub(crate) float: Option<super::edit::Float>,
    /// 新媒体部件名：位图；有矢量的另有一个
    pub(crate) part: Option<String>,
    pub(crate) svg: Option<String>,
}

fn body(c: &Container) -> bool {
    matches!(
        c,
        Container::Body | Container::Table { .. } | Container::TextBox
    )
}

fn shifted(para: usize, shifts: &[Shift]) -> usize {
    let by: i64 = shifts.iter().filter(|s| s.after < para).map(|s| s.by).sum();
    (para as i64 + by).max(0) as usize
}

fn cm(emu: i64) -> f64 {
    (emu as f64 / EMU_PER_CM * 100.0).round() / 100.0
}

enum Slot<'w> {
    Old(usize, Option<&'w Want>),
    New(&'w Want, usize),
}

/// 核对；交回每处 insert、replace 在新文件里是「图片几」（op → 编号）
pub(crate) fn verify(
    old: &Document,
    before: &[Image],
    bytes: &[u8],
    wants: &[(usize, &Want)],
    shifts: &[Shift],
    media: &BTreeMap<String, Vec<u8>>,
) -> std::result::Result<BTreeMap<usize, usize>, String> {
    let new = open(bytes).map_err(|e| format!("新文件打不开：{e}"))?;
    let (listing, spots) = patch::read_all(&new)
        .and_then(|r| list_with(&new, &r))
        .map_err(|e| format!("新文件列不出图片：{e}"))?;
    let after = listing.images;

    // 说好的先后
    let by_old: BTreeMap<usize, &Want> = wants
        .iter()
        .filter(|(_, w)| w.kind != OpKind::Insert)
        .map(|(_, w)| (w.index, *w))
        .collect();
    let mut inserts: Vec<&Want> = wants
        .iter()
        .filter(|(_, w)| w.kind == OpKind::Insert)
        .map(|(_, w)| *w)
        .collect();
    inserts.sort_by_key(|w| (w.at, w.op));
    // 每处插入在新文件里的段：插的那段之后，前面插在同一段后面的往后挪
    let mut offsets: BTreeMap<usize, usize> = BTreeMap::new();
    let mut new_para: BTreeMap<usize, usize> = BTreeMap::new();
    for w in &inserts {
        let o = offsets.entry(w.at).or_default();
        new_para.insert(w.op, shifted(w.at, shifts) + *o + 1);
        *o += 1 + usize::from(w.caption.is_some());
    }
    let mut slots: Vec<Slot> = Vec::new();
    let mut pending = inserts.iter().peekable();
    for (i, img) in before.iter().enumerate() {
        let w = by_old.get(&img.index).copied();
        if body(&img.container) {
            while let Some(x) = pending.peek()
                && x.at < img.para
            {
                slots.push(Slot::New(x, new_para[&x.op]));
                pending.next();
            }
        } else {
            for x in pending.by_ref() {
                slots.push(Slot::New(x, new_para[&x.op]));
            }
        }
        if w.is_some_and(|w| w.kind == OpKind::Delete) {
            continue;
        }
        slots.push(Slot::Old(i, w));
    }
    for x in pending {
        slots.push(Slot::New(x, new_para[&x.op]));
    }
    if slots.len() != after.len() {
        return Err(format!(
            "图片应该 {} 张，读回来 {} 张",
            slots.len(),
            after.len()
        ));
    }
    let (op_pkg, np) = (old.package(), new.package());
    fn part_bytes<'p>(pkg: &'p Package, part: &Option<String>) -> Option<&'p [u8]> {
        part.as_deref().and_then(|p| pkg.get(p))
    }
    let mut placed = BTreeMap::new();
    for (k, (slot, got)) in slots.iter().zip(&after).enumerate() {
        let n = k + 1;
        let fail = |what: &str| -> std::result::Result<BTreeMap<usize, usize>, String> {
            Err(format!("新文件的图片 {n}：{what}"))
        };
        let bad = |what: String| format!("新文件的图片 {n}：{what}");
        match slot {
            Slot::Old(i, w) => {
                let was = &before[*i];
                let para = if body(&was.container) {
                    shifted(was.para, shifts)
                } else {
                    was.para
                };
                if got.para != para {
                    return fail(&format!("应该在第 {para} 段，读回来第 {} 段", got.para));
                }
                if std::mem::discriminant(&got.container) != std::mem::discriminant(&was.container)
                    || (!matches!(was.container, Container::Body | Container::TextBox)
                        && got.container != was.container)
                {
                    return fail("位置变了");
                }
                if got.kind != was.kind || got.linked != was.linked {
                    return fail("嵌入、浮动或链接变了");
                }
                match w {
                    None => {
                        if (got.width_cm, got.height_cm) != (was.width_cm, was.height_cm)
                            || got.format != was.format
                            || got.pixels != was.pixels
                            || got.alt != was.alt
                        {
                            return fail("没让改的图变了");
                        }
                        if part_bytes(op_pkg, &was.part) != part_bytes(np, &got.part)
                            || part_bytes(op_pkg, &was.svg) != part_bytes(np, &got.svg)
                        {
                            return fail("没让改的图的文件变了");
                        }
                    }
                    Some(w) => {
                        check_new(got, &spots[k], w, np, media).map_err(bad)?;
                        placed.insert(w.op, n);
                    }
                }
            }
            Slot::New(w, para) => {
                if got.para != *para {
                    return fail(&format!(
                        "插的图应该在第 {para} 段，读回来第 {} 段",
                        got.para
                    ));
                }
                if got.kind
                    != if w.float.is_some() {
                        "floating"
                    } else {
                        "inline"
                    }
                    || !body(&got.container)
                {
                    return fail("插图位置或浮动方式不对");
                }
                check_new(got, &spots[k], w, np, media).map_err(bad)?;
                if let Some(c) = &w.caption
                    && got.caption.as_deref() != Some(c.as_str())
                {
                    return fail(&format!(
                        "图题应该是「{c}」，读回来{}",
                        got.caption
                            .as_deref()
                            .map_or("没有".to_string(), |x| format!("「{x}」"))
                    ));
                }
                placed.insert(w.op, n);
            }
        }
    }
    package(op_pkg, np)?;
    Ok(placed)
}

/// 换的、插的那张：大小、替代文字、用的是不是新部件，再看图本身（`picture`）
fn check_new(
    got: &Image,
    spot: &Spot,
    w: &Want,
    np: &Package,
    media: &BTreeMap<String, Vec<u8>>,
) -> std::result::Result<(), String> {
    if (got.width_cm, got.height_cm) != (cm(w.size.0), cm(w.size.1)) {
        return Err(format!(
            "大小应该 {}×{} cm，读回来 {}×{} cm",
            cm(w.size.0),
            cm(w.size.1),
            got.width_cm,
            got.height_cm
        ));
    }
    if got.alt != w.alt {
        return Err("替代文字不对".into());
    }
    if got.part != w.part || got.svg != w.svg {
        return Err(format!(
            "应该用新部件 {:?}、{:?}，读回来 {:?}、{:?}",
            w.part, w.svg, got.part, got.svg
        ));
    }
    if let Some(f) = &w.float {
        let xml = np.get_str(&spot.part).map_err(|e| e.to_string())?;
        let tree = verify::parse(&xml).map_err(|e| e.to_string())?;
        let anchor = tree
            .descendants()
            .find(|n| n.is_element() && n.range().start == spot.at)
            .and_then(|n| {
                n.ancestors()
                    .find(|a| a.has_tag_name((super::NS_WP, "anchor")))
            })
            .ok_or("没有锚点")?;
        let wrap = match f.wrap.as_str() {
            "square" => "wrapSquare",
            "top_bottom" => "wrapTopAndBottom",
            _ => "wrapNone",
        };
        if anchor.attribute("simplePos") != Some("0")
            || !anchor.children().any(|n| {
                n.has_tag_name((super::NS_WP, "simplePos"))
                    && n.attribute("x") == Some("0")
                    && n.attribute("y") == Some("0")
            })
            || anchor.attribute("behindDoc") != Some(if f.wrap == "behind" { "1" } else { "0" })
            || !anchor
                .children()
                .any(|n| n.has_tag_name((super::NS_WP, wrap)))
            || anchor
                .attribute("relativeHeight")
                .and_then(|s| s.parse::<u32>().ok())
                .is_none()
            || !anchor.children().any(|n| {
                n.has_tag_name((super::NS_WP, "extent"))
                    && n.attribute("cx").and_then(|s| s.parse::<i64>().ok()) == Some(w.size.0)
                    && n.attribute("cy").and_then(|s| s.parse::<i64>().ok()) == Some(w.size.1)
            })
            || anchor.attribute("layoutInCell") != Some("1")
            || anchor.attribute("locked") != Some("0")
            || anchor.attribute("allowOverlap") != Some("1")
        {
            return Err("环绕或层次不符".into());
        }
        for (axis, base, cm) in [
            ("positionH", &f.x_from, f.x_cm),
            ("positionV", &f.y_from, f.y_cm),
        ] {
            let pos = anchor
                .children()
                .find(|n| n.has_tag_name((super::NS_WP, axis)))
                .ok_or("缺锚点位置")?;
            if pos.attribute("relativeFrom") != Some(base.as_str())
                || pos
                    .children()
                    .find(|n| n.has_tag_name((super::NS_WP, "posOffset")))
                    .and_then(|n| n.text())
                    .and_then(|s| s.parse::<i32>().ok())
                    != Some((cm * EMU_PER_CM).round() as i32)
            {
                return Err("锚点偏移不符".into());
            }
        }
    }
    let source = media.get(&w.src).ok_or("不知道交来的是哪张图")?;
    picture(np, spot, source)
}

/// 新写的一张图对不对，照文件里写的看：`source` 是交来的文件
pub(crate) fn picture(
    pkg: &Package,
    spot: &Spot,
    source: &[u8],
) -> std::result::Result<(), String> {
    let xml = pkg.get_str(&spot.part).map_err(|e| e.to_string())?;
    let tree = verify::parse(&xml).map_err(|e| e.to_string())?;
    let blip = tree
        .descendants()
        .find(|n| n.is_element() && n.range().start == spot.at)
        .and_then(blip_of)
        .ok_or("找不到 a:blip")?;
    let rid = blip.attribute((NS_R, "embed")).ok_or("没有指图片的关系")?;
    let (part, bytes, format) = media_part(pkg, &spot.part, rid)?;
    if !matches!(format, Format::Png | Format::Jpeg | Format::Gif) {
        return Err(format!(
            "{part} 是 {}，不是能直接显示的位图",
            format.label()
        ));
    }
    let head = sniff::probe(bytes).map_err(|e| format!("{part} 认不出来：{e}"))?;
    let size = head
        .raw_size
        .filter(|(w, h)| *w > 0 && *h > 0)
        .ok_or_else(|| format!("{part} 读不出宽高"))?;
    if head.orientation != 1 {
        return Err(format!("{part} 还带着方向标记 {}", head.orientation));
    }

    // 矢量：写法照 Office 的，原图得是 SVG
    let of = sniff::probe(source).ok();
    let from_svg = match &of {
        Some(p) => p.format == Format::Svg,
        // 开头太长（注释、DTD）、压缩过的 SVG 文件头认不出
        None => true,
    };
    let svgs: Vec<Node> = blip
        .descendants()
        .filter(|d| is_el(d, NS_ASVG, "svgBlip"))
        .collect();
    match svgs[..] {
        [] => {}
        [svg] => {
            if !svg.parent().is_some_and(|ext| {
                is_el(&ext, NS_A, "ext")
                    && ext.attribute("uri") == Some(SVG_EXT)
                    && ext.parent().is_some_and(|l| {
                        is_el(&l, NS_A, "extLst") && l.parent().is_some_and(|b| b == blip)
                    })
            }) {
                return Err("svgBlip 没写在 a:blip 的扩展里".into());
            }
            if !from_svg {
                return Err("交来的不是 SVG，却带着矢量".into());
            }
            let rid = svg.attribute((NS_R, "embed")).ok_or("svgBlip 没有关系")?;
            let (part, bytes, format) = media_part(pkg, &spot.part, rid)?;
            if format != Format::Svg {
                return Err(format!("{part} 不是 SVG"));
            }
            let drawn = clean_svg(bytes).map_err(|why| format!("{part} {why}"))?;
            engine_image::verify::vector(bytes).map_err(|why| format!("{part} {why}"))?;
            if !same_shape(drawn, size) {
                return Err(format!("{part} 和它的 PNG 宽高比不一样"));
            }
        }
        _ => return Err("一张图带了几份矢量".into()),
    }

    // 位图和交来的文件
    let kept =
        engine_image::verify::bitmap(source, bytes).map_err(|why| format!("{part} {why}"))?;
    let Some(of) = of.filter(|p| p.format != Format::Svg) else {
        return Ok(());
    };
    if kept == Match::Redone
        && !of
            .size()
            .is_some_and(|(w, h)| same_shape((f64::from(w), f64::from(h)), size))
    {
        return Err(format!("{part} 的宽高比和原图（转正以后）不一样"));
    }
    Ok(())
}

/// 关系指的媒体部件：关系得是图片、在包里，内容类型和字节的格式一样
fn media_part<'p>(
    pkg: &'p Package,
    source: &str,
    rid: &str,
) -> std::result::Result<(String, &'p [u8], Format), String> {
    let (_, ty, target, mode) = relationships(pkg, &rels_path(source))
        .into_iter()
        .find(|r| r.0 == rid)
        .ok_or_else(|| format!("关系 {rid} 没有"))?;
    if !ty.ends_with("/image") || mode == "External" {
        return Err(format!("关系 {rid} 不是文档里的图片"));
    }
    let part = target_of(source, &target);
    let bytes = pkg.get(&part).ok_or_else(|| format!("找不到 {part}"))?;
    let Some(Kind::Image(format)) = sniff::recognize(bytes) else {
        return Err(format!("{part} 认不出是图片"));
    };
    let mime = patch::content_type(pkg, &part);
    if mime.as_deref() != Some(format.mime()) {
        return Err(format!(
            "{part} 是 {}，内容类型写的是 {mime:?}",
            format.label()
        ));
    }
    Ok((part, bytes, format))
}

/// 宽高比一样：照长边算短边，差不到一个像素（缩放取整）
fn same_shape(of: (f64, f64), (w, h): (u32, u32)) -> bool {
    let (w, h) = (f64::from(w), f64::from(h));
    let (short, want) = if w >= h {
        (h, w * of.1 / of.0)
    } else {
        (w, h * of.0 / of.1)
    };
    (short - want).abs() <= 1.0 + want * 0.001
}

/// 写进文档的 SVG 是干净的：没有 DTD、处理指令、脚本、动画、嵌别的文档，不取外面的东西。交回根上写的宽高
fn clean_svg(bytes: &[u8]) -> std::result::Result<(f64, f64), String> {
    const BANNED: &[&str] = &[
        "script",
        "foreignObject",
        "iframe",
        "object",
        "embed",
        "audio",
        "video",
        "handler",
        "listener",
        "set",
        "animate",
        "animateMotion",
        "animateTransform",
        "animateColor",
    ];
    let text = std::str::from_utf8(bytes).map_err(|_| "不是 UTF-8")?;
    // 不开 DTD：有就解析不了
    let tree = roxmltree::Document::parse(text).map_err(|e| format!("不是合法的 XML：{e}"))?;
    if tree.root().descendants().any(|n| n.is_pi()) {
        return Err("带处理指令".into());
    }
    let css = |s: &str| {
        let s = s.to_ascii_lowercase();
        // CSS 能用反斜杠把 url、@import 拆开写
        s.contains('\\')
            || s.contains("@import")
            || s.contains("image-set(")
            || s.split("url(")
                .skip(1)
                .any(|x| !x.trim_start_matches([' ', '"', '\'']).starts_with('#'))
    };
    for n in tree.descendants().filter(Node::is_element) {
        let name = n.tag_name().name();
        if BANNED.iter().any(|b| b.eq_ignore_ascii_case(name)) {
            return Err(format!("里有 {name}"));
        }
        for a in n.attributes() {
            let v = a.value().trim();
            if a.name().to_ascii_lowercase().starts_with("on") {
                return Err(format!("里有事件属性 {}", a.name()));
            }
            if matches!(a.name(), "href" | "src")
                && !v.starts_with('#')
                && !["png", "jpeg", "gif"]
                    .iter()
                    .any(|k| v.starts_with(&format!("data:image/{k};base64,")))
            {
                return Err("引用了外面的东西".into());
            }
            if css(v) && !v.starts_with("data:image/") {
                return Err("样式里引用了外面的东西".into());
            }
        }
        if name == "style" && n.descendants().filter_map(|t| t.text()).any(css) {
            return Err("样式里引用了外面的东西".into());
        }
    }
    let root = tree.root_element();
    let side = |k: &str| {
        root.attribute(k)
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
    };
    side("width")
        .zip(side("height"))
        .filter(|_| root.attribute("viewBox").is_some())
        .ok_or_else(|| "根上没写宽高和 viewBox".to_string())
}

/// 一个部件里指不到关系的 `r:` 属性
fn dangling(pkg: &Package, part: &str) -> Result<BTreeSet<String>> {
    let xml = pkg.get_str(part)?;
    let tree = verify::parse(&xml)?;
    let ids: BTreeSet<String> = relationships(pkg, &rels_path(part))
        .into_iter()
        .map(|r| r.0)
        .collect();
    Ok(tree
        .descendants()
        .filter(|n| n.is_element())
        .flat_map(|n| n.attributes())
        .filter(|a| a.namespace() == Some(NS_R) && !ids.contains(a.value()))
        .map(|a| a.value().to_string())
        .collect())
}

/// 没人指着的媒体部件
fn orphans(pkg: &Package) -> BTreeSet<String> {
    let mut targeted = BTreeSet::new();
    for name in pkg.names() {
        let Some(stem) = name.strip_suffix(".rels") else {
            continue;
        };
        let Some((dir, file)) = stem.rsplit_once("_rels/") else {
            continue;
        };
        let source = format!("{dir}{file}");
        for (_, _, target, mode) in relationships(pkg, name) {
            if mode != "External" {
                targeted.insert(target_of(&source, &target));
            }
        }
    }
    pkg.names()
        .into_iter()
        .filter(|n| n.contains("/media/") && !targeted.contains(*n))
        .map(str::to_string)
        .collect()
}

/// 一个部件的图片关系里没人用的
fn unused(pkg: &Package, part: &str) -> Result<BTreeSet<String>> {
    let used = patch::rel_ids_used(&pkg.get_str(part)?)?;
    Ok(relationships(pkg, &rels_path(part))
        .into_iter()
        .filter(|(id, ty, _, _)| ty.ends_with("/image") && !used.contains(id))
        .map(|r| r.0)
        .collect())
}

/// 包：关系、媒体、内容类型（只查新出来的问题）
fn package(old: &Package, new: &Package) -> std::result::Result<(), String> {
    for name in new.names() {
        let xml = name.ends_with(".xml") && name != patch::CONTENT_TYPES;
        if !xml || old.get(name) == new.get(name) {
            continue;
        }
        let now = dangling(new, name).map_err(|e| format!("{name} 解析不了：{e}"))?;
        let was = if old.get(name).is_some() {
            dangling(old, name).unwrap_or_default()
        } else {
            BTreeSet::new()
        };
        if let Some(id) = now.difference(&was).next() {
            return Err(format!("{name} 里的关系 {id} 指不到东西"));
        }
        let now = unused(new, name).map_err(|e| format!("{name} 解析不了：{e}"))?;
        let was = unused(old, name).unwrap_or_default();
        if let Some(id) = now.difference(&was).next() {
            return Err(format!("{name} 的图片关系 {id} 没人用了，应该删掉"));
        }
    }
    let (a, b) = (orphans(old), orphans(new));
    if let Some(p) = b.difference(&a).next() {
        return Err(format!("媒体部件 {p} 没人用了，应该删掉"));
    }
    for name in new.names() {
        if name == patch::CONTENT_TYPES {
            continue;
        }
        if patch::content_type(new, name).is_none() && patch::content_type(old, name).is_some() {
            return Err(format!("部件 {name} 没有内容类型"));
        }
        if patch::content_type(new, name).is_none() && old.get(name).is_none() {
            return Err(format!("新部件 {name} 没有内容类型"));
        }
    }
    Ok(())
}
