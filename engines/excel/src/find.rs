//! 统一的 find（engine-core 的 `Finder`，设计稿 §4、`docs/decisions.md`「find」）。
//!
//! 一行是一个单元：这一行的格子按列排好、中间用一个私用区的字隔开，交给 `Finder`。整句命中不会跨格（查询里去掉
//! 了这个字，归一化也不动它），所以整句总在一格里；整句找不到时按词找，几个词在同一行就算（站主 2026-11-28 定）。
//! 每处命中再按字节区间落回是哪一格。比的是归一化后的文字（简繁、全角半角、大小写……），交回的是格子原样的文字；
//! 前后文取同一行里的，格子之间写成 ` | `。

use crate::addr::{Area, cell_name, col_name};
use crate::book::{Book, Row, SheetKind, Visibility};
use crate::error::{Error, Result};
use crate::flow::Flow;
use crate::sniff::Format;
use engine_core::find::{Finder, Found, Hit, Query, Source};
use serde::{Deserialize, Serialize};
use std::ops::Range;

/// 格子之间的分隔（私用区的字：归一化不动它，不是空白也不是字母数字，按词找时算词的边界）。
const SEP: char = '\u{E000}';
/// 交回的前后文里，格子之间写成这样。
const SEP_SHOWN: &str = " | ";

/// 在哪里找。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Within {
    /// 格子显示的样子（日期、百分比按显示的找；公式格找它的结果）。
    #[default]
    Values,
    /// 公式的文字（`=SUM(B4:B8)`），只看有公式的格子。
    Formulas,
    /// 两样都找，各算各的。
    Both,
}

/// 命中在格子的哪一部分。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Value,
    Formula,
}

/// 命中的格子是隐藏的（表、行、列；都有时取前面的）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hidden {
    Sheet,
    Row,
    Column,
}

/// 命中的位置：表名、单元格地址（物理行号、列号从 1 起）、这一列的表头、这一行的行名。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExcelLoc {
    pub sheet: String,
    /// `B3`。
    pub cell: String,
    pub row: u32,
    pub col: u32,
    /// 表头行里同一列的字（命中在表头行本身时没有）。
    pub header: Option<String>,
    /// 这一行最左边的文字格（就是命中的这一格时没有）。
    pub row_label: Option<String>,
    pub within: Part,
    pub hidden: Option<Hidden>,
    /// 给人、给模型看的写法：`表「预算 表」B3（金额 · 房租）`；只有一张表时不写表名；CSV 写 `第 3 行 B 列（金额）`。
    pub label: String,
}

/// `excel_find` 的范围。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FindScope {
    /// 只在这几张表里找（规矩同 [`Book::index`]）；不写就找所有表，隐藏的表也找、标出来。
    pub sheets: Vec<String>,
    /// 只在这个区域里找：`A1:F200`、`B3`。
    pub range: Option<String>,
    pub within: Within,
    /// 表头是第几行；不写就猜（和 `excel_read` 一样）。
    pub header_row: Option<u32>,
}

/// 扫的时候记下的，找完再写成 [`ExcelLoc`]（隐藏的列要读完表尾才知道）。
struct Pending {
    sheet: usize,
    row: u32,
    col: u32,
    part: Part,
    row_hidden: bool,
    row_label: Option<(u32, String)>,
}

/// 一张表找完以后知道的。
#[derive(Default)]
struct SheetMeta {
    header_row: Option<u32>,
    header: Vec<(u32, String)>,
    hidden_cols: Vec<(u32, u32)>,
}

/// 这一行的一段：格子原样文字在单元里的字节区间。
struct Seg {
    range: Range<usize>,
    col: u32,
    part: Part,
}

