//! `excel_image` 写出后的核对：自己解包、读 drawing、关系、内容类型，不用写入器的函数（`tests/rules.rs`）。
//! 按请求排出每张表该有的东西：删的图片去掉（组合空了去掉组合，锚点空了去掉锚点）、换的图 `r:embed` 指着新字节
//! （裁剪、原来的 SVG 扩展去掉，`ratio` 按自己算的高改锚点）、新图接在最后（锚点、大小、名字、替代文字、字节）；
//! 别的东西逐个不变，没换的图片字节不变。格子一格不差；没点名的部件逐字节一样；没人用的图片部件去掉。
//! 图片文件头、默认名字、像素换 EMU、按行高往下数各写一份（想法同 `image/`，代码不共用）。转过格式的图不重转一遍
//! 对答案：从新文件里读出位图和矢量两个部件，查位图认得出、已经是正的、比例和原图转正后一样，SVG 部件是干净的，
//! 关系和内容类型对；不用转的（方向正的 PNG、JPEG、GIF）字节要和原文件一样，带拍摄位置的只许去掉元数据、
//! 像素数据一样；都读不出位置（`engine_image::verify`）。
use super::chart_doc::flat;
use super::charts::{
    N, Sheet, anchor_node, check, dom, drawing_in_order, find_sheet, has_members, overrides,
    package_whole, same_cells, sheets_of, strip_drawing, targets, values,
};
use super::fail;
use super::pkg::{Zip, rels_name};
use crate::error::{Error, Result};
use crate::image::{AddImage, ImageRequest};
use crate::{Cancel, Open};
use engine_image::sniff::{self, Format};
use engine_image::verify::{Match, bitmap, vector};
use quick_xml::events::Event;
use std::collections::{HashMap, HashSet};

const EMU: i64 = 9525;
const SVG_URI: &str = "{96DAC541-7B7A-43D3-8B79-37D633B846F1}";
/// 换过的图的 `r:embed` 在两边都写成这个再比（后面接换的是第几个）。
const STAR: &str = "\u{2217}";

// ---------- 图片文件 ----------

/// 文件头里的格式和像素：只认 PNG、JPEG、GIF。
fn dims(b: &[u8]) -> Option<(&'static str, u32, u32)> {
    let u16be =
        |i: usize| -> Option<u32> { Some(u32::from(*b.get(i)?) << 8 | u32::from(*b.get(i + 1)?)) };
    if b.len() > 24
        && b[..8] == [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]
        && &b[12..16] == b"IHDR"
    {
        let w = u32::from_be_bytes([b[16], b[17], b[18], b[19]]);
        let h = u32::from_be_bytes([b[20], b[21], b[22], b[23]]);
        return Some(("png", w, h));
    }
    if b.len() >= 10 && (&b[..6] == b"GIF87a" || &b[..6] == b"GIF89a") {
        let w = u32::from(b[6]) | u32::from(b[7]) << 8;
        let h = u32::from(b[8]) | u32::from(b[9]) << 8;
        return Some(("gif", w, h));
    }
    if b.len() > 3 && b[0] == 0xFF && b[1] == 0xD8 {
        let mut i = 2;
        while i + 3 < b.len() {
            if b[i] != 0xFF {
                return None;
            }
            let m = b[i + 1];
            if m == 0xFF {
                i += 1;
                continue;
            }
            if m == 0x01 || (0xD0..=0xD7).contains(&m) {
                i += 2;
                continue;
            }
            if m == 0xDA || m == 0xD9 {
                return None;
            }
            if (0xC0..=0xCF).contains(&m) && ![0xC4, 0xC8, 0xCC].contains(&m) {
                return Some(("jpeg", u16be(i + 7)?, u16be(i + 5)?));
            }
            let len = u16be(i + 2)? as usize;
            if len < 2 {
                return None;
            }
            i += 2 + len;
        }
    }
    None
}

fn image_type(format: &str) -> &'static str {
    match format {
        "png" => "image/png",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        _ => "image/jpeg",
    }
}

/// 请求里的一个文件该变成什么样。
enum Source<'r> {
    /// 不用转的：字节照原样，最多去掉位置。宽、高（像素）。
    Same(&'r [u8], u32, u32),
    /// 要转成 PNG、JPEG 的：转正后的宽、高。
    Turned(&'r [u8], u32, u32),
    /// SVG：按它自己写的宽高，读得出才有。
    Vector(Option<(u32, u32)>),
}

fn source<'r>(req: &'r ImageRequest, path: &str) -> Result<Source<'r>> {
    let Some(Ok(b)) = req.files.get(path) else {
        return fail();
    };
    if b.len() as u64 > crate::image::MAX_IMAGE {
        return fail();
    }
    let format = match sniff::image_format(b) {
        // 开头太长、压缩过的 SVG 只看文件头认不出
        None | Some(Format::Svg) => {
            let size = sniff::probe(b).ok().and_then(|p| p.size());
            return Ok(Source::Vector(size));
        }
        Some(f) => f,
    };
    let probe = sniff::probe(b).map_err(|_| Error::VerifyFailed)?;
    let (w, h) = probe.size().ok_or(Error::VerifyFailed)?;
    if w == 0 || h == 0 {
        return fail();
    }
    if !matches!(format, Format::Png | Format::Jpeg | Format::Gif) || probe.orientation != 1 {
        return Ok(Source::Turned(b, w, h));
    }
    // 自己的读法读得出的，两边要一样
    if dims(b).is_some_and(|d| d != (format.name(), w, h)) {
        return fail();
    }
    Ok(Source::Same(b, w, h))
}

