//! 中性文档（设计稿 §3）：App 交内容和样子，引擎写成 Word 认的 .docx（[`crate::create`]）。
//!
//! Pith 的报告、Pomelo 的回复、见字如面三处的生成合成这一份。块和行内都是带 `type` 的 JSON 对象
//! （`{"type": "para", "inlines": [{"type": "text", "text": "…", "bold": true}]}`），完整的写法见
//! `tools/schemas/neutral-doc.json`。图片只写 `src`（一个名字），字节由 App 另交（`create::Options::media`）。
//!
//! Markdown 用 [`from_markdown`] 换成中性文档（要知道哪几处公式没认出来用 [`from_markdown_noted`]）（pulldown-cmark；和 Pomelo 的差别见 `tests/fixtures/baseline/v0.3/DIFF.md`）。
//!
//! 样子（[`Look`]）：引擎自带「素净」（正文宋体 / Times New Roman，标题黑体 / Arial）；App 可以改字体、颜色、
//! 纸色、页面、页眉页码、目录；也可以交一份 .docx 当模板（`create::Options::template`），用它的样式和页面
//! （站主 2026-11-30 定，`docs/decisions.md`「生成」）。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

mod markdown;

pub use markdown::{from_markdown, from_markdown_in, from_markdown_noted};

fn is_false(b: &bool) -> bool {
    !*b
}

/// 一份中性文档
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Doc {
    /// 标题（写成 Word 的「标题」样式；空的不写）
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "Meta::is_empty")]
    pub meta: Meta,
    #[serde(default)]
    pub blocks: Vec<Block>,
    #[serde(default, skip_serializing_if = "Look::is_default")]
    pub look: Look,
}

/// 标题下面的几样（都可以没有）
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meta {
    /// 副标题（「副标题」样式）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// 署名、来源这一类，和日期、标签写在副标题下面的一行
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub byline: Option<String>,
    /// 日期，照写的样子
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    /// 标签，写成「#标签」
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// 作者：写进文件属性（不显示）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
}

impl Meta {
    pub fn is_empty(&self) -> bool {
        *self == Meta::default()
    }
}

/// 对齐
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    /// 两端对齐
    Justify,
}

/// 块
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Block {
    /// 标题 1–6（Word 的「标题 N」样式，带大纲级别，进导航和目录）
    Heading {
        level: u8,
        inlines: Vec<Inline>,
        /// 书签名：`ref` 可以指过来
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bookmark: Option<String>,
    },
    /// 段落；行内的 `\n` 是段内换行
    Para {
        inlines: Vec<Inline>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<Align>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bookmark: Option<String>,
    },
    /// 列表：Word 真的编号（每个列表从头编），多层用 `level`；任务项（`done`）写成 ☐ / ☑
    List {
        /// 有序（1. 2. 3.）还是项目符号
        #[serde(default)]
        ordered: bool,
        /// 有序列表从几开始（默认 1）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<u32>,
        items: Vec<ListItem>,
    },
    /// 引用、提示框：`label` 是开头加粗的小标题，`tint` 是底色（Look 里的名字或 #RRGGBB）
    Quote {
        inlines: Vec<Inline>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tint: Option<String>,
    },
    /// 代码块：一行一段，等宽字、浅底
    Code {
        lines: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lang: Option<String>,
    },
    /// 表格：细线，表头行加粗、跨页重复；行的格数不齐时补空格子
    Table {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        head: Option<Vec<Vec<Inline>>>,
        rows: Vec<Row>,
    },
    /// 独占一段的图（居中，太宽的缩到版心宽），`caption` 写在下面
    Picture {
        src: String,
        width_pt: f64,
        height_pt: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caption: Option<String>,
        /// 替代文字
        #[serde(default, skip_serializing_if = "Option::is_none")]
        alt: Option<String>,
    },
    /// 小字注（浅色小字）
    Note { inlines: Vec<Inline> },
    /// 分隔线
    Rule,
    /// 目录（Word 的目录域，先写好各标题，页码等 Word 更新域时填）
    Toc {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// 分页
    PageBreak,
    /// 独立公式（单独一段，LaTeX 写成 Word 公式）。`number` 是字面编号「(3.2)」：有就写成 Word 自己的编号
    /// （编号在公式里 `#` 后面，公式居中、编号靠右）；LaTeX 不认时整个调用报 `bad_latex`
    Math {
        latex: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        number: Option<String>,
    },
}

/// 列表的一项
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListItem {
    /// 第几层，从 0 起（最多 8）
    #[serde(default)]
    pub level: u8,
    pub inlines: Vec<Inline>,
    /// 这一层是有序还是项目符号（不写跟着列表）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordered: Option<bool>,
    /// 任务项：做完了（☑）、没做完（☐）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<bool>,
}

/// 表格的一行
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub cells: Vec<Vec<Inline>>,
    /// 书签名（放在第一格）：`ref` 可以指到这一行
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bookmark: Option<String>,
}

/// 行内
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Inline {
    /// 一段字；`\n` 换行、`\t` 制表符
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "is_false")]
        bold: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        italic: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        underline: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        strike: bool,
        /// 行内代码（等宽、浅底）
        #[serde(default, skip_serializing_if = "is_false")]
        code: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        sup: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        sub: bool,
        /// 高亮：Word 自带的颜色名（yellow、green……）、Look 里的名字，或 #RRGGBB
        #[serde(default, skip_serializing_if = "Option::is_none")]
        highlight: Option<String>,
        /// 字的颜色 #RRGGBB
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// 外部链接（只收 http、https、mailto）
    Link { url: String, inlines: Vec<Inline> },
    /// 文档内的跳转：指向一个书签
    Ref { to: String, inlines: Vec<Inline> },
    /// 文档里的一处书签（不占字）
    Bookmark { name: String },
    /// 脚注：正文里一个上标的号，注文写在页脚
    Footnote { inlines: Vec<Inline> },
    /// 行内的小图
    Picture {
        src: String,
        width_pt: f64,
        height_pt: f64,
    },
    /// 行内公式（LaTeX 写成 Word 公式）；不算字
    Math { latex: String },
}

