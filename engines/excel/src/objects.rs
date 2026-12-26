//! 表上的对象，读的一侧（设计稿 §8.7）：条件格式、数据验证、超链接、筛选在工作表 XML 的表尾，读格子时顺手记下
//! （`xlsx.rs` 的 `run` 交给 [`SheetObjects::take`]）；备注、新式批注在另外的部件，概况要时再读（`Xlsx::notes`）；
//! 定义的名称在工作簿里，打开时读。条件格式的差异格式（`dxf`）在样式表里，`Xlsx` 打开时读好。
//!
//! 编号：条件格式按文件里的先后从 1 数，先是各个 `conditionalFormatting` 里的每条 `cfRule`，再接 `extLst` 里
//! `x14:conditionalFormatting` 的（只能看）。改它们的工具认同一套编号。

use crate::book::Fixed;
use crate::value::{OFFSET_1904, date_text};
use crate::xml::el::El;
use crate::xml::unescape_text;
use quick_xml::events::BytesStart;
use serde::Serialize;

/// comments 部件里每条备注的格子 (列, 行)，照文件里的先后；读不懂交 `None`。改的一侧（`edit/ooxml/legacy.rs`）
/// 和概况（`Fixed::OddNotes`）用同一份。
pub(crate) fn note_cells(xml: &str) -> Option<Vec<(u32, u32)>> {
    let root = crate::xml::patch::parse(xml)?;
    let mut all = vec![];
    root.all("comment", &mut all);
    all.iter()
        .map(|c| c.attr("ref").and_then(crate::addr::parse_cell))
        .collect()
}

/// VML 里每个 `x:ClientData` 的 `ObjectType`（`Note` 是备注，`Checkbox`、`Button`、`Drop` 这些是表单控件）；
/// 读不懂交 `None`。
fn vml_kinds(xml: &str) -> Option<Vec<String>> {
    let root = crate::xml::patch::parse(xml)?;
    let mut all = vec![];
    root.all("ClientData", &mut all);
    Some(
        all.iter()
            .map(|c| c.attr("ObjectType").unwrap_or("").to_string())
            .collect(),
    )
}

/// 旧式绘图挡住增删行列的原因：有表单控件（不合规的 VML 里也认），或整份读不懂。
pub(crate) fn vml_fixed(xml: &str) -> Option<Fixed> {
    if has_form_control(xml) {
        return Some(Fixed::FormControl);
    }
    match vml_kinds(xml) {
        None => Some(Fixed::OddNotes),
        Some(kinds) if kinds.iter().any(|k| k != "Note") => Some(Fixed::FormControl),
        Some(_) => None,
    }
}

/// VML 里有没有不是备注的 `x:ClientData`（复选框、按钮这些表单控件）。VML 不一定是合规的 XML，只看开始标签。
fn has_form_control(vml: &str) -> bool {
    let mut r = quick_xml::Reader::from_str(vml);
    r.config_mut().check_end_names = false;
    loop {
        match r.read_event() {
            Ok(quick_xml::events::Event::Start(e) | quick_xml::events::Event::Empty(e))
                if e.local_name().as_ref() == "ClientData" =>
            {
                if crate::xml::attr(&e, "ObjectType").is_some_and(|t| t != "Note") {
                    return true;
                }
            }
            Ok(quick_xml::events::Event::Eof) | Err(_) => return false,
            _ => {}
        }
    }
}

/// 颜色元素 → `#RRGGBB`；主题色、调色板里的写成「主题色 N」「颜色 N」。
pub(crate) fn color_of(el: &El) -> Option<String> {
    if let Some(rgb) = el.attr("rgb") {
        // 文件里通常是 8 位 ARGB；不是 ASCII 的（写坏的）照原样，按字节切会在字中间断开
        let hex = rgb.trim();
        let hex = match hex.get(2..) {
            Some(rest) if hex.len() == 8 && hex.is_ascii() => rest,
            _ => hex,
        };
        return Some(format!("#{}", hex.to_uppercase()));
    }
    if let Some(t) = el.attr("theme") {
        return Some(format!("主题色 {t}"));
    }
    if let Some(i) = el.attr("indexed") {
        return Some(format!("颜色 {i}"));
    }
    el.flag("auto").filter(|a| *a).map(|_| "自动".to_string())
}

/// 文件里的范围（几块用空格分开）→ 给模型看的（用逗号）。
pub(crate) fn sqref_text(sqref: &str) -> String {
    sqref.split_whitespace().collect::<Vec<_>>().join(",")
}

/// 公式里的一个值：数字、带引号的文字照写，别的当公式写成 `=…`。
fn value_text(f: &str) -> String {
    let f = f.trim();
    if f.is_empty() || f.starts_with('"') || f.parse::<f64>().is_ok() {
        f.to_string()
    } else {
        format!("={f}")
    }
}

fn op_symbol(op: &str) -> Option<&'static str> {
    Some(match op {
        "greaterThan" => ">",
        "greaterThanOrEqual" => ">=",
        "lessThan" => "<",
        "lessThanOrEqual" => "<=",
        "equal" => "=",
        "notEqual" => "!=",
        _ => return None,
    })
}

