//! 新式批注的页、元素和文字锚点。
use super::{
    graph::{self, Rels},
    slides::{a, active, p},
    *,
};
use roxmltree::Node;

const PC: &str = "http://schemas.microsoft.com/office/powerpoint/2013/main/command";
const AC: &str = "http://schemas.microsoft.com/office/drawing/2013/main/command";
const CREATION: &str = "http://schemas.microsoft.com/office/drawing/2014/main";
const ZERO: &str = "{00000000-0000-0000-0000-000000000000}";

/// 挂得了批注的几种元素各自的标记。
const MARKS: [&str; 5] = ["spMk", "graphicFrameMk", "picMk", "cxnSpMk", "grpSpMk"];

struct Anchor {
    creation: Option<String>,
    text: Context,
    /// 表格的每一格，按行列的编号。
    cells: BTreeMap<(String, String), Context>,
}

/// 一段上下文的长度和摘要。
#[derive(Default, Clone, Copy)]
struct Context {
    len: usize,
    hash: u32,
}
impl Context {
    fn of(body: Option<Node<'_, '_>>) -> Self {
        let mut c = Self::default();
        for para in body
            .iter()
            .flat_map(|b| b.children())
            .filter(|n| a(*n, "p"))
        {
            for node in para.descendants().filter(|n| active(*n)) {
                if a(node, "t") {
                    for t in node
                        .children()
                        .filter(|n| n.is_text())
                        .filter_map(|n| n.text())
                    {
                        t.encode_utf16().for_each(|u| c.add(u));
                    }
                } else if a(node, "br") {
                    c.add(11);
                }
            }
            c.add(13);
        }
        c
    }
    fn add(&mut self, unit: u16) {
        self.len += 1;
        self.hash = self.hash.wrapping_mul(33).wrapping_add(u32::from(unit));
    }
}

fn cells(table: Node<'_, '_>) -> BTreeMap<(String, String), Context> {
    let id = |n: Node<'_, '_>, name: &str| {
        n.descendants()
            .find(|c| c.has_tag_name((CREATION, name)))
            .and_then(|c| c.attribute("val"))
            .unwrap_or_default()
            .to_owned()
    };
    let grid = table.children().find(|n| a(*n, "tblGrid"));
    let columns: Vec<_> = grid
        .iter()
        .flat_map(|g| g.children())
        .filter(|n| a(*n, "gridCol"))
        .map(|n| id(n, "colId"))
        .collect();
    let mut out = BTreeMap::new();
    for row in table.children().filter(|n| a(*n, "tr")) {
        let row_id = id(row, "rowId");
        for (cell, column) in row.children().filter(|n| a(*n, "tc")).zip(&columns) {
            let body = cell.children().find(|n| a(*n, "txBody"));
            // 编号重复时和读入一样，认前面那个。
            out.entry((row_id.clone(), column.clone()))
                .or_insert_with(|| Context::of(body));
        }
    }
    out
}

fn anchors(doc: &Document<'_>) -> BTreeMap<u32, Anchor> {
    let mut out = BTreeMap::new();
    for n in doc.descendants().filter(|n| p(*n, "cNvPr") && active(*n)) {
        let Some(id) = n.attribute("id").and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        let creation = n
            .descendants()
            .find(|c| c.has_tag_name((CREATION, "creationId")))
            .and_then(|n| n.attribute("id"))
            .map(str::to_owned);
        let shape = n.parent().and_then(|n| n.parent());
        let text = shape.and_then(|s| s.children().find(|c| p(*c, "txBody")));
        let table = shape
            .filter(|s| p(*s, "graphicFrame"))
            .and_then(|s| s.descendants().find(|c| a(*c, "tbl")));
        out.insert(
            id,
            Anchor {
                creation,
                text: Context::of(text),
                cells: table.map(cells).unwrap_or_default(),
            },
        );
    }
    out
}

pub(super) fn check(
    part: &str,
    doc: &Document<'_>,
    docs: &Docs<'_>,
    slides: &BTreeMap<u32, String>,
    rels: &Rels,
    problems: &mut Problems,
) {
    let mut cache = BTreeMap::new();
    for mark in doc
        .descendants()
        .filter(|n| n.has_tag_name((PC, "sldMk")) || n.has_tag_name((PC, "slideMk")))
    {
        let id = mark
            .attribute("sldId")
            .and_then(|id| id.parse::<u32>().ok());
        let slide = id.and_then(|id| slides.get(&id));
        let Some(slide) =
            slide.filter(|slide| graph::targets(rels, slide, "comments").any(|r| r.target == part))
        else {
            issue(
                problems,
                ProblemKind::CommentAnchor,
                part,
                "批注指向的页不存在或不相符",
            );
            continue;
        };
        let Some(slide_doc) = docs.get(slide) else {
            continue;
        };
        let Some(parent) = mark.parent() else {
            continue;
        };
        let shapes = cache.entry(slide).or_insert_with(|| anchors(slide_doc));
        let marks: Vec<_> = parent
            .children()
            .filter(|n| {
                n.tag_name().namespace() == Some(AC) && MARKS.contains(&n.tag_name().name())
            })
            .collect();
        for sp in &marks {
            let anchor = sp
                .attribute("id")
                .and_then(|id| id.parse::<u32>().ok())
                .and_then(|id| shapes.get(&id));
            let Some(anchor) = anchor else {
                issue(
                    problems,
                    ProblemKind::CommentAnchor,
                    part,
                    "批注指向的元素不存在",
                );
                continue;
            };
            if sp.attribute("creationId").is_some_and(|id| {
                id != ZERO
                    && !anchor
                        .creation
                        .as_ref()
                        .is_some_and(|actual| actual.eq_ignore_ascii_case(id))
            }) {
                issue(
                    problems,
                    ProblemKind::CommentAnchor,
                    part,
                    "批注指向的元素身份号不一致",
                );
            }
            // 选中的字在最里面那个元素里；外面的是它所在的组合。
            if Some(sp) != marks.last() {
                continue;
            }
            let cell = parent.children().find(|n| n.has_tag_name((AC, "tcMk")));
            let text = match cell {
                None => Some(anchor.text),
                Some(n) => {
                    let id = |name| n.attribute(name).unwrap_or_default().to_owned();
                    anchor.cells.get(&(id("rowId"), id("colId"))).copied()
                }
            };
            let Some(text) = text else {
                issue(
                    problems,
                    ProblemKind::CommentAnchor,
                    part,
                    "批注指向的格子不存在",
                );
                continue;
            };
            for tx in parent.children().filter(|n| n.has_tag_name((AC, "txMk"))) {
                let pos = tx.attribute("cp").and_then(|v| v.parse::<usize>().ok());
                let len = tx.attribute("len").unwrap_or("0").parse::<usize>().ok();
                let context = tx.children().find(|n| n.has_tag_name((AC, "context")));
                let valid_range = pos
                    .zip(len)
                    .and_then(|(p, n)| p.checked_add(n))
                    .is_some_and(|end| end <= text.len);
                let valid_context = context.is_none_or(|n| {
                    n.attribute("len").and_then(|v| v.parse::<usize>().ok()) == Some(text.len)
                        && n.attribute("hash").and_then(|v| v.parse::<u32>().ok())
                            == Some(text.hash)
                });
                if !valid_range || !valid_context {
                    issue(
                        problems,
                        ProblemKind::CommentAnchor,
                        part,
                        "批注的文字起点、长度或上下文摘要不一致",
                    );
                }
            }
        }
    }
}