/// `(w, h)` 是不是 `(from_w, from_h)` 原样或等比缩小的（两边各自取整）。
fn scaled_from((w, h): (u32, u32), (from_w, from_h): (u32, u32)) -> bool {
    let near = |a: u32, b: u32, from_a: u32, from_b: u32| {
        (f64::from(a) * f64::from(from_b) / f64::from(from_a) - f64::from(b)).abs() <= 1.01
    };
    w > 0
        && h > 0
        && w <= from_w
        && h <= from_h
        && (near(w, h, from_w, from_h) || near(h, w, from_h, from_w))
}

/// 新文件里的一张图（`pic`）：两个部件、关系合不合请求里的文件。交回算比例用的宽高（SVG 用位图后备的）。
fn picture(new: &Zip<'_>, drawing: &str, pic: &N, from: &Source<'_>) -> Result<(u32, u32)> {
    let blip = pic.at(&["blipFill", "blip"]).ok_or(Error::VerifyFailed)?;
    let bytes = data(new, drawing, blip.attr("embed").ok_or(Error::VerifyFailed)?)?;
    let (format, w, h) = dims(&bytes)
        .or_else(|| {
            let p = sniff::probe(&bytes).ok()?;
            let (w, h) = p.raw_size?;
            matches!(p.format, Format::Png | Format::Jpeg | Format::Gif)
                .then(|| (p.format.name(), w, h))
        })
        .ok_or(Error::VerifyFailed)?;
    if w == 0 || h == 0 || bytes.len() as u64 > crate::image::MAX_IMAGE {
        return fail();
    }
    let vectors: Vec<&N> = blip
        .get("extLst")
        .map(|l| l.kids.iter().filter(|k| is_svg(k)).collect())
        .unwrap_or_default();
    let upright = || sniff::probe(&bytes).is_ok_and(|p| p.orientation == 1);
    match (from, vectors.as_slice()) {
        (Source::Same(b, fw, fh) | Source::Turned(b, fw, fh), []) => match bitmap(b, &bytes) {
            Ok(Match::Same | Match::Stripped) => Ok((*fw, *fh)),
            // 没写完的也要重新编码
            Ok(Match::Redone)
                if matches!(format, "png" | "jpeg")
                    && upright()
                    && scaled_from((w, h), (*fw, *fh)) =>
            {
                Ok((*fw, *fh))
            }
            _ => fail(),
        },
        (Source::Vector(_), []) if format == "png" && upright() => Ok((w, h)),
        (Source::Vector(_), [ext]) if format == "png" && upright() => {
            let rid = ext
                .get("svgBlip")
                .filter(|_| ext.attr("uri") == Some(SVG_URI))
                .and_then(|b| b.attr("embed"))
                .ok_or(Error::VerifyFailed)?;
            let svg = data(new, drawing, rid)?;
            if !clean_svg(&svg) || vector(&svg).is_err() {
                return fail();
            }
            Ok((w, h))
        }
        _ => fail(),
    }
}

/// SVG 部件里没有会执行、会联网的东西：不带 DTD、处理指令、脚本、`foreignObject`、动画、`on…` 属性，引用只指着
/// 文件里的 `#…` 和内嵌的图。
fn clean_svg(b: &[u8]) -> bool {
    let Ok(xml) = std::str::from_utf8(b) else {
        return false;
    };
    if b.len() as u64 > crate::image::MAX_IMAGE || sniff::image_format(b) != Some(Format::Svg) {
        return false;
    }
    let inside = |v: &str| {
        let v = v.trim().trim_matches(['"', '\'']).trim();
        v.starts_with('#') || v.to_ascii_lowercase().starts_with("data:image/")
    };
    let css = |v: &str| {
        let low = v.to_ascii_lowercase();
        !low.contains("@import")
            && low
                .match_indices("url(")
                .all(|(i, _)| inside(low[i + 4..].split(')').next().unwrap_or("")))
    };
    let element = |e: &quick_xml::events::BytesStart| {
        let name = e.local_name().as_ref().to_ascii_lowercase();
        !matches!(
            name.as_str(),
            "script" | "foreignobject" | "iframe" | "object" | "embed" | "set" | "handler"
        ) && !name.starts_with("animate")
            && e.attributes().all(|a| {
                let Ok(a) = a else { return false };
                let Ok(v) = quick_xml::escape::unescape(&a.value) else {
                    return false;
                };
                let whole: &str = a.key.as_ref();
                let key = a.key.local_name().as_ref().to_ascii_lowercase();
                whole.starts_with("xmlns")
                    || (!key.starts_with("on") && (key != "href" || inside(&v)) && css(&v))
            })
    };
    let mut r = quick_xml::Reader::from_str(xml);
    let (mut depth, mut style, mut roots) = (0usize, false, 0);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                roots += usize::from(depth == 0);
                depth += 1;
                style = e.local_name().as_ref() == "style";
                if !element(&e) {
                    return false;
                }
            }
            Ok(Event::Empty(e)) => {
                roots += usize::from(depth == 0);
                if !element(&e) {
                    return false;
                }
            }
            Ok(Event::End(_)) => {
                depth = depth.saturating_sub(1);
                style = false;
            }
            Ok(Event::Text(t)) if style && !css(&t) => return false,
            Ok(Event::DocType(_) | Event::PI(_) | Event::CData(_)) | Err(_) => return false,
            Ok(Event::Eof) => return depth == 0 && roots == 1,
            Ok(_) => {}
        }
    }
}

