//! 给别的引擎（engine-ppt）用的窄接口：一份图表部件的 XML 加一份内嵌工作簿。
//!
//! [`create`] 从一份数据出部件、引用、缓存和工作簿；[`edit`] 只改写了的几样（图型、标题、图例、坐标轴、系列、
//! 标签）；[`set_data`] 换数据，图表和工作簿一起换；[`read`] 读出图型、系列、缓存和样子。锚点、页、关系、
//! 内容类型、`c:externalData` 归调用方。
//!
//! 为什么要三处（引用、缓存、工作簿）都从同一份数据出：PowerPoint 画面照缓存画，一点「编辑数据」就改照工作簿画，
//! 两处对不上图就当场变样。所以写完都用 `verify::chart_part` 核对一遍，它不用这里的代码。
//!
//! 各部分：`data` 认数据，`look` 排好要改的样子并写进去，`labels` 数据标签，`dress` 新图的样子，`renew` 换数据，
//! `sheet` 内嵌工作簿里图用的那一块，`info` 读。规矩见 `docs/design.md` §8.4「给别的引擎用的图表接口」。

mod data;
mod dress;
pub(crate) mod ex;
mod extended;
mod info;
mod look;
mod renew;
mod sheet;

pub use data::Data;
pub use ex::{EX_KINDS, extended_style, is_extended};
pub use info::{AxisInfo, Info, LabelInfo, SeriesInfo, read};
pub use renew::{set_data, set_data_with_subtotals};

pub use super::{Binning, Bound, BoxLook};

use super::model::{self, ChartDoc, kind_label};
use super::rework::{self, LABEL, bad, plain_ids};
use super::{build, style};
use super::{combo, labels};
use crate::pkg::C_NS;
use crate::xml::patch::{El, parse};
use crate::{Cancel, Error, verify};
use serde::Deserialize;

/// 能新建、能换成的图型。
pub const KINDS: &[&str] = &["column", "bar", "line", "area", "pie", "scatter"];

/// 一份数据最多这么多行（算上系列名那行）、这么多列（算上分类那列）。
pub const MAX_ROWS: usize = 500;
pub const MAX_COLS: usize = 64;
const MAX_CHART_XML: usize = 64 * 1024 * 1024;

/// 新建的内嵌工作簿里那张表的名字，引用写 `Sheet1!$B$2:$B$5`。
pub const SHEET: &str = "Sheet1";

/// 要的样子；哪样没写，新建时照默认，改时不动。字段和 `ppt_chart` 的 `chart` 一样（去掉 `type`、`data`）。
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Look {
    /// 空字符串去掉标题。
    #[serde(default)]
    pub title: Option<String>,
    /// `right`、`left`、`top`、`bottom`、`top_right`、`none`。
    #[serde(default)]
    pub legend: Option<String>,
    #[serde(default)]
    pub axes: Vec<AxisLook>,
    #[serde(default)]
    pub series: Vec<SeriesLook>,
    #[serde(default)]
    pub labels: Vec<LabelLook>,
    /// 瀑布图：第几个点是小计，从 1 数；空数组全去掉。
    #[serde(default)]
    pub subtotals: Option<Vec<u32>>,
    /// 直方图、一列原始数值的排列图怎么分箱。
    #[serde(default)]
    pub binning: Option<Binning>,
}

/// 一根坐标轴。
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AxisLook {
    /// `category`（散点图的 x 轴）、`value`、`secondary`（次数值轴）。
    pub axis: String,
    /// 空字符串去掉标题。
    #[serde(default)]
    pub title: Option<String>,
    /// 空字符串恢复跟着数据。
    #[serde(default)]
    pub number_format: Option<String>,
}

/// 一个系列。
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeriesLook {
    /// 系列名；重名的写 `#几`（从 1 数，照图上的先后）。
    pub name: String,
    /// `column`、`bar`、`line`、`area`，组合图用。
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    /// 走不走次坐标轴。
    #[serde(default)]
    pub secondary: Option<bool>,
    /// `#RRGGBB`，或主题色名 `accent1`–`accent6`、`text1`、`text2`、`bg1`、`bg2`；空字符串恢复默认。
    #[serde(default)]
    pub color: Option<String>,
    /// 改系列名，只给新式图表用。
    #[serde(default)]
    pub rename: Option<String>,
    /// 箱线图怎么画。
    #[serde(default)]
    pub box_whisker: Option<BoxLook>,
}

