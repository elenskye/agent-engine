//! 图表（`excel_chart`）：新建嵌在表上的柱、条、折线、面积、饼、散点和组合图；改标题、数据、类型、系列和样子
//! （图例、轴标题、数据标签、颜色、数字格式）；删图（组合里的也能删）。列出每张表上的图和它用的数据（`list`）给
//! 概况（`excel_outline`）和增删行列用。只改 .xlsx、.xlsm，只交回核对过的新文件。各部分：
//! `model` 读图，`build` 写新图的 XML，`combo` 组合图的分组和坐标轴，`style` 样子，`rework` 改一份图表 XML 的几步，
//! `apply` 规划和写出；`part` 是给 engine-ppt 的公开接口：一份图表部件的 XML 加一份内嵌工作簿，不碰表和包。
//! drawing、锚点、关系在 `crate::drawing`，小元素树用 `crate::xml::patch`。独立核对在 `verify::charts`（不调用
//! 这里的函数）。增删行列时图跟着移在 `edit::ooxml::charts`。做法见 `docs/design.md` §8.4，
//! `docs/decisions.md`「图表」。

mod apply;
mod build;
mod combo;
mod labels;
mod model;
pub mod part;
mod rework;
mod style;

pub(crate) use model::protected;

use crate::edit::EditResult;
use crate::{Cancel, Error, Format, Open, Result, sniff, verify};
use serde::{Deserialize, Serialize};

/// 新建图的默认大小：8 列宽、15 行高。
pub const DEFAULT_COLS: u32 = 8;
pub const DEFAULT_ROWS: u32 = 15;

/// 一个系列最多这么多点、一张图最多这么多个系列（Excel 的上限）。
pub const MAX_POINTS: u32 = 32_000;
pub const MAX_SERIES: u32 = 255;

/// 新式图表：缓存文字和分类路径分别计展开量。
pub(crate) const MAX_CACHE_BYTES: usize = 32 * 1024 * 1024;

fn eight() -> u32 {
    DEFAULT_COLS
}

fn fifteen() -> u32 {
    DEFAULT_ROWS
}

/// 图占几列几行。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Size {
    #[serde(default = "eight")]
    pub cols: u32,
    #[serde(default = "fifteen")]
    pub rows: u32,
}

/// 数据标签：显示什么、放哪、数字格式。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Labels {
    /// `value`、`category`、`series_name`、`percent`；空的关掉。不给照 `value`。
    #[serde(default)]
    pub show: Option<Vec<String>>,
    #[serde(default)]
    pub position: Option<String>,
    /// 空字符串跟着格子。
    #[serde(default)]
    pub number_format: Option<String>,
}

/// 一根坐标轴的标题和数字格式。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AxisSet {
    /// 空字符串去掉。
    #[serde(default)]
    pub title: Option<String>,
    /// 空字符串跟着格子（`General` + `sourceLinked`）。
    #[serde(default)]
    pub number_format: Option<String>,
}

/// 分类轴（散点图是 x 轴）、数值轴、次数值轴。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Axes {
    #[serde(default)]
    pub category: Option<AxisSet>,
    #[serde(default)]
    pub value: Option<AxisSet>,
    #[serde(default)]
    pub secondary: Option<AxisSet>,
}

/// 分箱；哪样没写就不动。`size`、`count`、`auto` 只写一种。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binning {
    /// 每箱多宽。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// 分几箱。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    /// `true` 交给 Office 自己定。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto: Option<bool>,
    /// 边界上的数算哪一箱：`right`（默认，算左边那箱，区间右闭）、`left`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<String>,
    /// 不大于它的归一箱；`auto` 自动定。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underflow: Option<Bound>,
    /// 大于它的归一箱；`auto` 自动定。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overflow: Option<Bound>,
}

/// 分箱的一头：一个数，或 `auto`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged, from = "RawBound")]
pub enum Bound {
    At(f64),
    Word(String),
}

/// 工具的参数只能是字，写成字的数照数认。
#[derive(Deserialize)]
#[serde(untagged)]
enum RawBound {
    At(f64),
    Word(String),
}

impl From<RawBound> for Bound {
    fn from(b: RawBound) -> Self {
        match b {
            RawBound::At(x) => Bound::At(x),
            RawBound::Word(w) => match w.trim().parse::<f64>() {
                Ok(x) if x.is_finite() => Bound::At(x),
                _ => Bound::Word(w),
            },
        }
    }
}

/// 箱线图一个系列怎么画；哪样没写就不动。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoxLook {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_line: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_marker: Option<bool>,
    /// 箱子里、须上的点也画出来。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inner_points: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outliers: Option<bool>,
    /// 四分位怎么算：`inclusive`、`exclusive`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quartile: Option<String>,
}

/// 一个系列的设置：按编号（从 1 数）或名字点。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SeriesSet {
    #[serde(default)]
    pub index: Option<u32>,
    #[serde(default)]
    pub name: Option<String>,
    /// `column`、`bar`、`line`、`area`（组合图）。
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    #[serde(default)]
    pub secondary: Option<bool>,
    /// `#RRGGBB`。
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub data_labels: Option<Labels>,
    /// 改系列名（新式图表）：写死的字，不再跟着格子。
    #[serde(default)]
    pub rename: Option<String>,
    #[serde(default)]
    pub box_whisker: Option<BoxLook>,
}

