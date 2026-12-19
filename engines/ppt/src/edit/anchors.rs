//! 字改了，批注跟着走：新式批注选中的那几个字往后挪，上下文的长度和摘要重算。
//!
//! 起点数的是 [`crate::model::comments::anchor_units`] 那一串。核对在 `verify/comments.rs`，另算一遍。
use super::{
    patch::{Patch, set_attr},
    retext::TextEdit,
};
use crate::model::comments::digest;
use roxmltree::{Document, Node};

const AC: &str = "http://schemas.microsoft.com/office/drawing/2013/main/command";
const PC: &str = "http://schemas.microsoft.com/office/powerpoint/2013/main/command";

/// 改了哪里的字。
pub(super) struct Place<'a> {
    pub slide_id: u32,
    /// 元素自己的编号（组合里的不带外面的）。
    pub shape: u32,
    /// `a16:rowId`、`a16:colId`。
    pub cell: Option<(&'a str, &'a str)>,
}

/// 一个批注部件要打的补丁，和几处批注选中的字被改掉了（改成挂整个框）。
pub(super) fn follow(
    text: &str,
    doc: &Document<'_>,
    place: &Place<'_>,
    edits: &[TextEdit],
    units: &[u16],
) -> (Vec<Patch>, usize) {
    let mut patches = Vec::new();
    let mut broken = 0;
    for mark in doc.descendants().filter(|n| n.has_tag_name((AC, "txMk"))) {
        if !mark.parent().is_some_and(|list| hangs(list, place)) {
            continue;
        }
        let number = |name| mark.attribute(name).and_then(|v| v.parse::<usize>().ok());
        let len = number("len").unwrap_or(0);
        if len > 0 {
            match shift(edits, number("cp").unwrap_or(0), len) {
                Some(start) => {
                    patches.extend(set_attr(text, mark, "cp", Some(&start.to_string())));
                }
                None => {
                    broken += 1;
                    patches.extend(set_attr(text, mark, "cp", Some("0")));
                    patches.extend(set_attr(text, mark, "len", None));
                }
            }
        }
        for context in mark.children().filter(|n| n.has_tag_name((AC, "context"))) {
            for (name, value) in [
                ("len", units.len().to_string()),
                ("hash", digest(units).to_string()),
            ] {
                if context.attribute(name).is_some() {
                    patches.extend(set_attr(text, context, name, Some(&value)));
                }
            }
        }
    }
    (patches, broken)
}

fn hangs(list: Node<'_, '_>, place: &Place<'_>) -> bool {
    let id = |n: Node<'_, '_>, name| n.attribute(name).and_then(|v| v.parse::<u32>().ok());
    let page = list
        .children()
        .filter(|n| n.tag_name().namespace() == Some(PC))
        .find_map(|n| id(n, "sldId"));
    let marks = || {
        list.children()
            .filter(|n| n.tag_name().namespace() == Some(AC))
    };
    // 组合里的元素外面还套着组合的标记，最里面的是最后一个。
    let shape = marks()
        .filter(|n| n.tag_name().name().ends_with("Mk"))
        .filter_map(|n| id(n, "id"))
        .next_back();
    let cell = marks()
        .find(|n| n.tag_name().name() == "tcMk")
        .map(|n| (n.attribute("rowId"), n.attribute("colId")));
    page == Some(place.slide_id)
        && shape == Some(place.shape)
        && cell == place.cell.map(|(row, col)| (Some(row), Some(col)))
}

/// 选中的字挪到哪；改动碰到了选中的字是 `None`。紧挨着前面插的往后推，紧挨着后面插的不动。
pub(super) fn shift(edits: &[TextEdit], start: usize, len: usize) -> Option<usize> {
    let mut moved = start;
    for e in edits {
        if e.at + e.old <= start {
            moved = moved + e.new - e.old;
        } else if e.at < start + len {
            return None;
        }
    }
    Some(moved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selections_move_or_break() {
        let edit = |at, old, new| [TextEdit { at, old, new }];
        for (edits, want) in [
            (edit(0, 0, 3), Some(8)),
            (edit(5, 0, 3), Some(8)),
            (edit(1, 4, 0), Some(1)),
            (edit(7, 0, 3), Some(5)),
            (edit(7, 2, 0), Some(5)),
            (edit(6, 0, 1), None),
            (edit(4, 2, 2), None),
            (edit(6, 3, 1), None),
        ] {
            assert_eq!(shift(&edits, 5, 2), want, "{edits:?}");
        }
    }
}