// ---------- 树 ----------

/// 东西里的每张图片：从东西往下的路径、在不在组合里（`Fallback` 不看）。
fn pics_in(n: &N, path: &mut Vec<usize>, grouped: bool, out: &mut Vec<(Vec<usize>, bool)>) {
    for (i, k) in n.kids.iter().enumerate() {
        path.push(i);
        match k.tag.as_str() {
            "Fallback" => {}
            "pic" => out.push((path.clone(), grouped)),
            "grpSp" => pics_in(k, path, true, out),
            _ => pics_in(k, path, grouped, out),
        }
        path.pop();
    }
}

fn pics_of(n: &N) -> Vec<(Vec<usize>, bool)> {
    let mut out = vec![];
    pics_in(n, &mut vec![], false, &mut out);
    out
}

fn at<'a>(n: &'a N, path: &[usize]) -> Option<&'a N> {
    path.iter().try_fold(n, |n, &i| n.kids.get(i))
}

fn at_mut<'a>(n: &'a mut N, path: &[usize]) -> Option<&'a mut N> {
    path.iter().try_fold(n, |n, &i| n.kids.get_mut(i))
}

fn kid_mut<'a>(n: &'a mut N, tag: &str) -> Option<&'a mut N> {
    n.kids.iter_mut().find(|k| k.tag == tag)
}

fn set(n: &mut N, key: &str, v: &str) {
    match n.attrs.iter_mut().find(|(k, _)| k == key) {
        Some((_, old)) => *old = v.to_string(),
        None => n.attrs.push((key.to_string(), v.to_string())),
    }
}

fn anchor_mut(n: &mut N) -> Option<&mut N> {
    if n.tag == "AlternateContent" {
        kid_mut(n, "Choice")?
            .kids
            .iter_mut()
            .find(|k| k.tag.ends_with("Anchor"))
    } else {
        Some(n).filter(|n| n.tag.ends_with("Anchor"))
    }
}

fn int(n: Option<&N>, key: &str) -> Option<i64> {
    n?.attr(key)?.trim().parse().ok()
}

fn text_int(n: Option<&N>) -> Option<i64> {
    n?.text.trim().parse().ok()
}

/// 去掉 `gone` 里的成员；原来有成员、现在空了的组合一起去掉（`Fallback` 不动）。
fn prune(n: &N, gone: &HashSet<Vec<usize>>, path: &mut Vec<usize>) -> N {
    let mut out = N {
        kids: vec![],
        ..n.clone()
    };
    for (i, k) in n.kids.iter().enumerate() {
        path.push(i);
        if !gone.contains(path) {
            if k.tag == "Fallback" {
                out.kids.push(k.clone());
            } else {
                let p = prune(k, gone, path);
                if !(k.tag == "grpSp" && has_members(k) && !has_members(&p)) {
                    out.kids.push(p);
                }
            }
        }
        path.pop();
    }
    out
}

fn is_svg(n: &N) -> bool {
    n.tag == "ext" && (n.attr("uri") == Some(SVG_URI) || n.get("svgBlip").is_some())
}

/// 换的图：`r:embed` 写成占位，去掉裁剪和 SVG 扩展（`extLst` 里只剩 SVG 的整个去掉）。
fn swapped(pic: &mut N, mark: &str) -> Option<()> {
    kid_mut(pic, "blipFill")?
        .kids
        .retain(|k| k.tag != "srcRect");
    marked(pic, mark)
}

/// `r:embed` 写成占位、去掉 SVG 扩展。新文件里换好的图也这样去掉再比（它的矢量另由 [`picture`] 查）。
fn marked(pic: &mut N, mark: &str) -> Option<()> {
    let blip = kid_mut(kid_mut(pic, "blipFill")?, "blip")?;
    blip.attr("embed")?;
    set(blip, "embed", mark);
    if let Some(i) = blip.kids.iter().position(|k| k.tag == "extLst") {
        let list = &mut blip.kids[i];
        if list.kids.iter().all(is_svg) {
            blip.kids.remove(i);
        } else {
            list.kids.retain(|k| !is_svg(k));
        }
    }
    Some(())
}

