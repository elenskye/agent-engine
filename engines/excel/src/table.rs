//! 表格对象和透视表（`excel_table`）：新建、改、删表格对象（「转换为区域」）和透视表。只改 .xlsx、.xlsm，
//! 只交回核对过的新文件。各部分：`names` 表格名、列名的规矩，`objects` 表格对象部件和表上 `tableParts` 的写法，
//! `apply` 排一批、按 `docs/design.md` §8.6 的先后做、打包，`pivot` 透视表的读、建、删和写出（只写定义，`recalc` 时借 Excel 刷新、读回 `PivotBack`），`pivot_edit` 改已有的。公式里的结构化引用怎么认、
//! 怎么改在 `crate::structured`。独立核对在 `verify::table`（不调用这里的函数）。做法见 `docs/design.md` §8.6、
//! `docs/decisions.md`「表格对象和透视表」。

mod apply;
pub(crate) mod names;
pub(crate) mod objects;
pub(crate) mod pivot;
mod pivot_edit;

use crate::edit::EditResult;
use crate::{Book, Error, Open, Result, verify};
use serde::{Deserialize, Serialize};

fn yes() -> bool {
    true
}

fn medium2() -> String {
    "TableStyleMedium2".into()
}

/// 汇总行一列怎么算。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Total {
    /// 列名或列字母。
    pub column: String,
    /// sum、average、count、count_numbers、max、min、std_dev、var、none。
    #[serde(default)]
    pub function: Option<String>,
    /// 写字（如「合计」），写了就不看 `function`。
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AddTable {
    #[serde(default)]
    pub sheet: String,
    pub range: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default = "yes")]
    pub header: bool,
    /// 空字符串不要样式。
    #[serde(default = "medium2")]
    pub style: String,
    #[serde(default)]
    pub totals_row: bool,
    #[serde(default)]
    pub totals: Vec<Total>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditTable {
    pub table: String,
    #[serde(default)]
    pub range: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub style: Option<String>,
    #[serde(default)]
    pub totals_row: Option<bool>,
    #[serde(default)]
    pub totals: Option<Vec<Total>>,
}

/// 透视表的值字段。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PivotValue {
    pub field: String,
    #[serde(default)]
    pub function: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub number_format: Option<String>,
    /// 显示成占比：total、row、column；none 是原来的数。
    #[serde(default)]
    pub percent_of: Option<String>,
}

/// 报表筛选字段。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PivotFilter {
    pub field: String,
    #[serde(default)]
    pub value: Option<String>,
}

/// 一个行、列字段怎么排。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PivotSort {
    pub field: String,
    #[serde(default)]
    pub descending: bool,
    /// 按哪个值字段（显示名，或字段名）的总计排；不写按字段自己的项排。
    #[serde(default)]
    pub by: Option<String>,
}

/// 日期分组。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PivotGroup {
    pub field: String,
    pub by: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AddPivot {
    pub source: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub sheet: Option<String>,
    #[serde(default)]
    pub cell: Option<String>,
    #[serde(default)]
    pub new_sheet: Option<String>,
    #[serde(default)]
    pub rows: Vec<String>,
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub values: Vec<PivotValue>,
    #[serde(default)]
    pub filters: Vec<PivotFilter>,
    #[serde(default)]
    pub group: Vec<PivotGroup>,
    /// both（默认）、right 只要右边的总计列、bottom 只要最下面的总计行、none。
    #[serde(default)]
    pub grand_totals: Option<String>,
    #[serde(default)]
    pub sort: Vec<PivotSort>,
}

/// 改已有的透视表：给了的几样整份换掉，没给的原样。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditPivot {
    pub pivot: String,
    pub sheet: String,
    /// 新名字。
    pub to: Option<String>,
    pub source: Option<String>,
    pub rows: Option<Vec<String>>,
    pub columns: Option<Vec<String>>,
    /// 和原来同一个字段的沿用原来的写法，只换写了的几样。
    pub values: Option<Vec<PivotValue>>,
    /// 原来就在筛选里的，不写 `value` 保持原来选的，空字符串是全部。
    pub filters: Option<Vec<PivotFilter>>,
    pub grand_totals: Option<String>,
    pub sort: Option<Vec<PivotSort>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeletePivot {
    pub pivot: String,
    #[serde(default)]
    pub sheet: String,
}

/// 一批表格对象、透视表的改动。位置都按改之前读到的写；`add_pivots.source` 写这一批做完以后的名字。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TableRequest {
    pub add_tables: Vec<AddTable>,
    pub edit_tables: Vec<EditTable>,
    /// 变回普通区域的表格对象名字。
    pub delete_tables: Vec<String>,
    pub add_pivots: Vec<AddPivot>,
    pub edit_pivots: Vec<EditPivot>,
    pub delete_pivots: Vec<DeletePivot>,
    pub check_only: bool,
    /// 写完借 Excel 刷新、读回（工具层做）；规划只用它决定提不提醒「要 Excel 打开时刷新才有数」。
    pub recalc: bool,
}

