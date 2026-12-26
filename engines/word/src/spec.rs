//! 排版规范（Formatting Spec）。Pith 的排版 Agent 从学校的要求文档提炼；样本见 `samples/spec/thesis-sample.json`。
//!
//! 从 Pith docx-engine 搬来，字段和 JSON 格式不改，Pith 存下的规范照样能读；错误报 `Error::BadSpec`。

use serde::{Deserialize, Serialize};

use crate::lang::Lang;
use crate::{Error, Result};

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TextStyle {
    pub font_latin: Option<String>,
    pub font_east_asia: Option<String>,
    pub size_pt: Option<f64>,
    pub bold: Option<bool>,
    /// 斜体（不写时序列化也不出现，和 Pith 存下的规范一样）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    pub color: Option<String>,
    /// both | center | left | right
    pub align: Option<String>,
    /// 行距倍数（1.0 单倍、1.5 倍）；与 line_spacing_exact_pt 二选一
    pub line_spacing: Option<f64>,
    /// 固定行距（磅），如「行距固定值 20 磅」
    pub line_spacing_exact_pt: Option<f64>,
    pub space_before_pt: Option<f64>,
    pub space_after_pt: Option<f64>,
    pub first_line_indent_chars: Option<f64>,
    /// 段前分页（如「一级标题换页」）
    pub page_break_before: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HeadingStyle {
    pub level: u8,
    #[serde(flatten)]
    pub style: TextStyle,
}

/// 目录各级的样子。旧写法 `{ ... }` 是 toc 1–3 一个样子（和 Pith 存下的规范一样）；
/// 也能分级写 `[{ "level": 1, ... }, ...]`，只改写到的那几级。
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(untagged)]
pub enum TocStyle {
    Same(TextStyle),
    Levels(Vec<HeadingStyle>),
}

/// 按写法分：数组是分级的，对象是 toc 1–3 一个样子。不用 `untagged` 读，出错时才能说清哪个字段不对
impl<'de> Deserialize<'de> for TocStyle {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        use serde::de::Error as _;
        let value = serde_json::Value::deserialize(d)?;
        let parsed = if value.is_array() {
            serde_json::from_value(value).map(TocStyle::Levels)
        } else {
            serde_json::from_value(value).map(TocStyle::Same)
        };
        parsed.map_err(|e| D::Error::custom(format!("toc：{}", explain(&e))))
    }
}

/// 一类段落的样子能写的字段（`TextStyle`），平铺进标题、代码、改样式里时 serde 报错不列它们，由 `explain` 补上
const STYLE_FIELDS: &str = "font_latin、font_east_asia、size_pt、bold、italic、color、align、line_spacing、line_spacing_exact_pt、space_before_pt、space_after_pt、first_line_indent_chars、page_break_before";

/// 规范、改样式的 JSON 读不进来时交给模型的原文：去掉行列号；平铺的样子写错字段时补上能写哪些
pub fn explain(e: &serde_json::Error) -> String {
    let mut why = crate::error::json_why(e);
    if why.contains("unknown field") && !why.contains("expected") {
        why.push_str(&format!(
            "；样子能写 {STYLE_FIELDS}（标题、分级目录另写 level，代码另写 style_names，改样式另写 style）"
        ));
    }
    why
}

