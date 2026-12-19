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
    table
        .rows
        .iter()
        .map(|row| {
            let written = row.height as f64 / measure::POINT;
            let cells = row
                .cells
                .iter()
                .enumerate()
                .filter(|(_, c)| !c.covered && c.row_span <= 1);
            let needed = cells
                .filter_map(|(i, cell)| {
                    let [left, top, right, bottom] =
                        [0, 1, 2, 3].map(|i| cell.insets[i].value as f64 / measure::POINT);
                    let width: f64 = table
                        .columns
                        .iter()
                        .skip(i)
                        .take(cell.col_span.max(1) as usize)
                        .map(|&w| w as f64 / measure::POINT)
                        .sum();
                    let flow = measure::flow(&cell.text, width - left - right, Scale::NONE)?;
                    Some(flow.height - flow.lead + top + bottom)
                })
                .fold(written, f64::max);
            Row { written, needed }
        })
        .collect()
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
