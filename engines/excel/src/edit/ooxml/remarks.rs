//! 写备注（`excel_edit` 的 `notes`，旧式批注）：comments 部件里加、改、删一条，VML 里加、删对应的备注框；
//! 表上没有备注时新建 `xl/commentsN.xml`、`xl/drawings/vmlDrawingN.vml`，登记表的关系、内容类型，表尾按
//! CT_Worksheet 的先后加 `<legacyDrawing r:id>`。新式批注（threadedComments）的格子只能删：连同对话和 Excel
//! 写的旧式占位一起删，对话删光时去掉它的部件、关系和内容类型。改的是 `NoteFollow` 里的部件，同一批的增删行列
//! 再挪改过的；一条不剩时由 `NoteFollow::finish` 去掉部件。
use super::legacy::{Doc, Follower, NoteFollow, note_shapes};
use super::parts::{COMMENTS_CT, COMMENTS_REL, Parts, VML_REL, rel_prefix, tail_with};
use super::*;
use crate::xml::patch::{El as Node, Patches, parse};

const MAIN_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const V_NS: &str = "urn:schemas-microsoft-com:vml";
const O_NS: &str = "urn:schemas-microsoft-com:office:office";
const X_NS: &str = "urn:schemas-microsoft-com:office:excel";

fn unreadable() -> String {
    "备注的部件读不懂".into()
}

/// 新的 comments 部件。
fn new_comments() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<comments xmlns=\"{MAIN_NS}\"><authors></authors><commentList></commentList></comments>"
    )
}

/// 新的 VML（布局和备注框的模板，还没有框）。`idmap` 是这份绘图的编号（框的编号从 `idmap * 1024 + 1` 起）。
fn new_vml(idmap: u32) -> String {
    format!(
        "<xml xmlns:v=\"{V_NS}\" xmlns:o=\"{O_NS}\" xmlns:x=\"{X_NS}\"><o:shapelayout v:ext=\"edit\"><o:idmap v:ext=\"edit\" data=\"{idmap}\"/></o:shapelayout>{}</xml>",
        shape_type("v:", "o:")
    )
}

fn shape_type(v: &str, o: &str) -> String {
    format!(
        "<{v}shapetype id=\"_x0000_t202\" coordsize=\"21600,21600\" {o}spt=\"202\" path=\"m,l,21600r21600,l21600,xe\"><{v}stroke joinstyle=\"miter\"/><{v}path gradientshapeok=\"t\" {o}connecttype=\"rect\"/></{v}shapetype>"
    )
}

/// 备注框的锚点（照 Excel 新建的样子）：从格子右边一列、上面一行起，三列宽、四行高。`col`、`row` 从 1 数。
pub(super) fn new_anchor(col: u32, row: u32) -> String {
    let (c0, r0) = (col - 1, row - 1);
    let left = (c0 + 1).min(MAX_COL - 1);
    let right = (c0 + 3).min(MAX_COL - 1);
    let top = r0.saturating_sub(1);
    let off = if r0 == 0 { 2 } else { 10 };
    let bottom = (top + 4).min(MAX_ROW - 1);
    format!("{left}, 15, {top}, {off}, {right}, 15, {bottom}, 4")
}

/// 一条备注的改动：(格子, 字（`None` 删掉）, 作者)。
type Change<'a> = ((u32, u32), Option<&'a str>, Option<&'a str>);