impl Book {
    /// 找一个词或一句话（`excel_find`）：按表、按行、按列的顺序交命中。位置见 [`ExcelLoc`]。
    pub fn find(&self, query: &Query, scope: &FindScope) -> Result<Found<ExcelLoc>> {
        let area = match scope.range.as_deref().map(str::trim) {
            Some(r) if !r.is_empty() => Some(Area::parse(r).ok_or_else(|| Error::BadAddress {
                text: r.to_string(),
            })?),
            _ => None,
        };
        let mut idxs = vec![];
        for s in &scope.sheets {
            let i = self.index(s)?;
            if !idxs.contains(&i) {
                idxs.push(i);
            }
        }
        if scope.sheets.is_empty() {
            idxs = (0..self.sheets.len()).collect();
        }
        idxs.sort_unstable();
        // 查询里不能有分隔用的字，整句才不会跨格
        let mut query = query.clone();
        query.text = query.text.replace(SEP, " ");
        let mut finder: Finder<Pending> = Finder::new(&query);
        let mut metas: Vec<SheetMeta> = (0..self.sheets.len())
            .map(|_| SheetMeta::default())
            .collect();
        let (values, formulas) = match scope.within {
            Within::Values => (true, false),
            Within::Formulas => (false, true),
            Within::Both => (true, true),
        };
        for idx in idxs {
            if self.sheets[idx].kind == SheetKind::Chart {
                continue;
            }
            let (header_row, header) = self.header_of(idx, scope.header_row)?;
            let from = area.map_or(1, |a| a.first_row);
            let out = self.scan(idx, true, from, &mut |row: Row| {
                if row.row < from {
                    return Flow::Go;
                }
                if area.is_some_and(|a| row.row > a.last_row) {
                    return Flow::Stop;
                }
                let mut text = String::new();
                let mut segs: Vec<Seg> = vec![];
                let mut push = |s: &str, col: u32, part: Part| {
                    if s.is_empty() {
                        return;
                    }
                    if !text.is_empty() {
                        text.push(SEP);
                    }
                    let start = text.len();
                    text.push_str(&s.replace(SEP, " "));
                    segs.push(Seg {
                        range: start..text.len(),
                        col,
                        part,
                    });
                };
                for c in &row.cells {
                    if area.is_some_and(|a| !a.contains(c.col, row.row)) {
                        continue;
                    }
                    if values {
                        push(&c.display(), c.col, Part::Value);
                    }
                    if formulas && let Some(f) = &c.formula {
                        push(&format!("={f}"), c.col, Part::Formula);
                    }
                }
                if segs.is_empty() {
                    return Flow::Go;
                }
                let row_label = row
                    .cells
                    .iter()
                    .find(|c| c.formula.is_none() && c.value.is_text())
                    .map(|c| (c.col, crate::book::name(&c.display())));
                finder.scan(&text, Source::Text, |r| {
                    let seg = segs
                        .iter()
                        .find(|s| r.start < s.range.end)
                        .unwrap_or(&segs[segs.len() - 1]);
                    Pending {
                        sheet: idx,
                        row: row.row,
                        col: seg.col,
                        part: seg.part,
                        row_hidden: row.hidden,
                        row_label: row_label.clone(),
                    }
                });
                Flow::Go
            })?;
            metas[idx] = SheetMeta {
                header_row,
                header,
                hidden_cols: out.frame.map(|f| f.hidden_cols).unwrap_or_default(),
            };
        }
        self.check()?;
        let found = finder.finish();
        let hits = found
            .hits
            .into_iter()
            .map(|h| Hit {
                location: self.loc(&h.location, &metas[h.location.sheet]),
                before: h.before.replace(SEP, SEP_SHOWN),
                matched: h.matched,
                after: h.after.replace(SEP, SEP_SHOWN),
                how: h.how,
                source: h.source,
            })
            .collect();
        Ok(Found {
            hits,
            total: found.total,
            truncated: found.truncated,
        })
    }

    fn loc(&self, p: &Pending, meta: &SheetMeta) -> ExcelLoc {
        let info = &self.sheets[p.sheet];
        let hidden = if info.visibility != Visibility::Visible {
            Some(Hidden::Sheet)
        } else if p.row_hidden {
            Some(Hidden::Row)
        } else if meta
            .hidden_cols
            .iter()
            .any(|(a, b)| (*a..=*b).contains(&p.col))
        {
            Some(Hidden::Column)
        } else {
            None
        };
        let in_header = meta.header_row == Some(p.row);
        let header = (!in_header)
            .then(|| meta.header.iter().find(|(c, _)| *c == p.col))
            .flatten()
            .map(|(_, h)| h.clone());
        let row_label = p
            .row_label
            .as_ref()
            .filter(|(c, _)| !in_header && *c != p.col)
            .map(|(_, t)| t.clone());
        let cell = cell_name(p.col, p.row);
        let mut notes = vec![];
        let names: Vec<&str> = header
            .iter()
            .chain(row_label.iter())
            .map(String::as_str)
            .collect();
        if !names.is_empty() {
            notes.push(names.join(" · "));
        }
        if in_header {
            notes.push("表头".to_string());
        }
        if p.part == Part::Formula {
            notes.push("在公式里".to_string());
        }
        match hidden {
            Some(Hidden::Sheet) => notes.push("隐藏的表".to_string()),
            Some(Hidden::Row) => notes.push("隐藏的行".to_string()),
            Some(Hidden::Column) => notes.push("隐藏的列".to_string()),
            None => {}
        }
        let place = if self.format == Format::Csv {
            format!("第 {} 行 {} 列", p.row, col_name(p.col))
        } else if self.sheets.len() == 1 {
            cell.clone()
        } else {
            format!("表「{}」{cell}", info.name)
        };
        let label = if notes.is_empty() {
            place
        } else {
            format!("{place}（{}）", notes.join("，"))
        };
        ExcelLoc {
            sheet: info.name.clone(),
            cell,
            row: p.row,
            col: p.col,
            header,
            row_label,
            within: p.part,
            hidden,
            label,
        }
    }
}
