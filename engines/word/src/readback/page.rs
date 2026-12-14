//! 分节页面设置。按节的物理顺序，奇偶页设置只归第一节。

use roxmltree::{Document as Tree, Node};
use serde::Serialize;

use super::format::{Change, Value, Values, length};
use crate::NS_W;
use crate::dom::{child, is, on};

#[derive(Debug, Serialize)]
pub struct PageChange {
    pub section: usize,
    pub changes: Vec<Change>,
}

pub(super) fn sections<'a>(doc: &'a Tree<'a>) -> Vec<Node<'a, 'a>> {
    doc.descendants()
        .filter(|n| {
            is(n, "sectPr")
                && n.parent().is_some_and(|p| {
                    is(&p, "body") || (is(&p, "pPr") && p.parent().is_some_and(|p| is(&p, "p")))
                })
        })
        .collect()
}

pub(super) fn settings(section: Option<Node>, odd_even: Option<bool>) -> Values {
    let elem = |tag| section.and_then(|s| child(s, tag));
    let get = |tag, key| elem(tag).and_then(|n| n.attribute((NS_W, key)));
    let mut values = Values::new();
    let mut margin = |prop, a, default| {
        let raw = get("pgMar", a).unwrap_or(default);
        let mut v = length(raw, true);
        v.raw = format!("{a}={raw}");
        values.insert(prop, v);
    };
    for (prop, a, default) in [
        ("margin_top", "top", "1440"),
        ("margin_bottom", "bottom", "1440"),
        ("margin_left", "left", "1440"),
        ("margin_right", "right", "1440"),
        ("gutter", "gutter", "0"),
        ("header_distance", "header", "720"),
        ("footer_distance", "footer", "720"),
    ] {
        margin(prop, a, default);
    }

    let (w, h) = (
        get("pgSz", "w").unwrap_or("12240"),
        get("pgSz", "h").unwrap_or("15840"),
    );
    let (width, height) = (length(w, true), length(h, true));
    let size = match (width.key.as_str(), height.key.as_str()) {
        ("11906" | "11907", "16838" | "16839") | ("16838" | "16839", "11906" | "11907") => {
            "A4".to_string()
        }
        ("12240", "15840") | ("15840", "12240") => "Letter".to_string(),
        _ => format!("{} × {}", width.shown, height.shown),
    };
    values.insert(
        "paper_size",
        Value::new(
            format!("{}×{}", width.key, height.key),
            size,
            format!("w={w}, h={h}"),
        ),
    );
    let orientation = get("pgSz", "orient").unwrap_or("portrait");
    values.insert(
        "orientation",
        Value::new(
            orientation,
            if orientation == "landscape" {
                "横向"
            } else {
                "纵向"
            },
            format!("orient={orientation}"),
        ),
    );

    let columns = elem("cols");
    let widths: Vec<_> = columns
        .into_iter()
        .flat_map(|c| c.children().filter(|n| is(n, "col")))
        .map(|c| {
            let w = c.attribute((NS_W, "w")).unwrap_or("0");
            let space = c.attribute((NS_W, "space")).unwrap_or("0");
            (length(w, true), length(space, true))
        })
        .collect();
    let count = get("cols", "num")
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or_else(|| widths.len().max(1));
    let space = length(get("cols", "space").unwrap_or("720"), true);
    let equal = !matches!(get("cols", "equalWidth"), Some("0" | "false" | "off"));
    let divider = matches!(get("cols", "sep"), Some("1" | "true" | "on"));
    let (mut key, mut shown, mut raw) = (
        count.to_string(),
        format!("{count} 栏"),
        format!("num={count}"),
    );
    if count > 1 {
        use std::fmt::Write as _;
        if equal {
            let _ = write!(key, ":{}", space.key);
            let _ = write!(shown, "，等宽，栏距 {}", space.shown);
            let _ = write!(raw, ", equalWidth=1, space={}", space.raw);
        } else {
            raw.push_str(", equalWidth=0");
            for (i, (width, space)) in widths.iter().enumerate() {
                let _ = write!(key, ":{}:{}", width.key, space.key);
                let _ = write!(
                    shown,
                    "，第 {} 栏宽 {}、栏距 {}",
                    i + 1,
                    width.shown,
                    space.shown
                );
                let _ = write!(raw, ", col w={} space={}", width.raw, space.raw);
            }
        }
        if divider {
            key.push_str(":sep");
            shown.push_str("，带分隔线");
            raw.push_str(", sep=1");
        }
    }
    values.insert("columns", Value::new(key, shown, raw));

    let fmt = get("pgNumType", "fmt").unwrap_or("decimal");
    let shown = match fmt {
        "decimal" => "阿拉伯数字",
        "upperRoman" => "大写罗马数字",
        "lowerRoman" => "小写罗马数字",
        "upperLetter" => "大写字母",
        "lowerLetter" => "小写字母",
        _ => fmt,
    };
    values.insert(
        "page_number_format",
        Value::new(fmt, shown, format!("fmt={fmt}")),
    );
    values.insert(
        "page_number_start",
        get("pgNumType", "start").map_or_else(
            || Value::new("", "接续编号", ""),
            |n| Value::new(n, n, format!("start={n}")),
        ),
    );
    let first = elem("titlePg").is_some_and(on);
    values.insert(
        "different_first_page",
        Value::new(
            u8::from(first).to_string(),
            if first {
                "首页不同"
            } else {
                "首页相同"
            },
            format!("titlePg={}", u8::from(first)),
        ),
    );
    if let Some(odd_even) = odd_even {
        values.insert(
            "different_odd_even",
            Value::new(
                u8::from(odd_even).to_string(),
                if odd_even {
                    "奇偶页不同"
                } else {
                    "奇偶页相同"
                },
                format!("evenAndOddHeaders={}", u8::from(odd_even)),
            ),
        );
    }
    values
}
