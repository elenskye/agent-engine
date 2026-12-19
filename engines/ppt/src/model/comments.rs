use super::*;
use crate::{
    Result,
    pkg::{Package, Rel},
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
    if let Some(sp) = anchor.and_then(|a| a.descendants().find(|e| e.name == "ac:spMk")) {
        let id = sp.val::<u32>("id");
        let creation = sp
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
        if let Some(tx) = anchor.and_then(|a| a.descendants().find(|e| e.name == "ac:txMk")) {
            let Some(len) = tx.attr("len").unwrap_or("0").parse::<usize>().ok() else {
                return Anchor::Lost(e.id.clone());
            };
            if len == 0 {
                return Anchor::Element(e.id.clone());
            }
            let Some(start) = tx.val::<usize>("cp") else {
                return Anchor::Lost(e.id.clone());
            };
            if let Some(body) = &e.text {
                let utf: Vec<_> = body
                    .paras
                    .iter()
                    .flat_map(|p| {
                        p.spans
                            .iter()
                            .flat_map(|s| {
                                let text = if s.what == SpanKind::Break {
                                    "\u{b}"
                                } else {
                                    &s.text
                                };
                                text.encode_utf16()
                            })
                            .chain(std::iter::once(13u16))
                    })
                    .collect();
                if tx
                    .child("ac:context")
                    .filter(|n| n.attr("hash").is_some())
                    .is_some_and(|n| {
                        n.val::<usize>("len") != Some(utf.len())
                            || n.val::<u32>("hash")
                                != Some(utf.iter().fold(0u32, |h, &c| {
                                    h.wrapping_mul(33).wrapping_add(u32::from(c))
                                }))
                    })
                {
                    return Anchor::Lost(e.id.clone());
                }
                if let Some(quote) = start.checked_add(len).and_then(|end| utf.get(start..end)) {
                    return Anchor::Text {
                        id: e.id.clone(),
                        start,
                        len,
                        quote: String::from_utf16_lossy(quote),
                    };
                }
            }
            return Anchor::Lost(e.id.clone());
        }
        Anchor::Element(e.id.clone())
    } else {
        Anchor::Page
    }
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