impl Inline {
    /// 一段普通的字
    pub fn text(s: impl Into<String>) -> Inline {
        Inline::Text {
            text: s.into(),
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            code: false,
            sup: false,
            sub: false,
            highlight: None,
            color: None,
        }
    }

    /// 一段加粗的字
    pub fn bold(s: impl Into<String>) -> Inline {
        let mut i = Inline::text(s);
        if let Inline::Text { bold, .. } = &mut i {
            *bold = true;
        }
        i
    }
}

/// 一行内的纯文字（链接、跳转取它的字；脚注、书签、图、公式不算，和「读」一样）
pub fn plain(list: &[Inline]) -> String {
    let mut out = String::new();
    for i in list {
        match i {
            Inline::Text { text, .. } => out.push_str(text),
            Inline::Link { inlines, .. } | Inline::Ref { inlines, .. } => {
                out.push_str(&plain(inlines))
            }
            Inline::Bookmark { .. }
            | Inline::Footnote { .. }
            | Inline::Picture { .. }
            | Inline::Math { .. } => {}
        }
    }
    out
}

/// 字体：西文和中文各一个
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Font {
    pub latin: String,
    pub east_asia: String,
}

impl Font {
    fn new(latin: &str, east_asia: &str) -> Font {
        Font {
            latin: latin.into(),
            east_asia: east_asia.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Fonts {
    /// 正文
    pub body: Font,
    /// 标题 1–6、目录标题
    pub heading: Font,
    /// 文档标题（不写跟着 `heading`）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<Font>,
    /// 代码（等宽）
    pub code: String,
}

impl Default for Fonts {
    /// 素净：正文宋体 / Times New Roman，标题黑体 / Arial，代码 Courier New（Mac 和 Windows 的 Word 都有）
    fn default() -> Self {
        Fonts {
            body: Font::new("Times New Roman", "宋体"),
            heading: Font::new("Arial", "黑体"),
            title: None,
            code: "Courier New".into(),
        }
    }
}

/// 颜色，都写 #RRGGBB；不写的用素净的
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Colors {
    /// 正文的字（默认自动，黑）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ink: Option<String>,
    /// 浅一点的字：副标题、日期标签、小字注、页眉页脚、引用（默认 #595959）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub soft: Option<String>,
    /// 链接（默认 #0563C1）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// 引用左边的竖线、下划线（默认 #BFBFBF）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// 表格和分隔线（默认 #808080）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
    /// 代码的底色（默认 #F2F2F2）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// 纸色（默认白，不写）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paper: Option<String>,
    /// 高亮的名字和颜色（`highlight` 用名字时查这里）
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub highlights: BTreeMap<String, String>,
    /// 引用底色的名字和颜色（`tint` 用名字时查这里）
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub tints: BTreeMap<String, String>,
}

/// 纸张
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Paper {
    #[default]
    A4,
    A5,
    B5,
    Letter,
}

impl Paper {
    /// 宽、高（twip，1/20 磅）
    pub fn twips(self) -> (u32, u32) {
        match self {
            Paper::A4 => (11906, 16838),
            Paper::A5 => (8391, 11906),
            Paper::B5 => (9978, 14173),
            Paper::Letter => (12240, 15840),
        }
    }
}

/// 页边距（厘米）
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Margins {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Page {
    pub paper: Paper,
    /// 横向
    #[serde(skip_serializing_if = "is_false")]
    pub landscape: bool,
    pub margins_cm: Margins,
}

impl Default for Page {
    fn default() -> Self {
        Page {
            paper: Paper::A4,
            landscape: false,
            margins_cm: Margins {
                top: 2.54,
                right: 2.2,
                bottom: 2.54,
                left: 2.2,
            },
        }
    }
}

/// 样子。全部有默认（素净）；App 交模板时，字体、颜色、页面、页眉页码用模板的
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Look {
    pub fonts: Fonts,
    pub colors: Colors,
    /// 正文字号（磅，默认 10.5，五号）
    pub size_pt: f64,
    /// 行距倍数（默认 1.25）
    pub line: f64,
    /// 文档标题的对齐（默认靠左）
    pub title_align: Align,
    pub page: Page,
    /// 页眉的字（不写就没有页眉）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    /// 首页也有页眉（默认首页不放）
    #[serde(skip_serializing_if = "is_false")]
    pub header_on_first_page: bool,
    /// 页脚居中写页码
    #[serde(skip_serializing_if = "is_false")]
    pub page_numbers: bool,
    /// 标题下面放一份目录（和在 `blocks` 里放 `toc` 一样）
    #[serde(skip_serializing_if = "is_false")]
    pub toc: bool,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            fonts: Fonts::default(),
            colors: Colors::default(),
            size_pt: 10.5,
            line: 1.25,
            title_align: Align::Left,
            page: Page::default(),
            header: None,
            header_on_first_page: false,
            page_numbers: false,
            toc: false,
        }
    }
}

impl Look {
    pub fn is_default(&self) -> bool {
        *self == Look::default()
    }
}