/// 数据标签：整张图的一条（不写 `series`），或一个系列的一条。写了的字段才改。
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LabelLook {
    #[serde(default)]
    pub series: Option<String>,
    /// `value`、`category`、`series_name`、`percent`；空数组关掉。
    #[serde(default)]
    pub show: Option<Vec<String>>,
    #[serde(default)]
    pub position: Option<String>,
    /// 空字符串恢复跟着数据。
    #[serde(default)]
    pub number_format: Option<String>,
}

/// 新建的图的底子。颜色和字体都跟着主题走，这里只定字号（百分之一磅）：标题比它大两磅，其余都照它。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub size: u32,
}

impl Default for Style {
    fn default() -> Style {
        Style { size: 1200 }
    }
}

/// 写好的一份：图表部件的 XML、内嵌工作簿（.xlsx 的字节）、要告诉用户的事。
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub xml: String,
    /// [`create`]、[`set_data`] 一定有。
    pub workbook: Option<Vec<u8>>,
    pub notes: Vec<String>,
}

/// 没做成：请求或图的毛病（一次列全，每条一句中文），或引擎的错（取消、超过上限、核对没过）。
#[derive(Debug, Clone, PartialEq)]
pub enum Stop {
    Refused(Vec<String>),
    Engine(Error),
}

impl Stop {
    /// 每条一句中文。
    pub fn reasons(&self) -> Vec<String> {
        match self {
            Stop::Refused(all) => all.clone(),
            Stop::Engine(e) => vec![e.to_string()],
        }
    }
}

impl From<Vec<String>> for Stop {
    fn from(all: Vec<String>) -> Stop {
        Stop::Refused(all)
    }
}

impl From<String> for Stop {
    fn from(one: String) -> Stop {
        Stop::Refused(vec![one])
    }
}

impl From<Error> for Stop {
    fn from(e: Error) -> Stop {
        Stop::Engine(e)
    }
}

impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reasons().join("；"))
    }
}

impl std::error::Error for Stop {}

type Done<T> = std::result::Result<T, Stop>;

/// 工具参数里 `binning`、`box_whisker` 是不列字段的对象（清单的短版放不下），键和值的类型在这里查：
/// 错了说出是哪一个、能写什么。`chart` 是工具参数里的那一份。
pub fn check_open(chart: &serde_json::Value) -> Result<(), String> {
    const BINNING: &[(&str, &str)] = &[
        ("size", "数"),
        ("count", "整数"),
        ("auto", "真假"),
        ("closed", "字"),
        ("underflow", "数或 auto"),
        ("overflow", "数或 auto"),
    ];
    const BOX: &[(&str, &str)] = &[
        ("mean_line", "真假"),
        ("mean_marker", "真假"),
        ("inner_points", "真假"),
        ("outliers", "真假"),
        ("quartile", "字"),
    ];
    let check = |name: &str, v: &serde_json::Value, fields: &[(&str, &str)]| {
        for (k, v) in v.as_object().into_iter().flatten() {
            let Some((_, kind)) = fields.iter().find(|(f, _)| f == k) else {
                let all: Vec<&str> = fields.iter().map(|(f, _)| *f).collect();
                return Err(format!("{name} 不认识 {k}；能写 {}", all.join("、")));
            };
            let good = match *kind {
                "数" => v.is_number(),
                "整数" => v.as_u64().is_some_and(|n| u32::try_from(n).is_ok()),
                "真假" => v.is_boolean(),
                "字" => v.is_string(),
                _ => v.is_number() || v.is_string(),
            };
            if !good {
                return Err(format!("{name} 的 {k} 要写{kind}"));
            }
        }
        Ok(())
    };
    check("binning", &chart["binning"], BINNING)?;
    for s in chart["series"].as_array().into_iter().flatten() {
        check("box_whisker", &s["box_whisker"], BOX)?;
    }
    Ok(())
}