/// 新建一张嵌在表上的图。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AddChart {
    #[serde(default)]
    pub sheet: String,
    /// `column`、`bar`、`line`、`area`、`pie`、`scatter`，或新式图表（[`part::EX_KINDS`]）。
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
    #[serde(default)]
    pub series: Vec<SeriesSet>,
    /// `right`、`left`、`top`、`bottom`、`top_right`、`none`。
    #[serde(default)]
    pub legend: Option<String>,
    #[serde(default)]
    pub axes: Option<Axes>,
    #[serde(default)]
    pub data_labels: Option<Labels>,
    /// 瀑布图：第几个点是小计，从 1 数；空数组全去掉。
    #[serde(default)]
    pub subtotals: Option<Vec<u32>>,
    /// 直方图、一列原始数值的排列图。
    #[serde(default)]
    pub binning: Option<Binning>,
}

/// 改一张已有的图：只改给了的几样。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    #[serde(default)]
    pub series: Vec<SeriesSet>,
    #[serde(default)]
    pub legend: Option<String>,
    #[serde(default)]
    pub axes: Option<Axes>,
    #[serde(default)]
    pub data_labels: Option<Labels>,
    /// 瀑布图：第几个点是小计，从 1 数；空数组全去掉。
    #[serde(default)]
    pub subtotals: Option<Vec<u32>>,
    /// 直方图、一列原始数值的排列图。
    #[serde(default)]
    pub binning: Option<Binning>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeleteChart {
    #[serde(default)]
    pub sheet: String,
    pub chart: u32,
}

/// 一批图表改动。编号都按改之前列出的（`excel_outline` 里的）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChartRequest {
    /// 工具的顶层 `sheet` 在工具层（`tools.rs` 的 `with_sheet`）已经填进各项、到不了这里；
    /// 直接用 Rust 接口多给了它时，只在拒绝原因里提醒写到每一项里。
    pub sheet: String,
    pub add: Vec<AddChart>,
    pub edit: Vec<EditChart>,
    pub delete: Vec<DeleteChart>,
    pub check_only: bool,
}

impl ChartRequest {
    /// 一项改动都没给（列出归 `excel_outline`）。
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
    /// 组合图里这个系列画成什么（不是组合图不给）。
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// 走次坐标轴。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub secondary: bool,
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
    /// 看得见的系列，按 `c:order` 排。
    pub series: Vec<SeriesInfo>,
    /// 隐藏的系列个数（「选择数据」里取消勾选的）。
    #[serde(skip_serializing_if = "is_zero")]
    pub hidden_series: usize,
    /// 盖住的格子，如 `E2:L16`。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// 能改数据、类型、系列和样子。
    pub editable: bool,
    /// 在组合里（能改、能删）。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub grouped: bool,
    /// 数据透视图：只能列出。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pivot: bool,
    /// 新式图表（chartEx：瀑布图、树状图等）。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub chart_ex: bool,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// 组合图里系列类型的简称。
fn short(kind: &str) -> &str {
    match kind {
        "column" => "柱形",
        "bar" => "条形",
        "line" => "折线",
        "area" => "面积",
        _ => kind,
    }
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
        if self.chart_ex && !self.editable {
            line.push_str("（新式图表，只能看）");
        } else if self.pivot {
            line.push_str("（数据透视图，只能看）");
        } else if !self.editable {
            line.push_str("（只能改标题）");
        }
        if self.grouped {
            line.push_str("（在组合里）");
        }
        let hidden = if self.hidden_series > 0 {
            format!("另有 {} 个隐藏的系列", self.hidden_series)
        } else {
            String::new()
        };
        if self.series.is_empty() {
            if !hidden.is_empty() {
                line.push('：');
                line.push_str(&hidden);
            }
            return line;
        }
        let first = self.series[0].categories.as_ref();
        // 散点图的「分类」是 x 值
        let cat = if self.kind == "scatter" {
            "x 值"
        } else {
            "分类"
        };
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
                    part.push_str(&format!("（{cat} {c}）"));
                }
                match (&s.kind, s.secondary) {
                    (Some(k), true) => part.push_str(&format!("（{}，次坐标轴）", short(k))),
                    (Some(k), false) => part.push_str(&format!("（{}）", short(k))),
                    (None, true) => part.push_str("（次坐标轴）"),
                    (None, false) => {}
                }
                part
            })
            .collect();
        line.push('：');
        if let (true, Some(c)) = (shared, first) {
            line.push_str(&format!("{cat} {c}；"));
        }
        line.push_str("系列");
        line.push_str(&parts.join("、"));
        if shown < self.series.len() {
            line.push_str(&format!(" 等 {} 个系列", self.series.len()));
        }
        if !hidden.is_empty() {
            line.push('，');
            line.push_str(&hidden);
        }
        line
    }
}

/// 列出图表。`sheet` 不空时只列这张表（或图表页）。CSV 没有图表。
pub fn list(bytes: &[u8], open: &Open<'_>, sheet: &str) -> Result<Vec<ChartInfo>> {
    crate::edit::check_size(bytes, open)?;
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
            let only = crate::drawing::only(&all, sheet)?;
            Ok(infos(&all, only))
        }
        _ => Err(Error::ReadOnlyFormat),
    }
}

fn infos(all: &[model::OnSheet], only: Option<usize>) -> Vec<ChartInfo> {
    all.iter()
        .enumerate()
        .filter(|(i, _)| only.is_none_or(|o| o == *i))
        .flat_map(|(_, s)| (0..s.items.len()).map(move |n| model::info(s, n)))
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
    chart_with(bytes, open, request, &[])
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum EditMode {
    #[default]
    Position,
    Name,
    Replace,
}

pub(crate) fn chart_with(
    bytes: &[u8],
    open: &Open<'_>,
    request: &ChartRequest,
    modes: &[EditMode],
) -> Result<EditResult> {
    crate::edit::check_size(bytes, open)?;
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
        || apply::run(bytes, open, request, modes),
        |before, out| verify::charts_with(before, out, request, open, modes),
    )
}
