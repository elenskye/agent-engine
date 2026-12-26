//! 生成：中性文档 → .docx（设计稿 §3）。
//!
//! - **真样式**：标题 1–6 带大纲级别；列表是 Word 的编号（每个列表从头编，多层）；目录是目录域（先写好各标题，
//!   页码等 Word 更新域时填）；脚注、超链接、书签和文档内跳转、图片（别的格式自动转，SVG 留矢量）、细线表格、代码、引用、
//!   小字注、分隔线、分页；纸张、页边距、页眉、页码。
//! - **样子**（`docs/decisions.md`「生成」）：引擎自带的「素净」，App 用 [`Look`] 改字体、颜色、纸色、页面；或者交一份模板
//!   .docx（[`Options::template`]）：用它的样式、编号、主题、页面和页眉页脚，按 Word 内置的样式名（标题 1、正文、
//!   列表段落、引用、题注、目录……）对上，模板里没有的用素净补。用模板时 `Look` 里的字体、颜色、页面、页眉页码不用。
//! - **写出前核对**：每个部件解析一遍，再用引擎自己的「读」读回来，每段的字、标题级别、列表、脚注、表格个数都对得上
//!   才交出文件，不然报 `VerifyFailed`。图片照 `images::check::picture` 逐张查部件、关系、内容类型。
//! - **公式**（`docs/decisions.md`「公式」）：行内 `math` 写成 `m:oMath`，块 `math` 写成独立公式段（`m:oMathPara`；带编号的用
//!   Word 自己的编号写法，编号在公式里 `#` 后面，和 `word_math_edit` 写的一样，`math::tag_latex`）。LaTeX 不认报
//!   `BadLatex`。
//!   只在有公式时给 `document.xml`、`footnotes.xml` 的根加 `xmlns:m`（没有公式的文档字节不变）。写出后用
//!   `math::list` 读回，个数、LaTeX（按记号）、独立、编号逐个对。
//! - 只交回新文件的字节，写到哪由 App 定。

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use engine_core::Cancel;
use engine_image::office::Prepared;
use engine_image::sniff::Format;
use roxmltree::Node;
use serde::Serialize;

use crate::lang::Lang;
use crate::math::{self, edit as math_edit, omml_write};
use crate::neutral::{self, Align, Block, Doc, Inline, ListItem, Look};
use crate::package::{Package, relationships};
use crate::patch::rels_path;
use crate::read::{Container, ListKind, Parts, ReadOptions};
use crate::xml::{escape_attr, escape_text};
use crate::{Document, Error, NS_M, NS_R, NS_W, Result};

const DECL: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const NS: &str = concat!(
    r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" "#,
    r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" "#,
    r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
    r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
    r#"xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture""#
);
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const CT: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
const EMU_PER_PT: f64 = 12_700.0;
/// 一张图最多多少字节
const MAX_PICTURE: usize = 200 * 1024 * 1024;
/// Word 自带的高亮颜色名
const WORD_HIGHLIGHTS: [&str; 15] = [
    "yellow",
    "green",
    "cyan",
    "magenta",
    "blue",
    "red",
    "darkBlue",
    "darkCyan",
    "darkGreen",
    "darkMagenta",
    "darkRed",
    "darkYellow",
    "darkGray",
    "lightGray",
    "black",
];

/// App 另交的东西
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// 图片：中性文档里的 `src` → 字节。PNG、JPEG、GIF 照原字节写（带方向标记的转正，拍摄位置去掉）；HEIC、AVIF（只在 Mac 上）、
    /// TIFF、WebP、BMP、SVG 自动转；EMF、WMF、PDF 不收
    pub media: BTreeMap<String, Vec<u8>>,
    /// 模板 .docx：用它的样式、编号、主题、页面和页眉页脚
    pub template: Option<Vec<u8>>,
    /// 引擎自己写的字（默认的目录标题、没有标题时目录里的一句、图片的名字）用中文还是英文；默认中文
    pub lang: Lang,
}

/// 生成的结果
#[derive(Clone, Debug, Serialize)]
pub struct Created {
    #[serde(skip)]
    pub bytes: Vec<u8>,
    /// 正文段数（含表格里的，和「读」的编号一样）
    pub paragraphs: usize,
    pub headings: usize,
    pub lists: usize,
    pub tables: usize,
    pub pictures: usize,
    pub footnotes: usize,
    /// 写进去几个公式（正文、表格、脚注里的都算）
    pub formulas: usize,
    pub page: PageInfo,
    /// 提醒：图片转了什么（`create::docx` 写）；Markdown 里没写成公式、留成字的几处由调
    /// [`neutral::from_markdown_noted`] 的一方加
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// 页面设置（给人看、给模型报告用）
#[derive(Clone, Debug, Serialize)]
pub struct PageInfo {
    pub width_cm: f64,
    pub height_cm: f64,
    pub landscape: bool,
    /// 上、右、下、左（厘米）
    pub margins_cm: [f64; 4],
    pub from_template: bool,
    pub header: bool,
    pub page_numbers: bool,
    pub toc: bool,
}

fn bad(why: impl Into<String>) -> Error {
    Error::BadDoc(why.into())
}

/// `#RRGGBB` → `RRGGBB`
fn hex(c: &str) -> Result<String> {
    let s = c.trim().trim_start_matches('#');
    if s.len() == 6 && s.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(s.to_ascii_uppercase())
    } else {
        Err(bad(format!("颜色「{c}」写法不对：写成 #RRGGBB")))
    }
}

fn cm_to_twips(cm: f64) -> u32 {
    (cm / 2.54 * 1440.0).round().max(0.0) as u32
}

fn twips_to_cm(t: u32) -> f64 {
    (t as f64 / 1440.0 * 2.54 * 100.0).round() / 100.0
}

/// 去掉 XML 里不能有的字符（控制字符，制表符和换行除外；回车不要）
fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| *c == '\t' || *c == '\n' || (*c >= ' ' && *c != '\u{fffe}' && *c != '\u{ffff}'))
        .collect()
}

/// 一段字写成 run：换行写成 `<w:br/>`，制表符写成 `<w:tab/>`
fn run(text: &str, rpr: &str) -> String {
    let mut inner = String::new();
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            inner.push_str("<w:br/>");
        }
        for (j, part) in line.split('\t').enumerate() {
            if j > 0 {
                inner.push_str("<w:tab/>");
            }
            if !part.is_empty() {
                let _ = write!(
                    inner,
                    r#"<w:t xml:space="preserve">{}</w:t>"#,
                    escape_text(part)
                );
            }
        }
    }
    if inner.is_empty() {
        return String::new();
    }
    if rpr.is_empty() {
        format!("<w:r>{inner}</w:r>")
    } else {
        format!("<w:r><w:rPr>{rpr}</w:rPr>{inner}</w:r>")
    }
}

fn rfonts(latin: &str, east_asia: &str) -> String {
    format!(
        r#"<w:rFonts w:ascii="{l}" w:hAnsi="{l}" w:eastAsia="{e}" w:cs="{l}"/>"#,
        l = escape_attr(latin),
        e = escape_attr(east_asia)
    )
}

fn field(code: &str, result: &str) -> String {
    format!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">{}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        escape_text(code),
        run(result, "")
    )
}

/// Word 的书签名：字母开头，只有字母、数字、下划线，不超过 40 个字。合格的原样用；不合格的换成
/// `b_<能留的字>_<编号>`，同一个名字总是换成同一个（`ref` 和书签对得上）
pub fn bookmark_name(name: &str) -> String {
    let ok = |s: &str| {
        let mut cs = s.chars();
        cs.next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && s.chars().count() <= 40
    };
    if ok(name) {
        return name.to_string();
    }
    let keep: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(24)
        .collect();
    format!("b_{keep}_{}", engine_core::stable_id::of(name))
}

// 图片格式（从字节认）和 `word_image` 共用
use crate::dom::{is as w_is, wattr};
use crate::images;

// ---------- 样式 ----------

/// 引擎要用的样式
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum K {
    Normal,
    Title,
    Subtitle,
    Meta,
    H(u8),
    Quote,
    Code,
    CodeChar,
    Note,
    Caption,
    List,
    TocHeading,
    Toc(u8),
    Link,
    FnText,
    FnRef,
    Header,
    Footer,
    Table,
    TableText,
}

const ALL_K: [K; 26] = [
    K::Normal,
    K::Title,
    K::Subtitle,
    K::Meta,
    K::H(1),
    K::H(2),
    K::H(3),
    K::H(4),
    K::H(5),
    K::H(6),
    K::Quote,
    K::Code,
    K::CodeChar,
    K::Note,
    K::Caption,
    K::List,
    K::TocHeading,
    K::Toc(1),
    K::Toc(2),
    K::Toc(3),
    K::Link,
    K::FnText,
    K::FnRef,
    K::Header,
    K::Footer,
    K::Table,
];

impl K {
    /// (样式类型, 样式名, 素净里的样式 ID)。样式名用 Word 内置的英文名（Word 按界面语言显示成「标题 1」这些），
    /// 引擎自己的几种用中文名
    fn spec(self) -> (&'static str, String, String) {
        let p = "paragraph";
        match self {
            K::Normal => (p, "Normal".into(), "Normal".into()),
            K::Title => (p, "Title".into(), "Title".into()),
            K::Subtitle => (p, "Subtitle".into(), "Subtitle".into()),
            K::Meta => (p, "文档信息".into(), "DocMeta".into()),
            K::H(n) => (p, format!("heading {n}"), format!("Heading{n}")),
            K::Quote => (p, "Quote".into(), "Quote".into()),
            K::Code => (p, "代码".into(), "CodeBlock".into()),
            K::CodeChar => ("character", "行内代码".into(), "CodeChar".into()),
            K::Note => (p, "小字注".into(), "Note".into()),
            K::Caption => (p, "caption".into(), "Caption".into()),
            K::List => (p, "List Paragraph".into(), "ListParagraph".into()),
            K::TocHeading => (p, "TOC Heading".into(), "TOCHeading".into()),
            K::Toc(n) => (p, format!("toc {n}"), format!("TOC{n}")),
            K::Link => ("character", "Hyperlink".into(), "Hyperlink".into()),
            K::FnText => (p, "footnote text".into(), "FootnoteText".into()),
            K::FnRef => (
                "character",
                "footnote reference".into(),
                "FootnoteReference".into(),
            ),
            K::Header => (p, "header".into(), "Header".into()),
            K::Footer => (p, "footer".into(), "Footer".into()),
            K::Table => ("table", "细线表格".into(), "EWTable".into()),
            K::TableText => (p, "表格文字".into(), "TableText".into()),
        }
    }
}

/// 解出来的颜色（都是 RRGGBB）
struct Palette {
    ink: Option<String>,
    soft: String,
    link: String,
    accent: String,
    line: String,
    code: String,
    paper: Option<String>,
    highlights: HashMap<String, String>,
    tints: HashMap<String, String>,
}

impl Palette {
    fn of(look: &Look) -> Result<Palette> {
        let c = &look.colors;
        let or = |v: &Option<String>, d: &str| -> Result<String> {
            v.as_deref().map(hex).unwrap_or_else(|| Ok(d.to_string()))
        };
        let map = |m: &BTreeMap<String, String>| -> Result<HashMap<String, String>> {
            m.iter().map(|(k, v)| Ok((k.clone(), hex(v)?))).collect()
        };
        Ok(Palette {
            ink: c.ink.as_deref().map(hex).transpose()?,
            soft: or(&c.soft, "595959")?,
            link: or(&c.link, "0563C1")?,
            accent: or(&c.accent, "BFBFBF")?,
            line: or(&c.line, "808080")?,
            code: or(&c.code, "F2F2F2")?,
            paper: c.paper.as_deref().map(hex).transpose()?,
            highlights: map(&c.highlights)?,
            tints: map(&c.tints)?,
        })
    }
}

