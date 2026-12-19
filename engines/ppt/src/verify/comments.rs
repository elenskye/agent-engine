//! 新式批注的页、元素和文字锚点。
use super::{
    graph::{self, Rels},
    slides::{a, active, p},
    *,
};

const PC: &str = "http://schemas.microsoft.com/office/powerpoint/2013/main/command";
const AC: &str = "http://schemas.microsoft.com/office/drawing/2013/main/command";
const CREATION: &str = "http://schemas.microsoft.com/office/drawing/2014/main";
const ZERO: &str = "{00000000-0000-0000-0000-000000000000}";

struct Anchor {
    creation: Option<String>,
    len: usize,
    hash: u32,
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
        let text = n
            .parent()
            .and_then(|n| n.parent())
            .and_then(|shape| shape.children().find(|c| p(*c, "txBody")));
        let mut len = 0usize;
        let mut hash = 0u32;
        let mut add = |c: u16| {
            len += 1;
            hash = hash.wrapping_mul(33).wrapping_add(u32::from(c));
        };
        if let Some(text) = text {
            for para in text.children().filter(|n| a(*n, "p")) {
                for node in para.descendants().filter(|n| active(*n)) {
                    if a(node, "t") {
                        if let Some(text) = node.text() {
                            for c in text.encode_utf16() {
                                add(c);
                            }
                        }
                    } else if a(node, "br") {
                        add(11);
                    }
                }
                add(13);
            }
        }
        out.insert(
            id,
            Anchor {
                creation,
                len,
                hash,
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
        for sp in parent.children().filter(|n| n.has_tag_name((AC, "spMk"))) {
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
            for tx in parent.children().filter(|n| n.has_tag_name((AC, "txMk"))) {
                let pos = tx.attribute("cp").and_then(|v| v.parse::<usize>().ok());
                let len = tx.attribute("len").unwrap_or("0").parse::<usize>().ok();
                let context = tx.children().find(|n| n.has_tag_name((AC, "context")));
                let valid_range = pos
                    .zip(len)
                    .and_then(|(p, n)| p.checked_add(n))
                    .is_some_and(|end| end <= anchor.len);
                let valid_context = context.is_none_or(|n| {
                    n.attribute("len").and_then(|v| v.parse::<usize>().ok()) == Some(anchor.len)
                        && n.attribute("hash").and_then(|v| v.parse::<u32>().ok())
                            == Some(anchor.hash)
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
