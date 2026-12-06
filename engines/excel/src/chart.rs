//! 图表（`excel_chart`）：新建嵌在表上的柱、条、折线、饼；改标题、数据、类型；删图。列出每张表上的图和它用的
//! 数据（`list`）给概况（`excel_outline`，1.2.0）和增删行列用。只改 .xlsx、.xlsm，只交回核对过的新文件。各部分：`pkg` 表名的引号（包和关系在 `crate::pkg`），`model`
//! 读图和锚点，`build` 写新图的 XML，`apply` 规划和写出；小元素树用 `crate::xml::patch`。独立核对在 `verify::charts`（不调用这里的函数）。
//! 增删行列时图跟着移在 `edit::ooxml::charts`。做法见 `docs/design.md` §7「图表」、`docs/decisions/0012-charts.md`。

mod apply;
mod build;
mod model;
mod pkg;

use crate::edit::EditResult;
use crate::{Cancel, Error, Format, Open, Result, sniff, verify};
use serde::{Deserialize, Serialize};

/// 新建图的默认大小：8 列宽、15 行高。
pub const DEFAULT_COLS: u32 = 8;
pub const DEFAULT_ROWS: u32 = 15;

/// 一个系列最多这么多点、一张图最多这么多个系列（Excel 的上限）。
pub const MAX_POINTS: u32 = 32_000;
pub const MAX_SERIES: u32 = 255;

fn eight() -> u32 {
    DEFAULT_COLS
}

fn fifteen() -> u32 {
    DEFAULT_ROWS
}

/// 图占几列几行。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Size {
    #[serde(default = "eight")]
    pub cols: u32,
    #[serde(default = "fifteen")]
    pub rows: u32,
}

/// 新建一张嵌在表上的图。
#[derive(Debug, Clone, Deserialize)]
pub struct AddChart {
    #[serde(default)]
    pub sheet: String,
    /// `column`、`bar`、`line`、`pie`。
    #[serde(rename = "type")]
    pub kind: String,
    /// `A1:C13`，或 `'表'!A1:C13`。
    pub data: String,
    /// `columns`（默认）或 `rows`。
    #[serde(default)]
    pub series_in: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    /// 左上角的格子；不给放在数据右边。
    #[serde(default)]
    pub at: Option<String>,
    #[serde(default)]
    pub size: Option<Size>,
}

/// 改一张已有的图：只改给了的几样。
#[derive(Debug, Clone, Deserialize)]
pub struct EditChart {
    #[serde(default)]
    pub sheet: String,
    /// 列出时的编号，从 1 数。
    pub chart: u32,
    /// 空字符串去掉标题。
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub data: Option<String>,
    #[serde(default)]
    pub series_in: Option<String>,
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeleteChart {
    #[serde(default)]
    pub sheet: String,
    pub chart: u32,
}

/// 一批图表改动。编号都按改之前列出的（`excel_outline` 里的）。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ChartRequest {
    /// 清单里没有：多给了顶层的 `sheet`（1.1 列出时用的）只为在拒绝原因里提醒写到每一项里。
    pub sheet: String,
    pub add: Vec<AddChart>,
    pub edit: Vec<EditChart>,
    pub delete: Vec<DeleteChart>,
    pub check_only: bool,
}

impl ChartRequest {
    /// 一项改动都没给（1.1 里这是列出，1.2.0 起列出归 `excel_outline`）。
    pub fn is_listing(&self) -> bool {
        self.add.is_empty() && self.edit.is_empty() && self.delete.is_empty()
    }
}

/// 一个系列用的数据。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SeriesInfo {
    /// 系列名（图里存的当前值）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub categories: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub values: Option<String>,
}

/// 列出时的一张图。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChartInfo {
    pub sheet: String,
    /// 这张表上的编号，从 1 数（照 drawing 里的先后）。
    pub chart: u32,
    pub chartsheet: bool,
    #[serde(rename = "type")]
    pub kind: String,
    /// 组合图里的每一种。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title_ref: Option<String>,
    pub series: Vec<SeriesInfo>,
    /// 盖住的格子，如 `E2:L16`。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// 能改数据和类型。
    pub editable: bool,
    /// 在组合里：能改标题和数据，不能单独删（请用户在 Excel 里取消组合）。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub grouped: bool,
    /// 数据透视图：只能列出。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pivot: bool,
    /// 新式图表（chartEx：瀑布图、树状图等）：只能列出。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub chart_ex: bool,
}

