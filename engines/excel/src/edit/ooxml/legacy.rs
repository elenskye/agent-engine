//! 备注（旧式批注：`commentsN.xml` + 表上 `legacyDrawing` 指着的 VML）跟着增删行列走：每条备注的 `ref`，
//! VML 里每个备注框的 `x:Row`、`x:Column`（从 0 数）和 `x:Anchor` 的行（列）那几项（跟着备注的格子挪同样
//! 的距离，框的样子不变）。删掉的格子上的备注一起删；一条不剩时去掉 comments 部件、VML（里面没有别的东西时）、
//! 它们的关系、内容类型的 Override 和表上的 `legacyDrawing`。VML 里有表单控件、读不懂的表不能增删行列
//! （`inspect_notes` 记进 `fixed`）；新式批注（threadedComment）在 `parse_sheet` 挡。
//! 第 3 期 part 4 写备注（`notes`）时复用这里的读法：`note_cells`、`vml_kinds`、`note_shapes`。
use super::*;
use crate::xml::patch::{El as Node, Patches, parse};

/// 一张表的备注部件：(关系编号, 包里的路径)。
#[derive(Debug, Clone, Default)]
pub(super) struct NoteParts {
    pub(super) comments: Option<(String, String)>,
    /// 表上 `legacyDrawing` 指着的 VML。
    pub(super) vml: Option<(String, String)>,
    /// 新式批注（threadedComments）的部件和它们所在的格子。
    pub(super) threaded: Option<(String, String)>,
    pub(super) threaded_cells: Vec<(u32, u32)>,
}

/// comments 部件里每条备注的格子 (列, 行)，照文件里的先后；读不懂交 `None`。
pub(super) fn note_cells(xml: &str) -> Option<Vec<(u32, u32)>> {
    let root = parse(xml)?;
    let mut all = vec![];
    root.all("comment", &mut all);
    all.iter()
        .map(|c| c.attr("ref").and_then(parse_addr))
        .collect()
}

/// VML 里每个 `x:ClientData` 的 `ObjectType`（`Note` 是备注，`Checkbox`、`Button`、`Drop` 这些是表单控件）；
/// 读不懂交 `None`。
pub(super) fn vml_kinds(xml: &str) -> Option<Vec<String>> {
    let root = parse(xml)?;
    let mut all = vec![];
    root.all("ClientData", &mut all);
    Some(
        all.iter()
            .map(|c| c.attr("ObjectType").unwrap_or("").to_string())
            .collect(),
    )
}

/// VML 里的备注框：直接带着 `ObjectType="Note"` 的 `x:ClientData` 的 `v:shape`（照先后）。
pub(super) fn note_shapes(root: &Node) -> Vec<&Node> {
    fn walk<'a>(e: &'a Node, out: &mut Vec<&'a Node>) {
        let note = e.local() == "shape"
            && e.kids("ClientData")
                .any(|c| c.attr("ObjectType") == Some("Note"));
        if note {
            out.push(e);
        } else {
            for c in &e.children {
                walk(c, out);
            }
        }
    }
    let mut out = vec![];
    walk(root, &mut out);
    out
}

/// 打开工作簿时看一张表的备注：记下部件和格子；VML 里有表单控件或读不懂时这张表不能增删行列。
pub(super) fn inspect_notes(
    pkg: &Package,
    rels: Option<&str>,
    sheet: &mut Sheet,
) -> Result<(), Fail> {
    let Some(rels) = rels else {
        return Ok(());
    };
    let all = pkg.parse_rels(rels, dir_of(&sheet.part));
    if let Some(c) = all.iter().find(|r| r.is("comments") && !r.external)
        && let Some(xml) = pkg.read(&c.target)?
    {
        match note_cells(&xml) {
            Some(cells) => {
                sheet.notes = cells;
                sheet.note_parts.comments = Some((c.id.clone(), c.target.clone()));
            }
            None => sheet.fixed.push("读不懂的备注"),
        }
    }
    if let Some(t) = all
        .iter()
        .find(|r| r.ty.ends_with("/threadedComment") && !r.external)
        && let Some(xml) = pkg.read(&t.target)?
    {
        let root = parse(&xml);
        let mut found = vec![];
        if let Some(root) = &root {
            root.all("threadedComment", &mut found);
        }
        sheet.note_parts.threaded_cells = found
            .iter()
            .filter_map(|c| c.attr("ref").and_then(parse_addr))
            .collect();
        sheet.note_parts.threaded = Some((t.id.clone(), t.target.clone()));
    }
    let vml = sheet
        .legacy
        .as_ref()
        .and_then(|id| all.iter().find(|r| &r.id == id && !r.external));
    if let Some(v) = vml
        && let Some(xml) = pkg.read(&v.target)?
    {
        match vml_kinds(&xml) {
            Some(kinds) if kinds.iter().all(|k| k == "Note") => {
                sheet.note_parts.vml = Some((v.id.clone(), v.target.clone()));
            }
            Some(_) => sheet.fixed.push("表单控件"),
            None => sheet.fixed.push("读不懂的备注"),
        }
    }
    Ok(())
}