impl TableRequest {
    /// 一项改动都没给（只给了 file）。
    pub fn is_empty(&self) -> bool {
        self.add_tables.is_empty()
            && self.edit_tables.is_empty()
            && self.delete_tables.is_empty()
            && self.add_pivots.is_empty()
            && self.edit_pivots.is_empty()
            && self.delete_pivots.is_empty()
    }
}

/// 新建、改、删表格对象和透视表：一批一起过，预览也生成、也核对。
pub fn table(bytes: &[u8], open: &Open<'_>, request: &TableRequest) -> Result<EditResult> {
    if let Some(cancel) = open.cancel {
        cancel.check()?;
    }
    if request.is_empty() {
        return Err(Error::InvalidEdit("没有指定表格对象或透视表的改动"));
    }
    crate::edit::guarded(
        bytes,
        open,
        request.check_only,
        || {
            Ok(EditResult {
                rejected: vec![
                    "CSV、TSV 是纯文字，存不了表格对象和透视表：先用 excel_create 建成 .xlsx"
                        .into(),
                ],
                ..EditResult::default()
            })
        },
        || apply::run(bytes, open, request),
        |before, out| verify::table(before, out, request, open),
    )
}

/// 借 Excel 刷新后读回的一张透视表（`excel_table` 的 `recalc`）。
#[derive(Debug, Clone, Serialize)]
pub struct PivotBack {
    pub name: String,
    pub sheet: String,
    /// 刷新后占的范围（含上面的筛选字段）；没刷新出来是空的。
    pub area: String,
    pub refreshed: bool,
    /// 每行的格子，写法同 `excel_read` 的 table 视图。
    pub rows: Vec<Vec<String>>,
    #[serde(skip)]
    pub row_numbers: Vec<u32>,
    pub truncated: bool,
}

const BACK_ROWS: u32 = 50;
const BACK_COLS: u32 = 20;

/// 这一批新建、改过的缓存（`fresh`，`office::fresh_caches`）的透视表（新建的、数据源变了的），在 Excel
/// 算好的那份里读出来。
pub(crate) fn pivots_after(
    new: &[u8],
    open: &Open<'_>,
    after: &Book,
    fresh: &[String],
) -> Result<Vec<PivotBack>> {
    let ours = Book::open(new, open)?;
    let done = after.pivots();
    let mut out = vec![];
    let ours_fresh = ours.pivots().into_iter().filter(|p| {
        p.refresh_on_open
            && p.cache
                .as_deref()
                .is_some_and(|c| fresh.iter().any(|f| f.eq_ignore_ascii_case(c)))
    });
    for p in ours_fresh {
        let mut back = PivotBack {
            name: p.name.clone(),
            sheet: p.sheet.clone(),
            area: String::new(),
            refreshed: false,
            rows: vec![],
            row_numbers: vec![],
            truncated: false,
        };
        let got = done.iter().find(|q| {
            q.sheet.eq_ignore_ascii_case(&p.sheet) && q.name.eq_ignore_ascii_case(&p.name)
        });
        if let Some(q) = got
            && (q.area.first_col, q.area.first_row) != (q.area.last_col, q.area.last_row)
        {
            let mut a = q.area;
            if q.pages > 0 {
                a.first_row = a.first_row.saturating_sub(q.pages.saturating_add(1)).max(1);
                a.last_col = a.last_col.max(a.first_col + 1);
            }
            let sheet = after.sheet(&q.sheet)?;
            let last_row = a.last_row.min(a.first_row + BACK_ROWS - 1);
            let last_col = a.last_col.min(a.first_col + BACK_COLS - 1);
            back.truncated = last_row < a.last_row || last_col < a.last_col;
            for r in a.first_row..=last_row {
                let cells: Vec<String> = (a.first_col..=last_col)
                    .map(|c| {
                        sheet
                            .cell(c, r)
                            .map(crate::read::table_cell)
                            .unwrap_or_default()
                    })
                    .collect();
                if cells.iter().any(|c| !c.is_empty()) {
                    back.rows.push(cells);
                    back.row_numbers.push(r);
                }
            }
            if !back.rows.is_empty() {
                back.refreshed = true;
                back.area = a.to_string();
            } else {
                back.truncated = false;
            }
        }
        out.push(back);
    }
    Ok(out)
}

impl PivotBack {
    /// 文字：小标题和 table 视图的行；没刷新出来照实说。
    pub(crate) fn lines(&self) -> Vec<String> {
        if !self.refreshed {
            return vec![format!(
                "透视表「{}」Excel 没刷新出来（可能是 Excel 版本太旧或数据源有问题），打开文件看一眼",
                self.name
            )];
        }
        let mut out = vec![format!(
            "「{}」在「{}」{}：",
            self.name, self.sheet, self.area
        )];
        for (r, cells) in self.row_numbers.iter().zip(&self.rows) {
            out.push(crate::read::markdown_line(*r, false, cells));
        }
        if self.truncated {
            out.push("（超过 50 行或 20 列，没列完；用 excel_read 读这份新文件）".into());
        }
        out
    }
}