// ---------- 差异格式（条件格式的样子） ----------

/// 样式表 `dxfs` 里的一条：条件格式满足时的样子。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dxf {
    /// 底色（`#RRGGBB` 或「主题色 N」）。
    pub fill: Option<String>,
    pub font_color: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub underline: bool,
    pub border: bool,
    pub num_fmt: bool,
}

impl Dxf {
    pub(crate) fn from_el(el: &El) -> Dxf {
        let mut d = Dxf::default();
        if let Some(font) = el.kid("font") {
            d.font_color = font.kid("color").and_then(color_of);
            let on = |n: &str| font.kid(n).is_some_and(|k| k.flag("val") != Some(false));
            d.bold = on("b");
            d.italic = on("i");
            d.strike = on("strike");
            d.underline = font.kid("u").is_some_and(|k| k.attr("val") != Some("none"));
        }
        if let Some(fill) = el.kid("fill") {
            if let Some(p) = fill.kid("patternFill") {
                d.fill = p
                    .kid("bgColor")
                    .and_then(color_of)
                    .or_else(|| p.kid("fgColor").and_then(color_of));
            } else if fill.kid("gradientFill").is_some() {
                d.fill = Some("渐变".into());
            }
        }
        d.border = el
            .kid("border")
            .is_some_and(|b| b.kids.iter().any(|k| k.attr("style").is_some()));
        d.num_fmt = el.kid("numFmt").is_some();
        d
    }

    /// 「底色 #C6EFCE、字色 #9C0006、加粗」。
    pub fn text(&self) -> String {
        let mut parts = vec![];
        if let Some(f) = &self.fill {
            parts.push(format!("底色 {f}"));
        }
        if let Some(c) = &self.font_color {
            parts.push(format!("字色 {c}"));
        }
        for (on, label) in [
            (self.bold, "加粗"),
            (self.italic, "斜体"),
            (self.strike, "删除线"),
            (self.underline, "下划线"),
            (self.border, "边框"),
            (self.num_fmt, "数字格式"),
        ] {
            if on {
                parts.push(label.into());
            }
        }
        parts.join("、")
    }
}

// ---------- 条件格式 ----------

/// 一条条件格式规则，照文件里存的。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CfRule {
    /// 套用的范围，文件里的写法（几块用空格分开）。
    pub sqref: String,
    /// 文件里的 `type`：`cellIs`、`expression`、`containsText`、`colorScale`……
    pub kind: String,
    pub operator: Option<String>,
    /// `formula` 子元素的字（x14 的是 `xm:f` 里的）。
    pub formulas: Vec<String>,
    /// `containsText` 这类的 `text` 属性。
    pub text: Option<String>,
    /// 样式表 `dxfs` 里的第几条（从 0 数）。
    pub dxf: Option<u32>,
    /// x14 的规则自带的差异格式。
    pub own_dxf: Option<Dxf>,
    pub priority: Option<i64>,
    pub stop: bool,
    /// `top10` 的项数、按百分比、取后几项。
    pub rank: Option<u32>,
    pub percent: bool,
    pub bottom: bool,
    /// `aboveAverage`：高于（默认）还是低于、含不含等于。
    pub above: bool,
    pub equal_average: bool,
    pub time_period: Option<String>,
    /// 色阶的几种颜色、数据条的颜色。
    pub colors: Vec<String>,
    /// 色阶、数据条的取值点（`cfvo`）：(`type`, `val`)。
    pub cfvo: Vec<(String, Option<String>)>,
    pub icon_set: Option<String>,
    /// 在 `extLst` 的 `x14:conditionalFormatting` 里：只能看。
    pub ext: bool,
    /// 和扩展里的规则配对的编号：主规则是自己 `extLst` 里的 `x14:id`，扩展里的是它的 `id`。Excel 2010 起的
    /// 数据条存成这样的一对（主规则 + 扩展里的渐变、负值样式），列出、删、改范围都当一条。
    pub ext_id: Option<String>,
}