/// 新建一张图：`kind` 是（主要的）图型，组合图的别的系列在 `look.series` 里另设。
pub fn create(
    kind: &str,
    data: &Data,
    look: &Look,
    style: &Style,
    cancel: Option<&Cancel>,
) -> Done<Part> {
    crate::cancel::check(cancel)?;
    let kind = kind.trim();
    if is_extended(kind) {
        return extended::create(kind, data, look, style, cancel);
    }
    if !KINDS.contains(&kind) {
        return Err(unknown_kind(kind).into());
    }
    data.fits(kind)?;
    data.check_size(0, cancel)?;
    let series = data.series(kind, cancel)?;
    let base = build::chart_xml(kind, None, &series, cancel)?;
    let doc = model::chart_doc(&base)?;
    let plan = look::plan(&doc, &data.names, None, look, true)?;
    let mut xml = base;
    if plan.targets != combo::current(&doc) {
        let sers: Vec<String> = plan
            .targets
            .iter()
            .zip(&series)
            .enumerate()
            .map(|(k, ((t, _), s))| {
                crate::cancel::check(cancel)?;
                Ok(build::ser_xml("c:", t, k as u32, k as u32, s))
            })
            .collect::<crate::Result<_>>()?;
        xml = combo::rebuild(&xml, &sers, &plan.targets, false)?.0;
    }
    xml = dress::new_chart(&xml, style, data)?;
    // 不写标题就不要：留着 `autoTitleDeleted` 0，单系列的图 PowerPoint 会拿系列名自己编一个。
    if plan.title.is_none() {
        xml = rework::titled(&xml, "", None, LABEL)?;
    }
    if plan.legend.is_none() {
        let code = (series.len() > 1 || kind == "pie").then_some("b");
        xml = style::with_legend(&xml, code)?;
    }
    let mut notes = plan.notes.clone();
    xml = look::applied(&xml, &plan, &data.names, style.size, &mut notes)?;
    dress::notes(&plan.targets, data, &mut notes);
    let xs = (kind == "scatter").then(|| (data.xs(), None));
    let workbook = sheet::new_workbook(data, xs.as_ref(), &[], false, cancel)?;
    checked(None, &xml, Some(&workbook), true, cancel)?;
    Ok(Part {
        xml,
        workbook: Some(workbook),
        notes,
    })
}

/// 改一张已有的图：`kind` 换整张的图型，`look` 里写了的才改。交回新 XML 和要告诉用户的事；数据（引用、缓存、
/// 工作簿）一个都不动。
/// 新式图表给系列改名要连内嵌工作簿一起换，走 [`edit_with_workbook`]。
pub fn edit(xml: &str, kind: Option<&str>, look: &Look) -> Done<(String, Vec<String>)> {
    let done = edit_with_workbook(xml, None, kind, look, None)?;
    Ok((done.xml, done.notes))
}

/// 同 [`edit`]；`workbook` 是图连着的内嵌工作簿，要一起改的（新式图表的系列改名）交回新的。
pub fn edit_with_workbook(
    xml: &str,
    workbook: Option<&[u8]>,
    kind: Option<&str>,
    look: &Look,
    cancel: Option<&Cancel>,
) -> Done<Part> {
    crate::cancel::check(cancel)?;
    if ex::read::is_ex(xml) {
        return extended::edit(xml, workbook, kind, look, cancel);
    }
    let (xml, notes) = plain_edit(xml, kind, look)?;
    Ok(Part {
        xml,
        workbook: None,
        notes,
    })
}

fn plain_edit(xml: &str, kind: Option<&str>, look: &Look) -> Done<(String, Vec<String>)> {
    let (plain, doc) = editable(xml)?;
    let names: Vec<String> = doc
        .series
        .iter()
        .map(|s| s.name.clone().unwrap_or_default())
        .collect();
    let plan = look::plan(&doc, &names, kind, look, false)?;
    let mut notes = plan.notes.clone();
    let size = look::title_size(&plain);
    let mut out = plain.clone();
    if plan.targets != combo::current(&doc) {
        out = look::retyped(&out, &plan.targets, &mut notes)?;
    }
    out = look::applied(&out, &plan, &names, size, &mut notes)?;
    if out == plain && plain == xml {
        // 什么都没改成：原样交回。
        return Ok((xml.to_string(), notes));
    }
    checked(Some(xml), &out, None, true, None)?;
    let color_names: Vec<_> = look
        .series
        .iter()
        .filter(|s| s.color.is_some())
        .map(|s| s.name.as_str())
        .collect();
    verify::chart_data_kept(xml, &out, &color_names)?;
    Ok((out, notes))
}

