//! 超链接（`excel_edit` 的 `links`）和表上新加的元素：自己读新旧两份工作表 XML 和表的关系（含外部的），
//! 按请求算出每张改过超链接的表上该有哪些超链接（格子、网址、文件里的位置、提示、显示的字），整批的行列去向
//! 照挪，逐条比；外部网址的关系要是 `TargetMode="External"`、类型是 hyperlink、目标就是网址，没人用的超链接
//! 关系不该多出来。表上的直属元素要照 CT_Worksheet 的先后，`r:id` 的前缀要在根元素上声明。不调用写入器的函数。

use super::pkg::{Zip, join, rels_name};
use super::{Plan, Rows, Where, moved};
use crate::addr::{Area, parse_cell};
use crate::error::{Error, Result};
use crate::xml::{WORKSHEET_ORDER, attr};
use quick_xml::Reader;
use quick_xml::events::Event;

const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn fail<T>() -> Result<T> {
    Err(Error::VerifyFailed)
}

/// 一条关系：编号、类型全文、目标（内部的解成包里的路径，外部的照原样）、是不是外部的。
#[derive(Debug, Clone)]
pub(super) struct AnyRel {
    pub id: String,
    pub ty: String,
    pub target: String,
    pub external: bool,
}

/// 部件的全部关系（含外部的）。
pub(super) fn all_rels(z: &Zip<'_>, part: &str) -> Result<Vec<AnyRel>> {
    let Some(xml) = z.text(&rels_name(part))? else {
        return Ok(vec![]);
    };
    let base = part.rsplit_once('/').map_or("", |(d, _)| d);
    let mut out = vec![];
    let mut r = Reader::from_str(&xml);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "Relationship" => {
                let external = attr(&e, "TargetMode").as_deref() == Some("External");
                if let (Some(id), Some(ty), Some(target)) =
                    (attr(&e, "Id"), attr(&e, "Type"), attr(&e, "Target"))
                {
                    let target = if external {
                        target
                    } else {
                        join(base, &target)
                    };
                    out.push(AnyRel {
                        id,
                        ty,
                        target,
                        external,
                    });
                }
            }
            Ok(Event::Eof) => return Ok(out),
            Err(_) => return fail(),
            _ => {}
        }
    }
}

/// 表上的一个超链接：范围、`r:id`、位置、提示、显示的字。
#[derive(Debug, Clone, PartialEq)]
struct Raw {
    area: (u32, u32, u32, u32),
    rid: Option<String>,
    location: Option<String>,
    tip: Option<String>,
    display: Option<String>,
}

fn raw_links(xml: &str) -> Result<Vec<Raw>> {
    let mut out = vec![];
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "hyperlink" => {
                let at = attr(&e, "ref").unwrap_or_default();
                let area = Area::parse(&at.to_ascii_uppercase().replace('$', ""))
                    .ok_or(Error::VerifyFailed)?
                    .bounds();
                out.push(Raw {
                    area,
                    rid: attr(&e, "id"),
                    location: attr(&e, "location"),
                    tip: attr(&e, "tooltip"),
                    display: attr(&e, "display"),
                });
            }
            Ok(Event::Eof) => return Ok(out),
            Err(_) => return fail(),
            _ => {}
        }
    }
}