impl CfRule {
    fn from_el(sqref: &str, el: &El, ext: bool) -> CfRule {
        let kind = el.attr("type").unwrap_or_default().to_string();
        let mut colors = vec![];
        let mut cfvo = vec![];
        let mut icon_set = None;
        let points = |e: &El| -> Vec<(String, Option<String>)> {
            e.all("cfvo")
                .map(|v| {
                    (
                        v.attr("type").unwrap_or_default().to_string(),
                        v.attr("val")
                            .map(str::to_string)
                            .or_else(|| v.kid("f").map(|f| f.text.clone())),
                    )
                })
                .collect()
        };
        if let Some(scale) = el.kid("colorScale") {
            colors = scale.all("color").filter_map(color_of).collect();
            cfvo = points(scale);
        }
        if let Some(bar) = el.kid("dataBar") {
            cfvo = points(bar);
            colors = bar
                .kid("color")
                .or_else(|| bar.kid("fillColor"))
                .and_then(color_of)
                .into_iter()
                .collect();
        }
        if let Some(icons) = el.kid("iconSet") {
            icon_set = Some(
                icons
                    .attr("iconSet")
                    .unwrap_or("3TrafficLights1")
                    .to_string(),
            );
        }
        CfRule {
            sqref: sqref.trim().to_string(),
            operator: el.attr("operator").map(str::to_string),
            // x14 的规则把公式直接写成 `xm:f`
            formulas: el
                .all("formula")
                .chain(el.all("f"))
                .map(El::formula)
                .collect(),
            text: el.attr("text").map(str::to_string),
            dxf: el.attr("dxfId").and_then(|v| v.parse().ok()),
            own_dxf: el.kid("dxf").map(Dxf::from_el),
            priority: el.attr("priority").and_then(|v| v.parse().ok()),
            stop: el.flag("stopIfTrue").unwrap_or(false),
            rank: el.attr("rank").and_then(|v| v.parse().ok()),
            percent: el.flag("percent").unwrap_or(false),
            bottom: el.flag("bottom").unwrap_or(false),
            above: el.flag("aboveAverage").unwrap_or(true),
            equal_average: el.flag("equalAverage").unwrap_or(false),
            time_period: el.attr("timePeriod").map(str::to_string),
            colors,
            cfvo,
            icon_set,
            kind,
            ext_id: if ext {
                el.attr("id").map(|v| v.trim().to_string())
            } else {
                el.kid("extLst")
                    .into_iter()
                    .flat_map(|l| l.all("ext"))
                    .find_map(|e| e.kid("id"))
                    .map(|i| i.text.trim().to_string())
            }
            .filter(|v| !v.is_empty()),
            ext,
        }
    }

    /// 工具里的种类：`cell`、`text`、`formula`、`duplicate`、`unique`、`top`、`bottom`、`color_scale`、
    /// `data_bar`，别的是 `other`。
    pub fn tool_type(&self) -> &'static str {
        match self.kind.as_str() {
            "cellIs" => "cell",
            "containsText" => "text",
            "expression" => "formula",
            "duplicateValues" => "duplicate",
            "uniqueValues" => "unique",
            "top10" if self.bottom => "bottom",
            "top10" => "top",
            "colorScale" => "color_scale",
            "dataBar" => "data_bar",
            _ => "other",
        }
    }

    /// 条件：「值 > 90」「包含「否」」「色阶 #F8696B → #63BE7B」。
    fn condition(&self) -> String {
        let f = |i: usize| {
            self.formulas
                .get(i)
                .map_or(String::new(), |f| value_text(f))
        };
        let quoted = |label: &str| format!("{label}「{}」", self.text.as_deref().unwrap_or(""));
        match self.kind.as_str() {
            "cellIs" => match self.operator.as_deref().unwrap_or("") {
                "between" => format!("值 介于 {} 和 {}", f(0), f(1)),
                "notBetween" => format!("值 不在 {} 和 {} 之间", f(0), f(1)),
                op => format!("值 {} {}", op_symbol(op).unwrap_or(op), f(0)),
            },
            "expression" => format!("公式 ={}", self.formulas.first().map_or("", |s| s.as_str())),
            "containsText" => quoted("包含"),
            "notContainsText" => quoted("不包含"),
            "beginsWith" => quoted("开头是"),
            "endsWith" => quoted("结尾是"),
            "containsBlanks" => "空白".into(),
            "notContainsBlanks" => "不空白".into(),
            "containsErrors" => "错误值".into(),
            "notContainsErrors" => "没有错误值".into(),
            "duplicateValues" => "重复值".into(),
            "uniqueValues" => "唯一值".into(),
            "top10" => format!(
                "{} {}{}",
                if self.bottom { "后" } else { "前" },
                self.rank.unwrap_or(10),
                if self.percent { "%" } else { " 项" }
            ),
            "aboveAverage" => match (self.above, self.equal_average) {
                (true, false) => "高于平均值".into(),
                (true, true) => "高于或等于平均值".into(),
                (false, false) => "低于平均值".into(),
                (false, true) => "低于或等于平均值".into(),
            },
            "timePeriod" => format!(
                "日期在{}",
                match self.time_period.as_deref().unwrap_or("") {
                    "today" => "今天",
                    "yesterday" => "昨天",
                    "tomorrow" => "明天",
                    "last7Days" => "最近 7 天",
                    "thisWeek" => "本周",
                    "lastWeek" => "上周",
                    "nextWeek" => "下周",
                    "thisMonth" => "本月",
                    "lastMonth" => "上月",
                    "nextMonth" => "下月",
                    other => other,
                }
            ),
            "colorScale" => format!("色阶 {}", self.colors.join(" → ")),
            "dataBar" => match self.colors.first() {
                Some(c) => format!("数据条 {c}"),
                None => "数据条".into(),
            },
            "iconSet" => format!("图标集 {}", self.icon_set.as_deref().unwrap_or("")),
            other => format!("其他（{other}）"),
        }
    }

    /// 给模型看的一行（不带编号）：范围、条件、满足时的样子。`dxfs` 是样式表里的差异格式。
    pub fn describe(&self, dxfs: &[Dxf]) -> String {
        let mut line = format!("{} {}", sqref_text(&self.sqref), self.condition());
        let mut notes = vec![];
        let styled = !matches!(self.kind.as_str(), "colorScale" | "dataBar" | "iconSet");
        let dxf = self
            .own_dxf
            .as_ref()
            .or_else(|| self.dxf.and_then(|i| dxfs.get(i as usize)));
        if styled && let Some(d) = dxf {
            let t = d.text();
            if !t.is_empty() {
                notes.push(t);
            }
        }
        if self.stop {
            notes.push("满足就不看后面的规则".into());
        }
        if self.ext {
            notes.push("扩展，只能看".into());
        }
        if !notes.is_empty() {
            line.push_str(&format!("（{}）", notes.join("；")));
        }
        line
    }
}