// ---------- 行高 ----------

/// 第几行（从 0 数）多高（EMU）：`ht`，藏着的 0，没写的 `defaultRowHeight`，再没有 15 磅。
fn heights(xml: &str) -> impl Fn(u32) -> i64 {
    let mut default = 15.0f64;
    let mut set: HashMap<u32, f64> = HashMap::new();
    let mut r = quick_xml::Reader::from_str(xml);
    let get = |e: &quick_xml::events::BytesStart, k: &str| {
        e.attributes()
            .flatten()
            .find(|a| a.key.local_name().as_ref() == k)
            .map(|a| a.value.to_string().trim().to_string())
    };
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) => {
                let name = e.local_name();
                if name.as_ref() == "sheetFormatPr" {
                    if let Some(h) = get(&e, "defaultRowHeight").and_then(|v| v.parse().ok()) {
                        default = h;
                    }
                } else if name.as_ref() == "row"
                    && let Some(n) = get(&e, "r").and_then(|v| v.parse::<u32>().ok())
                {
                    if matches!(get(&e, "hidden").as_deref(), Some("1" | "true")) {
                        set.insert(n - 1, 0.0);
                    } else if let Some(h) = get(&e, "ht").and_then(|v| v.parse().ok()) {
                        set.insert(n - 1, h);
                    }
                }
            }
            Ok(Event::End(e)) if e.local_name().as_ref() == "sheetData" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    move |row| (set.get(&row).copied().unwrap_or(default) * 12700.0).round() as i64
}

/// `ratio`：改锚点和 `a:xfrm` 的高。
fn by_ratio(obj: &mut N, path: &[usize], w: u32, h: u32, sheet_xml: Option<&str>) -> Result<()> {
    let pic = at(obj, path).ok_or(Error::VerifyFailed)?;
    let xcx = int(pic.at(&["spPr", "xfrm", "ext"]), "cx");
    let has_xfrm = pic.at(&["spPr", "xfrm", "ext"]).is_some();
    let anchor = anchor_node(obj).ok_or(Error::VerifyFailed)?;
    let tag = anchor.tag.clone();
    let cy_of = |cx: i64| ((cx * i64::from(h)) as f64 / f64::from(w)).round().max(1.0) as i64;
    let cy = match tag.as_str() {
        "oneCellAnchor" | "absoluteAnchor" => {
            let cy = cy_of(int(anchor.get("ext"), "cx").ok_or(Error::VerifyFailed)?);
            let a = anchor_mut(obj).ok_or(Error::VerifyFailed)?;
            set(
                kid_mut(a, "ext").ok_or(Error::VerifyFailed)?,
                "cy",
                &cy.to_string(),
            );
            cy
        }
        "twoCellAnchor" => {
            let cx = xcx.filter(|&c| c > 0).ok_or(Error::VerifyFailed)?;
            let cy = cy_of(cx);
            let from = anchor.get("from").ok_or(Error::VerifyFailed)?;
            let row0 = text_int(from.get("row")).ok_or(Error::VerifyFailed)?;
            let off0 = text_int(from.get("rowOff")).ok_or(Error::VerifyFailed)?;
            let ht = heights(sheet_xml.ok_or(Error::VerifyFailed)?);
            let (mut row, mut left) = (
                u32::try_from(row0).map_err(|_| Error::VerifyFailed)?,
                off0 + cy,
            );
            while row < crate::addr::MAX_ROW - 1 {
                let h = ht(row);
                if h > 0 && left < h {
                    break;
                }
                left -= h;
                row += 1;
            }
            let a = anchor_mut(obj).ok_or(Error::VerifyFailed)?;
            let to = kid_mut(a, "to").ok_or(Error::VerifyFailed)?;
            kid_mut(to, "row").ok_or(Error::VerifyFailed)?.text = row.to_string();
            kid_mut(to, "rowOff").ok_or(Error::VerifyFailed)?.text = left.max(0).to_string();
            cy
        }
        _ => return fail(),
    };
    if has_xfrm {
        let pic = at_mut(obj, path).ok_or(Error::VerifyFailed)?;
        let ext = kid_mut(pic, "spPr")
            .and_then(|s| kid_mut(s, "xfrm"))
            .and_then(|x| kid_mut(x, "ext"))
            .ok_or(Error::VerifyFailed)?;
        set(ext, "cy", &cy.to_string());
    }
    Ok(())
}

// ---------- 请求排出的样子 ----------

/// 一张表改完以后的一个东西。
enum Want<'r> {
    /// 原来的东西改完的树（换的图 `r:embed` 是占位）。
    Old(N),
    New(&'r AddImage, String),
}

