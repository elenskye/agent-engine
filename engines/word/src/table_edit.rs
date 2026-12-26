//! 表格（设计稿 §12.4，`docs/decisions.md`「表格、图片、题注」）：`word_table` 的实现。增删行列、改格子的字、插整张新表
//! （默认三线表，带表题）、删整张表（连表题）。
//!
//! - **位置都按改之前的文档算**：`table` 是 `word_read` 的「表格 N」（全文第几个，套着的也算），行、格从 1 起；
//!   加删列按列宽表（`tblGrid`）的第几列，改格子按 `word_read` 的「第 r 行第 c 格」。
//! - **一张表上的几处改动一起写**：表格拆成行、格（没动的原字节照抄），先改格子的字、删加列，再删加行（新行照改完列的
//!   相邻行），整张表换成新的一段 XML。新行、新列照相邻的行、格（行属性、格属性、第一段的段落和字的格式）。
//! - **线**：格子上画的三线表（格子没有左右线）：最后一行换了，底线挪到新的最后一行；第一行换了，顶线挪到新的第一行；
//!   新行夹在中间时去掉照抄来的顶线、底线。线写在表格或表格样式上的不用管。
//! - **合并格**：竖并块、横跨的格子被切开的拒绝（`why` 写哪一格）；改合并块里不是第一格的拒绝。
//! - **核对**两层：`patch::verify_change`（表外的段一字不差、别的部件逐字节一样、元素个数正好是说好的增减），再用
//!   roxmltree 把新文件的表格逐张读出来比：行列数、每格的字、每行的格数（横跨合计）和列宽表、三线表的线、新表题是题注。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use engine_core::Cancel;
use roxmltree::{Node as X, NodeId};
use serde::{Deserialize, Serialize};

use crate::caption::{self, Caption, Seen};
use crate::document::Document;
use crate::edit::In;
use crate::focus::{self, ContainerShift};
use crate::outline;
use crate::patch::{self, Batch, Expect, Refused, Shift, child, is, kids, wval};
use crate::place::Place;
use crate::read::{Container, HeaderKind, Reading};
use crate::structure::TCPR_ORDER;
use crate::verify;
use crate::{Error, NS_W, Result};

/// 一次最多几处
pub const MAX_OPS: usize = 100;
/// 一张表最多几列（Word 的上限）
pub const MAX_COLS: usize = 63;
/// 一处最多加几行
pub const MAX_ROWS: usize = 1000;

/// 一厘米多少 twip
const TWIPS_PER_CM: f64 = 1440.0 / 2.54;

/// 改一格的字
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CellText {
    pub row: usize,
    pub col: usize,
    /// 新的字，`\n` 分段
    pub text: String,
    /// 格子现在的字开头一截，对不上不改
    #[serde(default)]
    pub was: Option<String>,
}

