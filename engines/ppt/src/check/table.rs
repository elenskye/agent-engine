//! 表格：每一行要多高。
use super::measure::{self, Scale};
use crate::model::Table;

pub(super) struct Row {
    /// 文件里写的高，磅。
    pub written: f64,
    /// 装下最高的一格要多高，不低于写的。
    pub needed: f64,
}

impl Row {
    pub fn extra(&self) -> f64 {
        self.needed - self.written
    }
}

pub(super) fn rows(table: &Table) -> Vec<Row> {
    let mut rows: Vec<_> = table
        .rows
        .iter()
        .map(|row| {
            let written = row.height as f64 / measure::POINT;
            Row {
                written,
                needed: written,
            }
        })
        .collect();
    let mut merged = Vec::new();
    for (r, row) in table.rows.iter().enumerate() {
        for (c, cell) in row.cells.iter().enumerate().filter(|(_, c)| !c.covered) {
            let [left, top, right, bottom] =
                [0, 1, 2, 3].map(|i| cell.insets[i].value as f64 / measure::POINT);
            let width: f64 = table
                .columns
                .iter()
                .skip(c)
                .take(cell.col_span.max(1) as usize)
                .map(|&w| w as f64 / measure::POINT)
                .sum();
            let Some(flow) = measure::flow(&cell.text, width - left - right, Scale::NONE) else {
                continue;
            };
            let needed = flow.height - flow.lead + top + bottom;
            let last = (r + cell.row_span.max(1) as usize - 1).min(rows.len() - 1);
            if last == r {
                rows[r].needed = rows[r].needed.max(needed);
            } else {
                merged.push((last, r, needed));
            }
        }
    }
    // 先满足结束较早的合并格，已有的撑高也算进去。
    merged.sort_by_key(|&(last, _, _)| last);
    for (last, first, needed) in merged {
        let have: f64 = rows[first..=last].iter().map(|r| r.needed).sum();
        rows[last].needed += (needed - have).max(0.);
    }
    rows
}

/// `B3`：列字母、行号，从 1 起。
pub(super) fn address(row: usize, column: usize) -> String {
    let mut letters = vec![];
    let mut n = column + 1;
    while n > 0 {
        n -= 1;
        letters.push(char::from(b'A' + (n % 26) as u8));
        n /= 26;
    }
    letters.iter().rev().collect::<String>() + &(row + 1).to_string()
}
