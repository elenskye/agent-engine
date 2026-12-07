//! 增删行列后备注（旧式批注）跟着走：comments 里每条的 `ref`，VML 里每个备注框的 `x:Row`、`x:Column`
//! （从 0 数）和 `x:Anchor`（八项：左列、偏移、上行、偏移、右列、偏移、下行、偏移）。自己解压、自己读新旧两份，
//! 按整批的行列去向（`Rows`）算：格子被删的备注没了；留下的挪到新格子，框的锚点跟着挪同样的行数（列数）；
//! 一条不剩时 comments 部件、只有备注的 VML、它们的关系和表上的 `legacyDrawing` 都不该还在。
//! 改了备注（`excel_edit` 的 `notes`）的表：先照请求在改之前的格子上加、改、删（字、作者；新框的锚点照 Excel
//! 新建的样子），再挪；新建的部件要在包里、内容类型对，`legacyDrawing` 照先后、前缀声明过；删掉的新式批注连同
//! 对话没了。不调用写入器的函数。

use super::pkg::{Rel, Zip};
use super::{At, Plan, Rows};
use crate::addr::{MAX_COL, MAX_ROW, parse_cell};
use crate::error::{Error, Result};
use crate::xml::attr;
use crate::xml::el::El;
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::HashMap;

/// 一个备注框：(行, 列, 锚点的八项)，都从 0 数。
type Shape = (u32, u32, Vec<i64>);

fn fail<T>() -> Result<T> {
    Err(Error::VerifyFailed)
}

/// 表上 `legacyDrawing` 的关系编号。
fn legacy_id(sheet: &str) -> Result<Option<String>> {
    let mut r = Reader::from_str(sheet);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "legacyDrawing" => {
                return Ok(attr(&e, "id"));
            }
            Ok(Event::Eof) => return Ok(None),
            Err(_) => return fail(),
            _ => {}
        }
    }
}

fn walk<'a>(e: &'a El, name: &str, out: &mut Vec<&'a El>) {
    if e.name == name {
        out.push(e);
    }
    for k in &e.kids {
        walk(k, name, out);
    }
}

/// VML 里的备注框，和除了备注框、布局、框的模板以外还有没有别的东西。
fn note_shapes(xml: &str) -> Result<(Vec<Shape>, bool)> {
    let root = El::parse(xml).ok_or(Error::VerifyFailed)?;
    let mut shapes = vec![];
    let mut others = false;
    for k in &root.kids {
        let note = k.name == "shape"
            && k.all("ClientData")
                .any(|c| c.attr("ObjectType") == Some("Note"));
        if !note {
            others |= !matches!(k.name.as_str(), "shapelayout" | "shapetype");
            continue;
        }
        let data = k
            .all("ClientData")
            .find(|c| c.attr("ObjectType") == Some("Note"))
            .ok_or(Error::VerifyFailed)?;
        let number = |name: &str| -> Result<u32> {
            data.kid(name)
                .and_then(|e| e.text.trim().parse().ok())
                .ok_or(Error::VerifyFailed)
        };
        let anchor: Vec<i64> = match data.kid("Anchor") {
            Some(a) => a
                .text
                .split(',')
                .map(|t| t.trim().parse().map_err(|_| Error::VerifyFailed))
                .collect::<Result<_>>()?,
            None => vec![],
        };
        shapes.push((number("Row")?, number("Column")?, anchor));
    }
    Ok((shapes, others))
}

/// 一个号（从 1 数）改完以后的位置；被删交 `None`。
fn place(lines: Option<&Rows>, n: u32) -> Option<u32> {
    lines.map_or(Some(n), |l| l.place(At::Old(n)))
}

/// 一张表的备注部件：comments 的关系、VML 的关系（表上 `legacyDrawing` 指着的）。
fn parts(z: &Zip<'_>, sheet_part: &str) -> Result<(Option<Rel>, Option<Rel>, Option<String>)> {
    let rels = z.rels(sheet_part)?;
    let xml = z.text(sheet_part)?.ok_or(Error::VerifyFailed)?;
    let id = legacy_id(&xml)?;
    let comments = rels.iter().find(|r| r.kind == "comments").cloned();
    let vml = id
        .as_ref()
        .and_then(|id| rels.iter().find(|r| &r.id == id).cloned());
    Ok((comments, vml, id))
}

/// 一条备注：(列, 行, 字, 作者)。
type Note = (u32, u32, String, String);

