//! 写完再用读的那一套读回来，逐页和要写的比。
use super::{
    create::{MediaFile, Page},
    notes::note_lines,
    object::{Element, What},
    text::Line,
};
use crate::{
    Document,
    model::{self, Joint, Kind, Layer, SlotKind, SpanKind, TextBody},
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// 不一样的交回一句在哪、什么不一样。
pub(super) fn compare(
    made: &Document,
    pages: &[Page<'_>],
    media: &BTreeMap<String, MediaFile>,
) -> Result<(), String> {
    for (part, file) in media {
        let bytes = made.media(part).map_err(|e| e.to_string())?;
        if <[u8; 32]>::from(Sha256::digest(&bytes)) != file.sha {
            return Err(format!("图片 {part} 读回来不一样"));
        }
    }
    let deck = made.deck();
    if deck.pages.len() != pages.len() {
        return Err(format!(
            "写了 {} 页，读回来 {} 页",
            pages.len(),
            deck.pages.len()
        ));
    }
    for (want, got) in pages.iter().zip(&deck.pages) {
        let at = format!("第 {} 页", got.number);
        if want.layout != got.layout {
            return Err(format!("{at}的版式读回来不一样"));
        }
        if want.board.elements.len() != got.elements.len() {
            return Err(format!("{at}的元素个数读回来不一样"));
        }
        for (e, m) in want.board.elements.iter().zip(&got.elements) {
            let slot = e.slot.map(|i| want.canvas.slots[i].key());
            if let Some(what) = differs(e, m, slot, false) {
                return Err(format!("{at}「{}」的{what}读回来不一样", e.name));
            }
        }
        let same = match (want.notes, &got.notes) {
            (None, None) => true,
            (Some(text), Some(notes)) => same_text(&note_lines(text), &notes.text),
            _ => false,
        };
        if !same {
            return Err(format!("{at}的备注读回来不一样"));
        }
    }
    Ok(())
}

/// 写的和读回来的哪里不一样；`slot` 是它在版式上那个占位符的 `idx` 和种类。
pub(super) fn differs(
    e: &Element,
    m: &model::Element,
    slot: Option<(u32, SlotKind)>,
    nested: bool,
) -> Option<&'static str> {
    if (if nested {
        m.id.0.last() != Some(&e.id)
    } else {
        m.id.0 != [e.id]
    }) || m.name != e.name
    {
        return Some("编号和名字");
    }
    let same = match (slot, &m.slot) {
        (None, None) => true,
        (Some(a), Some(b)) => a == (b.idx, b.kind) && b.layout_name.is_some(),
        _ => false,
    };
    if !same {
        return Some("占位符");
    }
    if (if nested {
        m.own_frame
    } else {
        m.frame.as_ref().map(|f| f.value)
    }) != Some(e.frame)
    {
        return Some("位置");
    }
    let text = |lines: &[Line]| m.text.as_ref().is_some_and(|t| same_text(lines, t));
    match (&e.what, &m.kind) {
        (What::Text(lines, _), Kind::Shape { .. }) => (!text(lines)).then_some("字"),
        (What::Number(n), Kind::Shape { .. }) => {
            let spans = m.text.iter().flat_map(|t| &t.paras).flat_map(|p| &p.spans);
            let found: Vec<_> = spans.map(|s| (&s.what, &s.text)).collect();
            (found != [(&SpanKind::Field("slidenum".into()), n)]).then_some("页码")
        }
        (
            What::Shape {
                lines,
                text_box: true,
                ..
            },
            Kind::TextBox,
        ) => (!text(lines)).then_some("字"),
        (
            What::Shape {
                geometry,
                lines,
                text_box: false,
                ..
            },
            Kind::Shape { geometry: got },
        ) => {
            if got.value != *geometry {
                Some("形状")
            } else {
                (!text(lines)).then_some("字")
            }
        }
        (What::Line { joints, .. }, Kind::Connector { start, end, .. }) => {
            let joint = |i: usize| joints[i].map(|(id, site)| Joint { id, site });
            ((joint(0), joint(1)) != (*start, *end)).then_some("连线")
        }
        (What::Table(grid, _), Kind::Table(t)) => {
            let heights = t.rows.iter().map(|r| r.height);
            let cells = || {
                grid.cells
                    .iter()
                    .flatten()
                    .zip(t.rows.iter().flat_map(|r| &r.cells))
            };
            if t.columns != grid.columns
                || !heights.eq(grid.heights.iter().copied())
                || t.rows.iter().any(|r| r.cells.len() != grid.columns.len())
                || cells().enumerate().any(|(i, (a, b))| {
                    let covered = a.covered != (false, false);
                    let span = match a.covered {
                        (false, false) => a.span,
                        (true, false) => (
                            1,
                            grid.origin(i / grid.columns.len(), i % grid.columns.len())
                                .1,
                        ),
                        (false, true) => (
                            grid.origin(i / grid.columns.len(), i % grid.columns.len())
                                .0,
                            1,
                        ),
                        (true, true) => (1, 1),
                    };
                    covered != b.covered || span != (b.col_span as usize, b.row_span as usize)
                })
            {
                Some("行列")
            } else {
                cells()
                    .any(|(a, b)| !same_text(&a.text, &b.text))
                    .then_some("格子")
            }
        }
        (
            What::Picture {
                part,
                svg,
                alt,
                crop,
                ..
            },
            Kind::Picture(p),
        ) => {
            if p.part.as_ref() != Some(part) || p.svg != *svg || p.crop != *crop {
                Some("图")
            } else {
                (m.alt.as_ref() != Some(alt)).then_some("替代文字")
            }
        }
        _ => Some("种类"),
    }
}

fn same_text(lines: &[Line], body: &TextBody) -> bool {
    lines.len() == body.paras.len()
        && lines.iter().zip(&body.paras).all(|(line, para)| {
            let bold = para.spans.iter().flat_map(|s| {
                let direct = s.props.bold.value && s.props.bold.from == Layer::Direct;
                s.text.chars().map(move |_| direct)
            });
            let want = line
                .runs
                .iter()
                .flat_map(|(s, b)| s.chars().map(move |_| *b));
            line.level == para.level && line.plain() == para.plain() && want.eq(bold)
        })
}

#[cfg(all(test, feature = "samples"))]
#[test]
fn f1_bold_positions() {
    let doc = Document::open(crate::samples::report(), &crate::Open::default()).unwrap();
    let mut body = doc.deck().pages[0].elements[0].text.clone().unwrap();
    body.paras.truncate(1);
    let p = &mut body.paras[0];
    let mut span = p.spans[0].clone();
    span.props.bold.from = Layer::Direct;
    span.text = "甲".into();
    span.props.bold.value = false;
    p.spans = vec![span.clone(); 3];
    p.spans[1].props.bold.value = true;
    p.spans[2].props.bold.value = true;
    let want = Line {
        level: p.level,
        runs: vec![("甲甲".into(), true), ("甲".into(), false)],
    };
    assert!(!same_text(&[want], &body));
    let want = Line {
        level: body.paras[0].level,
        runs: vec![("甲".into(), false), ("甲甲".into(), true)],
    };
    assert!(same_text(&[want], &body));
}
