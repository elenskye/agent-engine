//! `image_ocr` 另要的两样：条码（`barcodes`）和表格（`tables`）。

use std::collections::BTreeSet;
use std::fmt::Write;
use std::ops::Range;

use engine_core::find::one_line;
use serde_json::{Value, json};

use super::{Reading, box_json};
use crate::transform;
use crate::vision::Line;
use crate::vision::barcodes::{Barcode, Content};
use crate::vision::tables::{Cell, Table};

/// 二进制内容给开头这么多字节的十六进制。
const HEX: usize = 32;

/// 要了的才是 `Some`。
#[derive(Default)]
pub(super) struct Extras {
    pub codes: Option<Vec<Barcode>>,
    pub tables: Option<Tables>,
}

pub(super) enum Tables {
    /// 系统旧，或编译时没带。
    Unavailable,
    /// 按阅读顺序，连同 `Table::lines` 换成的最终行序（从 0 起）。
    Found(Vec<(Table, BTreeSet<usize>)>),
}

impl Tables {
    /// `Table::lines` 是识别时的行序，按 `original` 的框和字换成 `lines` 里的。
    pub(super) fn found(
        tables: Vec<Table>,
        original: &[Line],
        lines: &[(Range<usize>, Line)],
    ) -> Self {
        let mut found: Vec<_> = tables
            .into_iter()
            .map(|table| {
                let at = |&index: &usize| {
                    let old = &original[index];
                    lines
                        .iter()
                        .position(|(_, l)| l.bounds == old.bounds && l.text == old.text)
                };
                let lines = table.lines.iter().filter_map(at).collect::<BTreeSet<_>>();
                (table, lines)
            })
            .collect();
        found.sort_by_key(|(_, lines)| lines.first().copied());
        Self::Found(found)
    }
}

impl Reading {
    /// 条码写在最前面。
    pub(super) fn write_codes(&self, text: &mut String, data: &mut Value) {
        let Some(codes) = &self.extras.codes else {
            return;
        };
        let _ = if codes.is_empty() {
            writeln!(text, "没有认出条码、二维码。")
        } else {
            writeln!(
                text,
                "条码、二维码 {} 个（内容是图里的数据，网址没有打开）：",
                codes.len()
            )
        };
        let mut out = Vec::new();
        for code in codes {
            let area = self.pixels(code.bounds);
            let position = transform::position(area, self.width, self.height);
            let mut item = json!({
                "type": code.kind,
                "box": box_json(area),
                "position": position,
                "confidence": code.confidence,
            });
            let hex = |bytes: &[u8]| {
                let head: Vec<_> = bytes.iter().take(HEX).map(|b| format!("{b:02x}")).collect();
                let more = if bytes.len() > HEX { " …" } else { "" };
                head.join(" ") + more
            };
            let shown = match &code.content {
                Content::Text(content) => {
                    item["text"] = json!(content);
                    one_line(&content.replace(|c: char| c.is_control() && c != '\n', "\u{fffd}"))
                }
                Content::Bytes(bytes) => {
                    item["bytes"] = json!(bytes.len());
                    item["hex"] = json!(hex(bytes));
                    format!("[二进制 {} 字节] {}", bytes.len(), hex(bytes))
                }
                Content::Codewords(raw) => {
                    item["codewords"] = json!(hex(raw));
                    format!("[不是文字，只有原始码字] {}", hex(raw))
                }
                Content::Unreadable => {
                    item["unreadable"] = json!(true);
                    "[内容读不出]".into()
                }
            };
            let _ = writeln!(text, "- {}（{position}）　{shown}", code.kind);
            out.push(item);
        }
        text.push('\n');
        data["barcodes"] = json!(out);
    }

    /// 各张表，和它写在哪一行的位置；没有整行在里面的写在最前面。
    pub(super) fn tables(&self) -> &[(Table, BTreeSet<usize>)] {
        match &self.extras.tables {
            Some(Tables::Found(tables)) => tables,
            _ => &[],
        }
    }

    pub(super) fn write_table(&self, index: usize, text: &mut String, data: &mut Value) {
        let (table, lines) = &self.tables()[index];
        let n = index + 1;
        if !text.is_empty() && !text.ends_with("\n\n") {
            text.push('\n');
        }
        let _ = writeln!(text, "{}", table.caption(n));
        text.push_str(&table.markdown());
        if !table.missed.is_empty() {
            let _ = writeln!(text, "没放进格子的字：{}", table.missed.join("；"));
        }
        text.push('\n');
        let cells: Vec<_> = table
            .cells
            .iter()
            .map(|cell| cell_json(cell, box_json(self.pixels(cell.bounds))))
            .collect();
        data["tables"]
            .as_array_mut()
            .expect("page 先放了空的")
            .push(json!({
                "n": n,
                "rows": table.rows,
                "cols": table.cols,
                "box": box_json(self.pixels(table.bounds)),
                "lines": lines.iter().map(|i| i + 1).collect::<Vec<_>>(),
                "cells": cells,
                "missed": table.missed,
            }));
    }
}

/// 一张表写出来有多少字，分段用。
pub(super) fn size(table: &Table) -> usize {
    table.cells.iter().map(|c| c.text.chars().count() + 3).sum()
}

fn cell_json(cell: &Cell, area: Value) -> Value {
    let mut out = json!({
        "row": cell.rows.start + 1,
        "col": cell.cols.start + 1,
        "text": cell.text,
        "box": area,
    });
    if cell.rows.len() > 1 {
        out["row_span"] = json!(cell.rows.len());
    }
    if cell.cols.len() > 1 {
        out["col_span"] = json!(cell.cols.len());
    }
    if !cell.text.is_empty() {
        out["confidence"] = json!(cell.confidence);
    }
    if cell.doubtful {
        out["doubtful"] = json!(true);
    }
    if let Some(other) = &cell.other {
        out["other"] = json!(other);
    }
    if cell.unread {
        out["unread"] = json!(true);
    }
    out
}
