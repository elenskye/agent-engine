//! engine-excel：Pith、Pomelo 共用的表格引擎。
//!
//! 读与查：`Book::open` 只读工作簿，格子要用时流式读；`Book::outline` 概况，`Book::read` 按行号、按条件查，
//! `Book::grid`、`Book::text` 整张表的文字，`Book::sheet` 整张表读进来。认的格式：.xlsx / .xlsm、CSV（编码用
//! engine-core 的）、.xls / .xlsb / .ods（calamine）、Excel 2003 的 XML、Numbers（macOS 上借 Numbers 导出）；
//! 冒充 .xls 的网页报 `web_page`。`Book::find` 找字（engine-core 的 find，一行一个单元）；给 Agent 的工具包在
//! [`tools`]（命令行 `engine`）。[`edit`] 提供编辑与新建，只交回核对后的新文件。设计见 `docs/design.md`，版本见
//! `ROADMAP.md`，接线见 `docs/toolkit.md`。
//!
//! ```no_run
//! # fn main() -> engine_excel::Result<()> {
//! use engine_excel::{Book, Cond, Op, Open, Read};
//! let bytes = std::fs::read("预算.xlsx").unwrap();
//! let book = Book::open(&bytes, &Open::new("预算.xlsx"))?;
//! println!("{}", book.outline()?.text());
//! let rows = book.read(&Read {
//!     sheet: "预算 表".into(),
//!     rows: Some("3-200".into()),
//!     filter: vec![Cond { column: Some("金额".into()), op: Op::Gt, value: "1000".into() }],
//!     ..Read::default()
//! })?;
//! println!("{}", rows.text); // 3：A=房租 | B=3000 | C=2026-10-01 | D==B3*2（结果 6000）……
//! # Ok(())
//! # }
//! ```

pub mod addr;
mod book;
pub mod calc;
mod cancel;
pub mod chart;
mod csv;
mod drawing;
pub mod edit;
mod error;
mod find;
mod flow;
pub mod format;
mod formula;
pub mod image;
pub mod numbers;
mod objects;
pub mod office;
mod old;
pub mod pages;
mod pkg;
mod read;
#[cfg(feature = "samples")]
pub mod samples;
pub mod sheets;
mod sniff;
mod steps;
mod structured;
pub mod table;
mod tables;
pub mod tools;
mod value;
pub mod verify;
mod xlsx;
mod xml;
mod xml2003;
mod xmlns;

pub use addr::Area;
pub use book::{
    Book, CheckItem, CondItem, Counts, FilterInfo, FilterItem, Fixed, Limits, Open, Outline, Row,
    Sheet, SheetInfo, SheetKind, SheetOutline, Visibility,
};
pub use calc::{Calc, CalcAsk, CalcCell};
pub use cancel::{Cancel, Cancelled};
pub use csv::CsvInfo;
/// CSV 的编码（engine-core 的）。
pub use engine_core::encoding::{DetectedBy, Encoding, Newline};
/// find 的问法和答法（engine-core 的）。
pub use engine_core::find::{Found, Hit, Match, Query, Source};
pub use error::{Error, Result};
pub use find::{ExcelLoc, FindScope, Hidden, Part, Within};
pub use objects::{
    AutoFilter, CfRule, DataCheck, DefinedName, Dxf, FilterColumn, FilterCond, Link, Note,
    SheetObjects,
};
pub use office::Office;
pub use pages::{PagesAsk, Printed};
pub use read::{Cond, Grid, GridRow, Op, Read, Rows, View};
pub use sniff::{Format, sniff};
pub use tables::{PivotInfo, PivotSortInfo, PivotSource, PivotValueInfo, TableInfo};
pub use value::{Cell, OFFSET_1904, Value, date_text, number_text, parse_date};

/// 引擎版本，和 `Cargo.toml` 一致。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    #[test]
    fn version_matches_manifest() {
        assert_eq!(super::VERSION, "1.7.1");
    }
}