/// comments 里一次改完一张表的备注（解析一次、补丁一次）：字为 `None` 删掉这格的；给了就加或换内容，`author`
/// 给了就换作者（新加的没给作者记成空作者）。同一格一批里只有一条（批里已经拦了）。
fn comments_edit(xml: &str, edits: &[Change<'_>]) -> Result<String, String> {
    let root = parse(xml).ok_or_else(unreadable)?;
    let p = root.prefix().to_string();
    let mut found: HashMap<(u32, u32), &Node> = HashMap::new();
    if let Some(l) = root.child("commentList") {
        for c in l.kids("comment") {
            if let Some(at) = c.attr("ref").and_then(parse_addr) {
                found.entry(at).or_insert(c);
            }
        }
    }
    let mut names: Vec<String> = root
        .child("authors")
        .map(|a| a.kids("author").map(|x| x.text(xml)).collect())
        .unwrap_or_default();
    let known = names.len();
    let mut patches = Patches::default();
    let mut added = String::new();
    for &(at, text, author) in edits {
        let old = found.get(&at).copied();
        let Some(text) = text else {
            if let Some(c) = old {
                patches.put(c.start, c.end, "");
            }
            continue;
        };
        // 作者的编号：已有的照用，没有就加在作者表末尾。改已有的一条又没给作者时不动。
        let author_id = if old.is_some() && author.is_none() {
            None
        } else {
            let want = author.unwrap_or("");
            Some(match names.iter().position(|n| n == want) {
                Some(k) => k,
                None => {
                    names.push(want.to_string());
                    names.len() - 1
                }
            })
        };
        let body = format!(
            "<{p}text><{p}t xml:space=\"preserve\">{}</{p}t></{p}text>",
            esc(&ooxml_escape(text))
        );
        match old {
            Some(c) => {
                if let Some(id) = author_id {
                    let tag = c.tag(xml);
                    match attribute_value(tag, "authorId") {
                        Some((a, b)) => patches.put(c.start + a, c.start + b, id.to_string()),
                        None => return Err(unreadable()),
                    }
                }
                match c.child("text") {
                    Some(t) => patches.put(t.start, t.end, body),
                    None if c.empty => return Err(unreadable()),
                    None => patches.put(c.inner, c.inner, body),
                }
            }
            None => added.push_str(&format!(
                "<{p}comment ref=\"{}\" authorId=\"{}\" shapeId=\"0\">{body}</{p}comment>",
                cell_name(at.0, at.1),
                author_id.unwrap_or(0)
            )),
        }
    }
    if names.len() > known {
        let entries: String = names[known..]
            .iter()
            .map(|n| format!("<{p}author>{}</{p}author>", esc(&ooxml_escape(n))))
            .collect();
        match root.child("authors") {
            Some(a) if a.empty => patches.put(
                a.start,
                a.end,
                format!("<{p}authors>{entries}</{p}authors>"),
            ),
            Some(a) => patches.put(a.inner_end, a.inner_end, entries),
            None => patches.put(
                root.inner,
                root.inner,
                format!("<{p}authors>{entries}</{p}authors>"),
            ),
        }
    }
    if !added.is_empty() {
        match root.child("commentList") {
            Some(l) if l.empty => patches.put(
                l.start,
                l.end,
                format!("<{p}commentList>{added}</{p}commentList>"),
            ),
            Some(l) => patches.put(l.inner_end, l.inner_end, added),
            None => patches.put(
                root.inner_end,
                root.inner_end,
                format!("<{p}commentList>{added}</{p}commentList>"),
            ),
        }
    }
    patches.apply(xml).ok_or_else(unreadable)
}

/// 备注框所在的格子（`x:Row`、`x:Column` 从 0 数，交回的从 1 数）。
fn shape_cell(xml: &str, s: &Node) -> Option<(u32, u32)> {
    let data = s
        .kids("ClientData")
        .find(|c| c.attr("ObjectType") == Some("Note"))?;
    let n = |k: &str| {
        data.child(k)
            .and_then(|e| xml[e.inner..e.inner_end].trim().parse::<u32>().ok())
    };
    Some((n("Column")? + 1, n("Row")? + 1))
}

/// 这份绘图的形状编号块：`o:idmap` 的 `data` 里每个数 n 管 `n*1024+1` 到 `n*1024+1023`。
pub(super) const IDMAP_BLOCK: u32 = 1024;

/// VML 里一次加框、去框（`edits` 是 (格子, 加不加)；已有就不再加，没有就不用去）。新框的编号照 `o:idmap` 的块取
/// 空着的；块都满了从 `next_idmap` 拿一个包里没用过的号加进 `data`。
fn vml_edit(
    xml: &str,
    edits: &[((u32, u32), bool)],
    next_idmap: &mut u32,
) -> Result<String, String> {
    let bad = || "备注的绘图读不懂".to_string();
    let root = parse(xml).ok_or_else(bad)?;
    let notes = note_shapes(&root);
    let z_base = notes.len();
    let mut at_cell: HashMap<(u32, u32), &Node> = HashMap::new();
    for s in &notes {
        if let Some(cell) = shape_cell(xml, s) {
            at_cell.entry(cell).or_insert(s);
        }
    }
    let mut patches = Patches::default();
    let mut adds = vec![];
    for &(cell, add) in edits {
        match (at_cell.get(&cell), add) {
            (Some(s), false) => patches.put(s.start, s.end, ""),
            (None, true) if !adds.contains(&cell) => adds.push(cell),
            _ => {}
        }
    }
    if !adds.is_empty() {
        let v = root.prefix_for(V_NS).ok_or_else(bad)?;
        let o = root.prefix_for(O_NS).ok_or_else(bad)?;
        let x = root.prefix_for(X_NS).ok_or_else(bad)?;
        if root.empty {
            return Err(bad());
        }
        let idmap = root.path(&["shapelayout", "idmap"]).ok_or_else(bad)?;
        let data = idmap.attr("data").unwrap_or("");
        let mut blocks: Vec<u32> = data
            .split(',')
            .filter_map(|d| d.trim().parse::<u32>().ok())
            .collect();
        let had_blocks = blocks.len();
        let mut all = vec![];
        root.all("shape", &mut all);
        let used: std::collections::HashSet<u32> = all
            .iter()
            .filter_map(|s| s.attr("id")?.strip_prefix("_x0000_s")?.parse::<u32>().ok())
            .collect();
        // 从第一块的开头往后找空号；只往前走，不回头。
        let (mut block, mut id) = (0usize, None::<u32>);
        let mut take = |blocks: &mut Vec<u32>| -> u32 {
            loop {
                if block == blocks.len() {
                    blocks.push(*next_idmap);
                    *next_idmap += 1;
                }
                let base = blocks[block] * IDMAP_BLOCK;
                let next = id.map_or(base + 1, |i| i + 1);
                if next >= base + IDMAP_BLOCK {
                    block += 1;
                    id = None;
                    continue;
                }
                id = Some(next);
                if !used.contains(&next) {
                    return next;
                }
            }
        };
        let mut new = String::new();
        if !xml.contains("\"_x0000_t202\"") {
            new.push_str(&shape_type(&v, &o));
        }
        for (k, &(col, row)) in adds.iter().enumerate() {
            let id = take(&mut blocks);
            new.push_str(&format!(
                "<{v}shape id=\"_x0000_s{id}\" type=\"#_x0000_t202\" style=\"position:absolute;margin-left:59.25pt;margin-top:1.5pt;width:108pt;height:59.25pt;z-index:{};visibility:hidden\" fillcolor=\"#ffffe1\" {o}insetmode=\"auto\"><{v}fill color2=\"#ffffe1\"/><{v}shadow on=\"t\" color=\"black\" obscured=\"t\"/><{v}path {o}connecttype=\"none\"/><{v}textbox style=\"mso-direction-alt:auto\"><div style=\"text-align:left\"></div></{v}textbox><{x}ClientData ObjectType=\"Note\"><{x}MoveWithCells/><{x}SizeWithCells/><{x}Anchor>{}</{x}Anchor><{x}AutoFill>False</{x}AutoFill><{x}Row>{}</{x}Row><{x}Column>{}</{x}Column></{x}ClientData></{v}shape>",
                z_base + k + 1,
                new_anchor(col, row),
                row - 1,
                col - 1
            ));
        }
        patches.put(root.inner_end, root.inner_end, new);
        if blocks.len() > had_blocks {
            let joined = blocks
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let tag = idmap.tag(xml);
            match attribute_value(tag, "data") {
                Some((a, b)) => patches.put(idmap.start + a, idmap.start + b, joined),
                None => {
                    let end = idmap.start + tag.len() - if idmap.empty { 2 } else { 1 };
                    patches.put(end, end, format!(" data=\"{joined}\""))
                }
            }
        }
    }
    patches.apply(xml).ok_or_else(bad)
}

/// 包里（和这一批新建的）VML 用到的最大 `o:idmap` 编号。
fn max_idmap(parts: &Parts<'_, '_>) -> Result<u32, Fail> {
    let mut most = 0;
    for name in parts
        .names()
        .into_iter()
        .filter(|n| n.to_ascii_lowercase().ends_with(".vml"))
    {
        let Some(xml) = parts.text(&name)? else {
            continue;
        };
        if let Some(root) = parse(&xml)
            && let Some(data) = root
                .path(&["shapelayout", "idmap"])
                .and_then(|m| m.attr("data"))
        {
            most = data
                .split(',')
                .filter_map(|d| d.trim().parse::<u32>().ok())
                .fold(most, u32::max);
        }
    }
    Ok(most)
}

/// 新式批注：删掉这格的对话（含回复）；删光了去掉部件、表的关系和内容类型。
fn drop_thread(sheet: &Sheet, at: (u32, u32), parts: &mut Parts<'_, '_>) -> Result<(), Fail> {
    let Some((id, path)) = &sheet.note_parts.threaded else {
        return Ok(());
    };
    let Some(xml) = parts.text(path)? else {
        return Ok(());
    };
    let root = parse(&xml).ok_or_else(unreadable)?;
    let all: Vec<&Node> = root.kids("threadedComment").collect();
    let mut patches = Patches::default();
    let mut left = 0;
    for c in &all {
        if c.attr("ref").and_then(parse_addr) == Some(at) {
            patches.put(c.start, c.end, "");
        } else {
            left += 1;
        }
    }
    if left == 0 {
        parts.remove(path);
        parts.drop_rels(&sheet.part, std::slice::from_ref(id))?;
    } else {
        parts.put(path, patches.apply(&xml).ok_or_else(unreadable)?);
    }
    Ok(())
}

/// 写这一批的备注（`Op::Note`），改 `notes` 里的部件；新建的部件、关系、内容类型记进 `parts`。
pub(super) fn write_notes(
    book: &mut Workbook,
    ops: &[Op],
    notes: &mut NoteFollow,
    parts: &mut Parts<'_, '_>,
) -> Result<(), Fail> {
    let mut sheets: Vec<&str> = vec![];
    for op in ops {
        if let Op::Note { sheet, .. } = op
            && !sheets.contains(&sheet.as_str())
        {
            sheets.push(sheet);
        }
    }
    // 这一批要用的下一个 idmap 号（新建的 VML 和块用满了的都从这里拿）。
    let mut next_idmap: Option<u32> = None;
    for name in sheets {
        let i = book.sheet_index(name)?;
        let mine: Vec<(u32, u32, &str, Option<&str>, bool)> = ops
            .iter()
            .filter_map(|op| match op {
                Op::Note {
                    sheet,
                    col,
                    row,
                    text,
                    author,
                    threaded,
                } if sheet == name => {
                    Some((*col, *row, text.as_str(), author.as_deref(), *threaded))
                }
                _ => None,
            })
            .collect();
        let adds = mine.iter().any(|n| !n.2.is_empty());
        for &(col, row, _, _, threaded) in &mine {
            if threaded {
                drop_thread(&book.sheets[i], (col, row), parts)?;
            }
        }
        let k = match notes.0.iter().position(|f| f.sheet == book.sheets[i].name) {
            Some(k) => k,
            None => {
                notes.0.push(Follower {
                    sheet: book.sheets[i].name.clone(),
                    comments: None,
                    vml: None,
                });
                notes.0.len() - 1
            }
        };
        let part = book.sheets[i].part.clone();
        if adds && notes.0[k].comments.is_none() {
            let path = parts.free_name("xl/", "comments", "xml");
            let id = parts.add_rel(&part, COMMENTS_REL, &path, false)?;
            parts.add_type(&path, COMMENTS_CT);
            book.sheets[i].note_parts.comments = Some((id.clone(), path.clone()));
            notes.0[k].comments = Some((
                id,
                Doc {
                    path,
                    xml: new_comments(),
                    changed: true,
                },
            ));
        }
        if adds && notes.0[k].vml.is_none() {
            let next = match next_idmap {
                Some(n) => n,
                None => max_idmap(parts)? + 1,
            };
            next_idmap = Some(next + 1);
            let path = parts.free_name("xl/drawings/", "vmlDrawing", "vml");
            let id = parts.add_rel(&part, VML_REL, &path, false)?;
            parts.want_vml_default();
            let s = &mut book.sheets[i];
            let r = rel_prefix(&mut s.head)?;
            let el = format!("<{}legacyDrawing {r}id=\"{}\"/>", s.pfx, esc_attr(&id));
            s.tail = tail_with(&s.tail, "legacyDrawing", &el)?;
            s.legacy = Some(id.clone());
            s.note_parts.vml = Some((id.clone(), path.clone()));
            s.changed = true;
            notes.0[k].vml = Some((
                id,
                Doc {
                    path,
                    xml: new_vml(next),
                    changed: true,
                },
            ));
        }
        let follower = &mut notes.0[k];
        let changes: Vec<Change<'_>> = mine
            .iter()
            .map(|&(col, row, text, author, _)| {
                ((col, row), (!text.is_empty()).then_some(text), author)
            })
            .collect();
        if let Some((_, doc)) = follower.comments.as_mut() {
            let new = comments_edit(&doc.xml, &changes)?;
            if new != doc.xml {
                doc.xml = new;
                doc.changed = true;
            }
        }
        if let Some((_, doc)) = follower.vml.as_mut() {
            let boxes: Vec<((u32, u32), bool)> = changes
                .iter()
                .map(|(at, text, _)| (*at, text.is_some()))
                .collect();
            if boxes.iter().any(|b| b.1) && next_idmap.is_none() {
                next_idmap = Some(max_idmap(parts)? + 1);
            }
            let mut next = next_idmap.unwrap_or(u32::MAX);
            let new = vml_edit(&doc.xml, &boxes, &mut next)?;
            if next_idmap.is_some() {
                next_idmap = Some(next);
            }
            if new != doc.xml {
                doc.xml = new;
                doc.changed = true;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchors_like_excel() {
        assert_eq!(new_anchor(1, 2), "1, 15, 0, 10, 3, 15, 4, 4");
        assert_eq!(new_anchor(2, 5), "2, 15, 3, 10, 4, 15, 7, 4");
        assert_eq!(new_anchor(1, 1), "1, 15, 0, 2, 3, 15, 4, 4");
    }

    #[test]
    fn comments_add_edit_and_delete() {
        let xml = new_comments();
        let one = comments_edit(&xml, &[((3, 2), Some("满分 100"), Some("编者"))]).unwrap();
        assert!(
            one.contains("<authors><author>编者</author></authors>"),
            "{one}"
        );
        assert!(one.contains("<comment ref=\"C2\" authorId=\"0\" shapeId=\"0\"><text><t xml:space=\"preserve\">满分 100</t></text></comment>"), "{one}");
        let two = comments_edit(&one, &[((1, 1), Some("a<b"), None)]).unwrap();
        assert!(
            two.contains("<author></author>") && two.contains("authorId=\"1\""),
            "{two}"
        );
        assert!(two.contains("a&lt;b"));
        let three = comments_edit(&two, &[((3, 2), Some("改了"), None)]).unwrap();
        assert!(three.contains("ref=\"C2\" authorId=\"0\"") && three.contains(">改了<"));
        let four = comments_edit(&three, &[((3, 2), None, None)]).unwrap();
        assert!(!four.contains("C2") && four.contains("A1"));
        // 一次改几条：一次解析、一次补丁，新作者只加一次。
        let many = comments_edit(
            &xml,
            &[
                ((1, 1), Some("一"), Some("甲")),
                ((1, 2), Some("二"), Some("乙")),
                ((1, 3), Some("三"), Some("甲")),
            ],
        )
        .unwrap();
        assert!(
            many.contains("<authors><author>甲</author><author>乙</author></authors>"),
            "{many}"
        );
        assert_eq!(many.matches("<comment ").count(), 3);
        assert!(many.contains("ref=\"A3\" authorId=\"0\""), "{many}");
    }

    #[test]
    fn vml_boxes_get_new_ids() {
        let mut next = 9;
        let xml = new_vml(3);
        let one = vml_edit(&xml, &[((2, 6), true)], &mut next).unwrap();
        assert!(
            one.contains("_x0000_s3073") && one.contains("<x:Row>5</x:Row><x:Column>1</x:Column>"),
            "{one}"
        );
        let two = vml_edit(&one, &[((1, 1), true)], &mut next).unwrap();
        assert!(two.contains("_x0000_s3074"));
        assert_eq!(vml_edit(&two, &[((2, 6), true)], &mut next).unwrap(), two);
        let three = vml_edit(&two, &[((2, 6), false)], &mut next).unwrap();
        assert!(!three.contains("_x0000_s3073") && three.contains("_x0000_s3074"));
        assert_eq!(next, 9);
    }

    #[test]
    fn full_idmap_blocks_get_a_new_number() {
        // 一块 1023 个号：加 1100 个框，用满第 3 块后从包里没用过的 9 号接着编，`data` 写成「3,9」。
        let mut next = 9;
        let xml = new_vml(3);
        let boxes: Vec<((u32, u32), bool)> = (1..=1100).map(|r| ((1, r), true)).collect();
        let out = vml_edit(&xml, &boxes, &mut next).unwrap();
        assert!(out.contains("data=\"3,9\""), "{}", &out[..300]);
        assert!(out.contains("_x0000_s4095\"") && !out.contains("_x0000_s4096\""));
        assert!(out.contains("_x0000_s9217\""));
        assert_eq!(out.matches("<v:shape ").count(), 1100);
        assert_eq!(next, 10);
    }
}
