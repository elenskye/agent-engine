//! 改图片的独立核对（另一条路：不用写的代码，读新文件）：
//!
//! - 新文件重新列出图片（`list`），和「改之前的列表 + 说好的改动」逐张比：个数、先后、在第几段、嵌入还是浮动、大小、
//!   格式、像素、替代文字；换的、插的那张媒体部件的字节就是交来的文件；插的带图题的，紧跟的图题字对得上。
//! - 包：改到的部件里每个 `r:` 属性都指得到关系；没有没人用的媒体部件、没有缺内容类型的部件（原来就有的不算）。

use std::collections::{BTreeMap, BTreeSet};

use super::{EMU_PER_CM, Image, edit::OpKind, list};
use crate::document::Document;
use crate::package::{Package, relationships};
use crate::patch::{self, Shift};
use crate::read::Container;
use crate::verify;
use crate::{NS_R, Result};

/// 说好的一处改动（`edit` 填）
#[derive(Clone, Debug)]
pub(crate) struct Want {
    pub(crate) op: usize,
    pub(crate) kind: OpKind,
    /// replace、delete：改之前的「图片几」
    pub(crate) index: usize,
    /// insert：插在改之前第几段后面
    pub(crate) at: usize,
    /// replace、insert：新图的字节、格式、像素、框的大小（EMU）
    pub(crate) bytes: Vec<u8>,
    pub(crate) format: &'static str,
    pub(crate) pixels: Option<(u32, u32)>,
    pub(crate) size: (i64, i64),
    pub(crate) alt: Option<String>,
    /// insert：图题读出来的字
    pub(crate) caption: Option<String>,
    /// 新媒体部件名
    pub(crate) part: Option<String>,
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
) -> std::result::Result<BTreeMap<usize, usize>, String> {
    let new = Document::open(bytes).map_err(|e| format!("新文件打不开：{e}"))?;
    let after = list(&new)
        .map_err(|e| format!("新文件列不出图片：{e}"))?
        .images;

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
    let part_bytes = |pkg: &Package, img: &Image| {
        img.part
            .as_deref()
            .and_then(|p| pkg.get(p).map(<[u8]>::to_vec))
    };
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
                        if part_bytes(op_pkg, was) != part_bytes(np, got) {
                            return fail("没让改的图的文件变了");
                        }
                    }
                    Some(w) => {
                        check_new(got, w, np).map_err(bad)?;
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
                if got.kind != "inline" || !body(&got.container) {
                    return fail("插的图应该是正文里的嵌入式图");
                }
                check_new(got, w, np).map_err(bad)?;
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

/// 换的、插的那张：大小、格式、像素、替代文字、媒体字节
fn check_new(got: &Image, w: &Want, np: &Package) -> std::result::Result<(), String> {
    if (got.width_cm, got.height_cm) != (cm(w.size.0), cm(w.size.1)) {
        return Err(format!(
            "大小应该 {}×{} cm，读回来 {}×{} cm",
            cm(w.size.0),
            cm(w.size.1),
            got.width_cm,
            got.height_cm
        ));
    }
    if got.format != w.format || got.pixels != w.pixels.map(|(a, b)| [a, b]) {
        return Err("格式或像素不是交来的图".into());
    }
    if got.alt != w.alt {
        return Err("替代文字不对".into());
    }
    let Some(part) = &got.part else {
        return Err("找不到图片文件".into());
    };
    if w.part.as_deref().is_some_and(|p| p != part) {
        return Err(format!(
            "应该用新部件 {}，读回来 {part}",
            w.part.as_deref().unwrap_or("")
        ));
    }
    if np.get(part) != Some(w.bytes.as_slice()) {
        return Err(format!("{part} 的字节不是交来的文件"));
    }
    Ok(())
}

/// 一个部件里指不到关系的 `r:` 属性
fn dangling(pkg: &Package, part: &str) -> Result<BTreeSet<String>> {
    let xml = pkg.get_str(part)?;
    let tree = verify::parse(&xml)?;
    let ids: BTreeSet<String> = relationships(pkg, &patch::rels_path(part))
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
                targeted.insert(patch::resolve_target(&source, &target));
            }
        }
    }
    pkg.names()
        .into_iter()
        .filter(|n| n.contains("/media/") && !targeted.contains(*n))
        .map(str::to_string)
        .collect()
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