/// `_xHHHH_` 写法换回字。
fn ooxml_text(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '_'
            && chars.get(i + 1) == Some(&'x')
            && chars.get(i + 6) == Some(&'_')
            && chars[i + 2..i + 6].iter().all(char::is_ascii_hexdigit)
        {
            let hex: String = chars[i + 2..i + 6].iter().collect();
            if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                out.push(c);
                i += 7;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// 备注的字：`<text>` 里所有 `<t>` 连起来，注音（`rPh`）不算。
fn note_text(e: &El, out: &mut String) {
    for k in &e.kids {
        match k.name.as_str() {
            "t" => out.push_str(&ooxml_text(&k.text)),
            "rPh" | "phoneticPr" => {}
            _ => note_text(k, out),
        }
    }
}

/// comments 部件里的每条备注。
fn comment_notes(xml: &str) -> Result<Vec<Note>> {
    let root = El::parse(xml).ok_or(Error::VerifyFailed)?;
    let authors: Vec<String> = root
        .kid("authors")
        .map(|a| a.all("author").map(|x| ooxml_text(&x.text)).collect())
        .unwrap_or_default();
    let mut all = vec![];
    walk(&root, "comment", &mut all);
    all.iter()
        .map(|c| {
            let (col, row) = c
                .attr("ref")
                .and_then(parse_cell)
                .ok_or(Error::VerifyFailed)?;
            let author = c
                .attr("authorId")
                .and_then(|a| a.parse::<usize>().ok())
                .and_then(|k| authors.get(k).cloned())
                .unwrap_or_default();
            let mut text = String::new();
            if let Some(t) = c.kid("text") {
                note_text(t, &mut text);
            }
            Ok((col, row, text, author))
        })
        .collect()
}

/// 新备注框的锚点（照 Excel 新建的样子）：右边一列起、三列宽，上面一行起、四行高。`col`、`row` 从 0 数。
fn fresh_anchor(col: u32, row: u32) -> Vec<i64> {
    let (c, r) = (col as i64, row as i64);
    let (max_c, max_r) = (MAX_COL as i64 - 1, MAX_ROW as i64 - 1);
    let top = (r - 1).max(0);
    vec![
        (c + 1).min(max_c),
        15,
        top,
        if r == 0 { 2 } else { 10 },
        (c + 3).min(max_c),
        15,
        (top + 4).min(max_r),
        4,
    ]
}

/// 新式批注部件里的格子。
fn thread_cells(xml: &str) -> Result<Vec<(u32, u32)>> {
    let root = El::parse(xml).ok_or(Error::VerifyFailed)?;
    let mut all = vec![];
    walk(&root, "threadedComment", &mut all);
    let mut out: Vec<(u32, u32)> = all
        .iter()
        .map(|c| {
            c.attr("ref")
                .and_then(parse_cell)
                .ok_or(Error::VerifyFailed)
        })
        .collect::<Result<_>>()?;
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// (键, 值) 的几对。
type Pairs = Vec<(String, String)>;

/// 内容类型：(Default 扩展名 → 类型, Override 部件 → 类型)。
fn content_types(z: &Zip<'_>) -> Result<(Pairs, Pairs)> {
    let root = El::parse(&z.text("[Content_Types].xml")?.ok_or(Error::VerifyFailed)?)
        .ok_or(Error::VerifyFailed)?;
    let pick = |name: &str, key: &str| -> Vec<(String, String)> {
        root.all(name)
            .filter_map(|d| {
                Some((
                    d.attr(key)?.trim_start_matches('/').to_lowercase(),
                    d.attr("ContentType")?.to_string(),
                ))
            })
            .collect()
    };
    Ok((pick("Default", "Extension"), pick("Override", "PartName")))
}

const COMMENTS_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.comments+xml";
const VML_TYPE: &str = "application/vnd.openxmlformats-officedocument.vmlDrawing";

/// 部件在包里，内容类型是 `ct`（Override 或按扩展名的 Default）。
fn typed_part(z: &Zip<'_>, part: &str, ct: &str) -> Result<()> {
    if z.name(part).is_none() {
        return fail();
    }
    let (defaults, overrides) = content_types(z)?;
    let low = part.to_lowercase();
    let got = overrides
        .iter()
        .find(|(p, _)| *p == low)
        .or_else(|| {
            let ext = low.rsplit_once('.').map(|(_, e)| e.to_string())?;
            defaults.iter().find(|(e, _)| *e == ext)
        })
        .map(|(_, t)| t.as_str());
    if got != Some(ct) {
        return fail();
    }
    // 去掉的备注部件不该还在内容类型里。
    if overrides
        .iter()
        .any(|(p, t)| t == COMMENTS_TYPE && z.name(p).is_none())
    {
        return fail();
    }
    Ok(())
}

/// 绘图里所有形状的编号（`_x0000_sN` 的 N）和 `o:idmap` 的块号。
fn ids_and_blocks(xml: &str) -> Result<(Vec<u32>, Vec<u32>)> {
    let root = El::parse(xml).ok_or(Error::VerifyFailed)?;
    let mut shapes = vec![];
    walk(&root, "shape", &mut shapes);
    let ids = shapes
        .iter()
        .filter_map(|s| s.attr("id")?.strip_prefix("_x0000_s")?.parse().ok())
        .collect();
    let mut maps = vec![];
    walk(&root, "idmap", &mut maps);
    let blocks = maps
        .first()
        .and_then(|m| m.attr("data"))
        .map(|d| d.split(',').filter_map(|x| x.trim().parse().ok()).collect())
        .unwrap_or_default();
    Ok((ids, blocks))
}

/// 新加的框：编号落在这份绘图自己的 idmap 块里（块号 n 管 `n*1024+1` 到 `n*1024+1023`）、不和别的形状重号；
/// 新用的块号包里别的 VML 没用过。
fn new_ids_in_blocks(
    old_vml: Option<&str>,
    new_vml: &str,
    target: &str,
    new: &Zip<'_>,
) -> Result<()> {
    let (old_ids, old_blocks) = match old_vml {
        Some(x) => ids_and_blocks(x)?,
        None => (vec![], vec![]),
    };
    let (ids, blocks) = ids_and_blocks(new_vml)?;
    let mut count: HashMap<u32, i64> = HashMap::new();
    for id in &ids {
        *count.entry(*id).or_default() += 1;
    }
    for id in &old_ids {
        *count.entry(*id).or_default() -= 1;
    }
    // 比原来多出来的编号就是新框的：得在块里，而且整份里只有这一个。
    for (id, more) in count {
        if more > 0
            && (more > 1
                || id % 1024 == 0
                || !blocks.contains(&(id / 1024))
                || old_ids.contains(&id))
        {
            return fail();
        }
    }
    let fresh: Vec<u32> = blocks
        .iter()
        .copied()
        .filter(|b| !old_blocks.contains(b))
        .collect();
    if fresh.is_empty() {
        return Ok(());
    }
    for name in new
        .names
        .iter()
        .filter(|n| n.to_ascii_lowercase().ends_with(".vml") && !n.eq_ignore_ascii_case(target))
    {
        let Some(xml) = new.text(name)? else { continue };
        let (_, theirs) = ids_and_blocks(&xml)?;
        if theirs.iter().any(|b| fresh.contains(b)) {
            return fail();
        }
    }
    Ok(())
}

/// 新式批注的关系和它的格子。
type Thread = (Rel, Vec<(u32, u32)>);

/// 一张表这一批的备注改动：(列, 行, 字, 作者)。
type NoteEdit<'r> = (u32, u32, &'r str, Option<&'r str>);

/// 比每张有增删行列或改了备注的表上的备注。
pub(super) fn compare_notes(
    old: &Zip<'_>,
    new: &Zip<'_>,
    sheets: &[(String, Option<String>, Option<String>)],
    plan: &Plan<'_>,
    request: &crate::edit::Edit,
) -> Result<()> {
    for (name, a, b) in sheets {
        let (rows, cols) = (plan.rows(name), plan.cols(name));
        let edits: Vec<NoteEdit<'_>> = request
            .notes
            .iter()
            .filter(|n| super::tail::named(&n.sheet, name, sheets.len()))
            .map(|n| {
                let (col, row) = parse_cell(&n.cell).ok_or(Error::VerifyFailed)?;
                let author = n.author.as_deref().map(str::trim).filter(|a| !a.is_empty());
                Ok((col, row, n.text.as_str(), author))
            })
            .collect::<Result<_>>()?;
        if rows.is_none() && cols.is_none() && edits.is_empty() {
            continue;
        }
        let (Some(a), Some(b)) = (a, b) else { continue };
        let (old_comments, old_vml, _) = parts(old, a)?;
        if old_comments.is_none() && old_vml.is_none() && edits.iter().all(|e| e.2.is_empty()) {
            continue;
        }
        let (new_comments, new_vml, new_id) = parts(new, b)?;
        if !edits.is_empty() {
            super::links::well_formed(&new.text(b)?.ok_or(Error::VerifyFailed)?)?;
        }
        // comments：先照请求改（按改之前的格子），再挪到新格子，被删的没了。
        let was = match &old_comments {
            Some(c) => comment_notes(&old.text(&c.target)?.ok_or(Error::VerifyFailed)?)?,
            None => vec![],
        };
        let had = !was.is_empty();
        let mut want = was;
        for &(col, row, text, author) in &edits {
            let at = want.iter().position(|n| (n.0, n.1) == (col, row));
            match (text.is_empty(), at) {
                (true, Some(k)) => {
                    want.remove(k);
                }
                (true, None) => {}
                (false, Some(k)) => {
                    want[k].2 = text.to_string();
                    if let Some(x) = author {
                        want[k].3 = x.to_string();
                    }
                }
                (false, None) => {
                    want.push((col, row, text.to_string(), author.unwrap_or("").into()))
                }
            }
        }
        let mut want: Vec<Note> = want
            .into_iter()
            .filter_map(|(col, row, t, by)| Some((place(cols, col)?, place(rows, row)?, t, by)))
            .collect();
        want.sort();
        let none_left = want.is_empty();
        if none_left {
            let target = old_comments.as_ref().map(|c| c.target.as_str());
            if new_comments.is_some() || target.is_some_and(|t| new.name(t).is_some()) {
                return fail();
            }
        } else {
            let Some(n) = &new_comments else {
                return fail();
            };
            let mut got = comment_notes(&new.text(&n.target)?.ok_or(Error::VerifyFailed)?)?;
            got.sort();
            if got != want || got.iter().any(|g| g.0 > MAX_COL || g.1 > MAX_ROW) {
                return fail();
            }
            if old_comments.is_none() {
                typed_part(new, &n.target, COMMENTS_TYPE)?;
            }
        }
        // VML：照请求删框、加框（新框照 Excel 的锚点），再跟着行列挪，锚点挪同样的距离；只有备注的 VML
        // 备注没了就整个去掉。
        let (was, others) = match &old_vml {
            Some(v) => note_shapes(&old.text(&v.target)?.ok_or(Error::VerifyFailed)?)?,
            None => (vec![], false),
        };
        let shapes_had = !was.is_empty();
        let mut shapes = was;
        for &(col, row, text, _) in &edits {
            let (r0, c0) = (row - 1, col - 1);
            let at = shapes.iter().position(|s| (s.0, s.1) == (r0, c0));
            match (text.is_empty(), at) {
                (true, Some(k)) => {
                    shapes.remove(k);
                }
                (false, None) => shapes.push((r0, c0, fresh_anchor(c0, r0))),
                _ => {}
            }
        }
        let mut shapes: Vec<Shape> = shapes
            .into_iter()
            .filter_map(|(row, col, anchor)| {
                let new_row = place(rows, row + 1)? - 1;
                let new_col = place(cols, col + 1)? - 1;
                let (dr, dc) = (new_row as i64 - row as i64, new_col as i64 - col as i64);
                let anchor = anchor
                    .iter()
                    .enumerate()
                    .map(|(i, &n)| match i {
                        2 | 6 => (n + dr).clamp(0, MAX_ROW as i64 - 1),
                        0 | 4 => (n + dc).clamp(0, MAX_COL as i64 - 1),
                        _ => n,
                    })
                    .collect();
                Some((new_row, new_col, anchor))
            })
            .collect();
        shapes.sort();
        let touched = had || shapes_had || !edits.is_empty();
        if shapes.is_empty() && !others && none_left && touched {
            let target = old_vml.as_ref().map(|v| v.target.as_str());
            if new_vml.is_some()
                || new_id.is_some()
                || target.is_some_and(|t| new.name(t).is_some())
            {
                return fail();
            }
        } else if old_vml.is_some() || !shapes.is_empty() {
            let Some(n) = &new_vml else {
                return fail();
            };
            let new_xml = new.text(&n.target)?.ok_or(Error::VerifyFailed)?;
            let (mut got, _) = note_shapes(&new_xml)?;
            got.sort();
            if got != shapes {
                return fail();
            }
            if edits.iter().any(|e| !e.2.is_empty()) {
                let old_xml = match &old_vml {
                    Some(v) => old.text(&v.target)?,
                    None => None,
                };
                new_ids_in_blocks(old_xml.as_deref(), &new_xml, &n.target, new)?;
            }
            if old_vml.is_none() {
                typed_part(new, &n.target, VML_TYPE)?;
            }
        }
        // 新式批注：删掉的格子连同对话没了，删光了部件和关系也不在。
        let threads = |z: &Zip<'_>, part: &str| -> Result<Option<Thread>> {
            let Some(rel) = z
                .rels(part)?
                .into_iter()
                .find(|r| r.kind == "threadedComment")
            else {
                return Ok(None);
            };
            let cells = thread_cells(&z.text(&rel.target)?.ok_or(Error::VerifyFailed)?)?;
            Ok(Some((rel, cells)))
        };
        if let Some((rel, cells)) = threads(old, a)? {
            let gone: Vec<(u32, u32)> = edits
                .iter()
                .filter(|e| e.2.is_empty())
                .map(|e| (e.0, e.1))
                .collect();
            let left: Vec<(u32, u32)> = cells.into_iter().filter(|c| !gone.contains(c)).collect();
            match threads(new, b)? {
                None if left.is_empty() && new.name(&rel.target).is_none() => {}
                Some((_, got)) if !left.is_empty() && got == left => {}
                _ => return fail(),
            }
        }
    }
    Ok(())
}
