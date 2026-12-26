//! Excel 与 CSV 的改动使用原文件的物理行号和列字母。一次请求全部通过才交付新文件。

mod csv;
pub(crate) mod ooxml;
mod report;

pub(crate) use report::Report;
pub use report::{Item, Kind, Status};

use crate::{Cancel, Error, Format, Limits, Open, Result, sniff, verify};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    #[serde(default)]
    pub sheet: String,
    pub cell: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AddRows {
    #[serde(default)]
    pub sheet: String,
    /// 0 表示在第一行之前插入。
    pub after: u32,
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeleteRows {
    #[serde(default)]
    pub sheet: String,
    pub rows: Vec<u32>,
}

/// 在某列后插入几列。`cols` 的每一项是一列，从 `from_row` 行往下的值。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AddCols {
    #[serde(default)]
    pub sheet: String,
    /// 改之前的列字母，在这一列后插入；空字符串表示在 A 列前。
    pub after: String,
    pub cols: Vec<Vec<String>>,
    #[serde(default = "first_row")]
    pub from_row: u32,
}

fn first_row() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeleteCols {
    #[serde(default)]
    pub sheet: String,
    /// 改之前的列字母。
    pub cols: Vec<String>,
}

/// 查找替换：`within` 是 `values`（常量格的文字、数）或 `formulas`（公式的字）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Replace {
    /// 表名；不写是全部表。
    #[serde(default)]
    pub sheet: String,
    /// 只在这块里换；不写是整张表。
    #[serde(default)]
    pub range: String,
    pub find: String,
    pub with: String,
    #[serde(default)]
    pub within: ReplaceIn,
    #[serde(default)]
    pub match_case: bool,
    #[serde(default)]
    pub whole_cell: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReplaceIn {
    #[default]
    Values,
    Formulas,
}

/// 填充：把 `range` 第一行（`right` 时第一列）的值、公式和样式抄满整块。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fill {
    #[serde(default)]
    pub sheet: String,
    pub range: String,
    #[serde(default)]
    pub direction: Direction,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    #[default]
    Down,
    Right,
}

/// 排序：`range` 里的行按 `by` 排（`header` 时第一行不动）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sort {
    #[serde(default)]
    pub sheet: String,
    pub range: String,
    #[serde(default = "yes")]
    pub header: bool,
    pub by: Vec<SortKey>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SortKey {
    /// 列名（表头里的字）或列字母。
    pub column: String,
    #[serde(default)]
    pub descending: bool,
}

fn yes() -> bool {
    true
}

/// 备注（旧式批注）：`text` 为空删掉这格的备注。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteEdit {
    #[serde(default)]
    pub sheet: String,
    pub cell: String,
    pub text: String,
    #[serde(default)]
    pub author: Option<String>,
}

/// 超链接：`url`（`""` 删掉）和 `to` 二选一；`text` 顺便写格子显示的字。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkEdit {
    #[serde(default)]
    pub sheet: String,
    pub cell: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub tip: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Edit {
    pub changes: Vec<Change>,
    pub replace: Vec<Replace>,
    pub fill: Vec<Fill>,
    pub sort: Vec<Sort>,
    pub notes: Vec<NoteEdit>,
    pub links: Vec<LinkEdit>,
    pub add_rows: Vec<AddRows>,
    pub delete_rows: Vec<DeleteRows>,
    pub add_cols: Vec<AddCols>,
    pub delete_cols: Vec<DeleteCols>,
    pub check_only: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewSheet {
    pub name: String,
    pub rows: Vec<Vec<String>>,
}

/// 改文件的结果。`preview`、`rejected`、`warnings` 给模型看，`items` 给 App 做确认卡片（`docs/decisions.md`「给确认卡片的 `items`」）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EditResult {
    pub preview: Vec<String>,
    pub rejected: Vec<String>,
    pub warnings: Vec<String>,
    #[serde(default)]
    pub items: Vec<Item>,
    /// 预览或任何一项被拒绝时为空；不序列化（作附件交）。
    #[serde(skip)]
    pub bytes: Option<Vec<u8>>,
}

/// 预览或执行整批改动。只读输入；预览和真写走同样的生成和核对，预览只是不交字节。
pub fn edit(bytes: &[u8], open: &Open<'_>, request: &Edit) -> Result<EditResult> {
    if let Some(cancel) = open.cancel {
        cancel.check()?;
    }
    if request.changes.is_empty()
        && request.replace.is_empty()
        && request.fill.is_empty()
        && request.sort.is_empty()
        && request.notes.is_empty()
        && request.links.is_empty()
        && request.add_rows.is_empty()
        && request.delete_rows.is_empty()
        && request.add_cols.is_empty()
        && request.delete_cols.is_empty()
    {
        return Err(Error::InvalidEdit("没有指定改动"));
    }
    guarded(
        bytes,
        open,
        request.check_only,
        || csv::edit(bytes, open, request),
        || ooxml::edit(bytes, request, open),
        |before, output| verify::compare(before, output, request, open),
    )
}

/// 新建有样式的 .xlsx 工作簿，包含规范化后的表名和内容预览。上限用默认的 `Limits`。
pub fn create(sheets: &[NewSheet], cancel: Option<&Cancel>) -> Result<EditResult> {
    create_limited(sheets, &Limits::default(), cancel)
}