/// 改的过程中的一个部件。
pub(super) struct Doc {
    pub(super) path: String,
    pub(super) xml: String,
    pub(super) changed: bool,
}

/// 一张表的备注部件，跟着这张表的每一步增删改。
pub(super) struct Follower {
    pub(super) sheet: String,
    pub(super) comments: Option<(String, Doc)>,
    pub(super) vml: Option<(String, Doc)>,
}

/// 整个工作簿里有备注的表。写备注（`remarks.rs`）先改这里的部件，增删行列再挪改过的。
pub(super) struct NoteFollow(pub(super) Vec<Follower>);

/// 写出时要做的：改写、删掉的部件，每张表的关系里要去掉的编号。
#[derive(Default)]
pub(super) struct NoteOut {
    pub(super) replaced: Vec<(String, String)>,
    pub(super) removed: Vec<String>,
    /// (工作表部件, 要去掉的关系编号)。
    pub(super) rels: Vec<(String, Vec<String>)>,
}

/// 一个号（行号或列号，从 1 数）这一步以后的去向；被删交 `Ok(None)`，挪出上限交错。
fn moved_number(m: Shift, n: u32) -> Result<Option<u32>, String> {
    match m.one(n) {
        Some(k) if k > m.axis().max() => Err(format!(
            "新增{}会把备注移出 Excel 的{}数上限",
            m.axis().unit(),
            m.axis().unit()
        )),
        other => Ok(other),
    }
}

/// comments 部件这一步以后的样子：`ref` 跟着挪，格子被删的整条去掉。没变交 `None`。
fn moved_comments(xml: &str, m: Shift) -> Result<Option<String>, String> {
    let bad = || "备注的部件读不懂".to_string();
    let root = parse(xml).ok_or_else(bad)?;
    let mut all = vec![];
    root.all("comment", &mut all);
    let mut p = Patches::default();
    for c in all {
        let Some((col, row)) = c.attr("ref").and_then(parse_addr) else {
            return Err(bad());
        };
        let n = match m.axis() {
            Axis::Row => row,
            Axis::Col => col,
        };
        match moved_number(m, n)? {
            None => p.put(c.start, c.end, ""),
            Some(k) if k != n => {
                let at = match m.axis() {
                    Axis::Row => cell_name(col, k),
                    Axis::Col => cell_name(k, row),
                };
                let (a, b) = attribute_value(c.tag(xml), "ref").ok_or_else(bad)?;
                p.put(c.start + a, c.start + b, at);
            }
            Some(_) => {}
        }
    }
    if p.is_empty() {
        return Ok(None);
    }
    p.apply(xml).map(Some).ok_or_else(bad)
}