/// 样式的定义（素净，或 App 改过的 Look）。`ids` 里 Normal 的 ID 用来写 basedOn
fn define(k: K, id: &str, normal: &str, look: &Look, pal: &Palette, text_width: u32) -> String {
    let (kind, name, _) = k.spec();
    let body = (look.size_pt * 2.0).round() as u32;
    let small = body.saturating_sub(3).max(12);
    let scale = |hp: u32| ((hp as f64) * look.size_pt / 10.5).round() as u32;
    let heading_font = rfonts(&look.fonts.heading.latin, &look.fonts.heading.east_asia);
    let title_font = look
        .fonts
        .title
        .as_ref()
        .map(|f| rfonts(&f.latin, &f.east_asia))
        .unwrap_or_else(|| heading_font.clone());
    let code_font = rfonts(&look.fonts.code, &look.fonts.body.east_asia);
    let jc = match look.title_align {
        Align::Left => String::new(),
        Align::Center => r#"<w:jc w:val="center"/>"#.into(),
        Align::Right => r#"<w:jc w:val="right"/>"#.into(),
        Align::Justify => r#"<w:jc w:val="both"/>"#.into(),
    };
    let sz = |hp: u32| format!(r#"<w:sz w:val="{hp}"/><w:szCs w:val="{hp}"/>"#);
    let color = |c: &str| format!(r#"<w:color w:val="{c}"/>"#);
    let ink = pal.ink.as_deref().map(color).unwrap_or_default();
    let based = format!(r#"<w:basedOn w:val="{}"/>"#, escape_attr(normal));
    let next = format!(r#"<w:next w:val="{}"/>"#, escape_attr(normal));
    let (head, inner) = match k {
        K::Normal => (
            r#" w:default="1""#.to_string(),
            format!("<w:qFormat/><w:rPr>{ink}</w:rPr>"),
        ),
        K::Title => (
            String::new(),
            format!(
                r#"{based}{next}<w:qFormat/><w:pPr><w:spacing w:before="0" w:after="120"/>{jc}</w:pPr><w:rPr>{title_font}<w:b/><w:bCs/>{ink}{}</w:rPr>"#,
                sz(scale(36))
            ),
        ),
        K::Subtitle => (
            String::new(),
            format!(
                r#"{based}{next}<w:qFormat/><w:pPr><w:spacing w:after="60"/>{jc}</w:pPr><w:rPr>{}{}</w:rPr>"#,
                color(&pal.soft),
                sz(body)
            ),
        ),
        K::Meta => (
            String::new(),
            format!(
                r#"{based}{next}<w:pPr><w:spacing w:after="240"/>{jc}</w:pPr><w:rPr>{}{}</w:rPr>"#,
                color(&pal.soft),
                sz(small)
            ),
        ),
        K::H(n) => {
            let hp = match n {
                1 => scale(30),
                2 => scale(26),
                3 => scale(22),
                _ => body,
            };
            (
                String::new(),
                format!(
                    r#"{based}{next}<w:uiPriority w:val="9"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="240" w:after="120"/><w:outlineLvl w:val="{}"/></w:pPr><w:rPr>{heading_font}<w:b/><w:bCs/>{ink}{}</w:rPr>"#,
                    n - 1,
                    sz(hp)
                ),
            )
        }
        K::Quote => (
            String::new(),
            format!(
                r#"{based}{next}<w:uiPriority w:val="29"/><w:qFormat/><w:pPr><w:pBdr><w:left w:val="single" w:sz="18" w:space="8" w:color="{}"/></w:pBdr><w:ind w:left="360" w:right="360"/></w:pPr><w:rPr>{}</w:rPr>"#,
                pal.accent,
                color(&pal.soft)
            ),
        ),
        K::Code => (
            String::new(),
            format!(
                r#"{based}<w:qFormat/><w:pPr><w:shd w:val="clear" w:color="auto" w:fill="{}"/><w:spacing w:after="0" w:line="240" w:lineRule="auto"/><w:ind w:left="120" w:right="120"/><w:contextualSpacing/></w:pPr><w:rPr>{code_font}{}</w:rPr>"#,
                pal.code,
                sz(small)
            ),
        ),
        K::CodeChar => (
            String::new(),
            format!(
                r#"<w:rPr>{code_font}<w:shd w:val="clear" w:color="auto" w:fill="{}"/></w:rPr>"#,
                pal.code
            ),
        ),
        K::Note => (
            String::new(),
            format!(
                r#"{based}{next}<w:pPr><w:spacing w:before="60" w:after="60"/></w:pPr><w:rPr>{}{}</w:rPr>"#,
                color(&pal.soft),
                sz(small)
            ),
        ),
        K::Caption => (
            String::new(),
            format!(
                r#"{based}{next}<w:uiPriority w:val="35"/><w:qFormat/><w:pPr><w:spacing w:before="60" w:after="240"/><w:jc w:val="center"/></w:pPr><w:rPr>{}{}</w:rPr>"#,
                color(&pal.soft),
                sz(small)
            ),
        ),
        K::List => (
            String::new(),
            format!(
                r#"{based}<w:uiPriority w:val="34"/><w:qFormat/><w:pPr><w:spacing w:after="60"/><w:ind w:left="420"/><w:contextualSpacing/></w:pPr>"#
            ),
        ),
        K::TocHeading => (
            String::new(),
            format!(
                r#"{based}{next}<w:uiPriority w:val="39"/><w:unhideWhenUsed/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="240" w:after="120"/><w:outlineLvl w:val="9"/></w:pPr><w:rPr>{heading_font}<w:b/><w:bCs/>{}</w:rPr>"#,
                sz(scale(26))
            ),
        ),
        K::Toc(n) => (
            String::new(),
            format!(
                r#"{based}{next}<w:uiPriority w:val="39"/><w:unhideWhenUsed/><w:pPr><w:tabs><w:tab w:val="right" w:leader="dot" w:pos="{text_width}"/></w:tabs><w:spacing w:after="60"/><w:ind w:left="{}"/></w:pPr>"#,
                (n as u32 - 1) * 420
            ),
        ),
        K::Link => (
            String::new(),
            format!(
                r#"<w:uiPriority w:val="99"/><w:unhideWhenUsed/><w:rPr>{}<w:u w:val="single"/></w:rPr>"#,
                color(&pal.link)
            ),
        ),
        K::FnText => (
            String::new(),
            format!(
                r#"{based}<w:uiPriority w:val="99"/><w:semiHidden/><w:unhideWhenUsed/><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:rPr>{}</w:rPr>"#,
                sz(small)
            ),
        ),
        K::FnRef => (
            String::new(),
            r#"<w:uiPriority w:val="99"/><w:semiHidden/><w:unhideWhenUsed/><w:rPr><w:vertAlign w:val="superscript"/></w:rPr>"#.to_string(),
        ),
        K::Header | K::Footer => (
            String::new(),
            format!(
                r#"{based}<w:uiPriority w:val="99"/><w:unhideWhenUsed/><w:pPr><w:tabs><w:tab w:val="center" w:pos="{}"/><w:tab w:val="right" w:pos="{text_width}"/></w:tabs><w:spacing w:after="0"/><w:jc w:val="center"/></w:pPr><w:rPr>{}{}</w:rPr>"#,
                text_width / 2,
                color(&pal.soft),
                sz(small)
            ),
        ),
        K::Table => (
            String::new(),
            format!(
                r#"<w:uiPriority w:val="59"/><w:tblPr><w:tblBorders><w:top w:val="single" w:sz="8" w:space="0" w:color="{l}"/><w:bottom w:val="single" w:sz="8" w:space="0" w:color="{l}"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="{l}"/></w:tblBorders><w:tblCellMar><w:top w:w="40" w:type="dxa"/><w:left w:w="100" w:type="dxa"/><w:bottom w:w="40" w:type="dxa"/><w:right w:w="100" w:type="dxa"/></w:tblCellMar></w:tblPr>"#,
                l = pal.line
            ),
        ),
        K::TableText => (
            String::new(),
            format!(
                r#"{based}<w:pPr><w:spacing w:before="20" w:after="20" w:line="240" w:lineRule="auto"/></w:pPr>"#
            ),
        ),
    };
    format!(
        r#"<w:style w:type="{kind}"{head} w:styleId="{}"><w:name w:val="{}"/>{inner}</w:style>"#,
        escape_attr(id),
        escape_attr(&name)
    )
}

/// 素净的 styles.xml
fn plain_styles(look: &Look, pal: &Palette, text_width: u32) -> String {
    let body = (look.size_pt * 2.0).round() as u32;
    let line = (look.line * 240.0).round() as u32;
    let mut s = format!(
        r#"{DECL}<w:styles xmlns:w="{NS_W}"><w:docDefaults><w:rPrDefault><w:rPr>{}<w:sz w:val="{body}"/><w:szCs w:val="{body}"/><w:lang w:val="en-US" w:eastAsia="zh-CN" w:bidi="ar-SA"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="120" w:line="{line}" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/><w:uiPriority w:val="1"/><w:semiHidden/><w:unhideWhenUsed/></w:style><w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/><w:uiPriority w:val="99"/><w:semiHidden/><w:unhideWhenUsed/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style>"#,
        rfonts(&look.fonts.body.latin, &look.fonts.body.east_asia)
    );
    for k in ALL_K.iter().chain([&K::TableText]) {
        let (_, _, id) = k.spec();
        s.push_str(&define(*k, &id, "Normal", look, pal, text_width));
    }
    s.push_str("</w:styles>");
    s
}

/// 用到的样式 ID
struct Ids(HashMap<K, String>);

impl Ids {
    fn get(&self, k: K) -> &str {
        &self.0[&k]
    }
}

// ---------- 模板 ----------

/// 从模板取来的东西
struct FromTemplate {
    styles: String,
    ids: Ids,
    numbering: Option<String>,
    /// (下一个 abstractNumId, 下一个 numId)
    num_base: (u32, u32),
    /// (部件名, 字节, 内容类型)：主题、字体表、页眉页脚和它们的关系、图
    parts: Vec<(String, Vec<u8>, Option<String>)>,
    /// 正文部件要加的关系：(类型, 目标)；页眉页脚的放在 `sect_refs`
    rels: Vec<(&'static str, String)>,
    /// 分节：(sectPr 里引用页眉页脚之外的内容, 页眉页脚引用：(标签名, 种类, 目标部件))
    sect_rest: String,
    sect_refs: Vec<(String, String, String)>,
    /// settings 里要带过来的：defaultTabStop、evenAndOddHeaders、characterSpacingControl、compat
    settings: Settings,
    /// 版心宽（twip）、页面
    text_width: u32,
    page: PageInfo,
    /// 扩展名 → 内容类型（模板的 Default）
    defaults: Vec<(String, String)>,
}

#[derive(Default)]
struct Settings {
    tab_stop: Option<String>,
    even_odd: Option<String>,
    char_spacing: Option<String>,
    compat: Option<String>,
}

/// 一个元素的原文
fn source<'a>(text: &'a str, n: Node) -> &'a str {
    &text[n.range()]
}

/// 关系的目标 → 包内路径（相对于拥有这份关系的部件）
fn part_target(rels_owner: &str, target: &str) -> String {
    if let Some(t) = target.strip_prefix('/') {
        return t.to_string();
    }
    crate::patch::resolve_target(rels_owner, target)
}

fn template(bytes: &[u8], look: &Look, pal: &Palette) -> Result<FromTemplate> {
    let doc = Document::open(bytes).map_err(|e| match e {
        Error::NotDocx { .. } => bad("模板不是 Word 文件（.docx、.dotx）"),
        e => e,
    })?;
    let pkg = doc.package();
    let main = doc.main_part().to_string();
    let main_rels = relationships(pkg, &rels_path(&main));
    let target_of = |kind: &str| {
        main_rels
            .iter()
            .find(|r| r.1.ends_with(&format!("/{kind}")) && r.3 != "External")
            .map(|r| part_target(&main, &r.2))
    };
    let ct = pkg.get_str("[Content_Types].xml").unwrap_or_default();
    let ct_doc = roxmltree::Document::parse(&ct)
        .map_err(|e| Error::damaged(e).in_part("[Content_Types].xml"))?;
    let override_of = |part: &str| {
        ct_doc
            .descendants()
            .find(|n| {
                n.has_tag_name("Override")
                    && n.attribute("PartName").map(|p| p.trim_start_matches('/')) == Some(part)
            })
            .and_then(|n| n.attribute("ContentType"))
            .map(str::to_string)
    };
    let defaults: Vec<(String, String)> = ct_doc
        .descendants()
        .filter(|n| n.has_tag_name("Default"))
        .filter_map(|n| {
            Some((
                n.attribute("Extension")?.to_ascii_lowercase(),
                n.attribute("ContentType")?.to_string(),
            ))
        })
        .collect();

    // 页面：正文最后的 sectPr
    let xml = pkg.get_str(&main)?;
    let tree = crate::outline::parse(&xml)?;
    let body = tree
        .descendants()
        .find(|n| w_is(n, "body"))
        .ok_or_else(|| bad("模板里没有正文"))?;
    let sect = body.children().rfind(|c| w_is(c, "sectPr"));
    let (mut pw, mut ph, mut landscape) = (11906u32, 16838u32, false);
    let mut margins = [1440u32, 1247, 1440, 1247];
    let mut gutter = 0u32;
    let mut sect_rest = String::new();
    let mut sect_refs = Vec::new();
    if let Some(s) = sect {
        for c in s.children().filter(|c| c.is_element()) {
            let name = c.tag_name().name();
            if c.tag_name().namespace() != Some(NS_W) {
                continue;
            }
            match name {
                "headerReference" | "footerReference" => {
                    let kind = wattr(c, "type").unwrap_or("default").to_string();
                    if let Some(t) = c
                        .attribute((NS_R, "id"))
                        .and_then(|id| main_rels.iter().find(|r| r.0 == id))
                        .map(|r| part_target(&main, &r.2))
                    {
                        sect_refs.push((name.to_string(), kind, t));
                    }
                }
                "pgSz" => {
                    pw = wattr(c, "w").and_then(|v| v.parse().ok()).unwrap_or(pw);
                    ph = wattr(c, "h").and_then(|v| v.parse().ok()).unwrap_or(ph);
                    landscape = wattr(c, "orient") == Some("landscape");
                    sect_rest.push_str(&format!(
                        r#"<w:pgSz w:w="{pw}" w:h="{ph}"{}/>"#,
                        if landscape {
                            r#" w:orient="landscape""#
                        } else {
                            ""
                        }
                    ));
                }
                "pgMar" => {
                    let g = |k: &str, d: u32| {
                        wattr(c, k)
                            .and_then(|v| v.parse::<i64>().ok())
                            .map(|v| v.unsigned_abs() as u32)
                            .unwrap_or(d)
                    };
                    margins = [
                        g("top", 1440),
                        g("right", 1247),
                        g("bottom", 1440),
                        g("left", 1247),
                    ];
                    gutter = g("gutter", 0);
                    sect_rest.push_str(&format!(
                        r#"<w:pgMar w:top="{}" w:right="{}" w:bottom="{}" w:left="{}" w:header="{}" w:footer="{}" w:gutter="{gutter}"/>"#,
                        margins[0],
                        margins[1],
                        margins[2],
                        margins[3],
                        g("header", 851),
                        g("footer", 992)
                    ));
                }
                // 只带这几样，别的（打印机设置、表单保护……）不要
                "pgNumType" | "cols" | "vAlign" | "titlePg" | "textDirection" | "docGrid" => {
                    let attrs: String = c
                        .attributes()
                        .filter(|a| a.namespace() == Some(NS_W))
                        .map(|a| format!(r#" w:{}="{}""#, a.name(), escape_attr(a.value())))
                        .collect();
                    if name == "cols" {
                        // 分栏的 w:col 子元素不要：只留栏数和间距
                        sect_rest.push_str(&format!("<w:cols{attrs}/>"));
                    } else {
                        sect_rest.push_str(&format!("<w:{name}{attrs}/>"));
                    }
                }
                _ => {}
            }
        }
    }
    let text_width = pw
        .saturating_sub(margins[1] + margins[3] + gutter)
        .max(1440);

    // 样式：按名字对上，没有的用素净补
    let styles_part = target_of("styles").unwrap_or_else(|| "word/styles.xml".into());
    let mut styles = pkg
        .get_str(&styles_part)
        .map_err(|_| bad("模板里没有样式（styles.xml）"))?;
    let st = crate::outline::parse(&styles).map_err(|e| e.in_part(&styles_part))?;
    let mut by_name: HashMap<(String, String), String> = HashMap::new();
    let mut taken: Vec<String> = Vec::new();
    let mut default_para = None;
    for s in st.descendants().filter(|n| w_is(n, "style")) {
        let kind = wattr(s, "type").unwrap_or("paragraph").to_string();
        let Some(id) = wattr(s, "styleId") else {
            continue;
        };
        taken.push(id.to_string());
        if kind == "paragraph" && matches!(wattr(s, "default"), Some("1" | "true" | "on")) {
            default_para = Some(id.to_string());
        }
        if let Some(name) = s
            .children()
            .find(|c| w_is(c, "name"))
            .and_then(|n| wattr(n, "val"))
        {
            by_name
                .entry((kind, name.to_lowercase()))
                .or_insert_with(|| id.to_string());
        }
    }
    drop(st);
    let mut ids = HashMap::new();
    let mut added = String::new();
    let normal_id = default_para
        .clone()
        .or_else(|| by_name.get(&("paragraph".into(), "normal".into())).cloned());
    let normal = normal_id.clone().unwrap_or_else(|| "Normal".into());
    for k in ALL_K.iter().chain([&K::TableText]) {
        let (kind, name, our) = k.spec();
        if let Some(id) = by_name.get(&(kind.to_string(), name.to_lowercase())) {
            ids.insert(*k, id.clone());
            continue;
        }
        if *k == K::Normal && normal_id.is_some() {
            ids.insert(*k, normal.clone());
            continue;
        }
        let mut id = our.clone();
        while taken.contains(&id) {
            id = format!("EW{id}");
        }
        taken.push(id.clone());
        // 模板没有默认段落样式时，Normal 也补上（它自己带 w:default）
        added.push_str(&define(*k, &id, &normal, look, pal, text_width));
        ids.insert(*k, id);
    }
    let at = styles
        .rfind("</w:styles>")
        .ok_or_else(|| Error::damaged("styles.xml 没有结尾").in_part(&styles_part))?;
    styles.insert_str(at, &added);

    // 编号：模板的留着，引擎的编号接在后面
    let numbering = target_of("numbering").and_then(|p| pkg.get_str(&p).ok());
    let mut num_base = (0u32, 0u32);
    if let Some(n) = &numbering {
        let d = crate::outline::parse(n).map_err(|e| e.in_part("word/numbering.xml"))?;
        for a in d.descendants().filter(|x| w_is(x, "abstractNum")) {
            if let Some(v) = wattr(a, "abstractNumId").and_then(|v| v.parse::<u32>().ok()) {
                num_base.0 = num_base.0.max(v + 1);
            }
        }
        for a in d.descendants().filter(|x| w_is(x, "num")) {
            if let Some(v) = wattr(a, "numId").and_then(|v| v.parse::<u32>().ok()) {
                num_base.1 = num_base.1.max(v);
            }
        }
    }

    // 主题、字体表、页眉页脚（连同它们的关系和图）
    let mut parts = Vec::new();
    let mut rels = Vec::new();
    for kind in ["theme", "fontTable"] {
        if let Some(p) = target_of(kind)
            && let Some(b) = pkg.get(&p)
        {
            parts.push((p.clone(), b.to_vec(), override_of(&p)));
            rels.push((
                if kind == "theme" {
                    "theme"
                } else {
                    "fontTable"
                },
                p,
            ));
        }
    }
    let mut copied: Vec<String> = Vec::new();
    for (_, _, part) in &sect_refs {
        if copied.contains(part) {
            continue;
        }
        copied.push(part.clone());
        let Some(b) = pkg.get(part) else { continue };
        parts.push((part.clone(), b.to_vec(), override_of(part)));
        let rp = rels_path(part);
        if let Some(rb) = pkg.get(&rp) {
            parts.push((rp.clone(), rb.to_vec(), None));
            for r in relationships(pkg, &rp) {
                if r.3 == "External" {
                    continue;
                }
                let t = part_target(part, &r.2);
                if !copied.contains(&t)
                    && let Some(tb) = pkg.get(&t)
                {
                    copied.push(t.clone());
                    parts.push((t.clone(), tb.to_vec(), override_of(&t)));
                }
            }
        }
    }

    // settings
    let mut settings = Settings::default();
    if let Some(p) = target_of("settings")
        && let Ok(sx) = pkg.get_str(&p)
        && let Ok(sd) = roxmltree::Document::parse(&sx)
    {
        for c in sd.root_element().children().filter(|c| c.is_element()) {
            let s = Some(source(&sx, c).to_string());
            match c.tag_name().name() {
                "defaultTabStop" => settings.tab_stop = s,
                "evenAndOddHeaders" => settings.even_odd = s,
                "characterSpacingControl" => settings.char_spacing = s,
                "compat" => settings.compat = s,
                _ => {}
            }
        }
    }

    let page = PageInfo {
        width_cm: twips_to_cm(pw),
        height_cm: twips_to_cm(ph),
        landscape,
        margins_cm: margins.map(twips_to_cm),
        from_template: true,
        header: sect_refs.iter().any(|r| r.0 == "headerReference"),
        page_numbers: false,
        toc: look.toc,
    };
    Ok(FromTemplate {
        styles,
        ids: Ids(ids),
        numbering,
        num_base,
        parts,
        rels,
        sect_rest,
        sect_refs,
        settings,
        text_width,
        page,
        defaults,
    })
}

// ---------- 写正文 ----------

/// 写出时记下的「读回来应该是什么样」
#[derive(Clone, Debug, PartialEq)]
struct Want {
    plain: String,
    /// 标题级别；不是标题的段不比（模板的「标题」「目录标题」样式可能带大纲级别）
    heading: Option<u8>,
    list: Option<ListKind>,
}

/// 行内的格式（一层层叠上去）
#[derive(Clone, Default)]
struct Marks {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    code: bool,
    sup: bool,
    sub: bool,
    highlight: Option<String>,
    color: Option<String>,
    /// 在链接里：用链接的字符样式，里面不能再有链接
    link: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Doc,
    Notes,
}

/// 读回来的公式应该是什么样（正文里的；脚注里的 `math::list` 不列，另记在 `want_note_math`）
#[derive(Clone, Debug)]
struct WantMath {
    /// `math::compile` 读回的规范写法
    latex: String,
    display: bool,
    number: Option<String>,
}

#[derive(Default)]
struct PPr<'a> {
    keep_next: bool,
    num: Option<(u32, u8)>,
    border_bottom: Option<&'a str>,
    shd: Option<String>,
    tabs: Option<String>,
    spacing: Option<&'a str>,
    ind: Option<String>,
    jc: Option<&'a str>,
}

/// 写进包里的一张图：位图部件，原图是 SVG 的另有矢量部件（都相对 `word/`）
struct MediaFile {
    image: Prepared,
    raster: String,
    svg: Option<String>,
}

/// 读回来的图应该是什么样
struct WantPicture {
    src: String,
    /// 框的大小（EMU）
    size: (i64, i64),
    alt: Option<String>,
}

struct Writer<'a> {
    equation_fields: bool,
    equation_labels: BTreeMap<String, (String, String)>,
    equation_counter: i64,
    look: &'a Look,
    lang: Lang,
    pal: Palette,
    ids: Ids,
    media: &'a BTreeMap<String, Vec<u8>>,
    text_width: u32,
    part: Part,
    /// 两个部件的关系：(Id, 类型, 目标, 外部)
    rels: [Vec<(String, String, String, bool)>; 2],
    cancel: &'a Cancel,
    /// src → 处理好的图和包里的文件名
    media_files: BTreeMap<String, MediaFile>,
    /// 正文、脚注里的图，按先后：核对用
    want_pictures: [Vec<WantPicture>; 2],
    /// 图片转了什么
    picture_notes: Vec<String>,
    bookmark_id: u32,
    shape_id: u32,
    bookmarks: Vec<String>,
    refs: Vec<String>,
    /// 目录要列的标题：(级别, 字, 书签)
    toc_entries: Vec<(u8, String, String)>,
    toc_seen: usize,
    lists_xml: (String, String),
    num_base: (u32, u32),
    lists: u32,
    notes: Vec<String>,
    want: Vec<Want>,
    want_notes: Vec<String>,
    tables: usize,
    pictures: usize,
    headings: usize,
    formulas: usize,
    want_math: Vec<WantMath>,
    /// 脚注里的公式（读回的规范写法），按先后
    want_note_math: Vec<String>,
}

const MATH_NS: omml_write::Ns = omml_write::Ns {
    m: "m",
    w: "w",
    declare_m: false,
};

impl<'a> Writer<'a> {
    /// LaTeX → 写成公式的树；记个数，正文里的记下读回来应是什么样
    fn formula(
        &mut self,
        latex: &str,
        display: bool,
        number: Option<&str>,
    ) -> Result<math::Written> {
        let w = math::compile(latex)?;
        self.formulas += 1;
        if self.part == Part::Doc {
            self.want_math.push(WantMath {
                latex: w.latex.clone(),
                display,
                // 写在公式里的 `\tag` 读回来就是编号
                number: number
                    .map(str::to_string)
                    .or_else(|| display.then(|| math::tag_of(&w.latex)).flatten()),
            });
        } else {
            self.want_note_math.push(w.latex.clone());
        }
        Ok(w)
    }

    /// LaTeX 加编号写成独立公式（编号在公式里）；记个数和读回来应是什么样
    fn formula_numbered(&mut self, latex: &str, number: &str) -> Result<math::Written> {
        let w = math::compile_numbered(latex, number)?;
        self.formulas += 1;
        if self.part == Part::Doc {
            self.want_math.push(WantMath {
                latex: w.latex.clone(),
                display: true,
                number: Some(number.to_string()),
            });
        }
        Ok(w)
    }

    /// 独立公式一段（`m:oMathPara`）：带编号的写成 Word 自己的编号（公式里 `#` 后面，`math::tag_latex`）
    fn math_block(&mut self, latex: &str, number: Option<&str>) -> Result<String> {
        let number = number.map(str::trim).filter(|n| !n.is_empty());
        if let Some(n) = number {
            if !crate::equation_numbers::number_re().is_match(n) {
                return Err(bad(format!(
                    "公式编号「{n}」写法不对：写成「(3.1)」这样括号里的数字"
                )));
            }
            if latex.contains(r"\tag") {
                return Err(bad("公式写了 number，LaTeX 里就不要再写 \\tag"));
            }
        }
        let number = number.map(clean);
        let w = match &number {
            Some(n) => self.formula_numbered(latex, n)?,
            None => self.formula(latex, true, None)?,
        };
        let mut xml = omml_write::omath_para(&w.row, &MATH_NS);
        if self.equation_fields
            && let Some(n) = &number
        {
            let value = math_edit::seq_value(n).map_err(bad)?;
            if n.chars().filter(|c| c.is_ascii_digit()).count() != value.to_string().len() {
                return Err(bad(
                    "Markdown 域编号只支持单级正整数，按章请用 word_math_edit",
                ));
            }
            let mut native =
                omml_write::seq_xml("m", "w", n, value != self.equation_counter + 1, "Equation");
            self.equation_counter = value;
            if let Some((_, label)) = latex.split_once(r"\label{") {
                let key = label.split('}').next().unwrap_or("");
                let name = self
                    .equation_labels
                    .get(key)
                    .ok_or_else(|| bad("读不到公式标签"))?
                    .0
                    .clone();
                native = self.next_bookmark(&name, &native)?;
            }
            let range = omml_write::tag_range(&xml, "m").ok_or_else(|| bad("找不到公式编号"))?;
            xml.replace_range(range, &native);
        }
        let ind = Some(math_edit::zero_ind("w"));
        Ok(self.para(
            K::Normal,
            PPr {
                ind,
                ..PPr::default()
            },
            &xml,
            Self::wanted(""),
        ))
    }

    fn rel(&mut self, kind: &str, target: &str, external: bool) -> String {
        let list = &mut self.rels[self.part as usize];
        if let Some(r) = list
            .iter()
            .find(|r| r.1 == kind && r.2 == target && r.3 == external)
        {
            return r.0.clone();
        }
        let id = format!("rId{}", list.len() + 1);
        list.push((id.clone(), kind.to_string(), target.to_string(), external));
        id
    }

    fn next_bookmark(&mut self, name: &str, inner: &str) -> Result<String> {
        let name = bookmark_name(name);
        if self.bookmarks.contains(&name) {
            return Err(bad(format!("书签「{name}」重复了")));
        }
        self.bookmarks.push(name.clone());
        self.bookmark_id += 1;
        Ok(format!(
            r#"<w:bookmarkStart w:id="{id}" w:name="{n}"/>{inner}<w:bookmarkEnd w:id="{id}"/>"#,
            id = self.bookmark_id,
            n = escape_attr(&name)
        ))
    }

    fn rpr(&self, m: &Marks) -> Result<String> {
        let mut s = String::new();
        if m.link {
            let _ = write!(
                s,
                r#"<w:rStyle w:val="{}"/>"#,
                escape_attr(self.ids.get(K::Link))
            );
            if m.code {
                s.push_str(&rfonts(
                    &self.look.fonts.code,
                    &self.look.fonts.body.east_asia,
                ));
            }
        } else if m.code {
            let _ = write!(
                s,
                r#"<w:rStyle w:val="{}"/>"#,
                escape_attr(self.ids.get(K::CodeChar))
            );
        }
        if m.bold {
            s.push_str("<w:b/><w:bCs/>");
        }
        if m.italic {
            s.push_str("<w:i/><w:iCs/>");
        }
        if m.strike {
            s.push_str("<w:strike/>");
        }
        if let Some(c) = &m.color {
            let _ = write!(s, r#"<w:color w:val="{}"/>"#, hex(c)?);
        }
        let mut shd = None;
        // 高亮：#RRGGBB、Look 里的名字、Word 的颜色名；别的名字当黄色（模型随手写的名字不算错）
        if let Some(h) = &m.highlight {
            if h.trim_start().starts_with('#') {
                shd = Some(hex(h)?);
            } else if let Some(c) = self.pal.highlights.get(h) {
                shd = Some(c.clone());
            } else {
                let w = WORD_HIGHLIGHTS
                    .iter()
                    .find(|w| w.eq_ignore_ascii_case(h))
                    .unwrap_or(&"yellow");
                let _ = write!(s, r#"<w:highlight w:val="{w}"/>"#);
            }
        }
        if m.underline && !m.link {
            let _ = write!(s, r#"<w:u w:val="single" w:color="{}"/>"#, self.pal.accent);
        }
        if let Some(c) = shd {
            let _ = write!(s, r#"<w:shd w:val="clear" w:color="auto" w:fill="{c}"/>"#);
        }
        if m.sup {
            s.push_str(r#"<w:vertAlign w:val="superscript"/>"#);
        } else if m.sub {
            s.push_str(r#"<w:vertAlign w:val="subscript"/>"#);
        }
        Ok(s)
    }

    /// 行内 → (XML, 读回来的纯文字)
    fn inlines(&mut self, list: &[Inline], base: &Marks) -> Result<(String, String)> {
        let mut xml = String::new();
        let mut plain = String::new();
        for i in list {
            match i {
                Inline::Text {
                    text,
                    bold,
                    italic,
                    underline,
                    strike,
                    code,
                    sup,
                    sub,
                    highlight,
                    color,
                } => {
                    let m = Marks {
                        bold: base.bold || *bold,
                        italic: base.italic || *italic,
                        underline: base.underline || *underline,
                        strike: base.strike || *strike,
                        code: base.code || *code,
                        sup: base.sup || *sup,
                        sub: base.sub || *sub,
                        highlight: highlight.clone().or_else(|| base.highlight.clone()),
                        color: color.clone().or_else(|| base.color.clone()),
                        link: base.link,
                    };
                    let t = clean(text);
                    let rpr = self.rpr(&m)?;
                    if self.equation_fields && !m.code && t.contains(r"\ref{") {
                        let mut rest = t.as_str();
                        while let Some((lead, key)) = rest.split_once(r"\ref{") {
                            let (label, tail) =
                                key.split_once('}').ok_or_else(|| bad("公式引用缺右括号"))?;
                            let (name, number) = self
                                .equation_labels
                                .get(label)
                                .ok_or_else(|| bad(format!("没有公式标签「{label}」")))?;
                            self.refs.push(name.clone());
                            xml.push_str(&run(lead, &rpr));
                            plain.push_str(lead);
                            xml.push_str(&crate::fields::field_with_cache(
                                "w",
                                &rpr,
                                &crate::fields::ref_code(name, None, false, true),
                                number,
                                true,
                            ));
                            rest = tail;
                        }
                        xml.push_str(&run(rest, &rpr));
                        plain.push_str(rest);
                    } else {
                        xml.push_str(&run(&t, &rpr));
                        plain.push_str(&t);
                    }
                }
                Inline::Link { url, inlines } => {
                    let u = url.trim();
                    let lower = u.to_ascii_lowercase();
                    if !(lower.starts_with("http://")
                        || lower.starts_with("https://")
                        || lower.starts_with("mailto:"))
                    {
                        return Err(bad(format!(
                            "链接「{}」不是 http、https 或 mailto",
                            u.chars().take(60).collect::<String>()
                        )));
                    }
                    if base.link {
                        let (x, p) = self.inlines(inlines, base)?;
                        xml.push_str(&x);
                        plain.push_str(&p);
                        continue;
                    }
                    let id = self.rel("hyperlink", u, true);
                    let m = Marks {
                        link: true,
                        ..base.clone()
                    };
                    let (x, p) = self.inlines(inlines, &m)?;
                    let _ = write!(
                        xml,
                        r#"<w:hyperlink r:id="{id}" w:history="1">{x}</w:hyperlink>"#
                    );
                    plain.push_str(&p);
                }
                Inline::Ref { to, inlines } => {
                    if base.link {
                        let (x, p) = self.inlines(inlines, base)?;
                        xml.push_str(&x);
                        plain.push_str(&p);
                        continue;
                    }
                    let anchor = bookmark_name(to);
                    self.refs.push(anchor.clone());
                    let m = Marks {
                        link: true,
                        ..base.clone()
                    };
                    let (x, p) = self.inlines(inlines, &m)?;
                    let _ = write!(
                        xml,
                        r#"<w:hyperlink w:anchor="{}" w:history="1">{x}</w:hyperlink>"#,
                        escape_attr(&anchor)
                    );
                    plain.push_str(&p);
                }
                Inline::Bookmark { name } => xml.push_str(&self.next_bookmark(name, "")?),
                Inline::Footnote { inlines } => {
                    if self.part == Part::Notes {
                        return Err(bad("脚注里不能再有脚注"));
                    }
                    let id = self.footnote(inlines)?;
                    let _ = write!(
                        xml,
                        r#"<w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:footnoteReference w:id="{id}"/></w:r>"#,
                        escape_attr(self.ids.get(K::FnRef))
                    );
                }
                Inline::Picture {
                    src,
                    width_pt,
                    height_pt,
                } => xml.push_str(&self.drawing(src, *width_pt, *height_pt, None)?),
                Inline::Math { latex } => {
                    let w = self.formula(latex, false, None)?;
                    xml.push_str(&omml_write::omath(&w.row, &MATH_NS));
                }
            }
        }
        Ok((xml, plain))
    }

    fn footnote(&mut self, list: &[Inline]) -> Result<usize> {
        let id = self.notes.len() + 1;
        self.part = Part::Notes;
        let r = self.inlines(list, &Marks::default());
        self.part = Part::Doc;
        let (inner, plain) = r?;
        self.notes.push(format!(
            r#"<w:footnote w:id="{id}"><w:p><w:pPr><w:pStyle w:val="{}"/></w:pPr><w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> </w:t></w:r>{inner}</w:p></w:footnote>"#,
            escape_attr(self.ids.get(K::FnText)),
            escape_attr(self.ids.get(K::FnRef))
        ));
        self.want_notes.push(format!(" {plain}"));
        Ok(id)
    }

    fn drawing(&mut self, src: &str, w: f64, h: f64, alt: Option<&str>) -> Result<String> {
        if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            return Err(bad(format!("图片「{src}」的宽高要是正数（磅）")));
        }
        if !self.media_files.contains_key(src) {
            let bytes = self
                .media
                .get(src)
                .ok_or_else(|| bad(format!("图片「{src}」没有交来")))?;
            let image = images::incoming::prepare(src, bytes, MAX_PICTURE, self.cancel).map_err(
                |e| match e {
                    Error::BadImage(why) => bad(why),
                    e => e,
                },
            )?;
            let stem = format!("media/ew-image{}", self.media_files.len() + 1);
            for note in &image.notes {
                if !self.picture_notes.contains(note) {
                    self.picture_notes.push(note.clone());
                }
            }
            self.media_files.insert(
                src.to_string(),
                MediaFile {
                    raster: format!("{stem}.{}", image.raster.extension()),
                    svg: image.svg.as_ref().map(|_| format!("{stem}.svg")),
                    image,
                },
            );
        }
        let file = &self.media_files[src];
        let (raster, svg) = (file.raster.clone(), file.svg.clone());
        let rid = self.rel("image", &raster, false);
        let svg = svg.map(|f| self.rel("image", &f, false));
        let blip = images::incoming::blip("a", "r", "", &rid, svg.as_deref());
        let max_w = self.text_width as f64 / 20.0;
        let (w, h) = if w > max_w {
            (max_w, h * max_w / w)
        } else {
            (w, h)
        };
        let (cx, cy) = (
            (w * EMU_PER_PT).round() as i64,
            (h * EMU_PER_PT).round() as i64,
        );
        self.shape_id += 1;
        self.pictures += 1;
        let n = self.shape_id;
        self.want_pictures[self.part as usize].push(WantPicture {
            src: src.to_string(),
            size: (cx, cy),
            alt: alt
                .map(|a| clean(a).trim().to_string())
                .filter(|a| !a.is_empty()),
        });
        let descr = alt
            .map(|a| format!(r#" descr="{}""#, escape_attr(&clean(a))))
            .unwrap_or_default();
        let name = self.lang.picture();
        Ok(format!(
            r#"<w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:docPr id="{n}" name="{name} {n}"{descr}/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{n}" name="{name} {n}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill>{blip}<a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
        ))
    }

    /// 一个正文段落；记下读回来应该是什么样
    fn para(&mut self, style: K, ppr: PPr, inner: &str, want: Want) -> String {
        let mut p = format!(
            r#"<w:pStyle w:val="{}"/>"#,
            escape_attr(self.ids.get(style))
        );
        if ppr.keep_next {
            p.push_str("<w:keepNext/>");
        }
        if let Some((num, lvl)) = ppr.num {
            let _ = write!(
                p,
                r#"<w:numPr><w:ilvl w:val="{lvl}"/><w:numId w:val="{num}"/></w:numPr>"#
            );
        }
        if let Some(c) = ppr.border_bottom {
            let _ = write!(
                p,
                r#"<w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="{c}"/></w:pBdr>"#
            );
        }
        if let Some(c) = ppr.shd {
            let _ = write!(p, r#"<w:shd w:val="clear" w:color="auto" w:fill="{c}"/>"#);
        }
        if let Some(t) = ppr.tabs {
            p.push_str(&t);
        }
        if let Some(s) = ppr.spacing {
            p.push_str(s);
        }
        if let Some(i) = ppr.ind {
            p.push_str(&i);
        }
        if let Some(j) = ppr.jc {
            let _ = write!(p, r#"<w:jc w:val="{j}"/>"#);
        }
        if self.part == Part::Doc {
            self.want.push(want);
        }
        format!("<w:p><w:pPr>{p}</w:pPr>{inner}</w:p>")
    }

    fn wanted(plain: impl Into<String>) -> Want {
        Want {
            plain: plain.into(),
            heading: None,
            list: None,
        }
    }

    fn align(a: Option<Align>) -> Option<&'static str> {
        match a? {
            Align::Left => None,
            Align::Center => Some("center"),
            Align::Right => Some("right"),
            Align::Justify => Some("both"),
        }
    }

    /// 目录：目录标题 + 目录域，域的结果先写好各标题（跳到标题的书签）
    fn toc(&mut self, title: Option<&str>) -> String {
        let mut out = String::new();
        let t = clean(title.unwrap_or(self.lang.contents()));
        out.push_str(&self.para(
            K::TocHeading,
            PPr::default(),
            &run(&t, ""),
            Self::wanted(t.clone()),
        ));
        let begin = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" \h \z \u </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#;
        let end = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
        let entries = self.toc_entries.clone();
        if entries.is_empty() {
            let text = self.lang.no_headings();
            let inner = format!("{begin}{}{end}", run(text, ""));
            out.push_str(&self.para(K::Toc(1), PPr::default(), &inner, Self::wanted(text)));
            return out;
        }
        let last = entries.len() - 1;
        for (i, (level, text, mark)) in entries.into_iter().enumerate() {
            let link = format!(
                r#"<w:hyperlink w:anchor="{}" w:history="1">{}</w:hyperlink>"#,
                escape_attr(&mark),
                run(&text, "")
            );
            let inner = format!(
                "{}{link}{}",
                if i == 0 { begin } else { "" },
                if i == last { end } else { "" }
            );
            out.push_str(&self.para(K::Toc(level), PPr::default(), &inner, Self::wanted(text)));
        }
        out
    }

    fn list(&mut self, ordered: bool, start: Option<u32>, items: &[ListItem]) -> Result<String> {
        if let Some(i) = items.iter().find(|i| i.level > 8) {
            return Err(bad(format!(
                "列表最多 9 层（level 0–8），这里写了 {}",
                i.level
            )));
        }
        let level_ordered: Vec<bool> = (0..9u8)
            .map(|l| {
                items
                    .iter()
                    .find(|i| i.level == l && i.done.is_none())
                    .map(|i| i.ordered.unwrap_or(ordered))
                    .unwrap_or(ordered)
            })
            .collect();
        let numbered = items.iter().any(|i| i.done.is_none());
        let mut num = 0;
        if numbered {
            let abs = self.num_base.0 + self.lists;
            num = self.num_base.1 + self.lists + 1;
            self.lists += 1;
            let mut lv = String::new();
            for (l, ord) in level_ordered.iter().enumerate() {
                // 有序的每层都是「1.」：和 App 页面上（HTML 的有序列表）看到的一样
                let (fmt, text) = if *ord {
                    ("decimal", format!("%{}.", l + 1))
                } else {
                    ("bullet", ["•", "◦", "▪"][l % 3].to_string())
                };
                let s = if l == 0 { start.unwrap_or(1).max(1) } else { 1 };
                let _ = write!(
                    lv,
                    r#"<w:lvl w:ilvl="{l}"><w:start w:val="{s}"/><w:numFmt w:val="{fmt}"/><w:lvlText w:val="{text}"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="{}" w:hanging="420"/></w:pPr></w:lvl>"#,
                    420 * (l + 1)
                );
            }
            let _ = write!(
                self.lists_xml.0,
                r#"<w:abstractNum w:abstractNumId="{abs}"><w:multiLevelType w:val="hybridMultilevel"/>{lv}</w:abstractNum>"#
            );
            let _ = write!(
                self.lists_xml.1,
                r#"<w:num w:numId="{num}"><w:abstractNumId w:val="{abs}"/></w:num>"#
            );
        }
        let kind = if level_ordered[0] {
            ListKind::Number
        } else {
            ListKind::Bullet
        };
        let mut out = String::new();
        for item in items {
            let (mut inner, mut plain) = self.inlines(&item.inlines, &Marks::default())?;
            let ppr = match item.done {
                Some(done) => {
                    let mark = if done { "☑ " } else { "☐ " };
                    inner = format!("{}{inner}", run(mark, ""));
                    plain = format!("{mark}{plain}");
                    PPr {
                        ind: Some(format!(
                            r#"<w:ind w:left="{}"/>"#,
                            420 * (item.level as u32 + 1)
                        )),
                        ..PPr::default()
                    }
                }
                None => PPr {
                    num: Some((num, item.level)),
                    ..PPr::default()
                },
            };
            let want = Want {
                plain,
                heading: None,
                list: item.done.is_none().then_some(kind),
            };
            out.push_str(&self.para(K::List, ppr, &inner, want));
        }
        Ok(out)
    }

    fn table(&mut self, head: Option<&Vec<Vec<Inline>>>, rows: &[neutral::Row]) -> Result<String> {
        let cols = rows
            .iter()
            .map(|r| r.cells.len())
            .chain(head.map(|h| h.len()))
            .max()
            .unwrap_or(1)
            .max(1);
        let w = self.text_width as usize / cols;
        let mut t = format!(
            r#"<w:tbl><w:tblPr><w:tblStyle w:val="{}"/><w:tblW w:w="5000" w:type="pct"/><w:tblLook w:val="04A0" w:firstRow="1" w:lastRow="0" w:firstColumn="0" w:lastColumn="0" w:noHBand="0" w:noVBand="1"/></w:tblPr><w:tblGrid>{}</w:tblGrid>"#,
            escape_attr(self.ids.get(K::Table)),
            (0..cols)
                .map(|_| format!(r#"<w:gridCol w:w="{w}"/>"#))
                .collect::<String>()
        );
        let row = |me: &mut Self,
                   cells: &[Vec<Inline>],
                   header: bool,
                   bookmark: Option<&str>|
         -> Result<String> {
            let mut r = format!(
                "<w:tr><w:trPr>{}</w:trPr>",
                if header {
                    "<w:tblHeader/>"
                } else {
                    "<w:cantSplit/>"
                }
            );
            let base = Marks {
                bold: header,
                ..Marks::default()
            };
            for c in 0..cols {
                let (mut inner, plain) = match cells.get(c) {
                    Some(i) => me.inlines(i, &base)?,
                    None => (String::new(), String::new()),
                };
                if c == 0
                    && let Some(b) = bookmark
                {
                    inner = me.next_bookmark(b, &inner)?;
                }
                let p = me.para(K::TableText, PPr::default(), &inner, Self::wanted(plain));
                let _ = write!(
                    r,
                    r#"<w:tc><w:tcPr><w:tcW w:w="{w}" w:type="dxa"/></w:tcPr>{p}</w:tc>"#
                );
            }
            r.push_str("</w:tr>");
            Ok(r)
        };
        if let Some(h) = head {
            t.push_str(&row(self, h, true, None)?);
        }
        for r in rows {
            t.push_str(&row(self, &r.cells, false, r.bookmark.as_deref())?);
        }
        t.push_str("</w:tbl>");
        self.tables += 1;
        Ok(t)
    }

    fn block(&mut self, b: &Block) -> Result<String> {
        Ok(match b {
            Block::Heading {
                level,
                inlines,
                bookmark,
            } => {
                if !(1..=6).contains(level) {
                    return Err(bad(format!("标题级别要在 1–6，这里写了 {level}")));
                }
                let (mut inner, plain) = self.inlines(inlines, &Marks::default())?;
                if *level <= 3 && !self.toc_entries.is_empty() {
                    let mark = self.toc_entries[self.toc_seen].2.clone();
                    self.toc_seen += 1;
                    inner = self.next_bookmark(&mark, &inner)?;
                }
                if let Some(bm) = bookmark {
                    inner = self.next_bookmark(bm, &inner)?;
                }
                self.headings += 1;
                self.para(
                    K::H(*level),
                    PPr::default(),
                    &inner,
                    Want {
                        plain,
                        heading: Some(*level),
                        list: None,
                    },
                )
            }
            Block::Para {
                inlines,
                align,
                bookmark,
            } => {
                let (mut inner, plain) = self.inlines(inlines, &Marks::default())?;
                if let Some(bm) = bookmark {
                    inner = self.next_bookmark(bm, &inner)?;
                }
                let ppr = PPr {
                    jc: Self::align(*align),
                    ..PPr::default()
                };
                self.para(K::Normal, ppr, &inner, Self::wanted(plain))
            }
            Block::List {
                ordered,
                start,
                items,
            } => self.list(*ordered, *start, items)?,
            Block::Quote {
                inlines,
                label,
                tint,
            } => {
                let (mut inner, mut plain) = self.inlines(inlines, &Marks::default())?;
                if let Some(l) = label.as_deref().map(clean).filter(|l| !l.is_empty()) {
                    inner = format!("{}{}{inner}", run(&l, "<w:b/><w:bCs/>"), run("　", ""));
                    plain = format!("{l}　{plain}");
                }
                // 底色：#RRGGBB、Look 里的名字；别的名字用代码的浅底
                let shd = match tint {
                    Some(t) if t.trim_start().starts_with('#') => Some(hex(t)?),
                    Some(t) => Some(
                        self.pal
                            .tints
                            .get(t)
                            .cloned()
                            .unwrap_or_else(|| self.pal.code.clone()),
                    ),
                    None => None,
                };
                let ppr = PPr {
                    shd,
                    ..PPr::default()
                };
                self.para(K::Quote, ppr, &inner, Self::wanted(plain))
            }
            Block::Code { lines, .. } => {
                let lines: Vec<String> = if lines.is_empty() {
                    vec![String::new()]
                } else {
                    lines.iter().map(|l| clean(l).replace('\n', " ")).collect()
                };
                let mut out = String::new();
                for l in lines {
                    let inner = run(&l, "");
                    out.push_str(&self.para(K::Code, PPr::default(), &inner, Self::wanted(l)));
                }
                out
            }
            Block::Table { head, rows } => self.table(head.as_ref(), rows)?,
            Block::Picture {
                src,
                width_pt,
                height_pt,
                caption,
                alt,
            } => {
                let d = self.drawing(src, *width_pt, *height_pt, alt.as_deref())?;
                let mut out = self.para(
                    K::Normal,
                    PPr {
                        keep_next: caption.is_some(),
                        spacing: Some(r#"<w:spacing w:before="120" w:after="120"/>"#),
                        jc: Some("center"),
                        ..PPr::default()
                    },
                    &d,
                    Self::wanted(""),
                );
                if let Some(c) = caption {
                    let c = clean(c);
                    out.push_str(&self.para(
                        K::Caption,
                        PPr::default(),
                        &run(&c, ""),
                        Self::wanted(c.clone()),
                    ));
                }
                out
            }
            Block::Note { inlines } => {
                let (inner, plain) = self.inlines(inlines, &Marks::default())?;
                self.para(K::Note, PPr::default(), &inner, Self::wanted(plain))
            }
            Block::Rule => {
                let line = self.pal.line.clone();
                self.para(
                    K::Normal,
                    PPr {
                        border_bottom: Some(&line),
                        ..PPr::default()
                    },
                    "",
                    Self::wanted(""),
                )
            }
            Block::Toc { title } => self.toc(title.as_deref()),
            Block::PageBreak => self.para(
                K::Normal,
                PPr::default(),
                r#"<w:r><w:br w:type="page"/></w:r>"#,
                Self::wanted("\n"),
            ),
            Block::Math { latex, number } => self.math_block(latex, number.as_deref())?,
        })
    }
}

fn header_part(tag: &str, style: &str, inner: &str) -> String {
    format!(
        r#"{DECL}<w:{tag} {NS}><w:p><w:pPr><w:pStyle w:val="{}"/></w:pPr>{inner}</w:p></w:{tag}>"#,
        escape_attr(style)
    )
}

/// 中性文档 → .docx 的字节
pub fn docx(doc: &Doc, opts: &Options) -> Result<Created> {
    docx_cancellable(doc, opts, &Cancel::new())
}

/// 同 [`docx`]，逐块查 `cancel`（工具包用）：取消了报 `Cancelled`，不交文件
pub fn docx_cancellable(doc: &Doc, opts: &Options, cancel: &Cancel) -> Result<Created> {
    docx_with_equations(doc, opts, cancel, false)
}

pub(crate) fn docx_with_equations(
    doc: &Doc,
    opts: &Options,
    cancel: &Cancel,
    seq: bool,
) -> Result<Created> {
    cancel.check()?;
    let mut equation_labels = BTreeMap::new();
    if seq {
        for (i, b) in doc.blocks.iter().enumerate() {
            if let Block::Math { latex, number } = b
                && let Some((_, label)) = latex.split_once(r"\label{")
            {
                let (key, _) = label
                    .split_once('}')
                    .ok_or_else(|| bad("公式标签缺右括号"))?;
                let n = number
                    .as_deref()
                    .ok_or_else(|| bad("带 label 的公式要写 tag"))?;
                let mark = format!("Eq{}", i + 1);
                if key.is_empty()
                    || equation_labels
                        .insert(key.to_string(), (mark, n.to_string()))
                        .is_some()
                {
                    return Err(bad("公式标签为空或重复"));
                }
            }
        }
    }
    let look = &doc.look;
    if !(look.size_pt.is_finite() && (5.0..=72.0).contains(&look.size_pt)) {
        return Err(bad("正文字号要在 5–72 磅"));
    }
    if !(look.line.is_finite() && (0.8..=4.0).contains(&look.line)) {
        return Err(bad("行距倍数要在 0.8–4"));
    }
    let pal = Palette::of(look)?;
    let tpl = match &opts.template {
        Some(b) => Some(template(b, look, &pal)?),
        None => None,
    };
    let (pw, ph) = {
        let (w, h) = look.page.paper.twips();
        if look.page.landscape { (h, w) } else { (w, h) }
    };
    let m = look.page.margins_cm;
    for v in [m.top, m.right, m.bottom, m.left] {
        if !(v.is_finite() && (0.0..=10.0).contains(&v)) {
            return Err(bad("页边距要在 0–10 厘米"));
        }
    }
    let margins = [
        cm_to_twips(m.top),
        cm_to_twips(m.right),
        cm_to_twips(m.bottom),
        cm_to_twips(m.left),
    ];
    let text_width = match &tpl {
        Some(t) => t.text_width,
        None => pw.saturating_sub(margins[1] + margins[3]).max(1440),
    };
    let ids = match &tpl {
        Some(t) => Ids(t.ids.0.clone()),
        None => Ids(ALL_K
            .iter()
            .chain([&K::TableText])
            .map(|k| (*k, k.spec().2))
            .collect()),
    };

    // 目录要列的标题（1–3 级），先数一遍好给书签编号
    let wants_toc = look.toc || doc.blocks.iter().any(|b| matches!(b, Block::Toc { .. }));
    let toc_entries: Vec<(u8, String, String)> = if wants_toc {
        doc.blocks
            .iter()
            .filter_map(|b| match b {
                Block::Heading { level, inlines, .. } if (1..=3).contains(level) => {
                    Some((*level, clean(&neutral::plain(inlines))))
                }
                _ => None,
            })
            .enumerate()
            .map(|(i, (l, t))| (l, t, format!("_Toc_ew{}", i + 1)))
            .collect()
    } else {
        Vec::new()
    };

    let mut w = Writer {
        equation_labels,
        equation_fields: seq,
        equation_counter: 0,
        look,
        lang: opts.lang,
        pal,
        ids,
        media: &opts.media,
        text_width,
        part: Part::Doc,
        rels: [Vec::new(), Vec::new()],
        cancel,
        media_files: BTreeMap::new(),
        want_pictures: [Vec::new(), Vec::new()],
        picture_notes: Vec::new(),
        bookmark_id: 0,
        shape_id: 0,
        bookmarks: Vec::new(),
        refs: Vec::new(),
        toc_entries,
        toc_seen: 0,
        lists_xml: (String::new(), String::new()),
        num_base: tpl.as_ref().map(|t| t.num_base).unwrap_or((0, 0)),
        lists: 0,
        notes: Vec::new(),
        want: Vec::new(),
        want_notes: Vec::new(),
        tables: 0,
        pictures: 0,
        headings: 0,
        formulas: 0,
        want_math: Vec::new(),
        want_note_math: Vec::new(),
    };

    // 标题、副标题、日期标签、目录
    let mut body = String::new();
    let title = clean(doc.title.trim());
    if !title.is_empty() {
        body.push_str(&w.para(
            K::Title,
            PPr::default(),
            &run(&title, ""),
            Writer::wanted(title.clone()),
        ));
    }
    if let Some(s) = doc
        .meta
        .subtitle
        .as_deref()
        .map(clean)
        .filter(|s| !s.trim().is_empty())
    {
        body.push_str(&w.para(
            K::Subtitle,
            PPr::default(),
            &run(&s, ""),
            Writer::wanted(s.clone()),
        ));
    }
    let mut meta: Vec<String> = Vec::new();
    meta.extend(
        doc.meta
            .byline
            .as_deref()
            .map(clean)
            .filter(|s| !s.trim().is_empty()),
    );
    meta.extend(
        doc.meta
            .date
            .as_deref()
            .map(clean)
            .filter(|s| !s.trim().is_empty()),
    );
    let tags: Vec<String> = doc
        .meta
        .tags
        .iter()
        .map(|t| clean(t.trim()))
        .filter(|t| !t.is_empty())
        .map(|t| format!("#{}", t.trim_start_matches('#')))
        .collect();
    if !tags.is_empty() {
        meta.push(tags.join(" "));
    }
    if !meta.is_empty() {
        let line = meta.join("　");
        body.push_str(&w.para(
            K::Meta,
            PPr::default(),
            &run(&line, ""),
            Writer::wanted(line.clone()),
        ));
    }
    let explicit_toc = doc.blocks.iter().any(|b| matches!(b, Block::Toc { .. }));
    if look.toc && !explicit_toc {
        body.push_str(&w.toc(None));
    }

    // 正文；表格后面紧跟表格、或者表格在最后时，垫一个空段
    for (i, b) in doc.blocks.iter().enumerate() {
        cancel.check()?;
        body.push_str(&w.block(b)?);
        if matches!(b, Block::Table { .. })
            && matches!(doc.blocks.get(i + 1), None | Some(Block::Table { .. }))
        {
            body.push_str(&w.para(
                K::Normal,
                PPr {
                    spacing: Some(r#"<w:spacing w:after="0"/>"#),
                    ..PPr::default()
                },
                "",
                Writer::wanted(""),
            ));
        }
    }
    if let Some(missing) = w.refs.iter().find(|r| !w.bookmarks.contains(r)) {
        return Err(bad(format!("跳转指向的书签「{missing}」不存在")));
    }
    if w.want.is_empty() {
        body.push_str(&w.para(K::Normal, PPr::default(), "", Writer::wanted("")));
    }

    // 页眉页脚、分节
    let mut pkg = Package::new();
    let mut overrides: Vec<(String, String)> = Vec::new();
    let mut extra_parts: Vec<(String, Vec<u8>)> = Vec::new();
    let mut sect_refs = String::new();
    let mut page_info;
    let sect_rest;
    let mut even_odd = None;
    match &tpl {
        Some(t) => {
            for (part, bytes, ct) in &t.parts {
                extra_parts.push((part.clone(), bytes.clone()));
                if let Some(ct) = ct {
                    overrides.push((part.clone(), ct.clone()));
                }
            }
            for (kind, target) in &t.rels {
                let target = target.strip_prefix("word/").unwrap_or(target).to_string();
                w.rel(kind, &target, false);
            }
            for (tag, kind, part) in &t.sect_refs {
                let target = part.strip_prefix("word/").unwrap_or(part).to_string();
                let rk = if tag == "headerReference" {
                    "header"
                } else {
                    "footer"
                };
                let id = w.rel(rk, &target, false);
                let _ = write!(
                    sect_refs,
                    r#"<w:{tag} w:type="{}" r:id="{id}"/>"#,
                    escape_attr(kind)
                );
            }
            sect_rest = t.sect_rest.clone();
            page_info = t.page.clone();
            even_odd = t.settings.even_odd.clone();
        }
        None => {
            let header = look
                .header
                .as_deref()
                .map(clean)
                .filter(|h| !h.trim().is_empty());
            let first_blank = header.is_some() && !look.header_on_first_page;
            let mut add =
                |w: &mut Writer, name: &str, tag: &str, kind: &str, style: K, inner: String| {
                    let xml = header_part(tag, w.ids.get(style), &inner);
                    extra_parts.push((format!("word/{name}"), xml.into_bytes()));
                    let ct = if tag == "hdr" { "header" } else { "footer" };
                    overrides.push((format!("word/{name}"), format!("{CT}.{ct}+xml")));
                    let id = w.rel(ct, name, false);
                    let rtag = if tag == "hdr" {
                        "headerReference"
                    } else {
                        "footerReference"
                    };
                    let _ = write!(sect_refs, r#"<w:{rtag} w:type="{kind}" r:id="{id}"/>"#);
                };
            if let Some(h) = &header {
                add(
                    &mut w,
                    "header1.xml",
                    "hdr",
                    "default",
                    K::Header,
                    run(h, ""),
                );
                if first_blank {
                    add(
                        &mut w,
                        "header2.xml",
                        "hdr",
                        "first",
                        K::Header,
                        String::new(),
                    );
                }
            }
            if look.page_numbers {
                add(
                    &mut w,
                    "footer1.xml",
                    "ftr",
                    "default",
                    K::Footer,
                    field(" PAGE ", "1"),
                );
                if first_blank {
                    add(
                        &mut w,
                        "footer2.xml",
                        "ftr",
                        "first",
                        K::Footer,
                        field(" PAGE ", "1"),
                    );
                }
            }
            sect_rest = format!(
                r#"<w:pgSz w:w="{pw}" w:h="{ph}"{}/><w:pgMar w:top="{}" w:right="{}" w:bottom="{}" w:left="{}" w:header="851" w:footer="992" w:gutter="0"/><w:cols w:space="425"/>{}<w:docGrid w:linePitch="312"/>"#,
                if look.page.landscape {
                    r#" w:orient="landscape""#
                } else {
                    ""
                },
                margins[0],
                margins[1],
                margins[2],
                margins[3],
                if first_blank { "<w:titlePg/>" } else { "" }
            );
            page_info = PageInfo {
                width_cm: twips_to_cm(pw),
                height_cm: twips_to_cm(ph),
                landscape: look.page.landscape,
                margins_cm: margins.map(twips_to_cm),
                from_template: false,
                header: header.is_some(),
                page_numbers: look.page_numbers,
                toc: false,
            };
        }
    }
    page_info.toc = wants_toc;
    let background = match (&w.pal.paper, &tpl) {
        (Some(c), None) => format!(r#"<w:background w:color="{c}"/>"#),
        _ => String::new(),
    };
    // 有公式才声明数学的命名空间：没有公式的文档和以前一字不差
    let ns = if w.formulas > 0 {
        format!(r#"{NS} xmlns:m="{NS_M}""#)
    } else {
        NS.to_string()
    };
    let document = format!(
        r#"{DECL}<w:document {ns}>{background}<w:body>{body}<w:sectPr>{sect_refs}{sect_rest}</w:sectPr></w:body></w:document>"#
    );

    // 脚注
    let has_notes = !w.notes.is_empty();
    if has_notes {
        let sep = |kind: &str, id: i32, el: &str| {
            format!(
                r#"<w:footnote w:type="{kind}" w:id="{id}"><w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:{el}/></w:r></w:p></w:footnote>"#
            )
        };
        let xml = format!(
            r#"{DECL}<w:footnotes {ns}>{}{}{}</w:footnotes>"#,
            sep("separator", -1, "separator"),
            sep("continuationSeparator", 0, "continuationSeparator"),
            w.notes.concat()
        );
        extra_parts.push(("word/footnotes.xml".into(), xml.into_bytes()));
        overrides.push(("word/footnotes.xml".into(), format!("{CT}.footnotes+xml")));
        w.rel("footnotes", "footnotes.xml", false);
        if !w.rels[1].is_empty() {
            extra_parts.push((
                "word/_rels/footnotes.xml.rels".into(),
                rels_xml(&w.rels[1]).into_bytes(),
            ));
        }
    }

    // 样式、编号、设置
    let styles = match &tpl {
        Some(t) => t.styles.clone(),
        None => plain_styles(look, &w.pal, text_width),
    };
    w.rel("styles", "styles.xml", false);
    w.rel("settings", "settings.xml", false);
    let numbering = match (&tpl.as_ref().and_then(|t| t.numbering.clone()), w.lists) {
        (Some(n), 0) => Some(n.clone()),
        (Some(n), _) => {
            let mut n = n.clone();
            let at = n
                .find("<w:num ")
                .or_else(|| n.rfind("</w:numbering>"))
                .ok_or_else(|| Error::Internal("模板的编号部件没有结尾".into()))?;
            n.insert_str(at, &w.lists_xml.0);
            let end = n
                .find("<w:numIdMacAtCleanup")
                .or_else(|| n.rfind("</w:numbering>"))
                .ok_or_else(|| Error::Internal("模板的编号部件没有结尾".into()))?;
            n.insert_str(end, &w.lists_xml.1);
            Some(n)
        }
        (None, 0) => None,
        (None, _) => Some(format!(
            r#"{DECL}<w:numbering xmlns:w="{NS_W}">{}{}</w:numbering>"#,
            w.lists_xml.0, w.lists_xml.1
        )),
    };
    if numbering.is_some() {
        w.rel("numbering", "numbering.xml", false);
        overrides.push(("word/numbering.xml".into(), format!("{CT}.numbering+xml")));
    }
    let (tab_stop, char_spacing, compat) = match &tpl {
        Some(t) => (
            t.settings.tab_stop.clone(),
            t.settings.char_spacing.clone(),
            t.settings.compat.clone(),
        ),
        None => (None, None, None),
    };
    let settings = format!(
        r#"{DECL}<w:settings xmlns:w="{NS_W}" xmlns:r="{NS_R}" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="w14"><w:zoom w:percent="100"/>{}{}{}{}{}{}</w:settings>"#,
        if background.is_empty() { "" } else { "<w:displayBackgroundShape/>" },
        tab_stop.unwrap_or_else(|| r#"<w:defaultTabStop w:val="420"/>"#.into()),
        even_odd.unwrap_or_default(),
        char_spacing.unwrap_or_else(|| r#"<w:characterSpacingControl w:val="compressPunctuation"/>"#.into()),
        if has_notes {
            r#"<w:footnotePr><w:footnote w:id="-1"/><w:footnote w:id="0"/></w:footnotePr>"#
        } else {
            ""
        },
        compat
            .map(|c| no_shift_return_stretch(&c))
            .unwrap_or_else(|| r#"<w:compat><w:doNotExpandShiftReturn/><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>"#.into())
    );

    // 内容类型
    let mut defaults: Vec<(String, String)> = vec![
        (
            "rels".into(),
            "application/vnd.openxmlformats-package.relationships+xml".into(),
        ),
        ("xml".into(), "application/xml".into()),
    ];
    let mut add_default = |ext: &str, ct: &str| {
        if !defaults.iter().any(|d| d.0 == ext) {
            defaults.push((ext.to_string(), ct.to_string()));
        }
    };
    for f in w.media_files.values() {
        add_default(f.image.raster.extension(), f.image.raster.mime());
        if f.svg.is_some() {
            add_default(Format::Svg.name(), Format::Svg.mime());
        }
    }
    if let Some(t) = &tpl {
        for (part, _) in &extra_parts {
            if let Some((_, ext)) = part.rsplit_once('.')
                && let Some(d) = t.defaults.iter().find(|d| d.0 == ext.to_ascii_lowercase())
            {
                add_default(&d.0, &d.1);
            }
        }
    }
    overrides.push((
        "word/document.xml".into(),
        format!("{CT}.document.main+xml"),
    ));
    overrides.push(("word/styles.xml".into(), format!("{CT}.styles+xml")));
    overrides.push(("word/settings.xml".into(), format!("{CT}.settings+xml")));
    overrides.push((
        "docProps/core.xml".into(),
        "application/vnd.openxmlformats-package.core-properties+xml".into(),
    ));
    let ct = format!(
        r#"{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">{}{}</Types>"#,
        defaults
            .iter()
            .map(|(e, c)| format!(
                r#"<Default Extension="{}" ContentType="{}"/>"#,
                escape_attr(e),
                escape_attr(c)
            ))
            .collect::<String>(),
        overrides
            .iter()
            .map(|(p, c)| format!(
                r#"<Override PartName="/{}" ContentType="{}"/>"#,
                escape_attr(p),
                escape_attr(c)
            ))
            .collect::<String>()
    );
    pkg.set("[Content_Types].xml", ct.into_bytes());
    pkg.set(
        "_rels/.rels",
        format!(
            r#"{DECL}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#
        )
        .into_bytes(),
    );
    pkg.set(
        "docProps/core.xml",
        format!(
            r#"{DECL}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{}</dc:title><dc:creator>{}</dc:creator></cp:coreProperties>"#,
            escape_text(&title),
            escape_text(&clean(doc.meta.author.as_deref().unwrap_or("")))
        )
        .into_bytes(),
    );
    pkg.set("word/document.xml", document.into_bytes());
    pkg.set(
        "word/_rels/document.xml.rels",
        rels_xml(&w.rels[0]).into_bytes(),
    );
    pkg.set("word/styles.xml", styles.into_bytes());
    pkg.set("word/settings.xml", settings.into_bytes());
    if let Some(n) = numbering {
        pkg.set("word/numbering.xml", n.into_bytes());
    }
    for (name, bytes) in extra_parts {
        pkg.set(&name, bytes);
    }
    for f in std::mem::take(&mut w.media_files).into_values() {
        if let (Some(name), Some(svg)) = (f.svg, f.image.svg) {
            pkg.set(&format!("word/{name}"), svg.into_bytes());
        }
        pkg.set(&format!("word/{}", f.raster), f.image.raster.bytes);
    }
    cancel.check()?;
    let bytes = pkg.write()?;
    check(&bytes, &w.want, &w.want_notes, w.tables)?;
    check_math(&bytes, &w.want_math)?;
    check_note_math(&bytes, &w.want_note_math)?;
    check_pictures(&bytes, &w.want_pictures, &opts.media)?;
    Ok(Created {
        bytes,
        paragraphs: w.want.len(),
        headings: w.headings,
        lists: w.lists as usize,
        tables: w.tables,
        pictures: w.pictures,
        footnotes: w.notes.len(),
        formulas: w.formulas,
        page: page_info,
        warnings: w.picture_notes,
    })
}

/// 两端对齐的段里，用段内换行（Shift+Return）断开的那一行不拉开字距（Word 的兼容选项）。模板的 compat 里没有就加上
fn no_shift_return_stretch(compat: &str) -> String {
    if compat.contains("doNotExpandShiftReturn") {
        return compat.to_string();
    }
    match compat.find('>') {
        Some(i) if !compat[..i].ends_with('/') => {
            format!(
                "{}<w:doNotExpandShiftReturn/>{}",
                &compat[..=i],
                &compat[i + 1..]
            )
        }
        _ => r#"<w:compat><w:doNotExpandShiftReturn/></w:compat>"#.to_string(),
    }
}

fn rels_xml(list: &[(String, String, String, bool)]) -> String {
    let mut s = format!(
        r#"{DECL}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#
    );
    for (id, kind, target, external) in list {
        let _ = write!(
            s,
            r#"<Relationship Id="{id}" Type="{REL}/{kind}" Target="{}"{}/>"#,
            escape_attr(target),
            if *external {
                r#" TargetMode="External""#
            } else {
                ""
            }
        );
    }
    s.push_str("</Relationships>");
    s
}

/// 写出前核对：每个 XML 部件解析得了；用引擎的「读」读回来，每段的字、标题级别、列表，脚注，表格个数都对得上
fn check(bytes: &[u8], want: &[Want], notes: &[String], tables: usize) -> Result<()> {
    let fail = |why: String| Error::VerifyFailed(why);
    let pkg = crate::verify::pkg::read(bytes).map_err(|e| fail(format!("压缩包读不回来：{e}")))?;
    for e in &pkg.entries {
        if e.name.ends_with(".xml") || e.name.ends_with(".rels") {
            let text =
                std::str::from_utf8(&e.data).map_err(|_| fail(format!("{} 不是 UTF-8", e.name)))?;
            roxmltree::Document::parse(text)
                .map_err(|x| fail(format!("{} 不是合法的 XML：{x}", e.name)))?;
        }
    }
    let doc = crate::verify::pkg::open(bytes).map_err(|e| fail(format!("打不开：{e}")))?;
    let r = doc
        .read(&ReadOptions {
            parts: Parts::ALL,
            ..ReadOptions::ALL
        })
        .map_err(|e| fail(format!("读不回来：{e}")))?;
    if r.paras.len() != want.len() {
        return Err(fail(format!(
            "正文应有 {} 段，读回来 {} 段",
            want.len(),
            r.paras.len()
        )));
    }
    for (p, w) in r.paras.iter().zip(want) {
        let got = Want {
            plain: p.plain.clone(),
            heading: w.heading.map(|_| p.heading),
            list: p.list,
        };
        if got != *w {
            return Err(fail(format!("第 {} 段应是 {w:?}，读回来 {got:?}", p.para)));
        }
    }
    let got_notes: Vec<&str> = r
        .notes
        .iter()
        .filter(|p| matches!(p.container, Container::Footnote { .. }))
        .map(|p| p.plain.as_str())
        .collect();
    if got_notes != notes.iter().map(String::as_str).collect::<Vec<_>>() {
        return Err(fail(format!("脚注应是 {notes:?}，读回来 {got_notes:?}")));
    }
    let o = doc
        .outline()
        .map_err(|e| fail(format!("结构读不出来：{e}")))?;
    if o.tables != tables {
        return Err(fail(format!("表格应有 {tables} 个，读回来 {}", o.tables)));
    }
    Ok(())
}

/// 图片读回来核对：正文、脚注里的张数、先后、大小、替代文字，和每张图的部件、关系、内容类型（页眉里的是模板的）
fn check_pictures(
    bytes: &[u8],
    want: &[Vec<WantPicture>; 2],
    media: &BTreeMap<String, Vec<u8>>,
) -> Result<()> {
    if want.iter().all(Vec::is_empty) {
        return Ok(());
    }
    let fail = |why: String| Error::VerifyFailed(why);
    let doc = crate::verify::pkg::open(bytes).map_err(|e| fail(format!("打不开：{e}")))?;
    let (listing, spots) = crate::patch::read_all(&doc)
        .and_then(|r| images::list_with(&doc, &r))
        .map_err(|e| fail(format!("图片读不回来：{e}")))?;
    let got: Vec<_> = listing
        .images
        .iter()
        .zip(&spots)
        .filter(|(_, s)| matches!(s.part.as_str(), "word/document.xml" | "word/footnotes.xml"))
        .collect();
    let want: Vec<&WantPicture> = want.iter().flatten().collect();
    if got.len() != want.len() {
        return Err(fail(format!(
            "应有 {} 张图，读回来 {} 张",
            want.len(),
            got.len()
        )));
    }
    let cm = |emu: i64| (emu as f64 / images::EMU_PER_CM * 100.0).round() / 100.0;
    for ((g, spot), w) in got.into_iter().zip(want) {
        if (g.width_cm, g.height_cm) != (cm(w.size.0), cm(w.size.1)) || g.alt != w.alt {
            return Err(fail(format!("图片 {} 的大小或替代文字不对", g.index)));
        }
        let source = media
            .get(&w.src)
            .ok_or_else(|| fail("不知道交来的是哪张图".into()))?;
        images::check::picture(doc.package(), spot, source)
            .map_err(|why| fail(format!("图片 {}：{why}", g.index)))?;
    }
    Ok(())
}

/// 脚注里的公式读回来核对：`footnotes.xml` 里的公式个数、先后和 LaTeX（按记号）和写进去的一样
fn check_note_math(bytes: &[u8], want: &[String]) -> Result<()> {
    if want.is_empty() {
        return Ok(());
    }
    let fail = |why: String| Error::VerifyFailed(why);
    let pkg = crate::verify::pkg::read(bytes).map_err(|e| fail(format!("打不开：{e}")))?;
    let xml = pkg
        .get_str("word/footnotes.xml")
        .map_err(|e| fail(format!("脚注读不回来：{e}")))?;
    let tree = roxmltree::Document::parse(&xml).map_err(|e| fail(format!("脚注解析不了：{e}")))?;
    let is_omath = |n: &roxmltree::Node| {
        n.is_element()
            && n.tag_name().namespace() == Some(crate::NS_M)
            && n.tag_name().name() == "oMath"
    };
    let got: Vec<String> = tree
        .descendants()
        .filter(|n| is_omath(n) && !n.ancestors().skip(1).any(|a| is_omath(&a)))
        .map(|n| math::latex_of(n).0)
        .collect();
    if got.len() != want.len() {
        return Err(fail(format!(
            "脚注里应有 {} 个公式，读回来 {} 个",
            want.len(),
            got.len()
        )));
    }
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        if math::tokens(g) != math::tokens(w) {
            return Err(fail(format!(
                "脚注里第 {} 个公式应是 {w}，读回来 {g}",
                i + 1
            )));
        }
    }
    Ok(())
}

/// 公式读回来核对：`math::list` 列出的正文公式和写进去的个数、LaTeX（按记号）一样；独立公式要读成独立的、
/// 编号一样。行内公式独占一段（或一格）时「读」也当独立公式，不比
fn check_math(bytes: &[u8], want: &[WantMath]) -> Result<()> {
    if want.is_empty() {
        return Ok(());
    }
    let fail = |why: String| Error::VerifyFailed(why);
    let doc = crate::verify::pkg::open(bytes).map_err(|e| fail(format!("打不开：{e}")))?;
    let got = math::list(&doc).map_err(|e| fail(format!("公式读不回来：{e}")))?;
    if got.len() != want.len() {
        return Err(fail(format!(
            "应有 {} 个公式，读回来 {} 个",
            want.len(),
            got.len()
        )));
    }
    for (g, w) in got.iter().zip(want) {
        if math::tokens(&g.latex) != math::tokens(&w.latex) {
            return Err(fail(format!(
                "公式 {} 应是 {}，读回来 {}",
                g.index, w.latex, g.latex
            )));
        }
        if w.display && (!g.display || g.number != w.number) {
            return Err(fail(format!(
                "公式 {} 应是独立公式、编号 {:?}，读回来{}、编号 {:?}",
                g.index,
                w.number,
                if g.display { "独立" } else { "行内" },
                g.number
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 脚注里的公式读回来核对：个数、LaTeX 对不上都报 `verify_failed`
    #[test]
    fn note_formulas_are_checked() {
        let doc = Doc {
            blocks: vec![Block::Para {
                inlines: vec![
                    Inline::text("见注"),
                    Inline::Footnote {
                        inlines: vec![
                            Inline::Math {
                                latex: r"\frac{1}{2}".into(),
                            },
                            Inline::Math { latex: "x".into() },
                        ],
                    },
                ],
                align: None,
                bookmark: None,
            }],
            ..Doc::default()
        };
        let c = docx(&doc, &Options::default()).unwrap();
        let want = [r"\frac{1}{2}".to_string(), "x".to_string()];
        assert!(check_note_math(&c.bytes, &want).is_ok());
        let e = check_note_math(&c.bytes, &want[..1]).unwrap_err();
        assert_eq!(e.kind(), "verify_failed");
        let e = check_note_math(&c.bytes, &["y".to_string(), "x".to_string()]).unwrap_err();
        assert!(matches!(e, Error::VerifyFailed(why) if why.contains("脚注")));
    }

    #[test]
    fn part_target_keeps_absolute_names_as_written() {
        for (owner, target, want) in [
            ("word/document.xml", "/x/./y", "x/./y"),
            ("word/document.xml", "../x", "x"),
            ("word/document.xml", "../../x", "x"),
            ("word/document.xml", "c//d", "word/c/d"),
            ("", "word/a.xml", "word/a.xml"),
        ] {
            assert_eq!(super::part_target(owner, target), want, "{owner} {target}");
        }
    }
}