/// 同 [`create`]，按调用方的上限：某张表的 XML 超过 `max_part`、整份文件超过 `max_file` 时报 `TooLarge`。
pub fn create_limited(
    sheets: &[NewSheet],
    limits: &Limits,
    cancel: Option<&Cancel>,
) -> Result<EditResult> {
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    ooxml::create(sheets, limits, cancel)
}

/// 写入器内部的失败：拒绝原因（给模型看的一句话），或引擎错误（取消、太大、坏了）。
#[derive(Debug)]
pub(crate) enum Fail {
    Reject(String),
    Engine(Error),
}

impl From<String> for Fail {
    fn from(reason: String) -> Fail {
        Fail::Reject(reason)
    }
}

impl From<&str> for Fail {
    fn from(reason: &str) -> Fail {
        Fail::Reject(reason.into())
    }
}

impl From<Error> for Fail {
    fn from(e: Error) -> Fail {
        Fail::Engine(e)
    }
}

/// 先查取消，再查整份文件有没有超过 `max_file`（`excel_chart`、`excel_image` 的入口和列表用）。
pub(crate) fn check_size(bytes: &[u8], open: &Open<'_>) -> Result<()> {
    crate::cancel::check(open.cancel)?;
    if bytes.len() as u64 > open.limits.max_file {
        return Err(Error::too_large(open.limits.max_file));
    }
    Ok(())
}

/// 表 XML 解压后超过它，只改几格时就只读、只核对用得着的行（`docs/decisions.md`「大表」）；小表整张读也就几十毫秒。
const BIG_SHEET: usize = 2 * 1024 * 1024;

#[cfg(feature = "samples")]
thread_local! {
    static BIG: std::cell::Cell<usize> = const { std::cell::Cell::new(BIG_SHEET) };
}

/// 换一个门槛跑 `f`（测试对拍用）：0 是每张表都只读用得着的行，`usize::MAX` 是都整张读。
#[cfg(feature = "samples")]
pub fn with_big_sheet<T>(bytes: usize, f: impl FnOnce() -> T) -> T {
    let old = BIG.with(|c| c.replace(bytes));
    let out = f();
    BIG.with(|c| c.set(old));
    out
}

pub(crate) fn big_sheet() -> usize {
    #[cfg(feature = "samples")]
    return BIG.with(std::cell::Cell::get);
    #[cfg(not(feature = "samples"))]
    BIG_SHEET
}

/// 只改格子的一批（没有查找替换、填充、排序、备注、超链接、增删行列）。
pub(crate) fn only_cells(request: &Edit) -> bool {
    let rest = Edit {
        changes: vec![],
        check_only: false,
        ..request.clone()
    };
    !request.changes.is_empty() && rest == Edit::default()
}

/// 改文件的工具共用的外壳（取消、空请求由各入口先查）：原文件大小 → 认格式 → CSV 交给 `csv` →
/// .xlsx、.xlsm 先按 ZIP 头里写的大小挡一道部件（真解压时还按实际字节数卡）→ `write` → 新文件大小 →
/// `verify` 独立核对 → 只预览时去掉字节。别的格式只读。
pub(crate) fn guarded(
    bytes: &[u8],
    open: &Open<'_>,
    check_only: bool,
    csv: impl FnOnce() -> Result<EditResult>,
    write: impl FnOnce() -> Result<EditResult>,
    verify: impl FnOnce(&[u8], &[u8]) -> Result<()>,
) -> Result<EditResult> {
    if bytes.len() as u64 > open.limits.max_file {
        return Err(Error::too_large(open.limits.max_file));
    }
    match sniff(bytes, open.name)? {
        Format::Csv => csv(),
        Format::Xlsx | Format::Xlsm => {
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
                .map_err(|_| Error::Damaged { part: "工作簿" })?;
            for index in 0..archive.len() {
                if let Some(cancel) = open.cancel {
                    cancel.check()?;
                }
                let entry = archive
                    .by_index_raw(index)
                    .map_err(|_| Error::Damaged { part: "ZIP 部件" })?;
                if entry.size() > open.limits.max_part {
                    return Err(Error::too_large(open.limits.max_part));
                }
            }
            let step = crate::steps::step("写（合计）");
            let mut result = write()?;
            drop(step);
            if let Some(output) = result.bytes.as_deref() {
                if output.len() as u64 > open.limits.max_file {
                    return Err(Error::too_large(open.limits.max_file));
                }
                let _step = crate::steps::step("核对（合计）");
                // 主命名空间带前缀的部件：核对读改写成默认命名空间的两份（`verify/plain.rs`）
                let max = open.limits.max_part;
                crate::verify::prefixes_gone(bytes, output, max, open.cancel)?;
                let (before, after) = (
                    crate::verify::plain(bytes, max, open.cancel)?,
                    crate::verify::plain(output, max, open.cancel)?,
                );
                verify(&before, &after)?;
            }
            if check_only {
                result.bytes = None;
            }
            Ok(result)
        }
        _ => Err(Error::ReadOnlyFormat),
    }
}