/// `x:Anchor` 的八项（左列、偏移、上行、偏移、右列、偏移、下行、偏移，从 0 数）里这个方向的两项加 `delta`，
/// 不出 0 到上限；分隔的空白照原样。
fn moved_anchor(text: &str, axis: Axis, delta: i64) -> String {
    let fields: &[usize] = match axis {
        Axis::Row => &[2, 6],
        Axis::Col => &[0, 4],
    };
    text.split(',')
        .enumerate()
        .map(|(i, token)| {
            let value = token.trim();
            match value.parse::<i64>() {
                Ok(n) if fields.contains(&i) => {
                    let lead = &token[..token.len() - token.trim_start().len()];
                    let tail = &token[lead.len() + value.len()..];
                    let n = (n + delta).clamp(0, axis.max() as i64 - 1);
                    format!("{lead}{n}{tail}")
                }
                _ => token.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// VML 这一步以后的样子：每个备注框的 `x:Row`（`x:Column`）跟着挪，`x:Anchor` 这个方向的两项挪同样的距离；
/// 格子被删的整个框去掉。没变交 `None`。
fn moved_vml(xml: &str, m: Shift) -> Result<Option<String>, String> {
    let bad = || "备注的绘图读不懂".to_string();
    let root = parse(xml).ok_or_else(bad)?;
    let axis = m.axis();
    let mut p = Patches::default();
    for shape in note_shapes(&root) {
        let Some(data) = shape
            .kids("ClientData")
            .find(|c| c.attr("ObjectType") == Some("Note"))
        else {
            continue;
        };
        let key = match axis {
            Axis::Row => "Row",
            Axis::Col => "Column",
        };
        let Some(el) = data.child(key) else {
            continue;
        };
        let n0 = xml[el.inner..el.inner_end]
            .trim()
            .parse::<u32>()
            .map_err(|_| bad())?;
        match moved_number(m, n0 + 1)? {
            None => p.put(shape.start, shape.end, ""),
            Some(k) if k != n0 + 1 => {
                p.put(el.inner, el.inner_end, (k - 1).to_string());
                if let Some(anchor) = data.child("Anchor") {
                    let text = &xml[anchor.inner..anchor.inner_end];
                    let delta = k as i64 - (n0 + 1) as i64;
                    p.put(
                        anchor.inner,
                        anchor.inner_end,
                        moved_anchor(text, axis, delta),
                    );
                }
            }
            Some(_) => {}
        }
    }
    if p.is_empty() {
        return Ok(None);
    }
    p.apply(xml).map(Some).ok_or_else(bad)
}

impl NoteFollow {
    pub(super) fn read(pkg: &Package, book: &Workbook) -> Result<NoteFollow, Fail> {
        let mut out = vec![];
        for s in &book.sheets {
            let doc = |part: &Option<(String, String)>| -> Result<Option<(String, Doc)>, Fail> {
                let Some((id, path)) = part else {
                    return Ok(None);
                };
                Ok(pkg.read(path)?.map(|xml| {
                    (
                        id.clone(),
                        Doc {
                            path: path.clone(),
                            xml,
                            changed: false,
                        },
                    )
                }))
            };
            let (comments, vml) = (doc(&s.note_parts.comments)?, doc(&s.note_parts.vml)?);
            if comments.is_some() || vml.is_some() {
                out.push(Follower {
                    sheet: s.name.clone(),
                    comments,
                    vml,
                });
            }
        }
        Ok(NoteFollow(out))
    }

    /// `sheet` 做了一步增删以后，挪它的备注。
    pub(super) fn moved(&mut self, sheet: &str, m: Shift) -> Result<(), String> {
        for f in self.0.iter_mut().filter(|f| f.sheet == sheet) {
            if let Some((_, doc)) = f.comments.as_mut()
                && let Some(new) = moved_comments(&doc.xml, m)?
            {
                doc.xml = new;
                doc.changed = true;
            }
            if let Some((_, doc)) = f.vml.as_mut()
                && let Some(new) = moved_vml(&doc.xml, m)?
            {
                doc.xml = new;
                doc.changed = true;
            }
        }
        Ok(())
    }

    /// 改完以后：改过的部件改写；备注一条不剩时去掉 comments、VML（里面只剩模板时）、它们的关系和表上的
    /// `legacyDrawing`。
    pub(super) fn finish(self, book: &mut Workbook) -> Result<NoteOut, String> {
        let mut out = NoteOut::default();
        for f in self.0 {
            let Some(i) = book.sheets.iter().position(|s| s.name == f.sheet) else {
                continue;
            };
            let mut gone_ids = vec![];
            let (mut no_notes, mut comments_gone) = (true, false);
            if let Some((id, doc)) = f.comments {
                let left = note_cells(&doc.xml).map_or(1, |c| c.len());
                no_notes = left == 0;
                if no_notes && doc.changed {
                    comments_gone = true;
                    out.removed.push(doc.path);
                    gone_ids.push(id);
                } else if doc.changed {
                    out.replaced.push((doc.path, doc.xml));
                }
            }
            if let Some((id, doc)) = f.vml {
                let root = parse(&doc.xml).ok_or("备注的绘图读不懂")?;
                // 只剩布局和框的模板（`o:shapelayout`、`v:shapetype`）就是空的。
                let empty = root
                    .children
                    .iter()
                    .all(|c| matches!(c.local(), "shapelayout" | "shapetype"));
                if no_notes && empty && (doc.changed || comments_gone) {
                    out.removed.push(doc.path);
                    book.sheets[i].tail = without_legacy_drawing(&book.sheets[i].tail, &id)?;
                    book.sheets[i].changed = true;
                    gone_ids.push(id);
                } else if doc.changed {
                    out.replaced.push((doc.path, doc.xml));
                }
            }
            if !gone_ids.is_empty() {
                out.rels.push((book.sheets[i].part.clone(), gone_ids));
            }
        }
        Ok(out)
    }
}

/// 表尾里去掉指着 `id` 的 `<legacyDrawing r:id>`。
fn without_legacy_drawing(tail: &str, id: &str) -> Result<String, String> {
    let mut r = tail_reader(tail);
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event() {
            Ok(Event::Empty(e)) if e.local_name().as_ref() == "legacyDrawing" => {
                if attr(&e, "id").as_deref() == Some(id) {
                    let mut out = tail.to_string();
                    out.replace_range(at..r.buffer_position() as usize, "");
                    return Ok(out);
                }
            }
            Ok(Event::Start(e)) if e.local_name().as_ref() == "legacyDrawing" => {
                if attr(&e, "id").as_deref() == Some(id) {
                    r.read_to_end(e.name()).map_err(|_| bad())?;
                    let mut out = tail.to_string();
                    out.replace_range(at..r.buffer_position() as usize, "");
                    return Ok(out);
                }
            }
            Ok(Event::Eof) => return Ok(tail.to_string()),
            Err(_) => return Err(bad()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchors_move_by_the_same_distance() {
        assert_eq!(
            moved_anchor("1, 15, 0, 10, 3, 15, 4, 4", Axis::Row, 2),
            "1, 15, 2, 10, 3, 15, 6, 4"
        );
        assert_eq!(
            moved_anchor("1, 15, 0, 10, 3, 15, 4, 4", Axis::Row, -3),
            "1, 15, 0, 10, 3, 15, 1, 4"
        );
        assert_eq!(
            moved_anchor("1,15,0,10,3,15,4,4", Axis::Col, 1),
            "2,15,0,10,4,15,4,4"
        );
    }
}