fn unknown_kind(kind: &str) -> String {
    format!(
        "type 只能是 {}、{}（写的是「{kind}」）",
        KINDS.join("、"),
        EX_KINDS.join("、")
    )
}

/// 读懂一份图表部件，挡下改不了的。交回轴号规整过的 XML 和解析结果。
fn editable(xml: &str) -> Done<(String, ChartDoc)> {
    let xml = plain_ids(xml).ok_or_else(|| bad(LABEL))?;
    let root = parse(&xml).ok_or_else(|| bad(LABEL))?;
    if let Some(why) = foreign(&root) {
        return Err(why.into());
    }
    let doc = model::chart_doc(&xml).map_err(|_| bad(LABEL))?;
    match why_not(&root, &doc, &xml) {
        Some(why) => Err(why.into()),
        None => Ok((xml, doc)),
    }
}

/// 根元素就不是普通图表部件的。
fn foreign(root: &El) -> Option<String> {
    let ns = root
        .attrs
        .iter()
        .find(|(k, _)| match root.prefix().strip_suffix(':') {
            Some(p) => k.strip_prefix("xmlns:") == Some(p),
            None => k == "xmlns",
        })
        .map_or("", |(_, v)| v.as_str());
    if ns == C_NS && root.local() == "chartSpace" {
        None
    } else if ns.contains("chartex") {
        Some("这种新式图表的写法认不出，不能改，只能看".into())
    } else if ns.contains("purl.oclc.org") {
        Some("图表是 Strict Open XML 的写法，不能改：请用户另存成普通的文件再改".into())
    } else {
        Some(bad(LABEL))
    }
}

/// 读懂了，但改不了的原因。
fn why_not(root: &El, doc: &ChartDoc, xml: &str) -> Option<String> {
    if doc.pivot {
        return Some("这是数据透视图，跟着透视表走，不能改".into());
    }
    if let Some(p) = doc.plots.iter().find(|p| !KINDS.contains(&p.kind.as_str())) {
        return Some(format!("{}不能改，只能看", kind_label(&p.kind)));
    }
    let mut refs = vec![];
    root.all("f", &mut refs);
    if refs.iter().any(|f| f.text(xml).contains('[')) {
        return Some("图表的数据连着别的文件，不能改".into());
    }
    if !doc.editable {
        return Some(if doc.plots.is_empty() {
            "图表里没有认得的图型，不能改".into()
        } else {
            "图表里几种图和坐标轴的搭配认不出，不能改".into()
        });
    }
    None
}

/// 交出去之前的核对：新图的结构没有会让 PowerPoint 修复的写法（原来就不合的，别怪这次改动），缓存和工作簿一致。
fn checked(
    before: Option<&str>,
    xml: &str,
    workbook: Option<&[u8]>,
    regrouped: bool,
    cancel: Option<&Cancel>,
) -> Done<()> {
    crate::cancel::check(cancel)?;
    if xml.len() > MAX_CHART_XML {
        return Err(Error::too_large(MAX_CHART_XML as u64).into());
    }
    let was_sound = before.is_none_or(|b| verify::chart_xml(b, false).is_ok());
    if was_sound {
        let ordered = regrouped && before.is_none_or(|b| verify::chart_xml(b, true).is_ok());
        verify::chart_xml(xml, ordered)?;
    } else {
        verify::chart_axes(xml)?;
    }
    if workbook.is_some() && verify::chart_series(xml, workbook, cancel).is_err() {
        crate::cancel::check(cancel)?;
        return Err(Error::VerifyFailed.into());
    }
    Ok(())
}