// ---------- 数据验证 ----------

/// 一条数据验证，照文件里存的。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DataCheck {
    pub sqref: String,
    /// 文件里的 `type`：`list`、`whole`、`decimal`、`date`、`time`、`textLength`、`custom`；没写是 `none`。
    pub kind: String,
    pub operator: Option<String>,
    pub formula1: Option<String>,
    pub formula2: Option<String>,
    pub allow_blank: bool,
    pub show_input: bool,
    pub show_error: bool,
    /// `stop`（默认）、`warning`、`information`。
    pub error_style: Option<String>,
    pub prompt_title: Option<String>,
    pub prompt: Option<String>,
    pub error_title: Option<String>,
    pub error: Option<String>,
    /// `showDropDown`（名字反着：写了 1 是不显示下拉箭头）。
    pub show_drop_down: bool,
    /// `imeMode`（输入法的开关）。
    pub ime_mode: Option<String>,
    /// 在 `extLst` 的 `x14:dataValidations` 里（引用别的表的列表，旧版 Excel 这样存）。
    pub ext: bool,
}

impl DataCheck {
    fn from_el(el: &El, ext: bool) -> DataCheck {
        let sqref = el
            .attr("sqref")
            .map(str::to_string)
            .or_else(|| el.kid("sqref").map(|s| s.text.clone()))
            .unwrap_or_default();
        let s = |k: &str| el.attr(k).map(str::to_string);
        DataCheck {
            sqref: sqref.trim().to_string(),
            kind: el.attr("type").unwrap_or("none").to_string(),
            operator: s("operator"),
            formula1: el.kid("formula1").map(El::formula),
            formula2: el.kid("formula2").map(El::formula),
            allow_blank: el.flag("allowBlank").unwrap_or(false),
            show_input: el.flag("showInputMessage").unwrap_or(false),
            show_error: el.flag("showErrorMessage").unwrap_or(false),
            error_style: s("errorStyle"),
            prompt_title: s("promptTitle"),
            prompt: s("prompt"),
            error_title: s("errorTitle"),
            error: s("error"),
            show_drop_down: el.flag("showDropDown").unwrap_or(false),
            ime_mode: s("imeMode"),
            ext,
        }
    }

    /// 工具里的种类：`list`、`whole`、`decimal`、`date`、`time`、`text_length`、`custom`、`any`。
    pub fn tool_type(&self) -> &'static str {
        match self.kind.as_str() {
            "list" => "list",
            "whole" => "whole",
            "decimal" => "decimal",
            "date" => "date",
            "time" => "time",
            "textLength" => "text_length",
            "custom" => "custom",
            _ => "any",
        }
    }

    /// 允许什么：「整数 0 到 100」「列表 是,否」。
    pub fn describe(&self, date1904: bool) -> String {
        let label = match self.kind.as_str() {
            "list" => {
                let f = self.formula1.as_deref().unwrap_or("").trim();
                return self.with_style(
                    match f.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
                        Some(items) => format!("列表 {}", items.replace("\"\"", "\"")),
                        None => format!("列表 ={f}"),
                    },
                );
            }
            "custom" => {
                return self.with_style(format!(
                    "公式 ={}",
                    self.formula1.as_deref().unwrap_or("").trim()
                ));
            }
            "whole" => "整数",
            "decimal" => "小数",
            "date" => "日期",
            "time" => "时间",
            "textLength" => "字数",
            _ => return "任何值".into(),
        };
        let v = |f: &Option<String>| {
            let f = f.as_deref().unwrap_or("").trim();
            match (self.kind.as_str(), f.parse::<f64>()) {
                ("date" | "time", Ok(x)) => {
                    let x = if date1904 { x + OFFSET_1904 } else { x };
                    date_text(x, self.kind == "time").unwrap_or_else(|| f.to_string())
                }
                _ => value_text(f),
            }
        };
        let (a, b) = (v(&self.formula1), v(&self.formula2));
        let cond = match self.operator.as_deref().unwrap_or("between") {
            "between" => format!("{label} {a} 到 {b}"),
            "notBetween" => format!("{label} 不在 {a} 到 {b} 之间"),
            op => format!("{label} {} {a}", op_symbol(op).unwrap_or(op)),
        };
        self.with_style(cond)
    }

    fn with_style(&self, mut text: String) -> String {
        let mut notes = vec![];
        if !self.show_error {
            notes.push("输错不拦");
        } else {
            match self.error_style.as_deref() {
                Some("warning") => notes.push("输错只警告"),
                Some("information") => notes.push("输错只提示"),
                _ => {}
            }
        }
        if self.ext {
            notes.push("扩展，只能看");
        }
        if !notes.is_empty() {
            text.push_str(&format!("（{}）", notes.join("；")));
        }
        text
    }
}