impl ChartInfo {
    /// 概况里的一行：编号、类型、标题、位置、改不了的标记、分类和系列的范围。`max_series` 给了就只写前几个系列。
    pub fn line(&self, max_series: Option<usize>) -> String {
        let mut kind = if self.kind == "other" && !self.chart_ex {
            "图".to_string()
        } else {
            model::kind_label(&self.kind)
        };
        if !self.kinds.is_empty() {
            let parts: Vec<String> = self.kinds.iter().map(|k| model::kind_label(k)).collect();
            kind = format!("{kind}（{}）", parts.join(" + "));
        }
        let title = match &self.title {
            Some(t) => format!("「{t}」"),
            None => "（没有标题）".into(),
        };
        let mut line = format!("{}. {kind}{title}", self.chart);
        if let Some(at) = &self.at {
            line.push_str(&format!("，在 {at}"));
        }
        if self.chart_ex {
            line.push_str("（新式图表，只能看）");
        } else if self.pivot {
            line.push_str("（数据透视图，只能看）");
        } else if !self.editable {
            line.push_str("（只能改标题）");
        }
        if self.grouped {
            line.push_str("（在组合里，不能删）");
        }
        if self.series.is_empty() {
            return line;
        }
        let first = self.series[0].categories.as_ref();
        let shared = first.is_some() && self.series.iter().all(|s| s.categories.as_ref() == first);
        let shown = max_series.unwrap_or(usize::MAX).min(self.series.len());
        let parts: Vec<String> = self.series[..shown]
            .iter()
            .map(|s| {
                let mut part = s
                    .name
                    .as_deref()
                    .map_or(String::new(), |n| format!("「{n}」"));
                if let Some(v) = &s.values {
                    part.push_str(v);
                }
                if part.is_empty() {
                    part.push_str("（没有名字和值）");
                }
                if let (false, Some(c)) = (shared, &s.categories) {
                    part.push_str(&format!("（分类 {c}）"));
                }
                part
            })
            .collect();
        line.push('：');
        if let (true, Some(c)) = (shared, first) {
            line.push_str(&format!("分类 {c}；"));
        }
        line.push_str("系列");
        line.push_str(&parts.join("、"));
        if shown < self.series.len() {
            line.push_str(&format!(" 等 {} 个系列", self.series.len()));
        }
        line
    }
}

fn check_size(bytes: &[u8], open: &Open<'_>) -> Result<()> {
    if let Some(cancel) = open.cancel {
        cancel.check()?;
    }
    if bytes.len() as u64 > open.limits.max_file {
        return Err(Error::TooLarge {
            limit_mb: open.limits.max_file / (1024 * 1024),
        });
    }
    Ok(())
}

/// 列出图表。`sheet` 不空时只列这张表（或图表页）。CSV 没有图表。
pub fn list(bytes: &[u8], open: &Open<'_>, sheet: &str) -> Result<Vec<ChartInfo>> {
    check_size(bytes, open)?;
    match sniff(bytes, open.name)? {
        Format::Csv => {
            if !sheet.trim().is_empty() {
                let book = crate::Book::open(bytes, open)?;
                book.sheet(sheet.trim())?;
            }
            Ok(vec![])
        }
        Format::Xlsx | Format::Xlsm => {
            let pkg = crate::pkg::Package::open(bytes, open.limits.max_part)?.cached();
            let all = model::read_all(&pkg, open.cancel)?;
            let want = sheet.trim();
            let only = if want.is_empty() {
                None
            } else {
                let names = all.iter().map(|s| s.sheet.name.as_str());
                Some(
                    crate::book::pick_sheet(names, want).ok_or_else(|| Error::NoSheet {
                        name: want.to_string(),
                        have: all.iter().map(|s| s.sheet.name.clone()).collect(),
                    })?,
                )
            };
            Ok(infos(&all, only))
        }
        _ => Err(Error::ReadOnlyFormat),
    }
}

fn infos(all: &[model::OnSheet], only: Option<usize>) -> Vec<ChartInfo> {
    all.iter()
        .enumerate()
        .filter(|(i, _)| only.is_none_or(|o| o == *i))
        .flat_map(|(_, s)| (0..s.charts.len()).map(move |n| model::info(s, n)))
        .collect()
}

/// 概况用：一份已经认出是 .xlsx、.xlsm 的包里的全部图。
pub(crate) fn in_package(
    bytes: &[u8],
    max_part: u64,
    cancel: Option<&Cancel>,
) -> Result<Vec<ChartInfo>> {
    let pkg = crate::pkg::Package::open(bytes, max_part)?.cached();
    Ok(infos(&model::read_all(&pkg, cancel)?, None))
}

/// 新建、修改、删除图：一批一起过，预览也生成、也核对。
pub fn chart(bytes: &[u8], open: &Open<'_>, request: &ChartRequest) -> Result<EditResult> {
    check_size(bytes, open)?;
    if request.is_listing() {
        return Err(Error::InvalidEdit("没有指定图表改动"));
    }
    crate::edit::guarded(
        bytes,
        open,
        request.check_only,
        || {
            Ok(EditResult {
                rejected: vec![
                "CSV、TSV 是纯文字，存不了图表：先用 excel_create 把内容建成 .xlsx，再对新文件加图"
                    .into(),
            ],
                ..EditResult::default()
            })
        },
        || apply::run(bytes, open, request),
        |out| verify::charts(bytes, out, request, open),
    )
}
