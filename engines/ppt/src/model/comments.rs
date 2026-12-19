use super::*;
use crate::{
    Result,
    pkg::{Package, Rel},
    read::render::cell_address,
    xml::El,
};
use std::collections::HashMap;

pub(crate) fn authors(pkg: &mut Package, rels: &[Rel]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for r in rels
        .iter()
        .filter(|r| !r.external && matches!(r.kind.as_str(), "commentAuthors" | "authors"))
    {
        if let Ok(root) = pkg.xml(&r.target) {
            for n in &root.children {
                if let (Some(id), Some(name)) = (n.attr("id"), n.attr("name")) {
                    out.insert(id.into(), name.into());
                }
            }
        }
    }
    out
}
fn author(n: &El, authors: &HashMap<String, String>) -> String {
    n.attr("authorId")
        .and_then(|id| authors.get(id))
        .cloned()
        .unwrap_or_default()
}
fn msg(n: &El) -> String {
    if let Some(t) = n.child("p:text") {
        return t.text.clone();
    }
    n.path(&["p188:txBody"])
        .map(|t| {
            t.kids("a:p")
                .map(|p| {
                    p.descendants()
                        .filter(|e| matches!(e.name.as_str(), "a:t" | "a:br"))
                        .map(|e| {
                            if e.name == "a:br" {
                                "\u{b}"
                            } else {
                                e.text.as_str()
                            }
                        })
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}
fn anchor(n: &El, page: &Page) -> Anchor {
    let anchor = n
        .children
        .iter()
        .find(|e| matches!(e.name.as_str(), "ac:deMkLst" | "ac:txMkLst" | "pc:sldMkLst"));
    if anchor.is_some_and(|a| {
        a.descendants().any(|e| {
            matches!(e.name.as_str(), "pc:sldMk" | "pc:slideMk")
                && e.val::<u32>("sldId") != Some(page.slide_id)
        })
    }) {
        return Anchor::Gone;
    }
    // 挂在哪个元素：文本框、表格、图片、连线、组合各有各的标记，组合里的外面还套着组合的。
    let Some(mark) = anchor.and_then(|a| {
        a.descendants()
            .filter(|e| {
                e.name.starts_with("ac:") && e.name.ends_with("Mk") && e.attr("id").is_some()
            })
            .last()
    }) else {
        return Anchor::Page;
    };
    let id = mark.val::<u32>("id");
    let creation = mark
        .attr("creationId")
        .filter(|s| s.chars().any(|c| c.is_ascii_hexdigit() && c != '0'));
    let Some(e) = page.walk().find(|e| {
        e.id.0.last().copied() == id
            && creation.is_none_or(|id| {
                e.creation_id
                    .as_ref()
                    .is_some_and(|c| c.eq_ignore_ascii_case(id))
            })
    }) else {
        return Anchor::Gone;
    };
    let find = |name| anchor.and_then(|a| a.descendants().find(|e| e.name == name));
    let cell = find("ac:tcMk");
    let tx = find("ac:txMk");
    if cell.is_none() && tx.is_none() {
        return Anchor::Element(e.id.clone());
    }
    text_anchor(e, tx, cell).unwrap_or_else(|| Anchor::Lost(e.id.clone()))
}
/// 选中的那几个字，或没有文字标记的整格；对不上是 `None`。
fn text_anchor(e: &Element, tx: Option<&El>, cell: Option<&El>) -> Option<Anchor> {
    let len = tx.map_or(Some(0), |n| {
        n.attr("len").unwrap_or("0").parse::<usize>().ok()
    })?;
    if len == 0 && cell.is_none() {
        return Some(Anchor::Element(e.id.clone()));
    }
    let (body, cell) = match cell {
        None => (e.text.as_ref()?, None),
        Some(mark) => {
            let Kind::Table(table) = &e.kind else {
                return None;
            };
            let (row, col) = table.cell_at(mark.attr("rowId")?, mark.attr("colId")?)?;
            let body = &table.rows[row].cells.get(col)?.text;
            (body, Some(cell_address(row + 1, col)))
        }
    };
    let Some(tx) = tx else {
        // 保留整格的地址，增删行列时才能知道有没有删掉它。
        return Some(Anchor::Text {
            id: e.id.clone(),
            cell,
            start: 0,
            len: 0,
            quote: String::new(),
        });
    };
    if len == 0 {
        return Some(Anchor::Element(e.id.clone()));
    }
    let start = tx.val::<usize>("cp")?;
    let units = anchor_units(body);
    let context = tx.child("ac:context").filter(|n| n.attr("hash").is_some());
    if context.is_some_and(|n| {
        n.val::<usize>("len") != Some(units.len()) || n.val::<u32>("hash") != Some(digest(&units))
    }) {
        return None;
    }
    let quote = units.get(start..start.checked_add(len)?)?;
    Some(Anchor::Text {
        id: e.id.clone(),
        cell,
        start,
        len,
        quote: String::from_utf16_lossy(quote),
    })
}
/// 锚点数字用的那一串：逐个 UTF-16 单元，软换行算一个 `\u{b}`，每段末尾一个 `\r`
/// （真 PowerPoint 上测过表情、组合符、软换行，`docs/design.md` §4.7）。
pub(crate) fn anchor_units(body: &TextBody) -> Vec<u16> {
    let mut units = Vec::new();
    for para in &body.paras {
        units.extend(para.plain().encode_utf16());
        units.push(13);
    }
    units
}
/// 锚点里上下文的摘要。
pub(crate) fn digest(units: &[u16]) -> u32 {
    units.iter().fold(0, |h: u32, &c| {
        h.wrapping_mul(33).wrapping_add(u32::from(c))
    })
}
pub(crate) fn read(
    pkg: &mut Package,
    rels: &[Rel],
    authors: &HashMap<String, String>,
    page: &Page,
    warnings: &mut Vec<String>,
    ctx: &super::text::TextContext<'_>,
) -> Result<Vec<Comment>> {
    let mut out = Vec::new();
    for r in rels
        .iter()
        .filter(|r| !r.external && matches!(r.kind.as_str(), "comments" | "comment"))
    {
        let Ok(root) = pkg.xml(&r.target) else {
            warnings.push("批注部件读不了".into());
            continue;
        };
        for n in &root.children {
            let before = out.len();
            if n.name == "p:cm" {
                let pos = n.child("p:pos");
                out.push(Comment {
                    id: format!(
                        "{}:{}",
                        n.attr("authorId").unwrap_or(""),
                        n.attr("idx").unwrap_or("")
                    ),
                    author: author(n, authors),
                    time: n.attr("dt").map(str::to_owned),
                    text: msg(n),
                    resolved: None,
                    replies: vec![],
                    anchor: Anchor::Point {
                        x: pos.and_then(|n| n.val("x")).unwrap_or(0),
                        y: pos.and_then(|n| n.val("y")).unwrap_or(0),
                    },
                });
            } else if n.name == "p188:cm" {
                let replies = n
                    .descendants()
                    .filter(|n| n.name == "p188:reply")
                    .map(|n| Reply {
                        id: n.attr("id").unwrap_or("").into(),
                        author: author(n, authors),
                        time: n.attr("created").map(str::to_owned),
                        text: msg(n),
                    })
                    .collect();
                out.push(Comment {
                    id: n.attr("id").unwrap_or("").into(),
                    author: author(n, authors),
                    time: n.attr("created").map(str::to_owned),
                    text: msg(n),
                    resolved: Some(n.attr("status") == Some("resolved")),
                    replies,
                    anchor: anchor(n, page),
                });
            }
            if out.len() > before
                && let Some(c) = out.last()
            {
                let quote = if let Anchor::Text { quote, .. } = &c.anchor {
                    quote.len()
                } else {
                    0
                };
                let replies: usize = c
                    .replies
                    .iter()
                    .map(|r| {
                        std::mem::size_of::<Reply>()
                            + r.text.len()
                            + r.author.len()
                            + r.id.len()
                            + r.time.as_ref().map_or(0, String::len)
                    })
                    .sum();
                ctx.reserve(
                    std::mem::size_of::<Comment>()
                        + c.id.len()
                        + c.author.len()
                        + c.text.len()
                        + c.time.as_ref().map_or(0, String::len)
                        + match &c.anchor {
                            Anchor::Element(id) | Anchor::Lost(id) | Anchor::Text { id, .. } => {
                                id.0.len() * std::mem::size_of::<u32>()
                            }
                            _ => 0,
                        }
                        + quote
                        + replies,
                )?;
            }
        }
    }
    Ok(out)
}