/// 每张表上的图片：(第几个东西, 路径, 在不在组合里)。
fn pics_on(s: &Sheet) -> Vec<(usize, Vec<usize>, bool)> {
    s.objs
        .iter()
        .enumerate()
        .flat_map(|(o, obj)| pics_of(&obj.tree).into_iter().map(move |(p, g)| (o, p, g)))
        .collect()
}

fn sheet_for(sheets: &[Sheet], want: &str, pics: bool) -> Result<usize> {
    let want = want.trim();
    if !want.is_empty() {
        return find_sheet(sheets, want);
    }
    let list: Vec<usize> = (0..sheets.len())
        .filter(|&i| {
            if pics {
                !pics_on(&sheets[i]).is_empty()
            } else {
                sheets[i].kind == "worksheet"
            }
        })
        .collect();
    match list.as_slice() {
        [one] => Ok(*one),
        _ => fail(),
    }
}

/// drawing 里一条关系指着的部件的字节。
fn data(z: &Zip<'_>, drawing: &str, rid: &str) -> Result<Vec<u8>> {
    let r = z
        .rels(drawing)?
        .into_iter()
        .find(|r| r.id == rid && r.kind == "image")
        .ok_or(Error::VerifyFailed)?;
    z.bytes(&r.target)?.ok_or(Error::VerifyFailed)
}