// ---------- 超链接 ----------

/// 一个超链接。外部网址在表的关系里（`rid`），概况读的时候填进 `url`。
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Link {
    /// 格子（或一块范围）。
    pub cell: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// 文件里的位置（`location`，如 `汇总!A1`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tip: Option<String>,
    /// 格子显示的字（`display`，可有可无）。
    #[serde(skip)]
    pub display: Option<String>,
    /// 表的关系里的编号（外部的才有）。
    #[serde(skip)]
    pub rid: Option<String>,
}

impl Link {
    fn from_el(el: &El) -> Link {
        let s = |k: &str| el.attr(k).filter(|v| !v.is_empty()).map(str::to_string);
        Link {
            cell: el.attr("ref").unwrap_or_default().to_string(),
            url: None,
            to: s("location"),
            tip: s("tooltip"),
            display: s("display"),
            rid: s("id"),
        }
    }

    /// 「E2 https://…」「E3 → 汇总!A1」。
    pub fn text(&self) -> String {
        let mut out = self.cell.clone();
        match (&self.url, &self.to) {
            (Some(u), Some(t)) => out.push_str(&format!(" {u}#{t}")),
            (Some(u), None) => out.push_str(&format!(" {u}")),
            (None, Some(t)) => out.push_str(&format!(" → {t}")),
            (None, None) => out.push_str(" （链接找不到）"),
        }
        if let Some(t) = &self.tip {
            out.push_str(&format!("（提示：{}）", short(t, 40)));
        }
        out
    }
}

// ---------- 筛选 ----------

/// 一列的筛选条件。
#[derive(Debug, Clone, PartialEq)]
pub enum FilterCond {
    /// 勾了几个值（`filters`）；`blank` 是也勾了空白，`dates` 是按日期分组勾的。
    Values {
        values: Vec<String>,
        blank: bool,
        dates: bool,
    },
    /// 一两个比较（`customFilters`）：(运算符, 值)，`and` 是两个都要满足。
    Custom {
        and: bool,
        items: Vec<(String, String)>,
    },
    /// 前几项、后几项（`top10`）。
    Top {
        top: bool,
        percent: bool,
        val: String,
    },
    /// 动态条件（`dynamicFilter`，如高于平均值、本月）。
    Dynamic(String),
    Color,
    Icon,
    /// 只有这一列的设置（如隐藏下拉箭头），没有条件。
    None,
}

/// 筛选里的一列：`col_id` 是从范围第一列数的第几列（从 0 数）。
#[derive(Debug, Clone, PartialEq)]
pub struct FilterColumn {
    pub col_id: u32,
    pub cond: FilterCond,
}

/// 表上的筛选（`autoFilter`，表格对象的不算）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AutoFilter {
    /// 范围，如 `A1:D9`。
    pub range: String,
    pub columns: Vec<FilterColumn>,
}

impl AutoFilter {
    fn from_el(el: &El) -> AutoFilter {
        let columns = el
            .all("filterColumn")
            .filter_map(|c| {
                let col_id = c.attr("colId")?.parse().ok()?;
                let cond = if let Some(f) = c.kid("filters") {
                    FilterCond::Values {
                        values: f
                            .all("filter")
                            .filter_map(|v| v.attr("val"))
                            .map(str::to_string)
                            .collect(),
                        blank: f.flag("blank").unwrap_or(false),
                        dates: f.kid("dateGroupItem").is_some(),
                    }
                } else if let Some(f) = c.kid("customFilters") {
                    FilterCond::Custom {
                        and: f.flag("and").unwrap_or(false),
                        items: f
                            .all("customFilter")
                            .map(|x| {
                                (
                                    x.attr("operator").unwrap_or("equal").to_string(),
                                    x.attr("val").unwrap_or("").to_string(),
                                )
                            })
                            .collect(),
                    }
                } else if let Some(t) = c.kid("top10") {
                    FilterCond::Top {
                        top: t.flag("top").unwrap_or(true),
                        percent: t.flag("percent").unwrap_or(false),
                        val: t.attr("val").unwrap_or("10").to_string(),
                    }
                } else if let Some(d) = c.kid("dynamicFilter") {
                    FilterCond::Dynamic(d.attr("type").unwrap_or("").to_string())
                } else if c.kid("colorFilter").is_some() {
                    FilterCond::Color
                } else if c.kid("iconFilter").is_some() {
                    FilterCond::Icon
                } else {
                    FilterCond::None
                };
                Some(FilterColumn { col_id, cond })
            })
            .collect();
        AutoFilter {
            range: el.attr("ref").unwrap_or_default().to_string(),
            columns,
        }
    }
}

