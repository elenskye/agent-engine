use super::*;
use crate::{
    Error, Result,
    pkg::{Package, Rel},
    read::render::cell_address,
    xml::El,
};
use std::collections::HashMap;

pub(crate) fn authors(
    pkg: &mut Package,
    rels: &[Rel],
    warnings: &mut Vec<String>,
    cancel: Option<&engine_core::Cancel>,
) -> Result<HashMap<String, String>> {
    let mut out = HashMap::new();
    for r in rels
        .iter()
        .filter(|r| !r.external && matches!(r.kind.as_str(), "commentAuthors" | "authors"))
    {
        if let Some(c) = cancel {
            c.check()?;
        }
        match pkg.xml(&r.target) {
            Ok(root) => {
                for n in &root.children {
                    if let Some(c) = cancel {
                        c.check()?;
                    }
                    if let (Some(id), Some(name)) = (n.attr("id"), n.attr("name")) {
                        out.insert(id.into(), name.into());
                    }
                }
            }
            Err(Error::Damaged(_)) => warnings.push("批注作者部件读不了".into()),
            Err(e) => return Err(e),
        }
    }
    Ok(out)
}
fn author<'a>(n: &El, authors: &'a HashMap<String, String>) -> &'a str {
    n.attr("authorId")
        .and_then(|id| authors.get(id))
        .map(String::as_str)
        .unwrap_or_default()
}
fn msg(
    n: &El,
    ctx: &super::text::TextContext<'_>,
    cancel: Option<&engine_core::Cancel>,
) -> Result<String> {
    if let Some(t) = n.child("p:text") {
        ctx.reserve(t.text.len())?;
        return Ok(t.text.clone());
    }
    let mut out = String::new();
    if let Some(t) = n.child("p188:txBody") {
        for (i, p) in t.kids("a:p").enumerate() {
            if let Some(c) = cancel {
                c.check()?;
            }
            if i > 0 {
                ctx.reserve(1)?;
                out.push('\n');
            }
            for e in p
                .descendants()
                .filter(|e| matches!(e.name.as_str(), "a:t" | "a:br"))
            {
                let text = if e.name == "a:br" {
                    "\u{b}"
                } else {
                    e.text.as_str()
                };
                ctx.reserve(text.len())?;
                out.push_str(text);
            }
        }
    }
    Ok(out)
}
fn anchor(n: &El, page: &Page, ctx: &super::text::TextContext<'_>) -> Result<Anchor> {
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
        return Ok(Anchor::Gone);
    }
    // 挂在哪个元素：文本框、表格、图片、连线、组合各有各的标记，组合里的外面还套着组合的。
    let Some(mark) = anchor.and_then(|a| {
        a.descendants()
            .filter(|e| {
                e.name.starts_with("ac:") && e.name.ends_with("Mk") && e.attr("id").is_some()
            })
            .last()
    }) else {
        return Ok(Anchor::Page);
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
        return Ok(Anchor::Gone);
    };
    let find = |name| anchor.and_then(|a| a.descendants().find(|e| e.name == name));
    let cell = find("ac:tcMk");
    let tx = find("ac:txMk");
    if cell.is_none() && tx.is_none() {
        return Ok(Anchor::Element(e.id.clone()));
    }
    Ok(text_anchor(e, tx, cell, ctx)
        .transpose()?
        .unwrap_or_else(|| Anchor::Lost(e.id.clone())))
}
/// 选中的那几个字，或没有文字标记的整格；对不上是 `None`。
fn text_anchor(
    e: &Element,
    tx: Option<&El>,
    cell: Option<&El>,
    ctx: &super::text::TextContext<'_>,
) -> Option<Result<Anchor>> {
    let len = tx.map_or(Some(0), |n| {
        n.attr("len").unwrap_or("0").parse::<usize>().ok()
    })?;
    if len == 0 && cell.is_none() {
        return Some(Ok(Anchor::Element(e.id.clone())));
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
    if len == 0 {
        // 保留整格的地址，增删行列时才能知道有没有删掉它。
        return Some(Ok(Anchor::Text {
            id: e.id.clone(),
            cell,
            start: 0,
            len: 0,
            quote: String::new(),
        }));
    }
    let tx = tx?;
    let start = tx.val::<usize>("cp")?;
    let units = anchor_units(body);
    let context = tx.child("ac:context").filter(|n| n.attr("hash").is_some());
    if context.is_some_and(|n| {
        n.val::<usize>("len") != Some(units.len()) || n.val::<u32>("hash") != Some(digest(&units))
    }) {
        return None;
    }
    let quote = units.get(start..start.checked_add(len)?)?;
    // 先验证选区，并按它实际的 UTF-8 字节数扣预算，再分配原文。
    let bytes = char::decode_utf16(quote.iter().copied())
        .try_fold(0, |n, c| c.ok().map(|c| n + c.len_utf8()))?;
    if let Err(e) = ctx.reserve(bytes) {
        return Some(Err(e));
    }
    Some(Ok(Anchor::Text {
        id: e.id.clone(),
        cell,
        start,
        len,
        quote: String::from_utf16(quote).ok()?,
    }))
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
    cancel: Option<&engine_core::Cancel>,
) -> Result<Vec<Comment>> {
    let mut out = Vec::new();
    for r in rels
        .iter()
        .filter(|r| !r.external && matches!(r.kind.as_str(), "comments" | "comment"))
    {
        if let Some(c) = cancel {
            c.check()?;
        }
        let root = match pkg.xml(&r.target) {
            Ok(root) => root,
            Err(Error::Damaged(_)) => {
                warnings.push("批注部件读不了".into());
                continue;
            }
            Err(e) => return Err(e),
        };
        for n in &root.children {
            if let Some(c) = cancel {
                c.check()?;
            }
            if !matches!(n.name.as_str(), "p:cm" | "p188:cm") {
                continue;
            }
            let author_name = author(n, authors);
            let old = n.name == "p:cm";
            let id_bytes = if old {
                n.attr("authorId").map_or(0, str::len) + n.attr("idx").map_or(0, str::len) + 1
            } else {
                n.attr("id").map_or(0, str::len)
            };
            let time = n.attr(if old { "dt" } else { "created" });
            ctx.reserve(
                std::mem::size_of::<Comment>()
                    + id_bytes
                    + author_name.len()
                    + time.map_or(0, str::len),
            )?;
            let text = msg(n, ctx, cancel)?;
            let mut replies = Vec::new();
            if !old {
                for n in n.descendants().filter(|n| n.name == "p188:reply") {
                    if let Some(c) = cancel {
                        c.check()?;
                    }
                    let id = n.attr("id").unwrap_or("");
                    let author_name = author(n, authors);
                    let time = n.attr("created");
                    ctx.reserve(
                        std::mem::size_of::<Reply>()
                            + id.len()
                            + author_name.len()
                            + time.map_or(0, str::len),
                    )?;
                    let text = msg(n, ctx, cancel)?;
                    replies.push(Reply {
                        id: id.into(),
                        author: author_name.into(),
                        time: time.map(str::to_owned),
                        text,
                    });
                }
            }
            let anchor = if old {
                let pos = n.child("p:pos");
                Anchor::Point {
                    x: pos.and_then(|n| n.val("x")).unwrap_or(0),
                    y: pos.and_then(|n| n.val("y")).unwrap_or(0),
                }
            } else {
                anchor(n, page, ctx)?
            };
            ctx.reserve(match &anchor {
                Anchor::Element(id) | Anchor::Lost(id) => id.0.len() * std::mem::size_of::<u32>(),
                Anchor::Text { id, cell, .. } => {
                    id.0.len() * std::mem::size_of::<u32>() + cell.as_ref().map_or(0, String::len)
                }
                _ => 0,
            })?;
            out.push(Comment {
                id: if old {
                    format!(
                        "{}:{}",
                        n.attr("authorId").unwrap_or(""),
                        n.attr("idx").unwrap_or("")
                    )
                } else {
                    n.attr("id").unwrap_or("").into()
                },
                author: author_name.into(),
                time: time.map(str::to_owned),
                text,
                resolved: (!old).then(|| n.attr("status") == Some("resolved")),
                replies,
                anchor,
            });
        }
    }
    Ok(out)
}

#[cfg(all(test, feature = "samples"))]
mod tests {
    use super::*;
    use crate::{Document, Limits, Open, samples};
    use std::{
        cell::Cell,
        io::{Cursor, Write},
    };

    #[test]
    fn f2_reply_budget_and_cancel() {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("comments.xml", zip::write::SimpleFileOptions::default())
            .unwrap();
        write!(zip, r#"<p188:cmLst xmlns:p188="http://schemas.microsoft.com/office/powerpoint/2018/8/main"><p188:cm id="c"><p188:replyLst>{}</p188:replyLst></p188:cm></p188:cmLst>"#, r#"<p188:reply id="r" authorId="author"/>"#.repeat(20)).unwrap();
        let mut pkg =
            Package::new(zip.finish().unwrap().into_inner().into(), Limits::default()).unwrap();
        let doc = Document::open(samples::report(), &Open::default()).unwrap();
        let theme = super::super::color::theme(None, String::new());
        let budget = Cell::new(3000);
        let ctx = super::super::text::TextContext {
            theme: &theme,
            map: &super::super::color::ColorMap::new(),
            rels: &[],
            pages: &[],
            budget: &budget,
        };
        let rels = [Rel {
            id: "c".into(),
            kind: "comments".into(),
            target: "comments.xml".into(),
            external: false,
        }];
        let authors = HashMap::from([("author".into(), "a".repeat(1024))]);
        let mut warnings = Vec::new();
        let page = &doc.deck().pages[0];
        assert!(matches!(
            read(&mut pkg, &rels, &authors, page, &mut warnings, &ctx, None),
            Err(Error::TooLarge)
        ));
        assert!(budget.get() < 1024);
        let cancel = engine_core::Cancel::new();
        cancel.cancel();
        assert!(matches!(
            read(
                &mut pkg,
                &rels,
                &authors,
                page,
                &mut warnings,
                &ctx,
                Some(&cancel)
            ),
            Err(Error::Cancelled)
        ));
    }
}