/// `excel_image` 写出后的核对。
pub fn images(before: &[u8], after: &[u8], request: &ImageRequest, open: &Open<'_>) -> Result<()> {
    let cancel = open.cancel;
    let max = open.limits.max_part;
    super::pkg::rewritten_parts_sound(before, after, max)?;
    let (old, new) = (Zip::open(before, max)?, Zip::open(after, max)?);
    let (os, ns) = (sheets_of(&old)?, sheets_of(&new)?);
    if os.len() != ns.len()
        || os
            .iter()
            .zip(&ns)
            .any(|(a, b)| a.name != b.name || a.kind != b.kind || a.part != b.part)
    {
        return fail();
    }
    same_cells(before, after, false, cancel)?;

    // 删、换点到的图片：(表, 第几张)。
    let mut gone: HashMap<usize, Vec<usize>> = HashMap::new();
    for d in &request.delete {
        let i = sheet_for(&os, &d.sheet, true)?;
        gone.entry(i)
            .or_default()
            .push((d.image as usize).wrapping_sub(1));
    }
    let mut swaps: HashMap<(usize, usize), usize> = HashMap::new();
    for (k, r) in request.replace.iter().enumerate() {
        let i = sheet_for(&os, &r.sheet, true)?;
        swaps.insert((i, (r.image as usize).wrapping_sub(1)), k);
    }
    let mut adds: HashMap<usize, Vec<&AddImage>> = HashMap::new();
    for a in &request.add {
        let i = sheet_for(&os, &a.sheet, false)?;
        if os[i].kind != "worksheet" {
            return fail();
        }
        adds.entry(i).or_default().push(a);
    }

    let mut may_change: HashSet<String> = HashSet::new();
    may_change.insert("[content_types].xml".into());
    let mut may_go: HashSet<String> = HashSet::new();
    let mut queue: Vec<String> = vec![];

    for (i, s) in os.iter().enumerate() {
        check(cancel)?;
        let dels = gone.get(&i).cloned().unwrap_or_default();
        let mine: Vec<(usize, usize)> = swaps
            .iter()
            .filter(|((si, _), _)| *si == i)
            .map(|(&(_, n), &k)| (n, k))
            .collect();
        let added = adds.get(&i).cloned().unwrap_or_default();
        if dels.is_empty() && mine.is_empty() && added.is_empty() {
            if ns[i].drawing != s.drawing {
                return fail();
            }
            continue;
        }
        let pics = pics_on(s);
        // 换的图在新文件里是第几张：前面删掉几张就往前挪几个
        let fresh = pics_on(&ns[i]);
        let now = |n: usize| -> Option<&N> {
            let (o, path, _) = fresh.get(n - dels.iter().filter(|&&d| d < n).count())?;
            at(&ns[i].objs[*o].tree, path)
        };
        if dels
            .iter()
            .chain(mine.iter().map(|(n, _)| n))
            .any(|&n| n >= pics.len())
        {
            return fail();
        }
        let sheet_xml = match &s.part {
            Some(p) => old.text(p)?,
            None => None,
        };
        let old_rels = match &s.drawing {
            Some(d) => old.rels(d)?,
            None => vec![],
        };
        let rel_ids: HashSet<&str> = old_rels.iter().map(|r| r.id.as_str()).collect();
        // 每个东西改完的样子。
        let mut wants: Vec<Want<'_>> = vec![];
        for (o, obj) in s.objs.iter().enumerate() {
            let mut tree = obj.tree.clone();
            let mut cut: HashSet<Vec<usize>> = HashSet::new();
            for (n, (po, path, grouped)) in pics.iter().enumerate() {
                if *po != o {
                    continue;
                }
                let node = at(&obj.tree, path).ok_or(Error::VerifyFailed)?;
                if dels.contains(&n) {
                    let mut used = HashSet::new();
                    values(node, &mut used);
                    queue.extend(
                        old_rels
                            .iter()
                            .filter(|r| used.contains(&r.id))
                            .map(|r| r.target.clone()),
                    );
                    cut.insert(path.clone());
                } else if let Some((_, k)) = mine.iter().find(|(m, _)| *m == n) {
                    let r = &request.replace[*k];
                    let blip = node.at(&["blipFill", "blip"]).ok_or(Error::VerifyFailed)?;
                    let mut used = HashSet::new();
                    values(blip, &mut used);
                    queue.extend(
                        old_rels
                            .iter()
                            .filter(|r| used.contains(&r.id) && rel_ids.contains(r.id.as_str()))
                            .map(|r| r.target.clone()),
                    );
                    let (w, h) = picture(
                        &new,
                        ns[i].drawing.as_deref().ok_or(Error::VerifyFailed)?,
                        now(n).ok_or(Error::VerifyFailed)?,
                        &source(request, &r.path)?,
                    )?;
                    let pic = at_mut(&mut tree, path).ok_or(Error::VerifyFailed)?;
                    swapped(pic, &format!("{STAR}{k}")).ok_or(Error::VerifyFailed)?;
                    if r.fit.as_deref().map(str::trim) == Some("ratio") {
                        if *grouped {
                            return fail();
                        }
                        by_ratio(&mut tree, path, w, h, sheet_xml.as_deref())?;
                    }
                }
            }
            let left = if cut.is_empty() {
                tree
            } else {
                prune(&tree, &cut, &mut vec![])
            };
            if anchor_node(&left).is_some_and(has_members) || cut.is_empty() {
                wants.push(Want::Old(left));
            }
        }
        let mut taken: HashSet<String> = HashSet::new();
        for obj in &s.objs {
            let mut all = vec![];
            obj.tree.every("cNvPr", &mut all);
            taken.extend(all.iter().filter_map(|n| n.attr("name").map(String::from)));
        }
        for a in &added {
            let name = match a.name.as_deref().map(str::trim).filter(|x| !x.is_empty()) {
                Some(n) => n.to_string(),
                None => (1..)
                    .map(|k| format!("图片 {k}"))
                    .find(|n| !taken.contains(n))
                    .unwrap(),
            };
            taken.insert(name.clone());
            wants.push(Want::New(a, name));
        }

        // 整个 drawing 去掉：表 XML 只少了 `<drawing r:id/>`，表的关系里不再有它。
        if wants.is_empty() {
            let (Some(part), Some(d)) = (&s.part, &s.drawing) else {
                return fail();
            };
            if ns[i].drawing.is_some()
                || new.rels(part)?.iter().any(|r| r.kind == "drawing")
                || strip_drawing(&old.text(part)?.ok_or(Error::VerifyFailed)?)
                    != new.text(part)?.ok_or(Error::VerifyFailed)?
            {
                return fail();
            }
            may_change.insert(part.to_lowercase());
            may_change.insert(rels_name(part).to_lowercase());
            queue.push(d.clone());
            continue;
        }
        let nd = ns[i].drawing.clone().ok_or(Error::VerifyFailed)?;
        match &s.drawing {
            Some(d) => {
                if !d.eq_ignore_ascii_case(&nd) {
                    return fail();
                }
            }
            None => {
                // 新 drawing：表 XML 只多了一个 <drawing r:id/>，放在 CT_Worksheet 规定的位置。
                let part = s.part.as_ref().ok_or(Error::VerifyFailed)?;
                if old.name(&nd).is_some() {
                    return fail();
                }
                let b = new.text(part)?.ok_or(Error::VerifyFailed)?;
                if strip_drawing(&b) != old.text(part)?.ok_or(Error::VerifyFailed)?
                    || !drawing_in_order(&b)
                {
                    return fail();
                }
                may_change.insert(part.to_lowercase());
                may_change.insert(rels_name(part).to_lowercase());
            }
        }
        may_change.insert(nd.to_lowercase());
        may_change.insert(rels_name(&nd).to_lowercase());
        objects_match(&old, &new, s, &ns[i], &nd, &wants, request)?;
    }
    while let Some(p) = queue.pop() {
        if !may_go.insert(p.to_lowercase()) {
            continue;
        }
        may_go.insert(rels_name(&p).to_lowercase());
        queue.extend(old.rels(&p)?.into_iter().map(|r| r.target));
    }
    parts_match(&old, &new, &may_change, &may_go, cancel)?;
    package_whole(&old, &new, &ns, &may_change, cancel)
}