/// 一处改动（`word_table` 的 `ops` 每项）
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum TableOp {
    InsertRows {
        table: usize,
        /// 第几行后面（0 = 最前；参数名 `after_row`）
        #[serde(rename = "after_row")]
        after: usize,
        /// 每行各格的字
        rows: Vec<Vec<String>>,
        /// 表题或第一行某一格的开头，对不上不改（可不写）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    DeleteRows {
        table: usize,
        /// 第几行（参数名 `which`：`rows` 是加行时的字）
        #[serde(rename = "which")]
        rows: Vec<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    InsertColumns {
        table: usize,
        /// 第几列后面（0 = 最左；参数名 `after_col`）
        #[serde(rename = "after_col")]
        after: usize,
        /// 每行一格的字（按改之前的行），可以空（参数名 `texts`：`cells` 是改格子用的）
        #[serde(default, rename = "texts")]
        cells: Vec<String>,
        #[serde(default)]
        width_cm: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    DeleteColumns {
        table: usize,
        /// 第几列（参数名 `which`，和删行一样）
        #[serde(rename = "which")]
        cols: Vec<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    SetCells {
        table: usize,
        cells: Vec<CellText>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    Create {
        /// 在哪个容器（`word_edit` 的那几个）；文本框里的段照正文的编号
        #[serde(default, rename = "in", skip_serializing_if = "In::is_body")]
        place: In,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        section: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<HeaderKind>,
        para: usize,
        starts_with: String,
        #[serde(default)]
        head: Vec<String>,
        #[serde(default)]
        rows: Vec<Vec<String>>,
        /// three_line（默认）、grid、plain，或文档里的表格样式名
        #[serde(default)]
        look: Option<String>,
        /// 表题的题目（放表格上面）
        #[serde(default)]
        caption: Option<String>,
        #[serde(default)]
        caption_style: Option<String>,
        #[serde(default)]
        widths_cm: Option<Vec<f64>>,
    },
    Delete {
        table: usize,
        /// 表题或第一行某一格的开头
        was: String,
    },
}

impl TableOp {
    pub fn name(&self) -> &'static str {
        match self {
            TableOp::InsertRows { .. } => "insert_rows",
            TableOp::DeleteRows { .. } => "delete_rows",
            TableOp::InsertColumns { .. } => "insert_columns",
            TableOp::DeleteColumns { .. } => "delete_columns",
            TableOp::SetCells { .. } => "set_cells",
            TableOp::Create { .. } => "create",
            TableOp::Delete { .. } => "delete",
        }
    }

    /// 核对表格用的 `was`（表题或第一行某一格的开头）：delete 必写，别的可不写，create 没有
    fn was(&self) -> Option<&str> {
        match self {
            TableOp::InsertRows { was, .. }
            | TableOp::DeleteRows { was, .. }
            | TableOp::InsertColumns { was, .. }
            | TableOp::DeleteColumns { was, .. }
            | TableOp::SetCells { was, .. } => was.as_deref(),
            TableOp::Delete { was, .. } => Some(was),
            TableOp::Create { .. } => None,
        }
    }

    /// create 的位置
    pub(crate) fn place(&self) -> Place {
        match self {
            TableOp::Create {
                place,
                note,
                id,
                section,
                kind,
                ..
            } => Place {
                place: *place,
                note: *note,
                id: *id,
                section: *section,
                kind: *kind,
            },
            _ => Place::default(),
        }
    }

    /// 表格编号减掉前面的 `n` 个
    fn local(&self, n: usize) -> TableOp {
        let mut o = self.clone();
        match &mut o {
            TableOp::InsertRows { table, .. }
            | TableOp::DeleteRows { table, .. }
            | TableOp::InsertColumns { table, .. }
            | TableOp::DeleteColumns { table, .. }
            | TableOp::SetCells { table, .. }
            | TableOp::Delete { table, .. } => *table -= n,
            TableOp::Create { .. } => {}
        }
        o
    }

    pub(crate) fn table(&self) -> Option<usize> {
        match self {
            TableOp::InsertRows { table, .. }
            | TableOp::DeleteRows { table, .. }
            | TableOp::InsertColumns { table, .. }
            | TableOp::DeleteColumns { table, .. }
            | TableOp::SetCells { table, .. }
            | TableOp::Delete { table, .. } => Some(*table),
            TableOp::Create { .. } => None,
        }
    }
}

/// 参数的样子（不看文档）：不对交一句原因
pub fn check(ops: &[TableOp]) -> std::result::Result<(), String> {
    if ops.is_empty() {
        return Err("ops 是空的".into());
    }
    if ops.len() > MAX_OPS {
        return Err(format!("一次最多 {MAX_OPS} 处，分几次改"));
    }
    for (k, o) in ops.iter().enumerate() {
        let n = k + 1;
        if o.table() == Some(0) {
            return Err(format!("第 {n} 处：table 从 1 起"));
        }
        match o {
            TableOp::InsertRows { rows, .. } => {
                if rows.is_empty() {
                    return Err(format!("第 {n} 处（insert_rows）：rows 是空的"));
                }
                if rows.len() > MAX_ROWS {
                    return Err(format!("第 {n} 处：一次最多加 {MAX_ROWS} 行"));
                }
            }
            TableOp::DeleteRows { rows, .. } => {
                if rows.is_empty() || rows.contains(&0) {
                    return Err(format!("第 {n} 处（delete_rows）：which 写第几行，从 1 起"));
                }
            }
            TableOp::InsertColumns { width_cm, .. } => {
                if let Some(w) = width_cm
                    && !(w.is_finite() && *w > 0.0 && *w <= 100.0)
                {
                    return Err(format!("第 {n} 处：width_cm 要大于 0、不超过 100"));
                }
            }
            TableOp::DeleteColumns { cols, .. } => {
                if cols.is_empty() || cols.contains(&0) {
                    return Err(format!(
                        "第 {n} 处（delete_columns）：which 写第几列，从 1 起"
                    ));
                }
            }
            TableOp::SetCells { cells, .. } => {
                if cells.is_empty() {
                    return Err(format!("第 {n} 处（set_cells）：cells 是空的"));
                }
                if cells.iter().any(|c| c.row == 0 || c.col == 0) {
                    return Err(format!("第 {n} 处（set_cells）：row、col 从 1 起"));
                }
            }
            TableOp::Create {
                para,
                head,
                rows,
                widths_cm,
                ..
            } => {
                if *para == 0 {
                    return Err(format!("第 {n} 处（create）：para 从 1 起"));
                }
                if head.is_empty() && rows.iter().all(Vec::is_empty) {
                    return Err(format!("第 {n} 处（create）：head、rows 至少给一行"));
                }
                if rows.len() > MAX_ROWS {
                    return Err(format!("第 {n} 处：一张新表最多 {MAX_ROWS} 行"));
                }
                let cols = rows
                    .iter()
                    .map(Vec::len)
                    .chain([head.len()])
                    .max()
                    .unwrap_or(0);
                if cols > MAX_COLS {
                    return Err(format!("第 {n} 处：一张表最多 {MAX_COLS} 列"));
                }
                if let Some(ws) = widths_cm {
                    if ws.len() != cols {
                        return Err(format!(
                            "第 {n} 处：widths_cm 给了 {} 个，表格是 {cols} 列",
                            ws.len()
                        ));
                    }
                    if ws
                        .iter()
                        .any(|w| !(w.is_finite() && *w > 0.0 && *w <= 100.0))
                    {
                        return Err(format!("第 {n} 处：widths_cm 每个要大于 0、不超过 100"));
                    }
                }
            }
            TableOp::Delete { was, .. } => {
                if was.trim().is_empty() {
                    return Err(format!(
                        "第 {n} 处（delete）：was 写表题或第一行某一格开头的几个字"
                    ));
                }
            }
        }
    }
    Ok(())
}

/// 做了的一处
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TableDone {
    /// 第几处（`ops` 里的下标，从 0 起）
    pub op: usize,
    pub what: &'static str,
    /// 哪张表：改的、删的是改之前的「表格 N」；新插的是新文件里的
    pub table: usize,
    /// 给人看的一句：「表格 3 加了 1 行（第 5 行后）」
    pub label: String,
}

/// 动过的表格改完的样子
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Shape {
    /// 新文件里的「表格 N」
    pub table: usize,
    pub rows: usize,
    pub cols: usize,
    /// 改之前是「表格几」（新插的没有）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub was: Option<usize>,
}

/// `word_table` 的结果
#[derive(Clone, Debug, Serialize)]
pub struct TableApplied {
    #[serde(skip)]
    pub bytes: Vec<u8>,
    pub changed: Vec<TableDone>,
    pub rejected: Vec<Refused>,
    pub parts: Vec<String>,
    pub shifts: Vec<Shift>,
    /// 脚注、页眉页脚里段号的变化
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub container_shifts: Vec<ContainerShift>,
    pub warnings: Vec<String>,
    pub tables: Vec<Shape>,
    /// 加删了题注以后引擎重算、改了的域结果（`fields::refresh`）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<crate::fields::Change>,
    /// 加删了题注，等一批做完再重算
    #[serde(skip)]
    pub(crate) renumber: bool,
}

// ---------- 读表格 ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Vm {
    No,
    Restart,
    Continue,
}

struct Cell<'a, 'i> {
    node: X<'a, 'i>,
    /// 占第几列到第几列（从 1 起，含两头）
    c1: usize,
    c2: usize,
    vm: Vm,
    /// 格子里的段（改之前的段落编号，套着的表格里的也算）
    paras: Vec<usize>,
}

struct Row<'a, 'i> {
    node: X<'a, 'i>,
    cells: Vec<Cell<'a, 'i>>,
    header: bool,
    /// gridBefore、gridAfter
    edge: bool,
}

struct Tbl<'a, 'i> {
    index: usize,
    node: X<'a, 'i>,
    rows: Vec<Row<'a, 'i>>,
    grid: Vec<i64>,
    /// 行是表格的子元素、格是行的子元素，每行的格数合计和列宽表一样
    regular: bool,
    /// 每行的格数合计和列宽表一样
    gridded: bool,
    textbox: bool,
    revised: bool,
    /// 表格里的段（改之前的编号，按先后）
    paras: Vec<usize>,
}

impl Tbl<'_, '_> {
    fn first_para(&self) -> usize {
        self.paras.first().copied().unwrap_or(0)
    }
    fn last_para(&self) -> usize {
        self.paras.last().copied().unwrap_or(0)
    }
    fn cols(&self) -> usize {
        self.grid.len()
    }
}

fn nearest<'a, 'i>(n: X<'a, 'i>, name: &str) -> Option<X<'a, 'i>> {
    n.ancestors().skip(1).find(|a| is(a, name))
}

fn num_attr(n: Option<X>, attr: &str) -> Option<i64> {
    n?.attribute((NS_W, attr))?.parse().ok()
}

const REVISION: &[&str] = &[
    "ins",
    "del",
    "moveFrom",
    "moveTo",
    "cellIns",
    "cellDel",
    "cellMerge",
    "tblPrChange",
    "trPrChange",
    "tcPrChange",
    "pPrChange",
    "rPrChange",
    "tblGridChange",
    "sectPrChange",
    "tblPrExChange",
];

fn read_tables<'a, 'i>(body: X<'a, 'i>, para_of: &HashMap<NodeId, usize>) -> Vec<Tbl<'a, 'i>> {
    let mut out = Vec::new();
    for (i, t) in body.descendants().filter(|n| is(n, "tbl")).enumerate() {
        let mut regular = true;
        let mut gridded = true;
        let grid: Vec<i64> = child(t, "tblGrid")
            .map(|g| {
                g.children()
                    .filter(|c| is(c, "gridCol"))
                    .map(|c| num_attr(Some(c), "w").unwrap_or(0))
                    .collect()
            })
            .unwrap_or_default();
        let mut rows = Vec::new();
        for tr in t
            .descendants()
            .filter(|n| is(n, "tr") && nearest(*n, "tbl").map(|x| x.id()) == Some(t.id()))
        {
            if tr.parent().map(|p| p.id()) != Some(t.id()) {
                regular = false;
            }
            let trpr = child(tr, "trPr");
            let before = num_attr(trpr.and_then(|p| child(p, "gridBefore")), "val").unwrap_or(0);
            let after = num_attr(trpr.and_then(|p| child(p, "gridAfter")), "val").unwrap_or(0);
            let header = trpr
                .and_then(|p| child(p, "tblHeader"))
                .is_some_and(patch::on);
            let mut c = before.max(0) as usize + 1;
            let mut cells = Vec::new();
            for tc in tr
                .descendants()
                .filter(|n| is(n, "tc") && nearest(*n, "tr").map(|x| x.id()) == Some(tr.id()))
            {
                if tc.parent().map(|p| p.id()) != Some(tr.id()) {
                    regular = false;
                }
                let tcpr = child(tc, "tcPr");
                let span = num_attr(tcpr.and_then(|p| child(p, "gridSpan")), "val")
                    .unwrap_or(1)
                    .max(1) as usize;
                let vm = match tcpr.and_then(|p| child(p, "vMerge")) {
                    None => Vm::No,
                    Some(v) if wval(v) == Some("restart") => Vm::Restart,
                    Some(_) => Vm::Continue,
                };
                let paras = tc
                    .descendants()
                    .filter(|p| is(p, "p"))
                    .filter_map(|p| para_of.get(&p.id()).copied())
                    .collect();
                cells.push(Cell {
                    node: tc,
                    c1: c,
                    c2: c + span - 1,
                    vm,
                    paras,
                });
                c += span;
            }
            if cells.is_empty() {
                regular = false;
            }
            if c - 1 + after.max(0) as usize != grid.len() {
                gridded = false;
            }
            rows.push(Row {
                node: tr,
                cells,
                header,
                edge: before > 0 || after > 0,
            });
        }
        let paras = t
            .descendants()
            .filter(|p| is(p, "p"))
            .filter_map(|p| para_of.get(&p.id()).copied())
            .collect();
        out.push(Tbl {
            index: i + 1,
            node: t,
            textbox: t.ancestors().any(|a| is(&a, "txbxContent")),
            revised: t.descendants().any(|d| REVISION.iter().any(|r| is(&d, r))),
            rows,
            grid,
            regular,
            gridded,
            paras,
        });
    }
    out
}

/// 竖并块：（哪一列起，第几行到第几行，块的第一格在第几格）
fn vblocks(t: &Tbl) -> Vec<(usize, usize, usize, usize)> {
    let mut out = Vec::new();
    for (r, row) in t.rows.iter().enumerate() {
        for (ci, c) in row.cells.iter().enumerate() {
            if c.vm != Vm::Restart {
                continue;
            }
            let mut end = r;
            for next in &t.rows[r + 1..] {
                if next
                    .cells
                    .iter()
                    .any(|x| x.c1 == c.c1 && x.vm == Vm::Continue)
                {
                    end += 1;
                } else {
                    break;
                }
            }
            if end > r {
                out.push((c.c1, r + 1, end + 1, ci + 1));
            }
        }
    }
    out
}

// ---------- 改动想好 ----------

/// 一张表上说好的改动（位置都是改之前的）
#[derive(Default)]
struct Plan {
    del_rows: BTreeSet<usize>,
    /// 每处删了哪几行
    del_rows_by: Vec<(usize, Vec<usize>)>,
    /// （第几行后，每行的字，第几处）
    ins_rows: Vec<(usize, Vec<Vec<String>>, usize)>,
    del_cols: BTreeSet<usize>,
    del_cols_by: Vec<(usize, Vec<usize>)>,
    /// （第几列后，每行一格的字，宽 twip，第几处）
    ins_cols: Vec<(usize, Vec<String>, Option<i64>, usize)>,
    /// （行，格）→（新的字分段，第几处）
    set: BTreeMap<(usize, usize), (Vec<String>, usize)>,
    /// 同一格写了两次：（行，格，前一处，这一处）
    set_twice: Vec<(usize, usize, usize, usize)>,
    delete: Option<usize>,
}

impl Plan {
    fn touches_cols(&self) -> bool {
        !self.del_cols.is_empty() || !self.ins_cols.is_empty()
    }

    fn ops(&self) -> BTreeSet<usize> {
        let mut out = BTreeSet::new();
        out.extend(self.del_rows_by.iter().map(|x| x.0));
        out.extend(self.ins_rows.iter().map(|x| x.2));
        out.extend(self.del_cols_by.iter().map(|x| x.0));
        out.extend(self.ins_cols.iter().map(|x| x.3));
        out.extend(self.set.values().map(|x| x.1));
        out.extend(self.delete);
        out
    }

    fn deletes(&self) -> bool {
        !self.del_rows.is_empty() || !self.del_cols.is_empty() || self.delete.is_some()
    }

    /// 改完以后第 `r` 行（改之前的编号）有几格
    fn cells_after(&self, row: &Row) -> usize {
        row.cells
            .iter()
            .filter(|c| !(c.c1..=c.c2).all(|x| self.del_cols.contains(&x)))
            .count()
            + self.ins_cols.len()
    }
}

/// 在第 `after` 行后加的新行照哪一行写、是不是表头行（表头要一直连着排在最上面）
fn template_row(tbl: &Tbl, after: usize) -> (usize, bool) {
    let n = tbl.rows.len();
    let hdr = |r: usize| r >= 1 && r <= n && tbl.rows[r - 1].header;
    let header =
        (after == 0 && hdr(1)) || (after >= 1 && hdr(after) && after < n && hdr(after + 1));
    let tpl = if header {
        after.max(1)
    } else if after >= 1 && !hdr(after) {
        after
    } else {
        (after + 1..=n).find(|r| !hdr(*r)).unwrap_or(after.max(1))
    };
    (tpl, header)
}

#[derive(Clone, Debug, PartialEq)]
enum Look {
    ThreeLine,
    Grid,
    Plain,
    Style(String),
}

impl Look {
    fn label(&self) -> String {
        match self {
            Look::ThreeLine => "三线表".into(),
            Look::Grid => "全框线".into(),
            Look::Plain => "无框线".into(),
            Look::Style(s) => format!("表格样式「{s}」"),
        }
    }
}

/// 一张新表格
struct NewTable {
    op: usize,
    /// 插在改之前第几段后面（表格里的段：那张表最后一段）
    anchor: usize,
    /// 插在哪个字节
    at: usize,
    xml: String,
    /// 新加的段的字（按先后）
    paras: Vec<String>,
    rows: Vec<Vec<String>>,
    cols: usize,
    look: Look,
    head: bool,
    caption: Option<caption::Built>,
}

struct Cx<'a, 'i> {
    src: &'a str,
    w: String,
    reading: &'a Reading,
    root: X<'a, 'i>,
    ps: Vec<X<'a, 'i>>,
    tables: Vec<Tbl<'a, 'i>>,
    seen: Vec<Seen>,
    doc: &'a Document,
}

fn refuse(op: usize, what: &'static str, kind: &'static str, why: impl Into<String>) -> Refused {
    Refused {
        op,
        what,
        kind,
        why: why.into(),
    }
}

fn join(list: impl IntoIterator<Item = usize>) -> String {
    list.into_iter()
        .map(|x| x.to_string())
        .collect::<Vec<_>>()
        .join("、")
}

fn lines(text: &str) -> Vec<String> {
    text.replace("\r\n", "\n")
        .split('\n')
        .map(String::from)
        .collect()
}

impl<'a, 'i> Cx<'a, 'i> {
    fn table(
        &self,
        k: usize,
        what: &'static str,
        t: usize,
    ) -> std::result::Result<&Tbl<'a, 'i>, Refused> {
        let Some(tbl) = self.tables.get(t.wrapping_sub(1)) else {
            return Err(refuse(
                k,
                what,
                "bad_range",
                format!("没有表格 {t}：文档里一共 {} 个表格", self.tables.len()),
            ));
        };
        if tbl.textbox {
            return Err(refuse(
                k,
                what,
                "not_editable",
                format!("表格 {t} 在文本框里，文本框里的不改"),
            ));
        }
        if tbl.revised {
            return Err(refuse(
                k,
                what,
                "not_editable",
                format!("表格 {t} 里有修订，先用 word_revise 接受或拒绝"),
            ));
        }
        if what != "delete" && (!tbl.regular || tbl.rows.is_empty()) {
            return Err(refuse(
                k,
                what,
                "not_editable",
                format!(
                    "表格 {t} 的行或格外面包着内容控件这类东西，结构不规整，请用户在 Word 里改"
                ),
            ));
        }
        Ok(tbl)
    }

    /// 格子里有只换字会丢的东西：交是什么
    fn blocker(&self, tc: X) -> Option<&'static str> {
        for d in tc.descendants().skip(1).filter(|d| d.is_element()) {
            let name = d.tag_name().name();
            let ns = d.tag_name().namespace();
            if ns == Some(crate::NS_M) && name == "oMath" {
                return Some("公式");
            }
            if ns != Some(NS_W) {
                continue;
            }
            let what = match name {
                "tbl" => "表格",
                "drawing" | "pict" | "object" => "图片或对象",
                "fldChar" | "fldSimple" => "域（引文、交叉引用、题注编号）",
                "footnoteReference" | "endnoteReference" => "脚注或尾注",
                "commentRangeStart" | "commentReference" => "批注",
                "bookmarkStart" => "书签",
                "sdt" => "内容控件",
                "hyperlink" => "超链接",
                "txbxContent" => "文本框",
                _ => continue,
            };
            return Some(what);
        }
        None
    }

    /// 删掉这几块会丢的、删不了的：批注、脚注；书签一头在里面一头在外面
    fn undeletable(&self, nodes: &[X]) -> Option<String> {
        let mut starts = BTreeSet::new();
        let mut ends = BTreeSet::new();
        for n in nodes {
            for d in n.descendants().filter(|d| d.is_element()) {
                if d.tag_name().namespace() != Some(NS_W) {
                    continue;
                }
                match d.tag_name().name() {
                    "commentRangeStart" | "commentRangeEnd" | "commentReference" => {
                        return Some("里有批注，先用 word_comment 删批注".into());
                    }
                    "footnoteReference" | "endnoteReference" => {
                        return Some("里有脚注或尾注，请用户在 Word 里删".into());
                    }
                    "bookmarkStart" => {
                        starts.insert(d.attribute((NS_W, "id")).unwrap_or("").to_string());
                    }
                    "bookmarkEnd" => {
                        ends.insert(d.attribute((NS_W, "id")).unwrap_or("").to_string());
                    }
                    _ => {}
                }
            }
        }
        (starts != ends).then(|| "里有书签一头在里面、一头在外面，请用户在 Word 里删".into())
    }

    fn cell_plain(&self, c: &Cell) -> String {
        c.paras
            .iter()
            .filter_map(|p| self.reading.paras.get(p - 1))
            .map(|p| p.plain.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// 紧挨在表格上面、认得出是题注（不是图题）的段
    /// `was`（表题或第一行某一格的开头）对得上这张表：对不上交一句「现在是什么」
    fn was_ok(&self, tbl: &Tbl<'a, 'i>, t: usize, was: &str) -> std::result::Result<(), String> {
        let cap = self.caption_of(tbl);
        // 第一行的格子（第一格空着时 word_read 的 first_row 从有字的格子起）
        let heads: Vec<String> = tbl
            .rows
            .first()
            .map(|r| r.cells.iter().map(|c| self.cell_plain(c)).collect())
            .unwrap_or_default();
        let first = heads
            .iter()
            .map(|h| h.trim())
            .filter(|h| !h.is_empty())
            .collect::<Vec<_>>()
            .join(" | ");
        let was = was
            .trim()
            .trim_start_matches(|c: char| c == '|' || c.is_whitespace());
        let ok = !was.is_empty()
            && (heads.iter().any(|h| h.trim_start().starts_with(was))
                || first.starts_with(was)
                || cap.is_some_and(|(_, s)| s.plain.trim_start().starts_with(was)));
        if ok {
            return Ok(());
        }
        Err(format!(
            "表格 {t} 的{}第一行是「{}」，和 was 对不上；用户说的「表 N」是题注号，先在 word_outline 里找到对应的「表格 N」再改",
            cap.map(|(_, s)| format!("表题是「{}」、", outline::snippet(&s.plain, 20)))
                .unwrap_or_else(|| "没有表题，".to_string()),
            outline::snippet(&first, 20)
        ))
    }

    fn caption_of(&self, tbl: &Tbl<'a, 'i>) -> Option<(X<'a, 'i>, &Seen)> {
        let prev = tbl.node.prev_sibling_element()?;
        if !is(&prev, "p") {
            return None;
        }
        let para = self.ps.iter().position(|p| p.id() == prev.id())? + 1;
        let s = self.seen.iter().find(|s| s.para == para)?;
        (s.kind != caption::Kind::Figure).then_some((prev, s))
    }

    /// 一处表格改动看能不能做、记进那张表的 `Plan`
    fn plan(
        &self,
        k: usize,
        o: &TableOp,
        plans: &mut BTreeMap<usize, Plan>,
    ) -> std::result::Result<(), Refused> {
        let what = o.name();
        let Some(t) = o.table() else { return Ok(()) };
        let tbl = self.table(k, what, t)?;
        let nrows = tbl.rows.len();
        let ncols = tbl.cols();
        let need_grid = || -> std::result::Result<(), Refused> {
            if !tbl.gridded || tbl.grid.is_empty() {
                return Err(refuse(
                    k,
                    what,
                    "not_editable",
                    format!(
                        "表格 {t} 的列宽表（tblGrid）和每行的格子对不上，请用户在 Word 里加删列"
                    ),
                ));
            }
            if tbl.rows.iter().any(|r| r.edge) {
                return Err(refuse(
                    k,
                    what,
                    "not_editable",
                    format!("表格 {t} 有的行前后空着几列，请用户在 Word 里加删列"),
                ));
            }
            Ok(())
        };
        let cut = |why: String| refuse(k, what, "not_editable", why);
        if let Some(was) = o.was() {
            self.was_ok(tbl, t, was)
                .map_err(|why| refuse(k, what, "para_mismatch", why))?;
        }
        match o {
            TableOp::InsertRows { after, rows, .. } => {
                if *after > nrows {
                    return Err(refuse(
                        k,
                        what,
                        "bad_range",
                        format!("表格 {t} 只有 {nrows} 行，after_row 最大是 {nrows}"),
                    ));
                }
                for (_, r1, r2, ci) in vblocks(tbl) {
                    if r1 <= *after && *after < r2 {
                        return Err(cut(format!(
                            "表格 {t} 第 {r1} 行第 {ci} 格往下合并到第 {r2} 行，第 {after} 行后面加行会把它切开"
                        )));
                    }
                }
                plans
                    .entry(t)
                    .or_default()
                    .ins_rows
                    .push((*after, rows.clone(), k));
            }
            TableOp::DeleteRows { rows, .. } => {
                let set: BTreeSet<usize> = rows.iter().copied().collect();
                if let Some(r) = set.iter().find(|r| **r > nrows) {
                    return Err(refuse(
                        k,
                        what,
                        "bad_range",
                        format!("表格 {t} 只有 {nrows} 行，没有第 {r} 行"),
                    ));
                }
                for (_, r1, r2, ci) in vblocks(tbl) {
                    let inside = (r1..=r2).filter(|r| set.contains(r)).count();
                    if inside > 0 && inside < r2 - r1 + 1 {
                        return Err(cut(format!(
                            "表格 {t} 第 {r1} 行第 {ci} 格往下合并到第 {r2} 行，只删其中几行会把它切开；整块一起删，或请用户在 Word 里先拆开"
                        )));
                    }
                }
                let nodes: Vec<X> = set.iter().map(|r| tbl.rows[r - 1].node).collect();
                if let Some(why) = self.undeletable(&nodes) {
                    return Err(cut(format!("表格 {t} 要删的行{why}")));
                }
                let plan = plans.entry(t).or_default();
                if (1..=nrows).all(|r| set.contains(&r) || plan.del_rows.contains(&r)) {
                    return Err(refuse(
                        k,
                        what,
                        "bad_range",
                        format!("不能删掉表格 {t} 的所有行；删整张表用 delete"),
                    ));
                }
                plan.del_rows_by.push((k, set.iter().copied().collect()));
                plan.del_rows.extend(set);
            }
            TableOp::InsertColumns {
                after,
                cells,
                width_cm,
                ..
            } => {
                need_grid()?;
                if *after > ncols {
                    return Err(refuse(
                        k,
                        what,
                        "bad_range",
                        format!("表格 {t} 只有 {ncols} 列，after_col 最大是 {ncols}"),
                    ));
                }
                if cells.len() > nrows {
                    return Err(refuse(
                        k,
                        what,
                        "bad_range",
                        format!("表格 {t} 只有 {nrows} 行，texts 给了 {} 格", cells.len()),
                    ));
                }
                for (r, row) in tbl.rows.iter().enumerate() {
                    for (ci, c) in row.cells.iter().enumerate() {
                        if c.c1 <= *after && *after < c.c2 {
                            return Err(cut(format!(
                                "表格 {t} 第 {} 行第 {} 格横跨第 {}–{} 列，第 {after} 列后面加列会把它切开",
                                r + 1,
                                ci + 1,
                                c.c1,
                                c.c2
                            )));
                        }
                    }
                }
                let width = width_cm.map(|w| (w * TWIPS_PER_CM).round() as i64);
                plans
                    .entry(t)
                    .or_default()
                    .ins_cols
                    .push((*after, cells.clone(), width, k));
            }
            TableOp::DeleteColumns { cols, .. } => {
                need_grid()?;
                let set: BTreeSet<usize> = cols.iter().copied().collect();
                if let Some(c) = set.iter().find(|c| **c > ncols) {
                    return Err(refuse(
                        k,
                        what,
                        "bad_range",
                        format!("表格 {t} 只有 {ncols} 列，没有第 {c} 列"),
                    ));
                }
                let mut nodes = Vec::new();
                for (r, row) in tbl.rows.iter().enumerate() {
                    for (ci, c) in row.cells.iter().enumerate() {
                        let inside = (c.c1..=c.c2).filter(|x| set.contains(x)).count();
                        if inside > 0 && inside < c.c2 - c.c1 + 1 {
                            return Err(cut(format!(
                                "表格 {t} 第 {} 行第 {} 格横跨第 {}–{} 列，只删其中几列会把它切开；整块一起删，或请用户在 Word 里先拆开",
                                r + 1,
                                ci + 1,
                                c.c1,
                                c.c2
                            )));
                        }
                        if inside > 0 {
                            nodes.push(c.node);
                        }
                    }
                }
                if let Some(why) = self.undeletable(&nodes) {
                    return Err(cut(format!("表格 {t} 要删的列{why}")));
                }
                let plan = plans.entry(t).or_default();
                if (1..=ncols).all(|c| set.contains(&c) || plan.del_cols.contains(&c)) {
                    return Err(refuse(
                        k,
                        what,
                        "bad_range",
                        format!("不能删掉表格 {t} 的所有列；删整张表用 delete"),
                    ));
                }
                plan.del_cols_by.push((k, set.iter().copied().collect()));
                plan.del_cols.extend(set);
            }
            TableOp::SetCells { cells, .. } => {
                let mut mine: Vec<((usize, usize), Vec<String>)> = Vec::new();
                for c in cells {
                    let Some(row) = tbl.rows.get(c.row - 1) else {
                        return Err(refuse(
                            k,
                            what,
                            "bad_range",
                            format!("表格 {t} 只有 {nrows} 行，没有第 {} 行", c.row),
                        ));
                    };
                    let Some(cell) = row.cells.get(c.col - 1) else {
                        return Err(refuse(
                            k,
                            what,
                            "bad_range",
                            format!(
                                "表格 {t} 第 {} 行只有 {} 格，没有第 {} 格",
                                c.row,
                                row.cells.len(),
                                c.col
                            ),
                        ));
                    };
                    let at = format!("表格 {t} 第 {} 行第 {} 格", c.row, c.col);
                    if cell.vm == Vm::Continue {
                        return Err(cut(format!("{at}和上面的格子合并了，改合并块的第一格")));
                    }
                    if let Some(x) = self.blocker(cell.node) {
                        return Err(cut(format!("{at}里有{x}，只换字会丢；改字用 word_edit")));
                    }
                    if let Some(was) = c.was.as_deref().map(str::trim).filter(|w| !w.is_empty()) {
                        let now = self.cell_plain(cell);
                        if !now.trim_start().starts_with(was) {
                            return Err(refuse(
                                k,
                                what,
                                "para_mismatch",
                                format!(
                                    "{at}现在是「{}」，和 was 对不上；重新读一下再改",
                                    outline::snippet(&now, 20)
                                ),
                            ));
                        }
                    }
                    mine.push(((c.row, c.col), lines(&c.text)));
                }
                let plan = plans.entry(t).or_default();
                for (key, v) in mine {
                    if let Some((_, prev)) = plan.set.insert(key, (v, k)) {
                        plan.set_twice.push((key.0, key.1, prev, k));
                    }
                }
            }
            TableOp::Delete { .. } => {
                let cap = self.caption_of(tbl);
                let mut nodes = vec![tbl.node];
                if let Some((p, _)) = cap {
                    nodes.push(p);
                    if p.descendants().any(|d| REVISION.iter().any(|r| is(&d, r))) {
                        return Err(cut(format!(
                            "表格 {t} 的表题里有修订，先用 word_revise 接受或拒绝"
                        )));
                    }
                }
                if let Some(why) = self.undeletable(&nodes) {
                    return Err(cut(format!("表格 {t}{why}")));
                }
                plans.entry(t).or_default().delete = Some(k);
            }
            TableOp::Create { .. } => {}
        }
        Ok(())
    }

    /// 新表格：放在哪、长什么样（表题后面一起编）
    #[allow(clippy::type_complexity)]
    fn plan_create(
        &self,
        k: usize,
        o: &TableOp,
    ) -> std::result::Result<(usize, usize, Option<X<'a, 'i>>, Look), Refused> {
        let TableOp::Create {
            para,
            starts_with,
            look,
            ..
        } = o
        else {
            unreachable!("只给 create")
        };
        let what = "create";
        let info = patch::locate(self.reading, *para, starts_with)
            .map_err(|(kind, why)| refuse(k, what, kind, why))?;
        if info.container == Container::TextBox {
            return Err(refuse(
                k,
                what,
                "not_editable",
                format!("{}在文本框里，文本框里不插表格", info.label),
            ));
        }
        let look = match look.as_deref().map(str::trim) {
            None | Some("" | "three_line") => Look::ThreeLine,
            Some("grid") => Look::Grid,
            Some("plain") => Look::Plain,
            Some(name) => match table_style(self.doc, name) {
                Some(id) => Look::Style(id),
                None => {
                    return Err(refuse(
                        k,
                        what,
                        "bad_range",
                        format!(
                            "文档里没有表格样式「{name}」；look 写 three_line、grid、plain 或文档里有的表格样式名"
                        ),
                    ));
                }
            },
        };
        let p = self.ps[para - 1];
        // 段在表格里：放在最外面那张表格后面
        let outer = p.ancestors().filter(|a| is(a, "tbl")).last();
        if let Some(t) = outer {
            if t.ancestors().any(|a| is(&a, "txbxContent")) {
                return Err(refuse(
                    k,
                    what,
                    "not_editable",
                    format!("{}在文本框里的表格里，文本框里不插表格", info.label),
                ));
            }
            let tbl = self
                .tables
                .iter()
                .find(|x| x.node.id() == t.id())
                .expect("表格都读过");
            return Ok((tbl.last_para(), t.range().end, Some(t), look));
        }
        Ok((*para, p.range().end, None, look))
    }
}

/// 表格样式：按名字（不分大小写）或 ID 找，交回 ID
fn table_style(doc: &Document, want: &str) -> Option<String> {
    let rels = patch::Rels::of(doc, doc.main_part());
    let part = rels.by_type("styles").unwrap_or("word/styles.xml");
    let xml = doc.package().get_str(part).ok()?;
    let tree = outline::parse(&xml).ok()?;
    let list: Vec<(String, String)> = tree
        .descendants()
        .filter(|n| is(n, "style") && n.attribute((NS_W, "type")) == Some("table"))
        .filter_map(|s| {
            Some((
                s.attribute((NS_W, "styleId"))?.to_string(),
                child(s, "name").and_then(wval).unwrap_or("").to_string(),
            ))
        })
        .collect();
    list.iter()
        .find(|(_, n)| n.eq_ignore_ascii_case(want))
        .or_else(|| list.iter().find(|(id, _)| id == want))
        .map(|(id, _)| id.clone())
}

// ---------- 写：一格、一行、一张表 ----------

#[derive(Clone, Debug)]
struct MCell {
    /// 开始标签（前面夹着的原文也在里面）
    open: String,
    /// tcPr 里 tcBorders 以外的子元素
    tcpr: Vec<(String, String)>,
    /// tcBorders 的子元素
    borders: Vec<(String, String)>,
    /// tcPr 原文（没改时照抄）
    tcpr_raw: String,
    dirty: bool,
    /// tcPr 后面到结束标签前的原文
    body: String,
    /// 新的字（改了字的格、新格）
    lines: Option<Vec<String>>,
    /// 改之前的段
    paras: Vec<usize>,
    /// 新写字用的段落、字的格式（格子第一段的 pPr、第一个 run 的 rPr）
    ppr: String,
    rpr: String,
    /// 改之前的格（行、格，从 1 起）
    origin: Option<(usize, usize)>,
}

impl MCell {
    fn grid_like(&self) -> bool {
        self.borders.iter().any(|(n, raw)| {
            matches!(n.as_str(), "left" | "right" | "start" | "end") && !border_off(raw)
        })
    }

    fn border(&self, side: &str) -> Option<&String> {
        self.borders
            .iter()
            .find(|(n, r)| n == side && !border_off(r))
            .map(|(_, r)| r)
    }

    fn set_border(&mut self, side: &str, raw: Option<String>) {
        let before = self.borders.clone();
        self.borders.retain(|(n, _)| n != side);
        if let Some(r) = raw {
            self.borders.push((side.to_string(), r));
        }
        if before != self.borders {
            self.dirty = true;
        }
    }

    fn set_kid(&mut self, name: &str, raw: Option<String>) {
        let before = self.tcpr.clone();
        self.tcpr.retain(|(n, _)| n != name);
        if let Some(r) = raw {
            self.tcpr.push((name.to_string(), r));
        }
        if before != self.tcpr {
            self.dirty = true;
        }
    }

    fn changed(&self) -> bool {
        self.dirty || self.lines.is_some()
    }

    fn render(&self, w: &str) -> String {
        let tcpr = if self.dirty {
            let mut kids = self.tcpr.clone();
            if !self.borders.is_empty() {
                kids.push((
                    "tcBorders".into(),
                    patch::props(w, "tcBorders", self.borders.clone(), BORDER_ORDER),
                ));
            }
            patch::props(w, "tcPr", kids, TCPR_ORDER)
        } else {
            self.tcpr_raw.clone()
        };
        let body = match &self.lines {
            Some(lines) => paras_xml(w, &self.ppr, &self.rpr, lines),
            None => self.body.clone(),
        };
        format!("{}{tcpr}{body}</{w}:tc>", self.open)
    }
}

const BORDER_ORDER: &[&str] = &[
    "top", "start", "left", "bottom", "end", "right", "insideH", "insideV", "tl2br", "tr2bl",
];
const TRPR_ORDER: &[&str] = &[
    "cnfStyle",
    "divId",
    "gridBefore",
    "gridAfter",
    "wBefore",
    "wAfter",
    "cantSplit",
    "trHeight",
    "tblHeader",
    "tblCellSpacing",
    "jc",
    "hidden",
    "ins",
    "del",
    "trPrChange",
];

fn border_off(raw: &str) -> bool {
    attr_of(raw, "val").is_none_or(|v| v == "nil" || v == "none")
}

/// 一个元素原文里某个属性（不管前缀）
fn attr_of(raw: &str, name: &str) -> Option<String> {
    let end = raw.find('>')?;
    let head = &raw[..end];
    let key = format!(":{name}=\"");
    let at = head.find(&key)? + key.len();
    let rest = &head[at..];
    Some(rest[..rest.find('"')?].to_string())
}

/// 几段字写成段落：每段一个 run（空的不写 run）
/// 第一段照 `ppr`，多出来的段去掉列表编号（不然后面同一列表的编号都会顺延）
fn paras_xml(w: &str, ppr: &str, rpr: &str, lines: &[String]) -> String {
    let rest = without_numbering(w, ppr);
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let chars: Vec<char> = l.chars().collect();
            let run = if chars.is_empty() {
                String::new()
            } else {
                patch::new_run(w, rpr, &chars)
            };
            let ppr = if i == 0 { ppr } else { rest.as_str() };
            format!("<{w}:p>{ppr}{run}</{w}:p>")
        })
        .collect()
}

/// 段落格式去掉 `numPr`（列表编号）
fn without_numbering(w: &str, ppr: &str) -> String {
    let open = format!("<{w}:numPr");
    let Some(a) = ppr.find(&open) else {
        return ppr.to_string();
    };
    let close = format!("</{w}:numPr>");
    let b = match ppr[a..].find(&close) {
        Some(e) => a + e + close.len(),
        None => match ppr[a..].find("/>") {
            Some(e) => a + e + 2,
            None => return ppr.to_string(),
        },
    };
    let out = format!("{}{}", &ppr[..a], &ppr[b..]);
    if out == format!("<{w}:pPr></{w}:pPr>") {
        String::new()
    } else {
        out
    }
}

/// 结束标签开头的字节位置
fn close_start(src: &str, n: X) -> usize {
    let end = n.range().end;
    src[..end].rfind("</").unwrap_or(end)
}

/// 一个元素的子元素去掉几种
fn kids_without(src: &str, n: Option<X>, drop: &[&str]) -> Vec<(String, String)> {
    n.map(|n| {
        kids(src, n)
            .into_iter()
            .filter(|(k, _)| !drop.contains(&k.as_str()))
            .collect()
    })
    .unwrap_or_default()
}

const RUN_REVISION: &[&str] = &["ins", "del", "moveFrom", "moveTo", "rPrChange"];

/// 格子第一段的段落格式、第一个有字的 run 的字的格式（去掉修订、分节符）
fn cell_format(src: &str, w: &str, tc: X) -> (String, String) {
    let p = tc
        .descendants()
        .find(|p| is(p, "p") && nearest(*p, "tc").map(|x| x.id()) == Some(tc.id()));
    let Some(p) = p else {
        return (String::new(), String::new());
    };
    let ppr = child(p, "pPr");
    let mut pk = kids_without(src, ppr, &["sectPr", "pPrChange", "rPr"]);
    let mark = ppr.and_then(|pp| child(pp, "rPr"));
    let mark_kids = kids_without(src, mark, RUN_REVISION);
    if !mark_kids.is_empty() {
        pk.push((
            "rPr".into(),
            patch::props(w, "rPr", mark_kids.clone(), patch::RPR_ORDER),
        ));
    }
    let run = p
        .descendants()
        .find(|r| is(r, "r") && r.children().any(|t| is(&t, "t")));
    let rk = match (run, run.and_then(|r| child(r, "rPr"))) {
        (_, Some(rpr)) => kids_without(src, Some(rpr), RUN_REVISION),
        (Some(_), None) => Vec::new(),
        (None, None) => mark_kids,
    };
    (
        patch::props(w, "pPr", pk, patch::PPR_ORDER),
        patch::props(w, "rPr", rk, patch::RPR_ORDER),
    )
}

fn mcell(src: &str, w: &str, c: &Cell, lead: &str, origin: (usize, usize)) -> MCell {
    let tc = c.node;
    let open = format!(
        "{lead}{}",
        &src[tc.range().start..patch::start_tag_end(src, tc)]
    );
    let tcpr = child(tc, "tcPr");
    let (tcpr_raw, body_from) = match tcpr {
        Some(p) => (src[p.range()].to_string(), p.range().end),
        None => (String::new(), patch::start_tag_end(src, tc)),
    };
    let body = src[body_from..close_start(src, tc)].to_string();
    let borders = tcpr
        .and_then(|p| child(p, "tcBorders"))
        .map(|b| kids(src, b))
        .unwrap_or_default();
    let (ppr, rpr) = cell_format(src, w, tc);
    MCell {
        open,
        tcpr: kids_without(src, tcpr, &["tcBorders"]),
        borders,
        tcpr_raw,
        dirty: false,
        body,
        lines: None,
        paras: c.paras.clone(),
        ppr,
        rpr,
        origin: Some(origin),
    }
}

/// 照 `tpl` 新写一格：去掉合并、修订
fn fresh_cell(w: &str, tpl: &MCell, text: &str) -> MCell {
    let mut c = tpl.clone();
    c.open = format!("<{w}:tc>");
    c.paras = Vec::new();
    c.origin = None;
    for k in [
        "vMerge",
        "hMerge",
        "cellIns",
        "cellDel",
        "cellMerge",
        "tcPrChange",
    ] {
        c.set_kid(k, None);
    }
    c.dirty = true;
    c.ppr = without_numbering(w, &c.ppr);
    c.lines = Some(lines(text));
    c
}

#[derive(Clone, Debug)]
struct MRow {
    /// 改之前第几行（新行没有）
    origin: Option<usize>,
    /// 开始标签和 trPr 前面的原文（tblPrEx 这类）
    open: String,
    /// trPr 后面到第一格前
    head_after: String,
    trpr: Vec<(String, String)>,
    trpr_raw: String,
    trpr_dirty: bool,
    cells: Vec<MCell>,
    tail: String,
    /// 格子加了、删了
    dirty: bool,
    raw: String,
}

impl MRow {
    fn render(&self, w: &str) -> String {
        if !self.dirty && !self.trpr_dirty && !self.cells.iter().any(MCell::changed) {
            return self.raw.clone();
        }
        let trpr = if self.trpr_dirty {
            patch::props(w, "trPr", self.trpr.clone(), TRPR_ORDER)
        } else {
            self.trpr_raw.clone()
        };
        let cells: String = self.cells.iter().map(|c| c.render(w)).collect();
        format!(
            "{}{trpr}{}{cells}{}</{w}:tr>",
            self.open, self.head_after, self.tail
        )
    }

    fn set_header(&mut self, w: &str, on: bool) {
        let has = self.trpr.iter().any(|(n, _)| n == "tblHeader");
        if has != on {
            self.trpr.retain(|(n, _)| n != "tblHeader");
            if on {
                self.trpr
                    .push(("tblHeader".into(), format!("<{w}:tblHeader/>")));
            }
            self.trpr_dirty = true;
        }
    }
}

fn mrow(src: &str, w: &str, r: usize, row: &Row) -> MRow {
    let tr = row.node;
    let content = patch::start_tag_end(src, tr);
    let first = row.cells[0].node.range().start;
    let trpr = child(tr, "trPr");
    let (open, trpr_raw, head_after) = match trpr {
        Some(p) => (
            src[tr.range().start..p.range().start].to_string(),
            src[p.range()].to_string(),
            src[p.range().end..first].to_string(),
        ),
        None => (
            src[tr.range().start..content].to_string(),
            String::new(),
            src[content..first].to_string(),
        ),
    };
    let mut cells = Vec::new();
    let mut prev = first;
    for (ci, c) in row.cells.iter().enumerate() {
        let lead = &src[prev..c.node.range().start];
        cells.push(mcell(src, w, c, lead, (r, ci + 1)));
        prev = c.node.range().end;
    }
    MRow {
        origin: Some(r),
        open,
        head_after,
        trpr: trpr.map(|p| kids(src, p)).unwrap_or_default(),
        trpr_raw,
        trpr_dirty: false,
        cells,
        tail: src[prev..close_start(src, tr)].to_string(),
        dirty: false,
        raw: src[tr.range()].to_string(),
    }
}

/// 一张表改完：新的 XML、读回来该是什么样
struct Rendered {
    xml: String,
    slots: Vec<Slot>,
    /// 每行每格该是什么字
    cells: Vec<Vec<Want>>,
    /// 格子上画的三线表：顶线、底线原文，和改之前的第一行、最后一行到了新表第几行
    top: Option<String>,
    bottom: Option<String>,
    old_first_at: Option<usize>,
    old_last_at: Option<usize>,
    labels: Vec<(usize, String)>,
}

/// 读回来这一段该是：原样、改成这些字、新的
#[derive(Clone, Debug)]
enum Slot {
    Old(usize),
    Changed(usize, String),
    New(String),
}

#[derive(Clone, Debug)]
enum Want {
    /// 改之前第几行第几格（照原样）
    Same(usize, usize),
    Text(String),
}

enum Item {
    Row(Box<MRow>),
    Raw(String),
}

impl Cx<'_, '_> {
    /// 一张表上的改动一起写；不行交原因（整次不做）
    fn render(&self, tbl: &Tbl, plan: &Plan) -> std::result::Result<Rendered, String> {
        let w = self.w.as_str();
        let src = self.src;
        let t = tbl.index;
        let nrows = tbl.rows.len();
        let mut labels: Vec<(usize, String)> = Vec::new();
        let mut rows: Vec<MRow> = tbl
            .rows
            .iter()
            .enumerate()
            .map(|(r, row)| mrow(src, w, r + 1, row))
            .collect();

        // 改字
        let mut by_op: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
        for ((r, c), (text, k)) in &plan.set {
            rows[r - 1].cells[c - 1].lines = Some(text.clone());
            by_op.entry(*k).or_default().push((*r, *c));
        }
        for (k, list) in by_op {
            let shown: Vec<String> = list
                .iter()
                .take(5)
                .map(|(r, c)| format!("第 {r} 行第 {c} 格"))
                .collect();
            let more = if list.len() > 5 { "……" } else { "" };
            labels.push((
                k,
                format!(
                    "表格 {t} 改了 {} 格（{}{more}）",
                    list.len(),
                    shown.join("、")
                ),
            ));
        }

        // 列：删、加；宽重算
        let mut grid_new: Option<Vec<i64>> = None;
        if plan.touches_cols() {
            let n = tbl.cols();
            let ins_at = |b: usize| -> Vec<usize> {
                plan.ins_cols
                    .iter()
                    .enumerate()
                    .filter(|(_, x)| x.0 == b)
                    .map(|(i, _)| i)
                    .collect()
            };
            let kept_cols: Vec<usize> = (1..=n).filter(|c| !plan.del_cols.contains(c)).collect();
            if kept_cols.is_empty() && plan.ins_cols.is_empty() {
                return Err(format!("不能删掉表格 {t} 的所有列；删整张表用 delete"));
            }
            let kept: i64 = kept_cols.iter().map(|c| tbl.grid[c - 1]).sum();
            let total = if kept > 0 {
                kept
            } else {
                tbl.grid.iter().sum()
            };
            let count = (kept_cols.len() + plan.ins_cols.len()) as i64;
            let new_w: Vec<i64> = plan
                .ins_cols
                .iter()
                .map(|x| x.2.unwrap_or(total / count.max(1)))
                .collect();
            let added: i64 = new_w.iter().sum();
            if kept > 0 && added >= total {
                return Err(format!(
                    "新列合计 {:.1} 厘米，不比表格 {t} 窄；width_cm 写小一点",
                    added as f64 / TWIPS_PER_CM
                ));
            }
            let scale = if kept > 0 {
                (total - added) as f64 / kept as f64
            } else {
                1.0
            };
            // 改之前第 c 列的新宽
            let mut old_w: HashMap<usize, i64> = kept_cols
                .iter()
                .map(|c| (*c, (tbl.grid[c - 1] as f64 * scale).round() as i64))
                .collect();
            let drift = total - old_w.values().sum::<i64>() - added;
            if let Some(last) = kept_cols.last() {
                *old_w.get_mut(last).expect("留下的列") += drift;
            }
            let mut widths = Vec::new();
            widths.extend(ins_at(0).iter().map(|j| new_w[*j]));
            for c in 1..=n {
                if let Some(x) = old_w.get(&c) {
                    widths.push(*x);
                }
                widths.extend(ins_at(c).iter().map(|j| new_w[*j]));
            }
            for (r, row) in rows.iter_mut().enumerate() {
                let orig = &tbl.rows[r];
                let mut out: Vec<MCell> = Vec::new();
                let add = |b: usize, out: &mut Vec<MCell>, row: &MRow| {
                    for j in ins_at(b) {
                        let tpl = orig.cells.iter().position(|c| c.c2 == b).unwrap_or(0);
                        let text = plan.ins_cols[j].1.get(r).cloned().unwrap_or_default();
                        let mut c = fresh_cell(w, &row.cells[tpl], &text);
                        c.set_kid("gridSpan", None);
                        c.set_kid(
                            "tcW",
                            Some(format!(r#"<{w}:tcW {w}:w="{}" {w}:type="dxa"/>"#, new_w[j])),
                        );
                        out.push(c);
                    }
                };
                add(0, &mut out, row);
                for (ci, c) in orig.cells.iter().enumerate() {
                    if !(c.c1..=c.c2).all(|x| plan.del_cols.contains(&x)) {
                        let mut m = row.cells[ci].clone();
                        let sum: i64 = (c.c1..=c.c2).filter_map(|x| old_w.get(&x)).sum();
                        let tcw = m
                            .tcpr
                            .iter()
                            .find(|(n, _)| n == "tcW")
                            .map(|(_, r)| r.clone());
                        if let Some(raw) = tcw
                            && attr_of(&raw, "type").as_deref() == Some("dxa")
                            && attr_of(&raw, "w").and_then(|v| v.parse::<i64>().ok()) != Some(sum)
                        {
                            m.set_kid(
                                "tcW",
                                Some(format!(r#"<{w}:tcW {w}:w="{sum}" {w}:type="dxa"/>"#)),
                            );
                        }
                        out.push(m);
                    }
                    add(c.c2, &mut out, row);
                }
                row.dirty = true;
                row.cells = out;
            }
            grid_new = Some(widths);
            for (j, (after, _, _, k)) in plan.ins_cols.iter().enumerate() {
                let at = if *after == 0 {
                    "最左边".to_string()
                } else {
                    format!("第 {after} 列后")
                };
                let wcm = new_w[j] as f64 / TWIPS_PER_CM;
                labels.push((*k, format!("表格 {t} 加了 1 列（{at}，宽 {wcm:.1} 厘米）")));
            }
            for (k, cols) in &plan.del_cols_by {
                labels.push((
                    *k,
                    format!("表格 {t} 删了第 {} 列", join(cols.iter().copied())),
                ));
            }
        }

        // 行：删、加（新行照改完列的相邻行）
        let mut items: Vec<Item> = Vec::new();
        let push_new = |b: usize, items: &mut Vec<Item>| {
            for (after, texts, _) in plan.ins_rows.iter().filter(|x| x.0 == b) {
                let (tpl_r, header) = template_row(tbl, *after);
                let tpl = &rows[tpl_r - 1];
                for cells in texts {
                    let mut nr = tpl.clone();
                    nr.origin = None;
                    nr.open = format!("<{w}:tr>");
                    nr.tail = String::new();
                    nr.head_after = String::new();
                    nr.dirty = true;
                    nr.trpr
                        .retain(|(n, _)| !matches!(n.as_str(), "ins" | "del" | "trPrChange"));
                    nr.trpr_dirty = true;
                    nr.set_header(w, header);
                    nr.cells = tpl
                        .cells
                        .iter()
                        .enumerate()
                        .map(|(ci, c)| fresh_cell(w, c, cells.get(ci).map_or("", String::as_str)))
                        .collect();
                    items.push(Item::Row(Box::new(nr)));
                }
            }
        };
        push_new(0, &mut items);
        for r in 1..=nrows {
            if r >= 2 {
                let lead =
                    &src[tbl.rows[r - 2].node.range().end..tbl.rows[r - 1].node.range().start];
                if !lead.is_empty() {
                    items.push(Item::Raw(lead.to_string()));
                }
            }
            if !plan.del_rows.contains(&r) {
                items.push(Item::Row(Box::new(rows[r - 1].clone())));
            }
            push_new(r, &mut items);
        }
        let mut live: Vec<&mut MRow> = items
            .iter_mut()
            .filter_map(|i| match i {
                Item::Row(r) => Some(r.as_mut()),
                Item::Raw(_) => None,
            })
            .collect();
        if live.is_empty() {
            return Err(format!("不能删掉表格 {t} 的所有行；删整张表用 delete"));
        }

        // 线：格子上画的三线表（格子没有左右线），顶线、底线跟着第一行、最后一行走；新行夹在中间不要照抄来的线。
        // 只认「整行每格都画、相邻那行没有同样的线」的：每行都画底线的（表单的下划线）不算，照抄
        let edge = |row: &MRow, side: &str| -> Option<String> {
            let cells: Vec<&MCell> = row.cells.iter().filter(|c| !c.grid_like()).collect();
            let first = cells.first()?.border(side)?.clone();
            cells
                .iter()
                .all(|c| c.border(side).is_some_and(|b| sz_of(b) == sz_of(&first)))
                .then_some(first)
        };
        let distinct = |line: Option<String>, next: Option<&MRow>, side: &str| {
            line.filter(|l| {
                next.is_none_or(|r| edge(r, side).is_none_or(|x| sz_of(&x) != sz_of(l)))
            })
        };
        // 两行的三线表（顶线、表头下线、底线常一样粗）：第一行有顶线、第二行有底线，表头下线只画在一边
        // （第一行的底线或第二行的顶线，两边都画的多半是每行都画线的表单）就认，不查相邻那行
        let two = nrows == 2
            && edge(&rows[0], "top").is_some()
            && edge(&rows[1], "bottom").is_some()
            && edge(&rows[0], "bottom").is_some() != edge(&rows[1], "top").is_some();
        let (orig_top, orig_bottom) = if two {
            (edge(&rows[0], "top"), edge(&rows[1], "bottom"))
        } else {
            (
                distinct(edge(&rows[0], "top"), rows.get(1), "top"),
                distinct(
                    edge(&rows[nrows - 1], "bottom"),
                    nrows.checked_sub(2).map(|i| &rows[i]),
                    "bottom",
                ),
            )
        };
        let n = live.len();
        for (i, row) in live.iter_mut().enumerate() {
            let (first, last) = (i == 0, i == n - 1);
            let origin = row.origin;
            for c in row.cells.iter_mut().filter(|c| !c.grid_like()) {
                // 照抄来的、挪到中间的原第一行、最后一行：去掉和边线一样的线
                if let Some(x) = &orig_top
                    && !first
                    && (origin.is_none() || origin == Some(1))
                    && c.border("top").is_some_and(|b| sz_of(b) == sz_of(x))
                {
                    c.set_border("top", None);
                }
                if let Some(x) = &orig_bottom
                    && !last
                    && (origin.is_none() || origin == Some(nrows))
                    && c.border("bottom").is_some_and(|b| sz_of(b) == sz_of(x))
                {
                    c.set_border("bottom", None);
                }
                if first
                    && origin != Some(1)
                    && let Some(x) = &orig_top
                {
                    c.set_border("top", Some(x.clone()));
                }
                if last
                    && origin != Some(nrows)
                    && let Some(x) = &orig_bottom
                {
                    c.set_border("bottom", Some(x.clone()));
                }
            }
        }
        let old_first_at = live.iter().position(|r| r.origin == Some(1)).map(|i| i + 1);
        let old_last_at = live
            .iter()
            .position(|r| r.origin == Some(nrows))
            .map(|i| i + 1);

        // 读回来该是什么样
        let mut slots = Vec::new();
        let mut want_rows = Vec::new();
        for row in &live {
            let mut want = Vec::new();
            for c in &row.cells {
                match (&c.lines, c.origin) {
                    (Some(lines), Some(_)) => {
                        let mut it = lines.iter();
                        if let (Some(p), Some(l)) = (c.paras.first(), it.next()) {
                            slots.push(Slot::Changed(*p, l.clone()));
                        }
                        slots.extend(it.map(|l| Slot::New(l.clone())));
                        want.push(Want::Text(lines.join("\n")));
                    }
                    (Some(lines), None) => {
                        slots.extend(lines.iter().map(|l| Slot::New(l.clone())));
                        want.push(Want::Text(lines.join("\n")));
                    }
                    (None, Some((r, ci))) => {
                        slots.extend(c.paras.iter().map(|p| Slot::Old(*p)));
                        want.push(Want::Same(r, ci));
                    }
                    (None, None) => want.push(Want::Text(String::new())),
                }
            }
            want_rows.push(want);
        }

        // 写：表格开头到第一行（列宽表、表格宽照新的），各行，最后一行到结尾
        let tnode = tbl.node;
        let base = tnode.range().start;
        let mut pre = src[base..tbl.rows[0].node.range().start].to_string();
        if let Some(widths) = &grid_new {
            let mut edits: Vec<((usize, usize), String)> = Vec::new();
            if let Some(grid) = child(tnode, "tblGrid") {
                edits.push((
                    (grid.range().start - base, grid.range().end - base),
                    format!(
                        "<{w}:tblGrid>{}</{w}:tblGrid>",
                        widths
                            .iter()
                            .map(|x| format!(r#"<{w}:gridCol {w}:w="{x}"/>"#))
                            .collect::<String>()
                    ),
                ));
            }
            let total: i64 = widths.iter().sum();
            if let Some(tw) = child(tnode, "tblPr").and_then(|p| child(p, "tblW")) {
                let raw = &src[tw.range()];
                if attr_of(raw, "type").as_deref() == Some("dxa")
                    && attr_of(raw, "w").and_then(|v| v.parse::<i64>().ok()) != Some(total)
                {
                    edits.push((
                        (tw.range().start - base, tw.range().end - base),
                        format!(r#"<{w}:tblW {w}:w="{total}" {w}:type="dxa"/>"#),
                    ));
                }
            }
            edits.sort_by_key(|e| std::cmp::Reverse(e.0.0));
            for ((a, b), x) in edits {
                pre.replace_range(a..b, &x);
            }
        }
        let mut xml = pre;
        for it in &items {
            match it {
                Item::Row(m) => xml.push_str(&m.render(w)),
                Item::Raw(s) => xml.push_str(s),
            }
        }
        xml.push_str(&src[tbl.rows[nrows - 1].node.range().end..tnode.range().end]);

        for (after, texts, k) in &plan.ins_rows {
            let at = if *after == 0 {
                "最前面".to_string()
            } else {
                format!("第 {after} 行后")
            };
            labels.push((*k, format!("表格 {t} 加了 {} 行（{at}）", texts.len())));
        }
        for (k, list) in &plan.del_rows_by {
            labels.push((
                *k,
                format!("表格 {t} 删了第 {} 行", join(list.iter().copied())),
            ));
        }
        Ok(Rendered {
            xml,
            slots,
            cells: want_rows,
            top: orig_top,
            bottom: orig_bottom,
            old_first_at,
            old_last_at,
            labels,
        })
    }

    /// 新表格的列宽、每行每格的字、列数、有没有表头
    fn new_table(&self, o: &TableOp, width: i64) -> (Vec<i64>, Vec<Vec<String>>, usize, bool) {
        let TableOp::Create {
            head,
            rows,
            widths_cm,
            ..
        } = o
        else {
            unreachable!("只给 create")
        };
        let cols = rows
            .iter()
            .map(Vec::len)
            .chain([head.len()])
            .max()
            .unwrap_or(1)
            .max(1);
        let widths: Vec<i64> = match widths_cm {
            Some(ws) => ws
                .iter()
                .map(|x| (x * TWIPS_PER_CM).round() as i64)
                .collect(),
            None => {
                let each = width / cols as i64;
                let mut v = vec![each; cols];
                v[cols - 1] += width - each * cols as i64;
                v
            }
        };
        let mut all: Vec<Vec<String>> = Vec::new();
        let has_head = !head.is_empty();
        if has_head {
            all.push(head.clone());
        }
        all.extend(rows.iter().filter(|r| !r.is_empty()).cloned());
        for r in &mut all {
            r.resize(cols, String::new());
            for c in r.iter_mut() {
                *c = c.replace("\r\n", "\n");
            }
        }
        (widths, all, cols, has_head)
    }
}

const LINE_THICK: &str = "12";
const LINE_THIN: &str = "6";
const LINE_GRID: &str = "4";

fn border_el(w: &str, side: &str, sz: Option<&str>) -> String {
    match sz {
        Some(sz) => format!(
            r#"<{w}:{side} {w}:val="single" {w}:sz="{sz}" {w}:space="0" {w}:color="auto"/>"#
        ),
        None => format!(r#"<{w}:{side} {w}:val="nil"/>"#),
    }
}

/// 新表格的 XML：look 的线、居中、列宽；每格一段、居中、不缩进
fn table_xml(w: &str, look: &Look, widths: &[i64], all: &[Vec<String>], head: bool) -> String {
    let total: i64 = widths.iter().sum();
    let sides = |top, left, bottom, right, ih, iv| {
        format!(
            "<{w}:tblBorders>{}{}{}{}{}{}</{w}:tblBorders>",
            border_el(w, "top", top),
            border_el(w, "left", left),
            border_el(w, "bottom", bottom),
            border_el(w, "right", right),
            border_el(w, "insideH", ih),
            border_el(w, "insideV", iv)
        )
    };
    let (style, borders) = match look {
        Look::ThreeLine => (
            String::new(),
            sides(Some(LINE_THICK), None, Some(LINE_THICK), None, None, None),
        ),
        Look::Grid => (
            String::new(),
            sides(
                Some(LINE_GRID),
                Some(LINE_GRID),
                Some(LINE_GRID),
                Some(LINE_GRID),
                Some(LINE_GRID),
                Some(LINE_GRID),
            ),
        ),
        Look::Plain => (String::new(), sides(None, None, None, None, None, None)),
        Look::Style(id) => (
            format!(r#"<{w}:tblStyle {w}:val="{}"/>"#, patch::esc(id)),
            String::new(),
        ),
    };
    let look_el = format!(
        r#"<{w}:tblLook {w}:val="{}" {w}:firstRow="{}" {w}:lastRow="0" {w}:firstColumn="0" {w}:lastColumn="0" {w}:noHBand="1" {w}:noVBand="1"/>"#,
        if head { "0620" } else { "0600" },
        u8::from(head)
    );
    let mut xml = format!(
        r#"<{w}:tbl><{w}:tblPr>{style}<{w}:tblW {w}:w="{total}" {w}:type="dxa"/><{w}:jc {w}:val="center"/>{borders}{look_el}</{w}:tblPr><{w}:tblGrid>{}</{w}:tblGrid>"#,
        widths
            .iter()
            .map(|x| format!(r#"<{w}:gridCol {w}:w="{x}"/>"#))
            .collect::<String>()
    );
    let ppr = format!(
        r#"<{w}:pPr><{w}:ind {w}:firstLine="0" {w}:firstLineChars="0"/><{w}:jc {w}:val="center"/></{w}:pPr>"#
    );
    for (r, row) in all.iter().enumerate() {
        let is_head = head && r == 0;
        xml.push_str(&format!("<{w}:tr>"));
        if is_head {
            xml.push_str(&format!("<{w}:trPr><{w}:tblHeader/></{w}:trPr>"));
        }
        for (c, text) in row.iter().enumerate() {
            let line = if is_head && *look == Look::ThreeLine {
                format!(
                    "<{w}:tcBorders>{}</{w}:tcBorders>",
                    border_el(w, "bottom", Some(LINE_THIN))
                )
            } else {
                String::new()
            };
            xml.push_str(&format!(
                r#"<{w}:tc><{w}:tcPr><{w}:tcW {w}:w="{}" {w}:type="dxa"/>{line}<{w}:vAlign {w}:val="center"/></{w}:tcPr>{}</{w}:tc>"#,
                widths[c],
                paras_xml(w, &ppr, "", &lines(text))
            ));
        }
        xml.push_str(&format!("</{w}:tr>"));
    }
    xml + &format!("</{w}:tbl>")
}

/// 版心宽（twip）：`at` 字节处所在分节的页宽减左右页边距和装订线
fn text_width(src: &str, body: X, at: usize) -> i64 {
    let sect = body
        .descendants()
        .filter(|n| is(n, "sectPr"))
        .find(|s| s.range().start >= at)
        .or_else(|| body.children().rfind(|n| is(n, "sectPr")));
    let get = |name: &str, attr: &str| -> Option<i64> {
        num_attr(sect.and_then(|s| child(s, name)), attr)
    };
    let _ = src;
    let page = get("pgSz", "w").unwrap_or(11906);
    let left = get("pgMar", "left").unwrap_or(1800);
    let right = get("pgMar", "right").unwrap_or(1800);
    let gutter = get("pgMar", "gutter").unwrap_or(0);
    (page - left - right - gutter).max(1440)
}

// ---------- 核对（另一条路：roxmltree 读新文件的表格） ----------

/// 一格的字：格子里的段（不算套着的表格、文本框），`w:t` 连起来，制表符、换行照写，段之间 `\n`
fn cell_text(tc: X) -> String {
    tc.descendants()
        .filter(|p| {
            is(p, "p")
                && nearest(*p, "tc").map(|x| x.id()) == Some(tc.id())
                && !p.ancestors().any(|a| is(&a, "txbxContent"))
        })
        .map(|p| {
            let mut s = String::new();
            for d in p.descendants().filter(|d| d.is_element()) {
                if d.ancestors().any(|a| {
                    is(&a, "txbxContent")
                        || (a.tag_name().name() == "Fallback" && !is(&a, "Fallback"))
                }) {
                    continue;
                }
                if is(&d, "t") {
                    s.push_str(d.text().unwrap_or(""));
                } else if is(&d, "tab") && d.parent().is_some_and(|r| is(&r, "r")) {
                    s.push('\t');
                } else if (is(&d, "br") || is(&d, "cr")) && d.parent().is_some_and(|r| is(&r, "r"))
                {
                    s.push('\n');
                }
            }
            s
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 表格的行（最近的表格是它的）、每行的格
fn rows_of<'a, 'i>(t: X<'a, 'i>) -> Vec<Vec<X<'a, 'i>>> {
    t.descendants()
        .filter(|n| is(n, "tr") && nearest(*n, "tbl").map(|x| x.id()) == Some(t.id()))
        .map(|tr| {
            tr.descendants()
                .filter(|n| is(n, "tc") && nearest(*n, "tr").map(|x| x.id()) == Some(tr.id()))
                .collect()
        })
        .collect()
}

/// 新文件里的一张表格：（排序的键，该是什么样，改之前是第几个，第几张新插的）
type Placed = (
    (usize, usize, usize),
    Expected,
    Option<usize>,
    Option<usize>,
);

/// 新文件里一张表格该是什么样
#[derive(Clone)]
enum Expected {
    /// 没动的：几行、每行几格
    Same(Vec<usize>),
    Modified {
        old: usize,
        cells: Vec<Vec<Want>>,
        top: Option<String>,
        bottom: Option<String>,
        old_first_at: Option<usize>,
        old_last_at: Option<usize>,
    },
    New {
        cells: Vec<Vec<String>>,
        look: Look,
        head: bool,
    },
}

fn sz_of(raw: &str) -> (Option<String>, Option<String>) {
    (attr_of(raw, "val"), attr_of(raw, "sz"))
}

/// 一格的某一边的线（val、sz）
fn cell_border(tc: X, side: &str) -> Option<(Option<String>, Option<String>)> {
    let b = child(tc, "tcPr").and_then(|p| child(p, "tcBorders"))?;
    let s = child(b, side)?;
    let val = s.attribute((NS_W, "val")).map(String::from);
    if matches!(val.as_deref(), Some("nil" | "none")) {
        return None;
    }
    Some((val, s.attribute((NS_W, "sz")).map(String::from)))
}

fn grid_like_node(tc: X) -> bool {
    ["left", "right", "start", "end"]
        .iter()
        .any(|s| cell_border(tc, s).is_some())
}

fn verify_tables(
    old_tables: &[Vec<Vec<String>>],
    new_src: &str,
    expected: &[Expected],
) -> std::result::Result<Vec<(usize, usize)>, String> {
    let tree = outline::parse(new_src).map_err(|e| e.to_string())?;
    let body = tree
        .descendants()
        .find(|n| is(n, "body"))
        .ok_or("新文件没有正文")?;
    let tables: Vec<X> = body.descendants().filter(|n| is(n, "tbl")).collect();
    if tables.len() != expected.len() {
        return Err(format!(
            "应该 {} 个表格，读回来 {} 个",
            expected.len(),
            tables.len()
        ));
    }
    let mut shapes = Vec::new();
    for (i, (t, ex)) in tables.iter().zip(expected).enumerate() {
        let no = i + 1;
        let rows = rows_of(*t);
        let grid = child(*t, "tblGrid")
            .map(|g| g.children().filter(|c| is(c, "gridCol")).count())
            .unwrap_or(0);
        shapes.push((rows.len(), grid));
        let counts: Vec<usize> = rows.iter().map(Vec::len).collect();
        let check_grid = || -> std::result::Result<(), String> {
            for (r, tr) in t
                .descendants()
                .filter(|n| is(n, "tr") && nearest(*n, "tbl").map(|x| x.id()) == Some(t.id()))
                .enumerate()
            {
                let trpr = child(tr, "trPr");
                let edge = num_attr(trpr.and_then(|p| child(p, "gridBefore")), "val").unwrap_or(0)
                    + num_attr(trpr.and_then(|p| child(p, "gridAfter")), "val").unwrap_or(0);
                let spans: i64 = rows[r]
                    .iter()
                    .map(|tc| {
                        num_attr(child(*tc, "tcPr").and_then(|p| child(p, "gridSpan")), "val")
                            .unwrap_or(1)
                    })
                    .sum();
                if (spans + edge) as usize != grid {
                    return Err(format!(
                        "新表格 {no} 第 {} 行占 {} 列，列宽表是 {grid} 列",
                        r + 1,
                        spans + edge
                    ));
                }
            }
            Ok(())
        };
        match ex {
            Expected::Same(want) => {
                if *want != counts {
                    return Err(format!("没动的表格（新表格 {no}）行或格变了"));
                }
            }
            Expected::Modified {
                old,
                cells,
                top,
                bottom,
                old_first_at,
                old_last_at,
            } => {
                if cells.len() != rows.len() {
                    return Err(format!(
                        "新表格 {no} 应该 {} 行，读回来 {} 行",
                        cells.len(),
                        rows.len()
                    ));
                }
                for (r, (want, got)) in cells.iter().zip(&rows).enumerate() {
                    if want.len() != got.len() {
                        return Err(format!(
                            "新表格 {no} 第 {} 行应该 {} 格，读回来 {} 格",
                            r + 1,
                            want.len(),
                            got.len()
                        ));
                    }
                    for (c, (wt, tc)) in want.iter().zip(got).enumerate() {
                        let should = match wt {
                            Want::Same(or, oc) => old_tables[old - 1][or - 1][oc - 1].clone(),
                            Want::Text(s) => s.clone(),
                        };
                        let is_now = cell_text(*tc);
                        if should != is_now {
                            return Err(format!(
                                "新表格 {no} 第 {} 行第 {} 格应该是「{}」，读回来是「{}」",
                                r + 1,
                                c + 1,
                                outline::snippet(&should, 20),
                                outline::snippet(&is_now, 20)
                            ));
                        }
                    }
                }
                check_grid()?;
                // 三线表的线：最后一行有底线、原来的最后一行挪到中间就没有；顶线同理
                let n = rows.len();
                for (spec, side, at_end, old_at) in [
                    (bottom, "bottom", n, *old_last_at),
                    (top, "top", 1, *old_first_at),
                ] {
                    let Some(spec) = spec else { continue };
                    let spec = sz_of(spec);
                    let row = &rows[at_end - 1];
                    if row
                        .iter()
                        .filter(|tc| !grid_like_node(**tc))
                        .any(|tc| cell_border(*tc, side) != Some(spec.clone()))
                    {
                        return Err(format!("新表格 {no} 第 {at_end} 行的{side}线不对"));
                    }
                    if let Some(a) = old_at
                        && a != at_end
                        && rows[a - 1]
                            .iter()
                            .filter(|tc| !grid_like_node(**tc))
                            .any(|tc| cell_border(*tc, side) == Some(spec.clone()))
                    {
                        return Err(format!("新表格 {no} 第 {a} 行不该还有{side}线"));
                    }
                }
            }
            Expected::New { cells, look, head } => {
                let got: Vec<Vec<String>> = rows
                    .iter()
                    .map(|r| r.iter().map(|tc| cell_text(*tc)).collect())
                    .collect();
                if got != *cells {
                    return Err(format!("新插的表格（新表格 {no}）的字读回来不对"));
                }
                check_grid()?;
                let tb = child(*t, "tblPr").and_then(|p| child(p, "tblBorders"));
                let side = |s: &str| {
                    tb.and_then(|b| child(b, s))
                        .and_then(|x| x.attribute((NS_W, "sz")).map(String::from))
                };
                let ok = match look {
                    Look::ThreeLine => {
                        side("top").as_deref() == Some(LINE_THICK)
                            && side("bottom").as_deref() == Some(LINE_THICK)
                            && side("insideH").is_none()
                            && (!head
                                || rows[0].iter().all(|tc| {
                                    cell_border(*tc, "bottom").and_then(|x| x.1).as_deref()
                                        == Some(LINE_THIN)
                                }))
                    }
                    Look::Grid => ["top", "left", "bottom", "right", "insideH", "insideV"]
                        .iter()
                        .all(|s| side(s).as_deref() == Some(LINE_GRID)),
                    Look::Plain => side("top").is_none() && side("bottom").is_none(),
                    Look::Style(id) => {
                        child(*t, "tblPr")
                            .and_then(|p| child(p, "tblStyle"))
                            .and_then(wval)
                            == Some(id.as_str())
                    }
                };
                if !ok {
                    return Err(format!("新插的表格（新表格 {no}）的线不对"));
                }
            }
        }
    }
    Ok(shapes)
}

// ---------- 做 ----------

/// 一段 XML 单独拿出来数（包上根元素的开始标签，命名空间才认得）
fn story(src: &str, root: X, frag: &str) -> std::result::Result<verify::Story, String> {
    let open = &src[root.range().start..patch::start_tag_end(src, root)];
    let name = open
        .trim_start_matches('<')
        .split(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .next()
        .unwrap_or("w:document");
    verify::story_of(&format!("{open}{frag}</{name}>")).map_err(|e| e.to_string())
}

/// 一处替换的元素增减记进 `ex`；`lose` 时 id 这类（书签、图片）可以少
fn account(
    cx: &Cx,
    ex: &mut Expect,
    main: &str,
    old: &str,
    new: &str,
    lose: bool,
) -> std::result::Result<(), String> {
    let (a, b) = (story(cx.src, cx.root, old)?, story(cx.src, cx.root, new)?);
    if a.field_codes != b.field_codes {
        ex.fields = true;
    }
    if a.math != b.math {
        ex.math = true;
    }
    if lose {
        for k in a.ids.keys().chain(b.ids.keys()) {
            if a.ids.get(k) != b.ids.get(k) {
                ex.ids.insert(k.clone());
            }
        }
    }
    let keys: BTreeSet<&String> = a.counts.keys().chain(b.counts.keys()).collect();
    for k in keys {
        let d = *b.counts.get(k).unwrap_or(&0) as i64 - *a.counts.get(k).unwrap_or(&0) as i64;
        if d != 0 {
            ex.count(main, k, d);
        }
    }
    Ok(())
}

/// 段的去留记进 `ex`、`shifts`：`start` 是第一段前面那一段（新段挂在它后面）
fn put_slots(
    ex: &mut Expect,
    shifts: &mut Vec<Shift>,
    start: usize,
    slots: &[Slot],
    all: &[usize],
) {
    let mut anchor = start;
    let mut kept = BTreeSet::new();
    for s in slots {
        match s {
            Slot::Old(p) => {
                anchor = *p;
                kept.insert(*p);
            }
            Slot::Changed(p, text) => {
                anchor = *p;
                kept.insert(*p);
                ex.text.insert(*p, Some(text.clone()));
            }
            Slot::New(text) => {
                ex.added.entry(anchor).or_default().push(text.clone());
                shifts.push(Shift {
                    after: anchor,
                    by: 1,
                });
            }
        }
    }
    for p in all.iter().filter(|p| !kept.contains(p)) {
        ex.text.insert(*p, None);
        shifts.push(Shift { after: *p, by: -1 });
    }
}

/// 改表格（`word_table`）：`ops` 都按 `doc`（改之前）定位。一处都没做成时 `bytes` 是空的、原因在 `rejected`；
/// 几处互相打架报 `BadRange`；核对不过报 `VerifyFailed`
pub fn apply(doc: &Document, ops: &[TableOp], cancel: &Cancel) -> Result<TableApplied> {
    check(ops).map_err(Error::BadRange)?;
    let texts = focus::Texts::of(doc);
    let st = focus::Stories::of(doc, &texts)?;
    let mut spots = Vec::new();
    let mut lost = Vec::new();
    for (k, o) in ops.iter().enumerate() {
        let spot = match o {
            TableOp::Create {
                para,
                caption: Some(_),
                ..
            } => st
                .spot(&o.place(), *para)?
                .and_then(focus::Spot::check_caption),
            TableOp::Create { para, .. } => st.spot(&o.place(), *para)?,
            _ => st.numbered(focus::What::Table, o.table().unwrap_or(0))?,
        };
        match spot {
            Ok(s) => spots.push((k, s)),
            Err((kind, why)) => lost.push(refuse(k, o.name(), kind, why)),
        }
    }
    if lost.is_empty() && spots.iter().all(|s| s.1.is_main()) {
        return apply_tampered(doc, ops, cancel, |_| {});
    }
    let mut out = focus::run(
        &st,
        focus::group(spots),
        &[focus::What::Table],
        |k| ops[k].name(),
        cancel,
        |doc, g, base| {
            let mine: Vec<TableOp> = g.ops.iter().map(|k| ops[*k].local(base.tables)).collect();
            let a = apply_tampered(doc, &mine, cancel, |_| {})?;
            Ok(focus::Ran {
                bytes: a.bytes,
                changed: (a.changed.into_iter().map(Did::Op))
                    .chain(a.tables.into_iter().map(Did::Shape))
                    .collect(),
                rejected: a.rejected,
                shifts: a.shifts,
                warnings: a.warnings,
                renumber: a.renumber,
            })
        },
    )?;
    out.rejected.append(&mut lost);
    out.rejected.sort_by_key(|r| r.op);
    let (mut changed, mut tables) = (Vec::new(), Vec::new());
    for d in out.changed {
        match d {
            Did::Op(d) => changed.push(d),
            Did::Shape(s) => tables.push(s),
        }
    }
    changed.sort_by_key(|c| c.op);
    tables.sort_by_key(|s| s.table);
    Ok(TableApplied {
        bytes: out.bytes,
        changed,
        rejected: out.rejected,
        parts: out.parts,
        shifts: out.shifts,
        container_shifts: out.container_shifts,
        warnings: out.warnings,
        tables,
        fields: out.fields,
        renumber: false,
    })
}

/// 一批里的一项结果
enum Did {
    Op(TableDone),
    Shape(Shape),
}

impl focus::Item for Did {
    fn op(&mut self) -> Option<&mut usize> {
        match self {
            Did::Op(d) => Some(&mut d.op),
            Did::Shape(_) => None,
        }
    }

    fn rename(&mut self, names: &focus::Names) {
        match self {
            Did::Op(d) => {
                let new = d.what == "create";
                d.table += if new { names.new } else { names.old }.tables;
                names.text(&mut d.label, new);
            }
            Did::Shape(s) => {
                s.table += names.new.tables;
                s.was = s.was.map(|w| w + names.old.tables);
            }
        }
    }

    fn moved(&mut self, m: &focus::Moved) {
        match self {
            Did::Op(d) if d.what == "create" => {
                let was = d.table;
                m.number(focus::What::Table, &mut d.table);
                d.label = d.label.replacen(
                    &format!("加了表格 {was}（"),
                    &format!("加了表格 {}（", d.table),
                    1,
                );
            }
            Did::Op(_) => {}
            Did::Shape(s) => m.number(focus::What::Table, &mut s.table),
        }
    }
}

/// `tamper` 在写出之后、核对之前动一下新文件（测试核对用）
fn apply_tampered(
    doc: &Document,
    ops: &[TableOp],
    cancel: &Cancel,
    tamper: impl Fn(&mut crate::package::Package),
) -> Result<TableApplied> {
    check(ops).map_err(Error::BadRange)?;
    let reading = patch::read_all(doc)?;
    let main = doc.main_part().to_string();
    let src = doc.package().get_str(&main)?;
    let tree = outline::parse(&src).map_err(|e| e.in_part(&main))?;
    let root = tree.root_element();
    let body = tree
        .descendants()
        .find(|n| is(n, "body"))
        .ok_or_else(|| Error::BadDoc("正文部件里没有 body".into()))?;
    let ps = patch::body_paras(&tree);
    if ps.len() < reading.paras.len() {
        return Err(Error::BadDoc("正文的段落数不上，没法定位".into()));
    }
    let para_of: HashMap<NodeId, usize> = ps
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id(), i + 1))
        .collect();
    let tables = read_tables(body, &para_of);
    let seen = caption::scan(doc)?;
    let w = root
        .lookup_prefix(NS_W)
        .filter(|p| !p.is_empty())
        .unwrap_or("w")
        .to_string();
    let cx = Cx {
        src: &src,
        w: w.clone(),
        reading: &reading,
        root,
        ps,
        tables,
        seen,
        doc,
    };

    // 每处想好
    let mut rejected: Vec<Refused> = Vec::new();
    let mut plans: BTreeMap<usize, Plan> = BTreeMap::new();
    let mut creates: Vec<(usize, usize, usize, Option<X>, Look)> = Vec::new();
    for (k, o) in ops.iter().enumerate() {
        cancel.check()?;
        let r = match o {
            TableOp::Create { .. } => cx
                .plan_create(k, o)
                .map(|(anchor, at, after, look)| creates.push((k, anchor, at, after, look))),
            _ => cx.plan(k, o, &mut plans),
        };
        if let Err(r) = r {
            rejected.push(r);
        }
    }
    // 新行的格数：照改完列的那一行
    for (t, plan) in plans.iter_mut() {
        let tbl = &cx.tables[t - 1];
        let mut bad = Vec::new();
        for (i, (after, texts, k)) in plan.ins_rows.iter().enumerate() {
            let (tpl, _) = template_row(tbl, *after);
            let n = plan.cells_after(&tbl.rows[tpl - 1]);
            if let Some((r, row)) = texts.iter().enumerate().find(|(_, x)| x.len() > n) {
                rejected.push(refuse(
                    *k,
                    "insert_rows",
                    "bad_range",
                    format!(
                        "表格 {t} 新行照第 {tpl} 行写，一行 {n} 格；第 {} 个新行给了 {} 格",
                        r + 1,
                        row.len()
                    ),
                ));
                bad.push(i);
            }
        }
        for i in bad.into_iter().rev() {
            plan.ins_rows.remove(i);
        }
    }
    plans.retain(|_, p| !p.ops().is_empty());

    // 互相打架的：整次不做
    let clash = |a: usize, b: usize, why: String| {
        Error::BadRange(format!(
            "第 {} 处和第 {} 处{why}，分两次改",
            a.min(b) + 1,
            a.max(b) + 1
        ))
    };
    for (t, plan) in &plans {
        let ops_here = plan.ops();
        if let Some(d) = plan.delete
            && let Some(o) = ops_here.iter().find(|o| **o != d)
        {
            return Err(clash(d, *o, format!("都在改表格 {t}（一处要删掉整张表）")));
        }
        for (after, _, k) in &plan.ins_rows {
            if let Some((d, _)) = plan.del_rows_by.iter().find(|(_, rs)| rs.contains(after)) {
                return Err(clash(
                    *d,
                    *k,
                    format!("在表格 {t} 删了第 {after} 行又往它后面加行"),
                ));
            }
        }
        for (after, _, _, k) in &plan.ins_cols {
            if let Some((d, _)) = plan.del_cols_by.iter().find(|(_, cs)| cs.contains(after)) {
                return Err(clash(
                    *d,
                    *k,
                    format!("在表格 {t} 删了第 {after} 列又往它后面加列"),
                ));
            }
        }
        if let Some((r, c, a, b)) = plan.set_twice.first() {
            return Err(clash(*a, *b, format!("都在改表格 {t} 第 {r} 行第 {c} 格")));
        }
        let tbl = &cx.tables[t - 1];
        for ((r, c), (_, k)) in &plan.set {
            if let Some((d, _)) = plan.del_rows_by.iter().find(|(_, rs)| rs.contains(r)) {
                return Err(clash(
                    *d,
                    *k,
                    format!("在表格 {t} 删了第 {r} 行又改它的格子"),
                ));
            }
            let cell = &tbl.rows[r - 1].cells[c - 1];
            if (cell.c1..=cell.c2).all(|x| plan.del_cols.contains(&x))
                && let Some((d, _)) = plan.del_cols_by.first()
            {
                return Err(clash(
                    *d,
                    *k,
                    format!("在表格 {t} 删了第 {r} 行第 {c} 格所在的列又改它"),
                ));
            }
        }
    }
    // 套着的表格和外面的表格同一批里都改
    let touched: Vec<usize> = plans.keys().copied().collect();
    for a in &touched {
        for b in &touched {
            let (ta, tb) = (&cx.tables[a - 1], &cx.tables[b - 1]);
            if a != b && tb.node.ancestors().skip(1).any(|x| x.id() == ta.node.id()) {
                let (oa, ob) = (
                    *plans[a].ops().first().unwrap_or(&0),
                    *plans[b].ops().first().unwrap_or(&0),
                );
                return Err(clash(
                    oa,
                    ob,
                    format!("改了表格 {a} 又改套在它里面的表格 {b}"),
                ));
            }
        }
    }
    // 新表格插在要删的表格里面、要删的表题后面
    for (k, anchor, _, _, _) in &creates {
        for (t, plan) in &plans {
            let Some(d) = plan.delete else { continue };
            let tbl = &cx.tables[t - 1];
            let cap = cx.caption_of(tbl).map(|(_, s)| s.para);
            if tbl.paras.contains(anchor) || cap == Some(*anchor) {
                return Err(clash(d, *k, format!("删了表格 {t} 又在它那里插新表格")));
            }
        }
    }

    // 写
    let mut batch = Batch::default();
    let mut ex = Expect::default();
    ex.part(&main);
    let mut shifts: Vec<Shift> = Vec::new();
    let mut changed: Vec<TableDone> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    // 改之前每张表格的格子的字（核对用）
    let old_cells: Vec<Vec<Vec<String>>> = cx
        .tables
        .iter()
        .map(|t| {
            t.rows
                .iter()
                .map(|r| r.cells.iter().map(|c| cell_text(c.node)).collect())
                .collect()
        })
        .collect();
    // 新文件里的表格：（排序的键，该是什么样，改之前第几个 / 第几处新插的）
    let mut expected: Vec<Placed> = Vec::new();
    let mut deleted: std::collections::HashSet<NodeId> = Default::default();
    let mut lost = false;
    // 加删了题注：写好以后重算编号和引用
    let mut renumber = false;

    for (t, plan) in &plans {
        cancel.check()?;
        let tbl = &cx.tables[t - 1];
        let old_xml = &src[tbl.node.range()];
        if let Some(k) = plan.delete {
            let cap = cx.caption_of(tbl);
            let from = cap.map_or(tbl.node.range().start, |(p, _)| p.range().start);
            let range = (from, tbl.node.range().end);
            // 删了以后前后两张表格挨上、格子里没段了：留一个空段
            let start_node = cap.map_or(tbl.node, |(p, _)| p);
            let prev_tbl = start_node
                .prev_sibling_element()
                .is_some_and(|x| is(&x, "tbl"));
            let next_tbl = tbl
                .node
                .next_sibling_element()
                .is_some_and(|x| is(&x, "tbl"));
            let parent_tc = tbl.node.parent().filter(|p| is(p, "tc"));
            let cell_empty = parent_tc.is_some_and(|tc| {
                !tc.children()
                    .filter(|c| is(c, "p"))
                    .any(|c| cap.is_none_or(|(p, _)| p.id() != c.id()))
            });
            let filler = if (prev_tbl && next_tbl) || cell_empty {
                format!("<{w}:p/>")
            } else {
                String::new()
            };
            let old = &src[range.0..range.1];
            account(&cx, &mut ex, &main, old, &filler, true).map_err(Error::VerifyFailed)?;
            batch.push(&main, k, range, filler.clone());
            let mut all: Vec<usize> = cap.map(|(_, s)| vec![s.para]).unwrap_or_default();
            all.extend(&tbl.paras);
            let slots: Vec<Slot> = if filler.is_empty() {
                Vec::new()
            } else {
                vec![Slot::New(String::new())]
            };
            let start = all.first().copied().unwrap_or(1) - 1;
            put_slots(&mut ex, &mut shifts, start, &slots, &all);
            for d in tbl.node.descendants().filter(|n| is(n, "tbl")) {
                deleted.insert(d.id());
            }
            lost = true;
            let label = match cap {
                Some((_, s)) => {
                    renumber = true;
                    let later: Vec<&Seen> = cx
                        .seen
                        .iter()
                        .filter(|x| x.para > s.para && x.kind == s.kind)
                        .collect();
                    // SEQ 域的写好以后重算（`fields::after_edit`），手写的提醒
                    if !later.is_empty() && s.seq_field.is_none() {
                        warnings.push(format!(
                            "删了表题「{}」：后面的 {} 个表题编号没顺延，要用 word_edit 逐个改",
                            s.plain,
                            later.len()
                        ));
                    }
                    format!(
                        "删了表格 {t}（连表题「{}」）",
                        outline::snippet(&s.plain, 30)
                    )
                }
                None => format!("删了表格 {t}"),
            };
            changed.push(TableDone {
                op: k,
                what: "delete",
                table: *t,
                label,
            });
            continue;
        }
        let rendered = cx.render(tbl, plan).map_err(Error::BadRange)?;
        let first_op = *plan.ops().first().unwrap_or(&0);
        account(&cx, &mut ex, &main, old_xml, &rendered.xml, plan.deletes())
            .map_err(Error::VerifyFailed)?;
        lost |= plan.deletes();
        batch.push(
            &main,
            first_op,
            (tbl.node.range().start, tbl.node.range().end),
            rendered.xml.clone(),
        );
        put_slots(
            &mut ex,
            &mut shifts,
            tbl.first_para() - 1,
            &rendered.slots,
            &tbl.paras,
        );
        for (k, label) in &rendered.labels {
            changed.push(TableDone {
                op: *k,
                what: ops[*k].name(),
                table: *t,
                label: label.clone(),
            });
        }
        expected.push((
            (tbl.first_para(), 0, 0),
            Expected::Modified {
                old: *t,
                cells: rendered.cells,
                top: rendered.top,
                bottom: rendered.bottom,
                old_first_at: rendered.old_first_at,
                old_last_at: rendered.old_last_at,
            },
            Some(*t),
            None,
        ));
    }

    // 新表格：按位置先后写表题（后面的照前面刚写的接着编）
    creates.sort_by_key(|c| (c.1, c.0));
    let mut seen = cx.seen.clone();
    let mut news: Vec<NewTable> = Vec::new();
    for (k, anchor, at, after_tbl, look) in &creates {
        cancel.check()?;
        let o = &ops[*k];
        let TableOp::Create {
            caption: cap_title,
            caption_style,
            para,
            ..
        } = o
        else {
            continue;
        };
        if doc.focus().is_some_and(|f| f.no_width)
            && matches!(
                o,
                TableOp::Create {
                    widths_cm: None,
                    ..
                }
            )
        {
            rejected.push(refuse(
                *k,
                "create",
                "not_editable",
                "认不出这个文本框有多宽：写上 widths_cm（每列多宽）",
            ));
            continue;
        }
        let width = text_width(&src, body, *at);
        let (widths, all, cols, head) = cx.new_table(o, width);
        let mut xml = String::new();
        let mut paras = Vec::new();
        let built = match cap_title {
            Some(title) => {
                let b = caption::build_in(
                    doc,
                    &reading,
                    &seen,
                    &w,
                    *anchor,
                    &Caption {
                        label: "表".into(),
                        title: title.clone(),
                        style: caption_style.clone(),
                    },
                );
                match b {
                    Ok(b) => {
                        caption::push_built(&mut seen, &b, *anchor, &w);
                        Some(b)
                    }
                    Err(e) => {
                        rejected.push(refuse(*k, "create", e.kind(), e.to_string()));
                        continue;
                    }
                }
            }
            None => None,
        };
        if let Some(b) = &built {
            xml.push_str(&b.xml);
            paras.push(b.plain.clone());
            warnings.extend(b.warnings.iter().map(|x| format!("第 {} 处：{x}", k + 1)));
        } else if after_tbl.is_some() {
            xml.push_str(&format!("<{w}:p/>"));
            paras.push(String::new());
        }
        xml.push_str(&table_xml(&w, look, &widths, &all, head));
        for row in &all {
            for c in row {
                paras.extend(lines(c));
            }
        }
        let next = match after_tbl {
            Some(t) => t.next_sibling_element(),
            None => cx.ps[para - 1].next_sibling_element(),
        };
        if next.is_none_or(|n| is(&n, "tbl") || is(&n, "sectPr")) {
            xml.push_str(&format!("<{w}:p/>"));
            paras.push(String::new());
        }
        if after_tbl.is_none()
            && child(cx.ps[para - 1], "pPr")
                .and_then(|p| child(p, "sectPr"))
                .is_some()
        {
            warnings.push(format!(
                "第 {} 处：第 {para} 段带着分节符，新表格在分节符后面（下一节的开头）；要放在这一节里，para 写前一段",
                k + 1
            ));
        }
        news.push(NewTable {
            op: *k,
            anchor: *anchor,
            at: *at,
            xml,
            paras,
            rows: all,
            cols,
            look: look.clone(),
            head,
            caption: built,
        });
    }
    for (i, nt) in news.iter().enumerate() {
        account(&cx, &mut ex, &main, "", &nt.xml, false).map_err(Error::VerifyFailed)?;
        batch.push(&main, nt.op, (nt.at, nt.at), nt.xml.clone());
        for text in &nt.paras {
            ex.added.entry(nt.anchor).or_default().push(text.clone());
            shifts.push(Shift {
                after: nt.anchor,
                by: 1,
            });
        }
        expected.push((
            (nt.anchor, 1, i),
            Expected::New {
                cells: nt.rows.clone(),
                look: nt.look.clone(),
                head: nt.head,
            },
            None,
            Some(i),
        ));
    }

    // 没动的表格
    let modified: BTreeSet<usize> = plans.keys().copied().collect();
    for tbl in &cx.tables {
        if modified.contains(&tbl.index) || deleted.contains(&tbl.node.id()) {
            continue;
        }
        expected.push((
            (tbl.first_para(), 0, 0),
            Expected::Same(tbl.rows.iter().map(|r| r.cells.len()).collect()),
            Some(tbl.index),
            None,
        ));
    }
    expected.sort_by_key(|e| e.0);

    rejected.sort_by_key(|r| r.op);
    if changed.is_empty() && news.is_empty() {
        return Ok(TableApplied {
            bytes: Vec::new(),
            changed,
            rejected,
            parts: Vec::new(),
            shifts: Vec::new(),
            container_shifts: Vec::new(),
            warnings: Vec::new(),
            tables: Vec::new(),
            fields: Vec::new(),
            renumber: false,
        });
    }
    if let Some((a, b)) = batch.clash() {
        return Err(Error::BadRange(format!(
            "第 {} 处和第 {} 处改到了同一处，分两次改",
            a + 1,
            b + 1
        )));
    }
    cancel.check()?;
    let mut pkg = doc.package().clone();
    for (part, xml) in batch.write(doc.package())? {
        pkg.set(&part, xml.into_bytes());
    }
    let mut parts = batch.parts();
    if lost {
        let removed = patch::prune_media(&mut pkg, doc.package(), std::slice::from_ref(&main))?;
        if !removed.is_empty() {
            ex.part(&patch::rels_path(&main));
            ex.part(patch::CONTENT_TYPES);
            parts.push(patch::rels_path(&main));
            for r in removed {
                ex.removed_parts.insert(r.clone());
                parts.push(r);
            }
        }
    }
    tamper(&mut pkg);
    let bytes = pkg.write()?;
    cancel.check()?;
    patch::verify_change(doc, &reading, &bytes, &ex).map_err(Error::VerifyFailed)?;
    let new_doc = crate::verify::pkg::open(&bytes)?;
    let new_src = new_doc.package().get_str(&main)?;
    let list: Vec<Expected> = expected.iter().map(|e| e.1.clone()).collect();
    let shapes = verify_tables(&old_cells, &new_src, &list).map_err(Error::VerifyFailed)?;
    // 新表题读回来是题注
    let found = caption::scan(&new_doc)?;
    for nt in &news {
        if let Some(b) = &nt.caption
            && !found
                .iter()
                .any(|s| s.plain == b.plain && s.number == b.number)
        {
            return Err(Error::VerifyFailed(format!(
                "新表题「{}」读回来认不出是题注",
                b.plain
            )));
        }
    }

    // 结果：动过的表格改完的样子
    let mut tables = Vec::new();
    for (i, e) in expected.iter().enumerate() {
        let (rows, cols) = shapes[i];
        if let Some(t) = e.2
            && modified.contains(&t)
        {
            tables.push(Shape {
                table: i + 1,
                rows,
                cols,
                was: Some(t),
            });
        }
        if let Some(j) = e.3 {
            let nt = &news[j];
            tables.push(Shape {
                table: i + 1,
                rows,
                cols,
                was: None,
            });
            let cap = nt
                .caption
                .as_ref()
                .map(|b| format!("，表题「{}」", b.plain))
                .unwrap_or_default();
            changed.push(TableDone {
                op: nt.op,
                what: "create",
                table: i + 1,
                label: format!(
                    "第 {} 段后加了表格 {}（{} 行 {} 列，{}）{cap}",
                    nt.anchor,
                    i + 1,
                    nt.rows.len(),
                    nt.cols,
                    nt.look.label()
                ),
            });
        }
    }
    changed.sort_by_key(|c| c.op);
    renumber |= news.iter().any(|nt| nt.caption.is_some());
    let (bytes, fields) = if renumber && doc.focus().is_none() {
        cancel.check()?;
        crate::fields::after_edit(bytes, &mut parts, &mut warnings, cancel)?
    } else {
        (bytes, Vec::new())
    };
    Ok(TableApplied {
        bytes,
        changed,
        rejected,
        parts,
        shifts,
        container_shifts: Vec::new(),
        warnings,
        tables,
        fields,
        renumber,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ops_need_their_fields() {
        let bad = |v: serde_json::Value| {
            let ops: Vec<TableOp> = serde_json::from_value(v).unwrap();
            check(&ops).unwrap_err()
        };
        assert!(
            bad(serde_json::json!([{"op": "insert_rows", "table": 1, "after_row": 0, "rows": []}]))
                .contains("rows")
        );
        assert!(
            bad(serde_json::json!([{"op": "delete_rows", "table": 1, "which": [0]}]))
                .contains("从 1 起")
        );
        assert!(bad(serde_json::json!([{"op": "create", "para": 1, "starts_with": "", "rows": [["a"]], "widths_cm": [1, 2]}])).contains("widths_cm"));
        assert!(bad(serde_json::json!([{"op": "delete", "table": 1, "was": " "}])).contains("was"));
        assert!(
            serde_json::from_value::<Vec<TableOp>>(
                serde_json::json!([{"op": "create", "para": 1}])
            )
            .is_err()
        );
    }

    /// 合成样本表格 2 末尾加一行，写出来以后改坏 `document.xml`：核对要拦下
    #[cfg(feature = "samples")]
    fn tampered(edit: impl Fn(&str) -> String) -> Error {
        let doc = Document::open(&crate::samples::build_tables().write().unwrap()).unwrap();
        let ops: Vec<TableOp> = serde_json::from_value(serde_json::json!([
            {"op": "insert_rows", "table": 2, "after_row": 2, "rows": [["丙", "三"]]}
        ]))
        .unwrap();
        let main = doc.main_part().to_string();
        apply_tampered(&doc, &ops, &Cancel::new(), |pkg| {
            let xml = pkg.get_str(&main).unwrap();
            let bad = edit(&xml);
            assert_ne!(bad, xml);
            pkg.set(&main, bad.into_bytes());
        })
        .unwrap_err()
    }

    #[cfg(feature = "samples")]
    #[test]
    fn tampering_is_caught() {
        // 先确认不动时是过的
        let doc = Document::open(&crate::samples::build_tables().write().unwrap()).unwrap();
        let ops: Vec<TableOp> = serde_json::from_value(serde_json::json!([
            {"op": "insert_rows", "table": 2, "after_row": 2, "rows": [["丙", "三"]]}
        ]))
        .unwrap();
        assert!(apply(&doc, &ops, &Cancel::new()).is_ok());

        // 新行少一格（连它的段一起拿掉，只看表格这层的核对）
        let e = tampered(|x| {
            let at = x.find("丙").unwrap();
            let tc = x[..at].rfind("<w:tc>").unwrap();
            let end = at + x[at..].find("</w:tc>").unwrap() + "</w:tc>".len();
            let mut s = x.to_string();
            s.replace_range(tc..end, "");
            s.replacen("三", "丙三", 1)
        });
        assert!(matches!(e, Error::VerifyFailed(_)), "{e:?}");

        // 列宽表多一列：每行的格数对不上
        let e = tampered(|x| {
            let at = x.find("丙").unwrap();
            let grid = x[..at].rfind("</w:tblGrid>").unwrap();
            let mut s = x.to_string();
            s.insert_str(grid, r#"<w:gridCol w:w="100"/>"#);
            s
        });
        assert!(
            matches!(&e, Error::VerifyFailed(w) if w.contains("列宽表")),
            "{e:?}"
        );

        // 表外的一段改了字
        let e = tampered(|x| x.replacen("表格说明。", "表格说明！", 1));
        assert!(matches!(e, Error::VerifyFailed(_)), "{e:?}");

        // 底线没挪：新行的底线拿掉
        let e = tampered(|x| {
            let at = x.find("丙").unwrap();
            let tr = x[..at].rfind("<w:tr").unwrap();
            let end = at + x[at..].find("</w:tr>").unwrap();
            let row = x[tr..end].replace(r#"w:sz="12""#, r#"w:sz="4""#);
            format!("{}{row}{}", &x[..tr], &x[end..])
        });
        assert!(
            matches!(&e, Error::VerifyFailed(w) if w.contains("线")),
            "{e:?}"
        );
    }

    #[test]
    fn numbering_is_dropped_from_new_paragraphs() {
        let ppr = r#"<w:pPr><w:pStyle w:val="a"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr><w:jc w:val="center"/></w:pPr>"#;
        assert_eq!(
            without_numbering("w", ppr),
            r#"<w:pPr><w:pStyle w:val="a"/><w:jc w:val="center"/></w:pPr>"#
        );
        assert_eq!(without_numbering("w", "<w:pPr><w:numPr/></w:pPr>"), "");
        let two = paras_xml("w", ppr, "", &["一".into(), "二".into()]);
        assert_eq!(two.matches("numPr").count(), 2);
    }

    #[test]
    fn attributes_from_raw() {
        let raw = r#"<w:bottom w:val="single" w:sz="12" w:color="auto"/>"#;
        assert_eq!(attr_of(raw, "sz").as_deref(), Some("12"));
        assert!(!border_off(raw));
        assert!(border_off(r#"<w:top w:val="nil"/>"#));
    }
}