impl FilterCond {
    /// 「= 销售」「>= 80 且 < 90」「包含「字」」；没有条件交 `None`。
    pub fn text(&self) -> Option<String> {
        Some(match self {
            FilterCond::Values {
                values,
                blank,
                dates,
            } => {
                if *dates {
                    return Some("按日期勾了几组".into());
                }
                let mut v = values.clone();
                if *blank {
                    v.push("空白".into());
                }
                if v.is_empty() {
                    return None;
                }
                format!("= {}", v.join("、"))
            }
            FilterCond::Custom { and, items } => items
                .iter()
                .map(|(op, val)| custom_text(op, val))
                .collect::<Vec<_>>()
                .join(if *and { " 且 " } else { " 或 " }),
            FilterCond::Top { top, percent, val } => format!(
                "{} {val}{}",
                if *top { "前" } else { "后" },
                if *percent { "%" } else { " 项" }
            ),
            FilterCond::Dynamic(t) => match t.as_str() {
                "aboveAverage" => "高于平均值".into(),
                "belowAverage" => "低于平均值".into(),
                "today" => "今天".into(),
                "thisMonth" => "本月".into(),
                "thisYear" => "今年".into(),
                other => format!("动态条件 {other}"),
            },
            FilterCond::Color => "按颜色".into(),
            FilterCond::Icon => "按图标".into(),
            FilterCond::None => return None,
        })
    }
}

/// 一个比较：`*字*` 这类通配写成包含、开头是、结尾是。
fn custom_text(op: &str, val: &str) -> String {
    let inner = val.strip_prefix('*').and_then(|v| v.strip_suffix('*'));
    let pre = val.strip_suffix('*').filter(|v| !v.starts_with('*'));
    let post = val.strip_prefix('*').filter(|v| !v.ends_with('*'));
    let wild = |v: &str| !v.is_empty() && !v.contains(['*', '?']);
    match op {
        "equal" | "notEqual" => {
            let not = if op == "notEqual" { "不" } else { "" };
            if let Some(v) = inner.filter(|v| wild(v)) {
                return format!("{not}包含「{v}」");
            }
            if let Some(v) = pre.filter(|v| wild(v)) {
                return format!("开头{}是「{v}」", not);
            }
            if let Some(v) = post.filter(|v| wild(v)) {
                return format!("结尾{}是「{v}」", not);
            }
            if val.is_empty() {
                return if op == "equal" {
                    "空白".into()
                } else {
                    "不空白".into()
                };
            }
            format!("{} {val}", op_symbol(op).unwrap_or(op))
        }
        _ => format!("{} {val}", op_symbol(op).unwrap_or(op)),
    }
}

// ---------- 一张表的 ----------

/// 一张工作表 XML 里的对象（备注不在这里，见 `Xlsx::notes`）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SheetObjects {
    /// 按文件里的先后：编号是下标加 1。和主规则配对的扩展规则不在这里，在 `partners`。
    pub conditional: Vec<CfRule>,
    /// 扩展里和主规则配对的规则（`ext_id` 一样）。
    pub partners: Vec<CfRule>,
    pub validations: Vec<DataCheck>,
    /// `url` 还没填（关系在 `Xlsx` 里）。
    pub links: Vec<Link>,
    pub filter: Option<AutoFilter>,
}