impl TocStyle {
    /// (目录级别, 样子)
    pub fn levels(&self) -> Vec<(u8, &TextStyle)> {
        match self {
            TocStyle::Same(ts) => (1..=3).map(|l| (l, ts)).collect(),
            TocStyle::Levels(v) => v.iter().map(|h| (h.level, &h.style)).collect(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CodeStyle {
    /// 代码段落样式名（不区分大小写）；名字含 code / 代码 的样式也算
    #[serde(default)]
    pub style_names: Vec<String>,
    #[serde(flatten)]
    pub style: TextStyle,
}

/// 页边距（cm）。哪一边没写就保留原文档的值（规范没规定的不改）。
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Margins {
    pub top: Option<f64>,
    pub bottom: Option<f64>,
    pub left: Option<f64>,
    pub right: Option<f64>,
}

impl Margins {
    /// 要设置的各项（页眉、页脚、装订线也写在 pgMar 里）：(pgMar 的属性名, cm)
    pub(crate) fn settings(
        &self,
        header: Option<f64>,
        footer: Option<f64>,
        gutter: Option<f64>,
    ) -> Vec<(&'static str, f64)> {
        [
            ("top", self.top),
            ("right", self.right),
            ("bottom", self.bottom),
            ("left", self.left),
            ("header", header),
            ("footer", footer),
            ("gutter", gutter),
        ]
        .into_iter()
        .filter_map(|(k, v)| v.map(|v| (k, v)))
        .collect()
    }
}

/// 页面设置。每一项都可以不写：不写就保留原文档的值。
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Page {
    /// 目前只支持 A4；不写则不改纸张
    pub paper: Option<String>,
    #[serde(default)]
    pub margins_cm: Margins,
    pub header_cm: Option<f64>,
    pub footer_cm: Option<f64>,
    /// 装订线（cm）；不写则保留原值，改了页边距而原文档没有装订线时设为 0。
    /// 另加在左边距外面；开了 `mirror_margins` 加在内侧，版心都是纸宽 − 左 − 右 − 装订线
    pub gutter_cm: Option<f64>,
    /// 双面对称页边距：开了以后 left 是内侧（装订边）、right 是外侧，偶数页左右对调。整份文档一个设置
    /// （`settings.xml` 的 `w:mirrorMargins`）；不写不动，`false` 去掉
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror_margins: Option<bool>,
}

impl Page {
    /// 要设置的页边距各项：(pgMar 的属性名, cm)
    pub fn margin_settings(&self) -> Vec<(&'static str, f64)> {
        self.margins_cm
            .settings(self.header_cm, self.footer_cm, self.gutter_cm)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DirectFormatting {
    /// 去掉正文 run 上的直接字体（让样式生效）
    pub strip_fonts: bool,
    pub strip_sizes: bool,
    pub strip_colors: bool,
    /// 去掉段落上的直接行距、缩进、对齐（列表、参考文献段落保留缩进）
    pub strip_paragraph_spacing: bool,
    /// 这些字体的直接设置视为有意为之（如「关键词：」用黑体），清理时保留
    #[serde(default = "default_keep_fonts")]
    pub keep_fonts: Vec<String>,
}

impl Default for DirectFormatting {
    /// 默认全部清理：让样式生效（规范由要求清单生成时用这个）
    fn default() -> Self {
        DirectFormatting {
            strip_fonts: true,
            strip_sizes: true,
            strip_colors: true,
            strip_paragraph_spacing: true,
            keep_fonts: default_keep_fonts(),
        }
    }
}

fn default_keep_fonts() -> Vec<String> {
    [
        "黑体",
        "SimHei",
        "楷体",
        "KaiTi",
        "楷体_GB2312",
        "仿宋",
        "FangSong",
        "仿宋_GB2312",
        "Courier New",
        "Consolas",
        "Menlo",
        "Monaco",
        "Cambria Math",
        "Symbol",
        "Wingdings",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

/// 中文字体的中英文名视为同一字体（Word 两种写法都会出现）。
const FONT_ALIASES: &[(&str, &str)] = &[
    ("宋体", "SimSun"),
    ("黑体", "SimHei"),
    ("楷体", "KaiTi"),
    ("仿宋", "FangSong"),
    ("新宋体", "NSimSun"),
    ("微软雅黑", "Microsoft YaHei"),
    ("等线", "DengXian"),
    ("楷体_GB2312", "KaiTi_GB2312"),
    ("仿宋_GB2312", "FangSong_GB2312"),
    ("隶书", "LiSu"),
    ("幼圆", "YouYuan"),
    ("华文中宋", "STZhongsong"),
    ("华文行楷", "STXingkai"),
    ("华文细黑", "STXihei"),
    ("华文楷体", "STKaiti"),
    ("华文宋体", "STSong"),
    ("华文仿宋", "STFangsong"),
    ("华文黑体", "STHeiti"),
    ("华文彩云", "STCaiyun"),
    ("华文琥珀", "STHupo"),
    ("华文隶书", "STLiti"),
    ("华文新魏", "STXinwei"),
    ("方正舒体", "FZShuTi"),
    ("方正姚体", "FZYaoTi"),
];

/// 中文字体的中文名（英文名、中文名都认，别的交 `None`）
pub(crate) fn font_zh(name: &str) -> Option<&'static str> {
    let x = name.trim();
    FONT_ALIASES
        .iter()
        .find(|(zh, en)| x == *zh || x.eq_ignore_ascii_case(en))
        .map(|(zh, _)| *zh)
}

pub fn same_font(a: &str, b: &str) -> bool {
    let norm = |x: &str| font_zh(x).map_or_else(|| x.trim().to_lowercase(), str::to_string);
    norm(a) == norm(b)
}

// ---------- 结构类要求（照 Pith 的决定）：要改文档结构才能满足的，不只是样式 ----------

/// 页眉里代表「当前章名」的占位符（排成 STYLEREF 域，随所在页的一级标题变）
pub const CHAPTER: &str = "{章名}";

/// 页眉一行：左、中、右各放什么。文字照写，章名用 `{章名}`。
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HeaderLine {
    pub left: Option<String>,
    pub center: Option<String>,
    pub right: Option<String>,
}

impl HeaderLine {
    pub fn is_empty(&self) -> bool {
        self.left.is_none() && self.center.is_none() && self.right.is_none()
    }
}

/// 页眉的内容与横线。从前置部分（摘要）到正文结束；封面没有，致谢之后（计划里指出了的话）没有。
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HeaderSpec {
    /// 单面印制
    #[serde(default)]
    pub single: HeaderLine,
    /// 双面印制：奇数页（右页）
    #[serde(default)]
    pub odd: HeaderLine,
    /// 双面印制：偶数页（左页）
    #[serde(default)]
    pub even: HeaderLine,
    /// 页眉下的横线：true 加、false 去掉、不写则随页眉样式
    pub rule: Option<bool>,
}

impl HeaderSpec {
    /// 实际用的两行：(默认 / 奇数页, 偶数页)。双面而规范只给了单面的写法（或反过来）时互相顶替。
    pub fn lines(&self, duplex: bool) -> (HeaderLine, Option<HeaderLine>) {
        let pick =
            |a: &HeaderLine, b: &HeaderLine| if a.is_empty() { b.clone() } else { a.clone() };
        if duplex {
            let odd = pick(&self.odd, &self.single);
            let even = pick(&self.even, &odd);
            (odd, Some(even))
        } else {
            (pick(&self.single, &self.odd), None)
        }
    }
}

/// 页码：页脚里一个 PAGE 域；前置部分与正文各自从 1 起、各用各的数字形式。
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PageNumbers {
    /// left | center | right，不写按居中
    pub align: Option<String>,
    /// 前置部分（摘要、目录）：upper_roman | lower_roman | decimal
    pub front_format: Option<String>,
    /// 正文：decimal | upper_roman | lower_roman
    pub body_format: Option<String>,
}

pub fn page_format_ooxml(f: &str) -> Option<&'static str> {
    match f {
        "upper_roman" => Some("upperRoman"),
        "lower_roman" => Some("lowerRoman"),
        "decimal" => Some("decimal"),
        _ => None,
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FootnoteNumbering {
    /// circled（①②③）| decimal（1 2 3）
    pub format: Option<String>,
    /// each_page | each_section | continuous
    pub restart: Option<String>,
}

impl FootnoteNumbering {
    pub fn format_ooxml(&self) -> Option<&'static str> {
        match self.format.as_deref()? {
            "circled" => Some("decimalEnclosedCircleChinese"),
            "decimal" => Some("decimal"),
            _ => None,
        }
    }

    pub fn restart_ooxml(&self) -> Option<&'static str> {
        match self.restart.as_deref()? {
            "each_page" => Some("eachPage"),
            "each_section" => Some("eachSect"),
            "continuous" => Some("continuous"),
            _ => None,
        }
    }
}

/// 三线表的线宽（八分之一磅）：顶线、底线 1.5 磅，栏目线 0.75 磅（出版惯例；规范一般不写线宽）
pub const RULE_HEAVY: u32 = 12;
pub const RULE_LIGHT: u32 = 6;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Structure {
    pub header: Option<HeaderSpec>,
    pub page_numbers: Option<PageNumbers>,
    /// 正文（引言）从奇数页（右页）开始
    pub body_on_odd_page: Option<bool>,
    /// 数据表格排成三线表
    pub three_line_tables: Option<bool>,
    pub footnote_numbering: Option<FootnoteNumbering>,
    /// 紧跟上一级标题时段前不空的标题级别（如 [2]：二级标题紧跟一级标题时段前为 0）
    #[serde(default)]
    pub tight_headings: Vec<u8>,
    /// 多少页及以上双面印制（只用来给「单面 / 双面」一个默认值，排版器不看它）
    pub duplex_from_pages: Option<u32>,
    /// 目录：有目录的按现在的标题更新条目，没有的在计划指定的位置生成
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toc: Option<TocBuild>,
    /// 单独一行的公式后面带「（3.5）」这类编号的段：公式居中、编号靠右
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equation_numbers: Option<bool>,
    /// 三线表里最后一行是合计行的，合计行上面加一条线（四线表；要和 `three_line_tables` 一起开）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub four_line_tables: Option<bool>,
    /// 脚注和正文之间的分隔线（只改脚注部件里的分隔符）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footnote_separator: Option<FootnoteSeparator>,
    /// 四线表合计线的粗细（磅；不写 0.75，和栏目线一样；要和 `four_line_tables` 一起写）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub four_line_rule_pt: Option<f64>,
}

/// 脚注分隔线：长短（厘米或版心宽度的几分之几，二选一；都不写是 Word 默认的 5.08 cm）、粗细（磅，不写 0.5）
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FootnoteSeparator {
    pub length_cm: Option<f64>,
    /// 版心宽度的几分之几（0–1），如 0.25 是四分之一
    pub length_ratio: Option<f64>,
    pub width_pt: Option<f64>,
    /// 接续分隔线（脚注跨页时下一页的那条）也改：下边框、同样粗细、版心全宽（Word 默认的长度）。
    /// 不写是改，`false` 不动
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<bool>,
}

/// Word 默认的脚注分隔线：2 英寸、0.5 磅
pub const SEPARATOR_DEFAULT_TWIPS: i64 = 2880;
pub const SEPARATOR_DEFAULT_PT: f64 = 0.5;

impl FootnoteSeparator {
    /// 线长（twips），按版心宽度算
    pub fn length_twips(&self, text_width: i64) -> i64 {
        match (self.length_cm, self.length_ratio) {
            (Some(cm), _) => cm_to_twips(cm),
            (None, Some(r)) => (text_width as f64 * r).round() as i64,
            _ => SEPARATOR_DEFAULT_TWIPS,
        }
        .clamp(1, text_width.max(1))
    }

    /// 接续分隔线跟着改（不写是改）
    pub fn continuation(&self) -> bool {
        self.continuation != Some(false)
    }

    /// 线宽（八分之一磅，w:sz）
    pub fn size_eighths(&self) -> u32 {
        (self.width_pt.unwrap_or(SEPARATOR_DEFAULT_PT) * 8.0)
            .round()
            .clamp(2.0, 96.0) as u32
    }
}

/// 目录怎么排（`structure.toc`）。页码交给 Word 更新域时填，引擎不猜。
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TocBuild {
    /// 目录收到几级标题（1–9）。不写：已有的目录照它原来的，新生成的收 3 级
    pub depth: Option<u8>,
    /// 新生成目录时加在前面的标题（用「TOC Heading」样式，不进目录）。不写是「目  录」，写空字符串就不加
    pub title: Option<String>,
    /// 没写 `title` 时默认的标题用中文（「目  录」，不写就是它）还是英文（「Contents」）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<Lang>,
}

/// 新生成目录时默认的标题
pub const TOC_TITLE: &str = "目  录";

impl TocBuild {
    pub fn title(&self) -> Option<&str> {
        match self.title.as_deref() {
            None => Some(match self.lang.unwrap_or_default() {
                Lang::Zh => TOC_TITLE,
                Lang::En => Lang::En.contents(),
            }),
            Some(t) if t.trim().is_empty() => None,
            Some(t) => Some(t),
        }
    }
}

impl Structure {
    pub fn is_empty(&self) -> bool {
        *self == Structure::default()
    }

    /// 四线表合计线的线宽（八分之一磅，w:sz）；不写是栏目线的 0.75 磅
    pub fn four_line_rule_eighths(&self) -> u32 {
        self.four_line_rule_pt
            .map_or(RULE_LIGHT, |pt| (pt * 8.0).round().clamp(2.0, 96.0) as u32)
    }

    /// 要按「封面 / 前置部分 / 正文」分区处理的要求（需要计划里指出各部分从哪段开始）
    pub fn needs_zones(&self) -> bool {
        self.header.is_some() || self.page_numbers.is_some() || self.body_on_odd_page == Some(true)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub name: String,
    #[serde(default)]
    pub page: Page,
    #[serde(default)]
    pub body: TextStyle,
    #[serde(default)]
    pub headings: Vec<HeadingStyle>,
    pub caption: Option<TextStyle>,
    pub table_text: Option<TextStyle>,
    pub figure: Option<TextStyle>,
    pub footnote: Option<TextStyle>,
    /// 参考文献段落（内置样式 Bibliography，Zotero 书目也用它）
    pub bibliography: Option<TextStyle>,
    pub header_footer: Option<TextStyle>,
    /// 目录各级（toc 1–9）：旧的写法一个样子管 toc 1–3；也能分级写
    pub toc: Option<TocStyle>,
    pub code: Option<CodeStyle>,
    /// 表注：紧跟表格（只隔着空段也算）、以「注：」「Note:」开头的段（新建样式 RL Table Note）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_note: Option<TextStyle>,
    #[serde(default)]
    pub direct_formatting: DirectFormatting,
    /// 打开时让 Word 更新目录、页码引用等域
    #[serde(default)]
    pub update_fields_on_open: bool,
    /// 结构类要求（页眉、页码、三线表等）；没有就不动结构
    #[serde(default, skip_serializing_if = "Structure::is_empty")]
    pub structure: Structure,
    /// 「只检查」的中文摘要字数用哪种数法（`pith` 默认 / `word`，见 `checks::Method`）；排版不看它，
    /// 调用方照规范数摘要时用
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abstract_zh_chars_method: Option<crate::checks::Method>,
}

impl Spec {
    pub fn from_json(s: &str) -> Result<Spec> {
        let spec: Spec = serde_json::from_str(s).map_err(|e| Error::BadSpec(explain(&e)))?;
        spec.validate()?;
        Ok(spec)
    }

    pub fn validate(&self) -> Result<()> {
        let spec = self;
        if let Some(p) = spec.page.paper.as_deref()
            && p != "A4"
        {
            return Err(Error::BadSpec(format!("目前只支持 A4 纸，收到 {p}")));
        }
        for h in &spec.headings {
            if !(1..=9).contains(&h.level) {
                return Err(Error::BadSpec(format!("标题级别 {} 超出 1–9", h.level)));
            }
        }
        for ts in spec.text_styles() {
            ts.validate()?;
        }
        let st = &spec.structure;
        if let Some(p) = &st.page_numbers {
            for f in [&p.front_format, &p.body_format].into_iter().flatten() {
                if page_format_ooxml(f).is_none() {
                    return Err(Error::BadSpec(format!(
                        "页码形式只能是 upper_roman / lower_roman / decimal，收到 {f}"
                    )));
                }
            }
            if let Some(a) = p.align.as_deref()
                && !matches!(a, "left" | "center" | "right")
            {
                return Err(Error::BadSpec(format!(
                    "页码位置只能是 left / center / right，收到 {a}"
                )));
            }
        }
        if let Some(f) = &st.footnote_numbering {
            if f.format.is_some() && f.format_ooxml().is_none() {
                return Err(Error::BadSpec(format!(
                    "脚注编号形式只能是 circled / decimal，收到 {}",
                    f.format.clone().unwrap_or_default()
                )));
            }
            if f.restart.is_some() && f.restart_ooxml().is_none() {
                return Err(Error::BadSpec(format!(
                    "脚注编号的重新开始只能是 each_page / each_section / continuous，收到 {}",
                    f.restart.clone().unwrap_or_default()
                )));
            }
        }
        if let Some(TocStyle::Levels(v)) = &spec.toc {
            for h in v {
                if !(1..=9).contains(&h.level) {
                    return Err(Error::BadSpec(format!("目录级别 {} 超出 1–9", h.level)));
                }
            }
        }
        if let Some(d) = st.toc.as_ref().and_then(|t| t.depth)
            && !(1..=9).contains(&d)
        {
            return Err(Error::BadSpec(format!("目录收的标题级数 {d} 超出 1–9")));
        }
        if st.four_line_tables == Some(true) && st.three_line_tables != Some(true) {
            return Err(Error::BadSpec(
                "四线表（four_line_tables）要和三线表（three_line_tables）一起开".into(),
            ));
        }
        if let Some(pt) = st.four_line_rule_pt {
            if st.four_line_tables != Some(true) {
                return Err(Error::BadSpec(
                    "四线表合计线的粗细（four_line_rule_pt）要和四线表（four_line_tables）一起写"
                        .into(),
                ));
            }
            if !(pt > 0.0 && pt <= 6.0) {
                return Err(Error::BadSpec("四线表合计线的粗细要在 0–6 磅之间".into()));
            }
        }
        if let Some(f) = &st.footnote_separator {
            if f.length_cm.is_some() && f.length_ratio.is_some() {
                return Err(Error::BadSpec(
                    "脚注分隔线的 length_cm 和 length_ratio 只能写一个".into(),
                ));
            }
            if f.length_cm.is_some_and(|x| !(x > 0.0 && x <= 50.0)) {
                return Err(Error::BadSpec("脚注分隔线的长度要大于 0 cm".into()));
            }
            if f.length_ratio.is_some_and(|x| !(x > 0.0 && x <= 1.0)) {
                return Err(Error::BadSpec(
                    "脚注分隔线的 length_ratio 是版心宽度的几分之几，要在 0–1 之间".into(),
                ));
            }
            if f.width_pt.is_some_and(|x| !(x > 0.0 && x <= 6.0)) {
                return Err(Error::BadSpec("脚注分隔线的粗细要在 0–6 磅之间".into()));
            }
        }
        if st.tight_headings.iter().any(|l| !(2..=9).contains(l)) {
            return Err(Error::BadSpec(
                "「紧跟上一级标题时不空」只对 2–9 级标题有意义".into(),
            ));
        }
        Ok(())
    }
}

impl TextStyle {
    /// 对齐方式的取值、两种行距只写一个（规范和 `word_style` 共用）
    pub fn validate(&self) -> Result<()> {
        if let Some(a) = self.align.as_deref()
            && !matches!(a, "both" | "center" | "left" | "right")
        {
            return Err(Error::BadSpec(format!(
                "对齐方式只能是 both / center / left / right，收到 {a}"
            )));
        }
        if self.line_spacing.is_some() && self.line_spacing_exact_pt.is_some() {
            return Err(Error::BadSpec(
                "line_spacing 与 line_spacing_exact_pt 只能写一个".into(),
            ));
        }
        Ok(())
    }

    /// 什么都没写
    pub fn is_empty(&self) -> bool {
        *self == TextStyle::default()
    }
}

impl Spec {
    fn text_styles(&self) -> impl Iterator<Item = &TextStyle> {
        std::iter::once(&self.body)
            .chain(self.headings.iter().map(|h| &h.style))
            .chain(
                [
                    &self.caption,
                    &self.table_text,
                    &self.figure,
                    &self.footnote,
                    &self.bibliography,
                    &self.header_footer,
                    &self.table_note,
                ]
                .into_iter()
                .flatten(),
            )
            .chain(
                self.toc
                    .iter()
                    .flat_map(|t| t.levels().into_iter().map(|(_, ts)| ts)),
            )
            .chain(self.code.iter().map(|c| &c.style))
    }
}

pub fn cm_to_twips(cm: f64) -> i64 {
    (cm / 2.54 * 1440.0).round() as i64
}

pub const A4_TWIPS: (i64, i64) = (11906, 16838);

#[cfg(test)]
mod tests {
    use super::Spec;
    use crate::Error;

    fn why(json: &str) -> String {
        match Spec::from_json(json) {
            Err(Error::BadSpec(why)) => why,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn unknown_fields_name_what_can_be_written() {
        let heading = why(r#"{"name":"x","headings":[{"level":1,"size":12}]}"#);
        assert!(
            heading.contains("`size`") && heading.contains("size_pt"),
            "{heading}"
        );
        assert!(!heading.contains(" at line "), "{heading}");
        let toc = why(r#"{"name":"x","toc":{"size":1}}"#);
        assert!(toc.starts_with("toc：") && toc.contains("size_pt"), "{toc}");
        let levels = why(r#"{"name":"x","toc":[{"level":1,"size":1}]}"#);
        assert!(
            levels.contains("`size`") && levels.contains("level"),
            "{levels}"
        );
        let top = why(r#"{"name":"x","bdy":{}}"#);
        assert!(top.contains("`bdy`") && top.contains("`body`"), "{top}");
    }

    #[test]
    fn toc_reads_both_forms() {
        let same = Spec::from_json(r#"{"name":"x","toc":{"size_pt":12}}"#).unwrap();
        assert_eq!(same.toc.unwrap().levels().len(), 3);
        let levels = Spec::from_json(r#"{"name":"x","toc":[{"level":2,"bold":true}]}"#).unwrap();
        assert_eq!(levels.toc.unwrap().levels()[0].0, 2);
    }
}