/// 一张表上逐个比：原来的东西照改完的样子（换的图 `r:embed` 指着新字节，没换的图片字节不变），新图照请求。
fn objects_match(
    old: &Zip<'_>,
    new: &Zip<'_>,
    s: &Sheet,
    n: &Sheet,
    nd: &str,
    wants: &[Want<'_>],
    request: &ImageRequest,
) -> Result<()> {
    if n.objs.len() != wants.len() {
        return fail();
    }
    for (w, got) in wants.iter().zip(&n.objs) {
        match w {
            Want::Old(tree) => {
                let od = s.drawing.as_deref().ok_or(Error::VerifyFailed)?;
                let mut mine = got.tree.clone();
                let (want_pics, got_pics) = (pics_of(tree), pics_of(&mine));
                if want_pics.len() != got_pics.len() {
                    return fail();
                }
                for ((wp, _), (gp, _)) in want_pics.iter().zip(&got_pics) {
                    let wn = at(tree, wp).ok_or(Error::VerifyFailed)?;
                    let gn = at(&mine, gp).ok_or(Error::VerifyFailed)?;
                    let want_embed = wn.at(&["blipFill", "blip"]).and_then(|b| b.attr("embed"));
                    let got_embed = gn.at(&["blipFill", "blip"]).and_then(|b| b.attr("embed"));
                    match want_embed {
                        Some(mark) if mark.starts_with(STAR) => {
                            let k: usize = mark[STAR.len()..]
                                .parse()
                                .map_err(|_| Error::VerifyFailed)?;
                            picture(new, nd, gn, &source(request, &request.replace[k].path)?)?;
                            let mark = mark.to_string();
                            at_mut(&mut mine, gp)
                                .and_then(|p| marked(p, &mark))
                                .ok_or(Error::VerifyFailed)?;
                        }
                        // 没换的图：同一条关系，字节不变。
                        Some(rid) => same_data(old, new, od, nd, rid, got_embed)?,
                        None => {}
                    }
                }
                if flat(tree) != flat(&mine) {
                    return fail();
                }
            }
            Want::New(a, name) => new_pic(new, nd, &got.tree, a, name, request)?,
        }
    }
    Ok(())
}

/// 没换的图：`r:embed` 一样，指着的字节不变。
fn same_data(
    old: &Zip<'_>,
    new: &Zip<'_>,
    od: &str,
    nd: &str,
    rid: &str,
    got: Option<&str>,
) -> Result<()> {
    if got != Some(rid) || data(new, nd, rid)? != data(old, od, rid)? {
        return fail();
    }
    Ok(())
}

/// 新插的一张图：锚点、大小、名字、替代文字、字节。
fn new_pic(
    new: &Zip<'_>,
    nd: &str,
    tree: &N,
    a: &AddImage,
    name: &str,
    request: &ImageRequest,
) -> Result<()> {
    let from = source(request, &a.path)?;
    let pic = tree.get("pic").ok_or(Error::VerifyFailed)?;
    let (w, h) = picture(new, nd, pic, &from)?;
    let (c, r) = crate::addr::parse_cell(&a.at).ok_or(Error::VerifyFailed)?;
    let (c0, r0) = (i64::from(c - 1), i64::from(r - 1));
    let pos = |n: Option<&N>| -> Option<(i64, i64, i64, i64)> {
        let n = n?;
        Some((
            text_int(n.get("col"))?,
            text_int(n.get("colOff"))?,
            text_int(n.get("row"))?,
            text_int(n.get("rowOff"))?,
        ))
    };
    if pos(tree.get("from")) != Some((c0, 0, r0, 0)) {
        return fail();
    }
    let round = |n: u32, num: u32, den: u32| {
        ((f64::from(n) * f64::from(num) / f64::from(den)).round() as u32).max(1)
    };
    let ext = tree.get("ext");
    let natural = match from {
        Source::Vector(size) => {
            // 按 SVG 自己写的宽高、96 DPI；差不到一个像素（取整、单位换算）。读不出的只查比例和位图后备一样
            let shown = int(ext, "cx").zip(int(ext, "cy")).and_then(|(x, y)| {
                Some((u32::try_from(x / EMU).ok()?, u32::try_from(y / EMU).ok()?))
            });
            match (shown, size) {
                (Some((x, y)), Some((sw, sh))) if x.abs_diff(sw) <= 1 && y.abs_diff(sh) <= 1 => {
                    (x, y)
                }
                (Some((x, y)), _) if by_dpi(new, nd, pic, (x, y))? => (x, y),
                _ if a.size.is_some() || a.width.is_some() || a.height.is_some() => (0, 0),
                _ => return fail(),
            }
        }
        _ => (w, h),
    };
    let (px, py) = match a.size {
        Some(sz) => {
            if tree.tag != "twoCellAnchor"
                || tree.attr("editAs") != Some("oneCell")
                || pos(tree.get("to"))
                    != Some((c0 + i64::from(sz.cols), 0, r0 + i64::from(sz.rows), 0))
            {
                return fail();
            }
            (sz.cols * 64, sz.rows * 20)
        }
        None => {
            let (pw, ph) = match (a.width, a.height) {
                (Some(x), Some(y)) => (x, y),
                (Some(x), None) => (x, round(x, h, w)),
                (None, Some(y)) => (round(y, w, h), y),
                (None, None) => natural,
            };
            if tree.tag != "oneCellAnchor"
                || int(ext, "cx") != Some(i64::from(pw) * EMU)
                || int(ext, "cy") != Some(i64::from(ph) * EMU)
            {
                return fail();
            }
            (pw, ph)
        }
    };
    let tags: Vec<&str> = tree.kids.iter().map(|k| k.tag.as_str()).collect();
    let want_tags: &[&str] = if a.size.is_some() {
        &["from", "to", "pic", "clientData"]
    } else {
        &["from", "ext", "pic", "clientData"]
    };
    if tags != want_tags {
        return fail();
    }
    let nv = pic.at(&["nvPicPr", "cNvPr"]).ok_or(Error::VerifyFailed)?;
    let alt = a.alt.as_deref().map(str::trim).filter(|x| !x.is_empty());
    if nv.attr("name") != Some(name)
        || nv.attr("descr") != alt
        || pic
            .at(&["nvPicPr", "cNvPicPr", "picLocks"])
            .and_then(|l| l.attr("noChangeAspect"))
            != Some("1")
        || pic.at(&["blipFill", "stretch", "fillRect"]).is_none()
        || pic.at(&["spPr", "prstGeom"]).and_then(|g| g.attr("prst")) != Some("rect")
    {
        return fail();
    }
    let xfrm = pic.at(&["spPr", "xfrm", "ext"]);
    if int(xfrm, "cx") != Some(i64::from(px) * EMU) || int(xfrm, "cy") != Some(i64::from(py) * EMU)
    {
        return fail();
    }
    Ok(())
}

/// 显示的大小合不合位图后备自己写的分辨率（`px` 是 96 DPI 的像素，差不到一个）。
fn by_dpi(new: &Zip<'_>, nd: &str, pic: &N, px: (u32, u32)) -> Result<bool> {
    let rid = pic
        .at(&["blipFill", "blip"])
        .and_then(|b| b.attr("embed"))
        .ok_or(Error::VerifyFailed)?;
    let probe = sniff::probe(&data(new, nd, rid)?).map_err(|_| Error::VerifyFailed)?;
    let (Some((w, h)), Some((x, y))) = (probe.raw_size, probe.dpi) else {
        return Ok(false);
    };
    let near = |shown: u32, px: u32, dpi: f64| {
        (f64::from(px) / dpi * 96.0 - f64::from(shown)).abs() <= 1.0
    };
    Ok(near(px.0, w, x) && near(px.1, h, y))
}

/// 内容类型里的 `Default`：小写的扩展名 → 类型。
fn defaults(z: &Zip<'_>) -> Result<HashMap<String, String>> {
    let xml = z.text("[Content_Types].xml")?.ok_or(Error::VerifyFailed)?;
    let root = dom(&xml).ok_or(Error::VerifyFailed)?;
    Ok(root
        .kids
        .iter()
        .filter(|k| k.tag == "Default")
        .filter_map(|k| {
            Some((
                k.attr("Extension")?.to_lowercase(),
                k.attr("ContentType")?.to_string(),
            ))
        })
        .collect())
}

/// 部件：没点名的逐字节一样；去掉的只能是删、换掉的图片数据（和整个 drawing）；新的只能是图片、drawing 和关系；
/// 新图片部件的内容类型合它的文件头；没人用的图片部件不留。
fn parts_match(
    old: &Zip<'_>,
    new: &Zip<'_>,
    may_change: &HashSet<String>,
    may_go: &HashSet<String>,
    cancel: Option<&Cancel>,
) -> Result<()> {
    for name in &old.names {
        check(cancel)?;
        let low = name.to_lowercase();
        match new.name(name) {
            None => {
                if !may_go.contains(&low) {
                    return fail();
                }
            }
            Some(_) if may_change.contains(&low) => {}
            Some(_) => {
                if old.bytes(name)? != new.bytes(name)? {
                    return fail();
                }
            }
        }
    }
    let (types, ext_types) = (overrides(new)?, defaults(new)?);
    let (od, nd) = (targets(old)?, targets(new)?);
    for name in &new.names {
        check(cancel)?;
        let low = name.to_lowercase();
        let fresh = old.name(name).is_none();
        if fresh
            && !(low.ends_with(".rels")
                || low.starts_with("xl/media/")
                || low.starts_with("xl/drawings/"))
        {
            return fail();
        }
        if !low.starts_with("xl/media/") {
            continue;
        }
        if !nd.contains(&low) && (fresh || od.contains(&low)) {
            return fail();
        }
        if fresh {
            let bytes = new.bytes(name)?.ok_or(Error::VerifyFailed)?;
            let format = match dims(&bytes) {
                Some((f, ..)) => f,
                None => match sniff::image_format(&bytes) {
                    Some(f @ (Format::Png | Format::Jpeg | Format::Gif)) => f.name(),
                    Some(Format::Svg) if clean_svg(&bytes) => "svg",
                    _ => return fail(),
                },
            };
            let ext = low.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
            let ct = types.get(&low).or_else(|| ext_types.get(ext));
            if ct.map(String::as_str) != Some(image_type(format)) || ext != format {
                return fail();
            }
        }
    }
    Ok(())
}