impl SheetObjects {
    /// 工作表直属的一个元素读完了：是这几种就记下。
    pub(crate) fn take(&mut self, el: &El) {
        match el.name.as_str() {
            "conditionalFormatting" => {
                let sqref = el.attr("sqref").unwrap_or_default();
                for r in el.all("cfRule") {
                    self.conditional.push(CfRule::from_el(sqref, r, false));
                }
            }
            "dataValidations" => {
                for d in el.all("dataValidation") {
                    self.validations.push(DataCheck::from_el(d, false));
                }
            }
            "hyperlinks" => self.links.extend(el.all("hyperlink").map(Link::from_el)),
            "autoFilter" => self.filter = Some(AutoFilter::from_el(el)),
            "extLst" => {
                for ext in el.all("ext") {
                    for group in ext.all("conditionalFormattings") {
                        for cf in group.all("conditionalFormatting") {
                            let sqref = cf.kid("sqref").map_or("", |s| s.text.as_str());
                            for r in cf.all("cfRule") {
                                let rule = CfRule::from_el(sqref, r, true);
                                let paired = rule.ext_id.as_ref().is_some_and(|id| {
                                    self.conditional
                                        .iter()
                                        .any(|m| !m.ext && m.ext_id.as_ref() == Some(id))
                                });
                                if paired {
                                    self.partners.push(rule);
                                } else {
                                    self.conditional.push(rule);
                                }
                            }
                        }
                    }
                    for group in ext.all("dataValidations") {
                        for d in group.all("dataValidation") {
                            self.validations.push(DataCheck::from_el(d, true));
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// 读表时要整棵记下的表尾元素。
pub(crate) const TAKEN: [&str; 5] = [
    "autoFilter",
    "conditionalFormatting",
    "dataValidations",
    "hyperlinks",
    "extLst",
];

// ---------- 备注 ----------

/// 一条备注（旧式的 `commentsN.xml`）或新式批注（`threadedComments`，一串只算一条）。
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Note {
    pub cell: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub threaded: bool,
    /// 新式批注下面的回复条数。
    #[serde(skip)]
    pub replies: usize,
}

impl Note {
    /// 「A2「组长」（编者）」「A1「要核对」（新式批注）」。
    pub fn line(&self) -> String {
        let mut notes = vec![];
        if !self.threaded
            && let Some(a) = &self.author
        {
            notes.push(a.clone());
        }
        if self.threaded {
            notes.push("新式批注".into());
            if self.replies > 0 {
                notes.push(format!("回复 {} 条", self.replies));
            }
        }
        let mut out = format!("{}「{}」", self.cell, short(&self.text, 40));
        if !notes.is_empty() {
            out.push_str(&format!("（{}）", notes.join("，")));
        }
        out
    }
}

/// 旧式备注部件：作者、格子、字。Excel 会在字前面加一段粗体的「作者:」换行，去掉。
pub(crate) fn legacy_notes(xml: &str) -> Vec<Note> {
    let Some(root) = El::parse(xml) else {
        return vec![];
    };
    let authors: Vec<String> = root
        .kid("authors")
        .map(|a| a.all("author").map(|x| x.text.clone()).collect())
        .unwrap_or_default();
    let Some(list) = root.kid("commentList") else {
        return vec![];
    };
    list.all("comment")
        .map(|c| {
            let author = c
                .attr("authorId")
                .and_then(|i| i.parse::<usize>().ok())
                .and_then(|i| authors.get(i))
                .filter(|a| !a.is_empty())
                .cloned();
            let mut text = c.kid("text").map(rich_text).unwrap_or_default();
            if let Some(a) = &author
                && let Some(rest) = text.strip_prefix(&format!("{a}:"))
            {
                text = rest.trim_start_matches(['\n', '\r']).to_string();
            }
            Note {
                cell: c.attr("ref").unwrap_or_default().to_string(),
                text,
                author,
                threaded: false,
                replies: 0,
            }
        })
        .collect()
}

/// 富文本的字：直接的 `t`、各段 `r` 里的 `t`（注音 `rPh` 不算）。
fn rich_text(el: &El) -> String {
    let mut out = String::new();
    for k in &el.kids {
        match k.name.as_str() {
            "t" => out.push_str(&k.text),
            "r" => {
                if let Some(t) = k.kid("t") {
                    out.push_str(&t.text);
                }
            }
            _ => {}
        }
    }
    crate::xml::ooxml_unescape(&out)
}

/// 新式批注部件：一串（没有 `parentId` 的那条）算一条，回复记条数。`persons` 是人员表 (id, 名字)。
pub(crate) fn threaded_notes(xml: &str, persons: &[(String, String)]) -> Vec<Note> {
    let Some(root) = El::parse(xml) else {
        return vec![];
    };
    let all: Vec<&El> = root.all("threadedComment").collect();
    all.iter()
        .filter(|c| c.attr("parentId").is_none())
        .map(|c| {
            let id = c.attr("id").unwrap_or_default();
            Note {
                cell: c.attr("ref").unwrap_or_default().to_string(),
                text: c.kid("text").map(|t| t.text.clone()).unwrap_or_default(),
                author: c.attr("personId").and_then(|p| {
                    persons
                        .iter()
                        .find(|(pid, _)| pid == p)
                        .map(|(_, n)| n.clone())
                }),
                threaded: true,
                replies: all
                    .iter()
                    .filter(|r| !id.is_empty() && r.attr("parentId") == Some(id))
                    .count(),
            }
        })
        .collect()
}

/// 人员表（`persons/person.xml`）：(id, 显示的名字)。
pub(crate) fn persons(xml: &str) -> Vec<(String, String)> {
    El::parse(xml)
        .map(|root| {
            root.all("person")
                .filter_map(|p| {
                    Some((
                        p.attr("id")?.to_string(),
                        p.attr("displayName").unwrap_or_default().to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

// ---------- 定义的名称 ----------

/// 工作簿里一个定义的名称。
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DefinedName {
    /// 照文件里写（内置的如 `_xlnm.Print_Area`）。
    pub name: String,
    /// 指向，照文件里存的（不带 `=`）。
    pub refers_to: String,
    /// 局部名称所在的表；整份的是 `None`。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sheet: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub builtin: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// `localSheetId`：工作簿里第几张表（从 0 数）。
    #[serde(skip)]
    pub local: Option<usize>,
}

impl DefinedName {
    /// 「分数 = 名单!$C$2:$C$9」「Print_Area（打印区域）= 名单!$A$1:$E$9（只在「名单」）」。
    pub fn line(&self) -> String {
        let mut out = if self.builtin {
            let short = self
                .name
                .get(6..)
                .filter(|_| self.name.len() > 6)
                .unwrap_or(&self.name);
            match builtin_label(short) {
                Some(label) => format!("{short}（{label}）= {}", self.refers_to),
                None => format!("{short} = {}", self.refers_to),
            }
        } else {
            format!("{} = {}", self.name, self.refers_to)
        };
        if let Some(s) = &self.sheet {
            out.push_str(&format!("（只在「{s}」）"));
        }
        out
    }
}

fn builtin_label(name: &str) -> Option<&'static str> {
    Some(match name.to_ascii_lowercase().as_str() {
        "print_area" => "打印区域",
        "print_titles" => "打印标题",
        "_filterdatabase" => "筛选范围",
        "criteria" => "条件区域",
        "extract" => "提取区域",
        "consolidate_area" => "合并计算区域",
        "database" => "数据库",
        "sheet_title" => "表标题",
        _ => return None,
    })
}

/// 工作簿里的一个 `definedName`（开始标签已经读过）：`text` 是元素里的字（原样，未反转义）。表名之后再填。
pub(crate) fn defined_name(e: &BytesStart, text: &str) -> Option<DefinedName> {
    let el = El::of(e);
    let name = el.attr("name")?.to_string();
    Some(DefinedName {
        builtin: name.len() > 6
            && name
                .get(..6)
                .is_some_and(|p| p.eq_ignore_ascii_case("_xlnm.")),
        refers_to: unescape_text(text).trim().to_string(),
        sheet: None,
        hidden: el.flag("hidden").unwrap_or(false),
        comment: el
            .attr("comment")
            .filter(|c| !c.is_empty())
            .map(str::to_string),
        local: el.attr("localSheetId").and_then(|v| v.parse().ok()),
        name,
    })
}

/// 太长的字截一段，换行换成空格。
pub(crate) fn short(s: &str, max: usize) -> String {
    let flat: String = s
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    let flat = flat.trim();
    if flat.chars().count() > max {
        format!("{}…", flat.chars().take(max).collect::<String>())
    } else {
        flat.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_read_as_conditions() {
        assert_eq!(custom_text("equal", "*字*"), "包含「字」");
        assert_eq!(custom_text("notEqual", "*字*"), "不包含「字」");
        assert_eq!(custom_text("equal", "字*"), "开头是「字」");
        assert_eq!(custom_text("notEqual", "abc*"), "开头不是「abc」");
        assert_eq!(custom_text("equal", "*abc"), "结尾是「abc」");
        assert_eq!(custom_text("notEqual", "*abc"), "结尾不是「abc」");
        assert_eq!(custom_text("greaterThanOrEqual", "80"), ">= 80");
        assert_eq!(custom_text("equal", ""), "空白");
    }

    #[test]
    fn excel_shapes_read_right() {
        // Excel 在备注前加粗体的「作者:」换行
        let notes = legacy_notes(
            "<comments><authors><author>站主</author></authors><commentList><comment ref=\"B2\" authorId=\"0\"><text><r><rPr><b/></rPr><t>站主:</t></r><r><t xml:space=\"preserve\">\n记得改</t></r></text></comment></commentList></comments>",
        );
        assert_eq!(notes[0].line(), "B2「记得改」（站主）");
        // x14 的数据验证（引用别的表的列表）、自带 dxf 的 x14 规则
        let mut o = SheetObjects::default();
        let ext = El::parse(
            "<extLst><ext><x14:dataValidations><x14:dataValidation type=\"list\" showErrorMessage=\"1\"><x14:formula1><xm:f>选项!$A$1:$A$3</xm:f></x14:formula1><xm:sqref>B2:B9</xm:sqref></x14:dataValidation></x14:dataValidations><x14:conditionalFormattings><x14:conditionalFormatting><x14:cfRule type=\"expression\" priority=\"4\"><xm:f>A1&gt;选项!$B$1</xm:f><x14:dxf><font><b/></font></x14:dxf></x14:cfRule><xm:sqref>A1:A9 C1:C9</xm:sqref></x14:conditionalFormatting></x14:conditionalFormattings></ext></extLst>",
        )
        .unwrap();
        o.take(&ext);
        assert_eq!(
            o.validations[0].describe(false),
            "列表 =选项!$A$1:$A$3（扩展，只能看）"
        );
        assert_eq!(o.validations[0].sqref, "B2:B9");
        assert_eq!(
            o.conditional[0].describe(&[]),
            "A1:A9,C1:C9 公式 =A1>选项!$B$1（加粗；扩展，只能看）"
        );
        // 日期验证写成日子
        let d = DataCheck {
            kind: "date".into(),
            operator: Some("greaterThanOrEqual".into()),
            formula1: Some("46296".into()),
            show_error: true,
            ..DataCheck::default()
        };
        assert_eq!(d.describe(false), "日期 >= 2026-10-01");
        let f = FilterCond::Custom {
            and: true,
            items: vec![
                ("greaterThanOrEqual".into(), "80".into()),
                ("lessThan".into(), "90".into()),
            ],
        };
        assert_eq!(f.text().unwrap(), ">= 80 且 < 90");
    }

    #[test]
    fn odd_colors_do_not_panic() {
        // 8 个字节、开头是两字节的字：按字节切会断在字中间
        let el = El::parse("<color rgb=\"é123456\"/>").unwrap();
        assert_eq!(color_of(&el).as_deref(), Some("#É123456"));
        let el = El::parse("<color rgb=\"FF9C0006\"/>").unwrap();
        assert_eq!(color_of(&el).as_deref(), Some("#9C0006"));
    }

    #[test]
    fn tree_keeps_text_and_entities() {
        let el = El::parse("<a x=\"1&amp;2\"><b>A &lt; B</b><c/></a>").unwrap();
        assert_eq!(el.attr("x"), Some("1&2"));
        assert_eq!(el.kid("b").unwrap().text, "A < B");
        assert!(el.kid("c").is_some());
    }
}
