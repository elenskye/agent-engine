//! 表格：文档识别（macOS 26）给行列和合并格，格子里的字以普通识别的行为准。
//!
//! 为什么两样都要：文档识别的格子分得准，字却不如普通识别（常丢小数点、单个数字）。所以按位置把普通识别的字
//! 放进格子，再和文档识别的字对照；两边都没认出、格子里却有墨的，挑出来夹在认得的数字中间单独再认一次
//! （单个数字、`0` 孤零零的 Vision 认不出）。还是认不出就标 `unread`，落在格子外的字列进 `missed`，不悄悄丢。
//! 里面的坐标用原图的像素，左上角为原点。

#[cfg(any(target_os = "macos", test))]
mod again;
#[cfg(any(target_os = "macos", test))]
mod fill;
#[cfg(any(target_os = "macos", test))]
mod grid;

use std::fmt::Write;
use std::ops::Range;

#[cfg(any(target_os = "macos", test))]
use super::Line;
use super::{Bounds, Gray, Options, Page, documents};
use crate::Error;
use engine_core::Cancel;

/// 置信度低于它就算拿不准，和逐行识别一样。
#[cfg(any(target_os = "macos", test))]
const DOUBTFUL: f32 = 0.5;

/// 一张表。
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub rows: usize,
    pub cols: usize,
    /// 归一化坐标（左下原点），和 `Line::bounds` 一样。
    pub bounds: Bounds,
    /// 从上到下、从左到右；合并的格子只在左上那一格的位置出现一次。
    pub cells: Vec<Cell>,
    /// 普通识别认到、在表格外框里，却没有格子收的字。
    pub missed: Vec<String>,
    /// 整行都进了这张表的行（`Page::lines` 的行序），字都在 `cells` 和 `missed` 里。
    pub lines: Vec<usize>,
}

/// 一格。
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    /// 从 0 起，不含末尾。
    pub rows: Range<usize>,
    pub cols: Range<usize>,
    /// 格子里的几行用换行隔开。
    pub text: String,
    /// 这格最没把握的一行的置信度；空格是 1。
    pub confidence: f32,
    pub bounds: Bounds,
    /// 拿不准：置信度低，或两种识别认得不一样。
    pub doubtful: bool,
    /// 文档识别认成了别的。
    pub other: Option<String>,
    /// 格子里还有像字的墨没认出来。
    pub unread: bool,
}

/// 文档识别交回的一格。
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Found {
    /// 第几张表，从 0 起。
    pub table: usize,
    pub rows: Range<usize>,
    pub cols: Range<usize>,
    pub text: String,
    pub confidence: f32,
    /// 按字的方向从左上角起：左上、右上、右下、左下（归一化坐标）。
    pub corners: super::Quad,
}

/// 这台机器、这次编译认不认得了表格，条件和竖排一样。
pub fn available() -> bool {
    documents::available()
}

/// 认出图里的表格。`page` 是同一张图 `vision::read` 交回的（要逐字位置，`Positions::Search` 即可），
/// 只看它的横排行。认不了的系统报 `Unsupported`，先用 `available` 问。
pub fn read(
    gray: &Gray<'_>,
    page: &Page,
    options: &Options,
    cancel: &Cancel,
) -> Result<Vec<Table>, Error> {
    #[cfg(target_os = "macos")]
    {
        find(gray, page, &mut System { options, cancel }, cancel)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (gray, page, options, cancel);
        Err(Error::Unsupported("本机文字识别只在 macOS 上可用。"))
    }
}

/// 要用的两种系统识别。
#[cfg(any(target_os = "macos", test))]
trait Eyes {
    fn tables(&mut self, gray: &Gray<'_>) -> Result<Vec<Found>, Error>;
    /// 普通识别，整张认一遍。
    fn lines(&mut self, gray: &Gray<'_>) -> Result<Vec<Line>, Error>;
}

#[cfg(target_os = "macos")]
struct System<'a> {
    options: &'a Options,
    cancel: &'a Cancel,
}

#[cfg(target_os = "macos")]
impl Eyes for System<'_> {
    fn tables(&mut self, gray: &Gray<'_>) -> Result<Vec<Found>, Error> {
        #[cfg(feature = "documents")]
        {
            crate::sys::documents::tables(gray, self.options, self.cancel)
        }
        #[cfg(not(feature = "documents"))]
        {
            let _ = gray;
            Err(Error::Unsupported("这次编译没带表格识别。"))
        }
    }

    fn lines(&mut self, gray: &Gray<'_>) -> Result<Vec<Line>, Error> {
        let options = Options {
            positions: super::Positions::Search,
            ..self.options.clone()
        };
        super::recognize(gray, &options, self.cancel)
    }
}

#[cfg(any(target_os = "macos", test))]
fn find(
    gray: &Gray<'_>,
    page: &Page,
    eyes: &mut impl Eyes,
    cancel: &Cancel,
) -> Result<Vec<Table>, Error> {
    super::tiles::check(gray)?;
    let size = (f64::from(gray.width), f64::from(gray.height));
    let words = fill::words(&page.lines, size, page.turned);
    let mut tables = Vec::new();
    for grid in grid::find(gray, &words, page, eyes, cancel)? {
        cancel.check()?;
        // 歪得少的行只有外框，斜度照这张表的算，长行两头才不会落到隔壁行去。
        let mut words = fill::words(&page.lines, size, grid.angle());
        words.retain(|word| !fill::astray(&page.lines[word.line], size, grid.angle()));
        let mut filled = fill::Filled::new(&grid, &words);
        again::read(gray, &grid, &mut filled, eyes, cancel)?;
        tables.push(filled.table(&grid, size));
    }
    Ok(tables)
}

impl Table {
    /// 「表格 1（6 行 4 列）」。
    pub fn caption(&self, n: usize) -> String {
        format!("表格 {n}（{} 行 {} 列）", self.rows, self.cols)
    }

    /// Markdown 表，第一行当表头。合并的格子字写在左上那一格，其余写「〃」（同左、同上）。
    /// 拿不准的后面标「 ?」，有字没认出来的写「[没认出]」。
    pub fn markdown(&self) -> String {
        let mut shown = vec![vec![String::new(); self.cols]; self.rows];
        for cell in &self.cells {
            for row in cell.rows.clone() {
                for col in cell.cols.clone() {
                    let first = (row, col) == (cell.rows.start, cell.cols.start);
                    shown[row][col] = if first {
                        cell.shown()
                    } else if cell.text.is_empty() && !cell.unread {
                        String::new()
                    } else {
                        "〃".into()
                    };
                }
            }
        }
        let mut out = String::new();
        for (index, row) in shown.iter().enumerate() {
            let _ = writeln!(out, "| {} |", row.join(" | "));
            if index == 0 {
                let _ = writeln!(out, "|{}", " --- |".repeat(self.cols));
            }
        }
        out
    }
}

impl Cell {
    fn shown(&self) -> String {
        let mut text = self.text.replace('|', "\\|").replace('\n', "<br>");
        if self.unread {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str("[没认出]");
        }
        if self.doubtful {
            text.push_str(" ?");
        }
        text
    }
}

#[cfg(test)]
mod tests;