/// 一个超链接比的是这些：范围、网址、位置（规范化后）、提示、显示的字。
type Link = (
    (u32, u32, u32, u32),
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// 位置的比法：`表!A1` 的表名去掉引号、不分大小写，格子大写、去掉 `$`；定义的名称不分大小写。
fn location_key(s: &str) -> String {
    match s.trim().rsplit_once('!') {
        Some((sheet, at)) => {
            let sheet = sheet.trim();
            let sheet = sheet
                .strip_prefix('\'')
                .and_then(|x| x.strip_suffix('\''))
                .map_or_else(|| sheet.to_string(), |x| x.replace("''", "'"));
            format!(
                "{}!{}",
                sheet.to_lowercase(),
                at.trim().to_ascii_uppercase().replace('$', "")
            )
        }
        None => s.trim().to_lowercase(),
    }
}

/// 位置换成一定带引号的 `'表'!A1`（行列去向按这个换算），定义的名称照旧。
fn canonical(s: &str) -> String {
    match s.trim().rsplit_once('!') {
        Some((sheet, at)) => {
            let sheet = sheet.trim();
            let name = sheet
                .strip_prefix('\'')
                .and_then(|x| x.strip_suffix('\''))
                .map_or_else(|| sheet.to_string(), |x| x.replace("''", "'"));
            format!("'{}'!{}", name.replace('\'', "''"), at.trim())
        }
        None => s.trim().to_string(),
    }
}

fn links_with_urls(
    raw: Vec<Raw>,
    rels: &[AnyRel],
    loc: impl Fn(&str) -> String,
) -> Result<Vec<Link>> {
    raw.into_iter()
        .map(|l| {
            let url = match &l.rid {
                None => None,
                Some(id) => {
                    let rel = rels
                        .iter()
                        .find(|r| &r.id == id)
                        .ok_or(Error::VerifyFailed)?;
                    rel.external.then(|| rel.target.clone())
                }
            };
            Ok((
                l.area,
                url,
                l.location.as_deref().map(&loc),
                l.tip,
                l.display,
            ))
        })
        .collect()
}

/// 一张改过超链接的表：照请求和行列去向算出该有的超链接，和新文件里的比；关系也要对。
pub(super) fn check(
    old: &Zip<'_>,
    new: &Zip<'_>,
    (name, a, b): (&str, &str, &str),
    edits: &[&crate::edit::LinkEdit],
    plan: &Plan<'_>,
) -> Result<()> {
    let (old_xml, new_xml) = (
        old.text(a)?.ok_or(Error::VerifyFailed)?,
        new.text(b)?.ok_or(Error::VerifyFailed)?,
    );
    let (old_rels, new_rels) = (all_rels(old, a)?, all_rels(new, b)?);
    let old_raw = raw_links(&old_xml)?;
    let old_used: Vec<String> = old_raw.iter().filter_map(|l| l.rid.clone()).collect();
    let mut want = links_with_urls(old_raw, &old_rels, canonical)?;
    for e in edits {
        let (col, row) = parse_cell(&e.cell).ok_or(Error::VerifyFailed)?;
        let here = (col, row, col, row);
        let at = want.iter().position(|l| l.0 == here);
        let url = e.url.as_deref().map(str::trim);
        if url == Some("") {
            if let Some(k) = at {
                want.remove(k);
            }
            continue;
        }
        let location =
            e.to.as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(canonical);
        let link = (
            here,
            url.map(encoded),
            location,
            e.tip.clone().filter(|t| !t.is_empty()),
            e.text.clone().filter(|t| !t.is_empty()),
        );
        match at {
            Some(k) => want[k] = link,
            None => want.push(link),
        }
    }
    // 整批的行列去向。
    let (rows, cols) = (plan.rows(name), plan.cols(name));
    let ends = |lines: Option<&Rows>, a: u32, b: u32| match lines {
        None => Some((a, b)),
        Some(l) => {
            let line = super::Line {
                lines: l,
                own: None,
                at: None,
            };
            super::span(line, false, false, a, b)
        }
    };
    let here = Where {
        here: Some(name),
        at: None,
        at_col: None,
        own: None,
        own_col: None,
        grow: false,
    };
    let mut want: Vec<Link> = want
        .into_iter()
        .filter_map(|(area, url, loc, tip, display)| {
            let (r1, r2) = ends(rows, area.1, area.3)?;
            let (c1, c2) = ends(cols, area.0, area.2)?;
            // 改列名时位置里的结构化引用跟着改
            let loc =
                loc.map(|l| location_key(&plan.renamed(moved(&l, plan, &here), Some(name), None)));
            Some(((c1, r1, c2, r2), url, loc, tip, display))
        })
        .collect();
    let new_raw = raw_links(&new_xml)?;
    // 外部网址的关系：类型是 hyperlink、外部的。
    for l in &new_raw {
        if let Some(id) = &l.rid {
            let rel = new_rels
                .iter()
                .find(|r| &r.id == id)
                .ok_or(Error::VerifyFailed)?;
            if !rel.ty.ends_with("/hyperlink") || !rel.external {
                return fail();
            }
        }
    }
    // 没人用的超链接关系：只许是原来就没人用的。
    let new_used: Vec<&String> = new_raw.iter().filter_map(|l| l.rid.as_ref()).collect();
    for rel in new_rels.iter().filter(|r| r.ty.ends_with("/hyperlink")) {
        if !new_used.contains(&&rel.id)
            && !(old_rels.iter().any(|o| o.id == rel.id) && !old_used.contains(&rel.id))
        {
            return fail();
        }
    }
    let mut got = links_with_urls(new_raw, &new_rels, location_key)?;
    want.sort_by_key(|x| x.0);
    got.sort_by_key(|x| x.0);
    if want != got {
        return fail();
    }
    Ok(())
}

/// 表 XML 的直属元素照 CT_Worksheet 的先后；带 `id` 的 `hyperlink`、`legacyDrawing` 用的前缀在根元素上声明过。
pub(super) fn well_formed(xml: &str) -> Result<()> {
    let mut r = Reader::from_str(xml);
    let mut depth = 0usize;
    let mut declared: Vec<String> = vec![];
    let mut last = 0usize;
    loop {
        let ev = r.read_event();
        let (e, empty) = match &ev {
            Ok(Event::Start(e)) => (e, false),
            Ok(Event::Empty(e)) => (e, true),
            Ok(Event::End(_)) => {
                depth = depth.saturating_sub(1);
                continue;
            }
            Ok(Event::Eof) => return Ok(()),
            Err(_) => return fail(),
            _ => continue,
        };
        let local = AsRef::<str>::as_ref(&e.local_name()).to_string();
        if depth == 0 {
            for a in e.attributes().flatten() {
                let key = AsRef::<str>::as_ref(&a.key).to_string();
                if let Some(p) = key.strip_prefix("xmlns:")
                    && a.value.as_ref() == REL_NS
                {
                    declared.push(p.to_string());
                }
            }
        }
        if depth == 1
            && let Some(k) = WORKSHEET_ORDER.iter().position(|n| *n == local)
        {
            if k < last {
                return fail();
            }
            last = k;
        }
        if matches!(local.as_str(), "hyperlink" | "legacyDrawing") {
            for a in e.attributes().flatten() {
                let key = AsRef::<str>::as_ref(&a.key).to_string();
                if let Some((p, "id")) = key.split_once(':')
                    && !declared.iter().any(|d| d == p)
                {
                    return fail();
                }
            }
        }
        if !empty {
            depth += 1;
        }
    }
}

/// 排过序的表上不该还有排序状态（表上的、筛选里的）。
pub(super) fn no_sort_state(xml: &str) -> Result<()> {
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "sortState" => {
                return fail();
            }
            Ok(Event::Eof) => return Ok(()),
            Err(_) => return fail(),
            _ => {}
        }
    }
}

/// 网址照 URI 的规矩编码后的样子（核对自己算）：字母数字、`-._~`、保留字符（方括号除外）和已有的
/// `%` 加两位十六进制照留，别的字按 UTF-8 每个字节写成 `%XX`（大写）。
fn encoded(url: &str) -> String {
    const KEEP: &str = "-._~:/?#@!$&'()*+,;=";
    let chars: Vec<char> = url.chars().collect();
    let mut out = String::new();
    let mut k = 0;
    while k < chars.len() {
        let c = chars[k];
        let hex = |j: usize| chars.get(j).is_some_and(|x| x.is_ascii_hexdigit());
        if c == '%' && hex(k + 1) && hex(k + 2) {
            out.extend(&chars[k..k + 3]);
            k += 3;
            continue;
        }
        if c.is_ascii_alphanumeric() || KEEP.contains(c) {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push('%');
                out.push_str(&format!("{b:02X}"));
            }
        }
        k += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locations_compare_loosely() {
        assert_eq!(location_key("'预算 表'!$b$6"), location_key("预算 表!B6"));
        assert_eq!(location_key("合计格"), "合计格");
    }
}
