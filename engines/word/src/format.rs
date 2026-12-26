//! 排版器：按规范改样式、页面设置，清理与样式冲突的直接格式。只碰格式节点，不碰文字。
//!
//! 从 Pith docx-engine 搬来，行为不变：规范里没有结构类要求时排出的文件和 docx-engine 逐字节一样
//! （`tests/format_baseline.rs`）。结构类排版（`structure`）在格式排完之后做。
//!
//! - 样式按「内置样式名」找（heading 1、caption…），不按 ID（中文版 Word 的 ID 是 1、a5 这类）
//! - 设置字体时去掉主题字体属性（asciiTheme 等），否则主题会盖过显式字体
//! - 代码段落保留等宽字体；列表段落保留缩进；公式里的 run 不动
//! - 修订、批注、文本框、嵌入对象不处理，只在报告里列出
//! - 文档排版计划（Plan）：粘贴来的正文样式映射回正文、按文字识别题注、受保护的分节（封面）冻结原外观

use std::collections::{BTreeMap, HashSet};

use engine_core::Cancel;
use serde::Serialize;

use crate::dom::yes;
use crate::package::{Package, relationships, story_parts};
use crate::para_map::ParaMap;
use crate::plan::Plan;
use crate::spec::{A4_TWIPS, Spec, TextStyle, TocStyle, cm_to_twips, same_font};
use crate::structure::{P_ORDER, SECT_ORDER, SETTINGS_ORDER};
use crate::xml::{self, El, XmlDoc, unescape};
use crate::{Error, NS_M, NS_W, Result};

const R_ORDER: &[&str] = &[
    "rStyle",
    "rFonts",
    "b",
    "bCs",
    "i",
    "iCs",
    "caps",
    "smallCaps",
    "strike",
    "dstrike",
    "outline",
    "shadow",
    "emboss",
    "imprint",
    "noProof",
    "snapToGrid",
    "vanish",
    "webHidden",
    "color",
    "spacing",
    "w",
    "kern",
    "position",
    "sz",
    "szCs",
    "highlight",
    "u",
    "effect",
    "bdr",
    "shd",
    "fitText",
    "vertAlign",
    "rtl",
    "cs",
    "em",
    "lang",
    "eastAsianLayout",
    "specVanish",
    "oMath",
    "rPrChange",
];
pub(crate) const STYLE_ORDER: &[&str] = &[
    "name",
    "aliases",
    "basedOn",
    "next",
    "link",
    "autoRedefine",
    "hidden",
    "uiPriority",
    "semiHidden",
    "unhideWhenUsed",
    "qFormat",
    "locked",
    "personal",
    "personalCompose",
    "personalReply",
    "rsid",
    "pPr",
    "rPr",
    "tblPr",
    "trPr",
    "tcPr",
    "tblStylePr",
];
const STYLES_ROOT_ORDER: &[&str] = &["docDefaults", "latentStyles", "style"];
const DEFAULTS_ORDER: &[&str] = &["rPrDefault", "pPrDefault"];

pub const TABLE_TEXT_STYLE: (&str, &str) = ("RLTableText", "RL Table Text");
pub const FIGURE_STYLE: (&str, &str) = ("RLFigure", "RL Figure");
/// 表注（规范写了 `table_note` 才建）
pub const TABLE_NOTE_STYLE: (&str, &str) = ("RLTableNote", "RL Table Note");

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub spec: String,
    pub styles_changed: Vec<String>,
    pub styles_created: Vec<String>,
    pub parts_changed: Vec<String>,
    pub runs_cleaned: usize,
    pub paragraphs_cleaned: usize,
    pub table_paragraphs: usize,
    /// 其中原来用参考文献样式的（有的论文把表格文字设成参考文献样式）
    pub table_bib_paragraphs: usize,
    pub figure_paragraphs: usize,
    /// 已经另起一页、因此不再加段前分页的段落（否则会多出空白页）
    pub page_breaks_not_doubled: usize,
    /// 自带缩进、写明「0 字符」以免被继承来的字符缩进盖掉的样式（报告用的样式名）
    pub own_indent_styles: Vec<String>,
    /// 同上，段落上直接写的缩进（编号列表、参考文献）
    pub own_indent_paragraphs: usize,
    /// 规范没定参考文献的对齐时，参考文献样式保持的原对齐
    pub bibliography_align_kept: Option<String>,
    pub code_paragraphs_kept: usize,
    pub list_paragraphs_kept_indent: usize,
    /// 含嵌入式图片、固定行距改成「最小值」的段落（固定行距会裁掉图）
    #[serde(skip_serializing_if = "none")]
    pub picture_lines_relaxed: usize,
    pub sections: usize,
    /// 双面对称页边距：规范写了才有，true 开着、false 去掉了
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mirror_margins: Option<bool>,
    /// 样式映射：「原样式 → 目标样式」→ 段落数
    pub remapped: BTreeMap<String, usize>,
    /// 受保护分节里的段落数，以及为冻结外观写入的直接格式个数
    pub protected_paragraphs: usize,
    pub frozen_properties: usize,
    /// 未处理、原样保留的结构
    pub untouched: BTreeMap<String, usize>,
    pub notes: Vec<String>,
    /// 结构类排版做了什么（规范里有结构类要求时）
    pub structure: Option<crate::structure::StructReport>,
    /// 排版前后的段落编号对应：目录插进、删掉段落以后，拿原稿的编号找排好的那一段（反过来也行）。
    /// 工具的结果里不写，那里看逐段对照的 `para`、`old_para`
    #[serde(skip)]
    pub para_map: ParaMap,
}

fn none(n: &usize) -> bool {
    *n == 0
}

// ---------- 样式 ----------

pub(crate) struct Book {
    /// styleId → (小写名, 类型, basedOn)
    pub(crate) styles: BTreeMap<String, (String, String, Option<String>)>,
    normal_id: String,
    code_ids: HashSet<String>,
}

impl Book {
    fn read(doc: &XmlDoc, w: &str, spec: &Spec) -> Book {
        let mut styles = BTreeMap::new();
        let mut normal_id = String::new();
        for s in doc.root.els().filter(|e| e.name == format!("{w}:style")) {
            let id = s.attr(&format!("{w}:styleId")).unwrap_or("").to_string();
            let name = s
                .child(&format!("{w}:name"))
                .and_then(|n| n.attr(&format!("{w}:val")))
                .unwrap_or("")
                .to_lowercase();
            let ty = s.attr(&format!("{w}:type")).unwrap_or("").to_string();
            let based = s
                .child(&format!("{w}:basedOn"))
                .and_then(|n| n.attr(&format!("{w}:val")))
                .map(String::from);
            if ty == "paragraph"
                && (name == "normal" || yes(s.attr(&format!("{w}:default"))))
                && normal_id.is_empty()
            {
                normal_id = id.clone();
            }
            styles.insert(id, (name, ty, based));
        }
        let wanted: Vec<String> = spec
            .code
            .as_ref()
            .map(|c| c.style_names.iter().map(|s| s.to_lowercase()).collect())
            .unwrap_or_default();
        let code_ids = styles
            .iter()
            .filter(|(id, (name, ty, _))| {
                ty == "paragraph"
                    && (wanted.contains(name)
                        || name.contains("code")
                        || name.contains("代码")
                        || id.to_lowercase().contains("code"))
            })
            .map(|(id, _)| id.clone())
            .collect();
        Book {
            styles,
            normal_id,
            code_ids,
        }
    }

    fn id_by_name(&self, name: &str) -> Option<String> {
        self.styles
            .iter()
            .find(|(_, (n, _, _))| n == name)
            .map(|(id, _)| id.clone())
    }
}

pub(crate) fn q(w: &str, local: &str) -> String {
    format!("{w}:{local}")
}

fn twips(pt: f64) -> String {
    format!("{}", (pt * 20.0).round() as i64)
}

fn set_fonts(rpr: &mut El, w: &str, latin: Option<&str>, east: Option<&str>) {
    if latin.is_none() && east.is_none() {
        return;
    }
    let f = rpr.ensure_child(&q(w, "rFonts"), w, R_ORDER);
    f.remove_attrs_where(|k| k.ends_with("Theme") || k.ends_with(":cstheme"));
    if let Some(l) = latin {
        f.set_attr(&q(w, "ascii"), l);
        f.set_attr(&q(w, "hAnsi"), l);
        f.set_attr(&q(w, "cs"), l);
    }
    if let Some(e) = east {
        f.set_attr(&q(w, "eastAsia"), e);
    }
}

pub(crate) fn apply_text_style(style: &mut El, w: &str, ts: &TextStyle, body_size: f64) {
    {
        let rpr = style.ensure_child(&q(w, "rPr"), w, STYLE_ORDER);
        set_fonts(
            rpr,
            w,
            ts.font_latin.as_deref(),
            ts.font_east_asia.as_deref(),
        );
        if let Some(b) = ts.bold {
            for tag in ["b", "bCs"] {
                let e = rpr.ensure_child(&q(w, tag), w, R_ORDER);
                if b {
                    e.remove_attr(&q(w, "val"));
                } else {
                    e.set_attr(&q(w, "val"), "0");
                }
            }
        }
        if let Some(i) = ts.italic {
            for tag in ["i", "iCs"] {
                let e = rpr.ensure_child(&q(w, tag), w, R_ORDER);
                if i {
                    e.remove_attr(&q(w, "val"));
                } else {
                    e.set_attr(&q(w, "val"), "0");
                }
            }
        }
        if let Some(c) = &ts.color {
            let e = rpr.ensure_child(&q(w, "color"), w, R_ORDER);
            e.remove_attrs_where(|k| k.contains(":theme"));
            e.set_attr(&q(w, "val"), c);
        }
        if let Some(pt) = ts.size_pt {
            let v = format!("{}", (pt * 2.0).round() as i64);
            rpr.ensure_child(&q(w, "sz"), w, R_ORDER)
                .set_attr(&q(w, "val"), &v);
            rpr.ensure_child(&q(w, "szCs"), w, R_ORDER)
                .set_attr(&q(w, "val"), &v);
        }
        if rpr.children.is_empty() {
            style.remove_children(&q(w, "rPr"));
        }
    }
    let needs_ppr = ts.align.is_some()
        || ts.line_spacing.is_some()
        || ts.line_spacing_exact_pt.is_some()
        || ts.space_before_pt.is_some()
        || ts.space_after_pt.is_some()
        || ts.first_line_indent_chars.is_some()
        || ts.page_break_before.is_some();
    if !needs_ppr {
        return;
    }
    let ppr = style.ensure_child(&q(w, "pPr"), w, STYLE_ORDER);
    if let Some(b) = ts.page_break_before {
        let e = ppr.ensure_child(&q(w, "pageBreakBefore"), w, P_ORDER);
        if b {
            e.remove_attr(&q(w, "val"));
        } else {
            e.set_attr(&q(w, "val"), "0");
        }
    }
    if ts.line_spacing.is_some()
        || ts.line_spacing_exact_pt.is_some()
        || ts.space_before_pt.is_some()
        || ts.space_after_pt.is_some()
    {
        let sp = ppr.ensure_child(&q(w, "spacing"), w, P_ORDER);
        sp.remove_attrs_where(|k| k.ends_with("Lines") || k.ends_with("Autospacing"));
        if let Some(b) = ts.space_before_pt {
            sp.set_attr(&q(w, "before"), &twips(b));
        }
        if let Some(a) = ts.space_after_pt {
            sp.set_attr(&q(w, "after"), &twips(a));
        }
        if let Some(m) = ts.line_spacing {
            sp.set_attr(&q(w, "line"), &format!("{}", (240.0 * m).round() as i64));
            sp.set_attr(&q(w, "lineRule"), "auto");
        }
        if let Some(pt) = ts.line_spacing_exact_pt {
            sp.set_attr(&q(w, "line"), &twips(pt));
            sp.set_attr(&q(w, "lineRule"), "exact");
        }
    }
    if let Some(c) = ts.first_line_indent_chars {
        let ind = ppr.ensure_child(&q(w, "ind"), w, P_ORDER);
        ind.remove_attrs_where(|k| {
            k.ends_with(":hanging")
                || k.ends_with(":hangingChars")
                || k.ends_with(":firstLine")
                || k.ends_with(":firstLineChars")
        });
        let size = ts.size_pt.unwrap_or(body_size);
        ind.set_attr(
            &q(w, "firstLineChars"),
            &format!("{}", (c * 100.0).round() as i64),
        );
        ind.set_attr(
            &q(w, "firstLine"),
            &format!("{}", (c * size * 20.0).round() as i64),
        );
    }
    if let Some(a) = &ts.align {
        ppr.ensure_child(&q(w, "jc"), w, P_ORDER)
            .set_attr(&q(w, "val"), a);
    }
}

pub(crate) fn style_mut<'a>(root: &'a mut El, w: &str, id: &str) -> Option<&'a mut El> {
    let tag = q(w, "style");
    let key = q(w, "styleId");
    root.els_mut()
        .find(|e| e.name == tag && e.attr(&key) == Some(id))
}

fn create_style(root: &mut El, w: &str, id: &str, name: &str, based_on: &str) {
    let mut s = El::new(q(w, "style"))
        .with_attr(&q(w, "type"), "paragraph")
        .with_attr(&q(w, "customStyle"), "1")
        .with_attr(&q(w, "styleId"), id);
    s.children.push(xml::Node::El(
        El::new(q(w, "name")).with_attr(&q(w, "val"), name),
    ));
    s.children.push(xml::Node::El(
        El::new(q(w, "basedOn")).with_attr(&q(w, "val"), based_on),
    ));
    s.children.push(xml::Node::El(El::new(q(w, "qFormat"))));
    root.children.push(xml::Node::El(s));
}

/// 内置样式缺失时（Word 只写出用到的样式定义）按内置名新建，Word 按名字识别它们。
pub(crate) fn create_builtin(
    root: &mut El,
    w: &str,
    name: &str,
    normal: &str,
    existing: &BTreeMap<String, (String, String, Option<String>)>,
) -> Option<String> {
    let base_id = if let Some(n) = name.strip_prefix("heading ") {
        format!("Heading{n}")
    } else if let Some(n) = name.strip_prefix("toc ") {
        format!("TOC{n}")
    } else {
        match name {
            "caption" => "Caption".into(),
            "bibliography" => "Bibliography".into(),
            "footnote text" => "FootnoteText".into(),
            "endnote text" => "EndnoteText".into(),
            "header" => "Header".into(),
            "footer" => "Footer".into(),
            _ => return None,
        }
    };
    let mut id = base_id.clone();
    let mut k = 1;
    while existing.contains_key(&id) {
        id = format!("{base_id}RL{k}");
        k += 1;
    }
    let mut s = El::new(q(w, "style"))
        .with_attr(&q(w, "type"), "paragraph")
        .with_attr(&q(w, "styleId"), &id);
    s.children.push(xml::Node::El(
        El::new(q(w, "name")).with_attr(&q(w, "val"), name),
    ));
    s.children.push(xml::Node::El(
        El::new(q(w, "basedOn")).with_attr(&q(w, "val"), normal),
    ));
    s.children.push(xml::Node::El(
        El::new(q(w, "next")).with_attr(&q(w, "val"), normal),
    ));
    s.children.push(xml::Node::El(El::new(q(w, "qFormat"))));
    if let Some(n) = name
        .strip_prefix("heading ")
        .and_then(|n| n.parse::<u8>().ok())
    {
        let mut ppr = El::new(q(w, "pPr"));
        ppr.children.push(xml::Node::El(El::new(q(w, "keepNext"))));
        ppr.children.push(xml::Node::El(El::new(q(w, "keepLines"))));
        ppr.children.push(xml::Node::El(
            El::new(q(w, "outlineLvl")).with_attr(&q(w, "val"), &(n - 1).to_string()),
        ));
        s.children.push(xml::Node::El(ppr));
    }
    root.children.push(xml::Node::El(s));
    Some(id)
}

fn format_styles<'a>(
    pkg: &mut Package,
    spec: &'a Spec,
    plan: &Plan,
    rep: &mut Report,
) -> Result<Book> {
    let src = pkg.get_str("word/styles.xml")?;
    let mut doc = xml::parse(&src)?;
    let w = doc.prefix_of(NS_W).ok_or_else(|| {
        Error::damaged("没有 WordprocessingML 命名空间").in_part("word/styles.xml")
    })?;
    let mut book = Book::read(&doc, &w, spec);
    let body_size = spec.body.size_pt.unwrap_or(12.0);

    // 文档默认值：字体与字号（去掉主题字体）
    {
        let defaults = doc
            .root
            .ensure_child(&q(&w, "docDefaults"), &w, STYLES_ROOT_ORDER);
        let rprd = defaults.ensure_child(&q(&w, "rPrDefault"), &w, DEFAULTS_ORDER);
        let rpr = rprd.ensure_child(&q(&w, "rPr"), &w, &["rPr"]);
        set_fonts(
            rpr,
            &w,
            spec.body.font_latin.as_deref(),
            spec.body.font_east_asia.as_deref(),
        );
        if let Some(pt) = spec.body.size_pt {
            let v = format!("{}", (pt * 2.0).round() as i64);
            rpr.ensure_child(&q(&w, "sz"), &w, R_ORDER)
                .set_attr(&q(&w, "val"), &v);
            rpr.ensure_child(&q(&w, "szCs"), &w, R_ORDER)
                .set_attr(&q(&w, "val"), &v);
        }
        rep.styles_changed.push("文档默认值".into());
    }

    // 需要的自建样式
    let normal = book.normal_id.clone();
    if spec.table_text.is_some()
        && book
            .id_by_name(&TABLE_TEXT_STYLE.1.to_lowercase())
            .is_none()
    {
        create_style(
            &mut doc.root,
            &w,
            TABLE_TEXT_STYLE.0,
            TABLE_TEXT_STYLE.1,
            &normal,
        );
        rep.styles_created.push(TABLE_TEXT_STYLE.1.into());
    }
    if spec.figure.is_some() && book.id_by_name(&FIGURE_STYLE.1.to_lowercase()).is_none() {
        create_style(&mut doc.root, &w, FIGURE_STYLE.0, FIGURE_STYLE.1, &normal);
        rep.styles_created.push(FIGURE_STYLE.1.into());
    }
    if spec.table_note.is_some()
        && book
            .id_by_name(&TABLE_NOTE_STYLE.1.to_lowercase())
            .is_none()
    {
        create_style(
            &mut doc.root,
            &w,
            TABLE_NOTE_STYLE.0,
            TABLE_NOTE_STYLE.1,
            &normal,
        );
        rep.styles_created.push(TABLE_NOTE_STYLE.1.into());
    }
    book = Book::read(&doc, &w, spec);

    // (样式名, 规范, 报告名)
    let mut targets: Vec<(String, &'a TextStyle, String)> =
        vec![("normal".into(), &spec.body, "正文 Normal".into())];
    for h in &spec.headings {
        targets.push((
            format!("heading {}", h.level),
            &h.style,
            format!("标题 {}", h.level),
        ));
    }
    // 目录：旧写法 toc 1–3 一个样子（报告里写「目录（toc 1）」，和 Pith 一样）；分级写的各管各的
    let toc_groups: Vec<(Vec<String>, Option<&TextStyle>, String)> = match &spec.toc {
        None => Vec::new(),
        Some(TocStyle::Same(ts)) => vec![(
            vec!["toc 1".into(), "toc 2".into(), "toc 3".into()],
            Some(ts),
            "目录".into(),
        )],
        Some(TocStyle::Levels(v)) => v
            .iter()
            .map(|h| {
                (
                    vec![format!("toc {}", h.level)],
                    Some(&h.style),
                    format!("目录 {} 级", h.level),
                )
            })
            .collect(),
    };
    let group = |names: &[&str], ts: Option<&'a TextStyle>, label: &str| {
        (
            names.iter().map(|n| n.to_string()).collect::<Vec<_>>(),
            ts,
            label.to_string(),
        )
    };
    let groups = [
        group(&["caption"], spec.caption.as_ref(), "题注"),
        group(
            &["footnote text", "endnote text"],
            spec.footnote.as_ref(),
            "脚注 / 尾注",
        ),
        group(&["bibliography"], spec.bibliography.as_ref(), "参考文献"),
        group(
            &["header", "footer"],
            spec.header_footer.as_ref(),
            "页眉 / 页脚",
        ),
    ]
    .into_iter()
    .chain(toc_groups)
    .chain([
        group(&["rl table text"], spec.table_text.as_ref(), "表格文字"),
        group(&["rl figure"], spec.figure.as_ref(), "图片与公式段落"),
        group(&["rl table note"], spec.table_note.as_ref(), "表注"),
    ]);
    for (names, ts, label) in groups {
        if let Some(ts) = ts {
            for n in names {
                let l = format!("{label}（{n}）");
                targets.push((n, ts, l));
            }
        }
    }
    // 分级写的目录：缺的目录样式按 Word 的样子新建（逐级缩进、不随正文首行缩进），再套规范
    if let Some(TocStyle::Levels(v)) = &spec.toc {
        for h in v {
            let name = format!("toc {}", h.level);
            if book.id_by_name(&name).is_none() {
                let id =
                    crate::toc::create_style(&mut doc.root, &w, h.level, &normal, &book.styles);
                rep.styles_created.push(format!("{name}（{id}）"));
                book = Book::read(&doc, &w, spec);
            }
        }
    }
    // 排版计划要用到的目标样式：缺了就按内置名新建，建不了就报错
    for t in plan.targets() {
        if book.id_by_name(&t).is_none() {
            match create_builtin(&mut doc.root, &w, &t, &normal, &book.styles) {
                Some(id) => {
                    rep.styles_created.push(format!("{t}（{id}）"));
                    book = Book::read(&doc, &w, spec);
                }
                None => {
                    return Err(Error::BadSpec(format!(
                        "排版计划里的样式「{t}」在文档里不存在，也不是能自动新建的内置样式"
                    )));
                }
            }
        }
    }
    for (name, _, _) in &targets {
        if book.id_by_name(name).is_none()
            && let Some(id) = create_builtin(&mut doc.root, &w, name, &normal, &book.styles)
        {
            rep.styles_created.push(format!("{name}（{id}）"));
            book = Book::read(&doc, &w, spec);
        }
    }
    for (name, ts, label) in targets {
        match book.id_by_name(&name) {
            Some(id) => {
                if let Some(s) = style_mut(&mut doc.root, &w, &id) {
                    apply_text_style(s, &w, ts, body_size);
                    rep.styles_changed.push(label);
                }
            }
            None => rep
                .notes
                .push(format!("文档里没有样式「{name}」，跳过（{label}）")),
        }
    }
    if let Some(code) = &spec.code {
        let ids: Vec<String> = book.code_ids.iter().cloned().collect();
        for id in ids {
            if let Some(s) = style_mut(&mut doc.root, &w, &id) {
                apply_text_style(s, &w, &code.style, body_size);
                rep.styles_changed.push(format!("代码（{id}）"));
            }
        }
    }
    pkg.set("word/styles.xml", doc.to_xml().into_bytes());
    Ok(book)
}

// ---------- 受保护段落：冻结外观 ----------

/// 元素本地名 → 属性（本地名 → 未转义值）
pub(crate) type Props = BTreeMap<String, BTreeMap<String, String>>;

const FREEZE_P: &[&str] = &["spacing", "ind", "jc", "pageBreakBefore"];
const FREEZE_R: &[&str] = &["rFonts", "b", "bCs", "color", "sz", "szCs"];
const TOGGLES: &[&str] = &["pageBreakBefore", "b", "bCs"];

/// 样式解析（排版器一侧）：沿 basedOn 链合并 pPr / rPr 的子元素。用于冻结受保护段落的外观。
pub(crate) struct Resolver {
    /// styleId → (basedOn, pPr 属性, rPr 属性)
    styles: BTreeMap<String, (Option<String>, Props, Props)>,
    default_para: Option<String>,
    defaults_p: Props,
    defaults_r: Props,
}

fn props_of(container: Option<&El>, keys: &[&str]) -> Props {
    let mut out = Props::new();
    if let Some(c) = container {
        for e in c.els().filter(|e| keys.contains(&e.local())) {
            let attrs = e
                .attrs
                .iter()
                .filter_map(|(k, v)| k.split_once(':').map(|(_, l)| (l.to_string(), unescape(v))))
                .collect();
            out.insert(e.local().to_string(), attrs);
        }
    }
    out
}

/// 把 top 合并到 acc 上（top 优先）。字体按「显式字体 / 主题字体」成对覆盖。
fn merge(acc: &mut Props, top: &Props) {
    for (key, attrs) in top {
        let slot = acc.entry(key.clone()).or_default();
        for (k, v) in attrs {
            if key == "rFonts" {
                let pair = match k.as_str() {
                    "cstheme" => "cs".to_string(),
                    "cs" => "cstheme".to_string(),
                    k if k.ends_with("Theme") => k.trim_end_matches("Theme").to_string(),
                    k => format!("{k}Theme"),
                };
                slot.remove(&pair);
            }
            slot.insert(k.clone(), v.clone());
        }
    }
}

impl Resolver {
    pub(crate) fn read(doc: &XmlDoc, w: &str) -> Resolver {
        let mut styles = BTreeMap::new();
        let mut default_para = None;
        for s in doc.root.els().filter(|e| e.name == q(w, "style")) {
            let id = s.attr(&q(w, "styleId")).unwrap_or("").to_string();
            if s.attr(&q(w, "type")) == Some("paragraph")
                && yes(s.attr(&q(w, "default")))
                && default_para.is_none()
            {
                default_para = Some(id.clone());
            }
            let based = s
                .child(&q(w, "basedOn"))
                .and_then(|n| n.attr(&q(w, "val")))
                .map(String::from);
            styles.insert(
                id,
                (
                    based,
                    props_of(s.child(&q(w, "pPr")), FREEZE_P),
                    props_of(s.child(&q(w, "rPr")), FREEZE_R),
                ),
            );
        }
        let defaults = doc.root.child(&q(w, "docDefaults"));
        let inner = |outer: &str, c: &str| {
            defaults
                .and_then(|d| d.child(&q(w, outer)))
                .and_then(|o| o.child(&q(w, c)))
        };
        Resolver {
            styles,
            default_para,
            defaults_p: props_of(inner("pPrDefault", "pPr"), FREEZE_P),
            defaults_r: props_of(inner("rPrDefault", "rPr"), FREEZE_R),
        }
    }

    /// 样式链，最底层（最远的 basedOn）在前
    fn chain(&self, id: Option<&str>) -> Vec<&(Option<String>, Props, Props)> {
        let mut out = Vec::new();
        let mut cur = id.map(String::from);
        while let Some(i) = cur {
            if out.len() > 20 {
                break;
            }
            let Some(s) = self.styles.get(&i) else { break };
            out.push(s);
            cur = s.0.clone();
        }
        out.reverse();
        out
    }

    pub(crate) fn para(&self, pstyle: Option<&str>) -> Props {
        let mut acc = self.defaults_p.clone();
        for s in self.chain(pstyle.or(self.default_para.as_deref())) {
            merge(&mut acc, &s.1);
        }
        acc
    }

    pub(crate) fn run(&self, pstyle: Option<&str>, rstyle: Option<&str>) -> Props {
        let mut acc = self.defaults_r.clone();
        for s in self.chain(pstyle.or(self.default_para.as_deref())) {
            merge(&mut acc, &s.2);
        }
        for s in self.chain(rstyle) {
            merge(&mut acc, &s.2);
        }
        acc
    }
}

/// 新外观与旧外观不同时要写入的直接格式：旧值为准；新的一侧多出来的属性写成默认值。
fn frozen(
    key: &str,
    old: Option<&BTreeMap<String, String>>,
    new: Option<&BTreeMap<String, String>>,
) -> Option<BTreeMap<String, String>> {
    if old == new {
        return None;
    }
    if TOGGLES.contains(&key) {
        let on = |m: Option<&BTreeMap<String, String>>| {
            m.is_some_and(|a| {
                !matches!(
                    a.get("val").map(String::as_str),
                    Some("0" | "false" | "off")
                )
            })
        };
        if on(old) == on(new) {
            return None;
        }
        return Some(if on(old) {
            BTreeMap::new()
        } else {
            BTreeMap::from([("val".to_string(), "0".to_string())])
        });
    }
    let mut out = old.cloned().unwrap_or_default();
    if key == "rFonts" {
        // 旧值里的主题字体、显式字体原样写回即可覆盖样式；旧值缺失时无法表达「默认字体」，跳过
        return if out.is_empty() { None } else { Some(out) };
    }
    for k in new
        .map(|n| n.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let v = match (key, k.as_str()) {
            (_, "lineRule") => "auto",
            ("spacing", "line") => "240",
            ("jc", "val") => "left",
            ("color", "val") => "auto",
            ("sz" | "szCs", "val") => "20",
            _ => "0",
        };
        out.entry(k).or_insert_with(|| v.to_string());
    }
    Some(out)
}

/// 段落文字（不含文本框、公式内部）
fn text_of(el: &El, w: &str, out: &mut String) {
    for c in &el.children {
        if let xml::Node::El(e) = c {
            if e.name == q(w, "t") {
                for t in &e.children {
                    if let xml::Node::Raw(r) = t {
                        out.push_str(&unescape(r));
                    }
                }
            } else if (e.prefix() == w && e.name != q(w, "txbxContent"))
                || (e.prefix() != w
                    && !e.prefix().is_empty()
                    && e.local() != "oMath"
                    && e.local() != "oMathPara")
            {
                text_of(e, w, out);
            }
        }
    }
}

// ---------- 正文、脚注、页眉页脚 ----------

struct Walker<'a> {
    w: String,
    m: String,
    spec: &'a Spec,
    plan: &'a Plan,
    book: &'a Book,
    old: &'a Resolver,
    new: &'a Resolver,
    rep: &'a mut Report,
    table_style: Option<String>,
    figure_style: Option<String>,
    bib_style: Option<String>,
    /// 有分节的页边距（含页眉页脚的距离）真的变了
    margins_moved: bool,
    /// 只在 document.xml 里按分节计数
    track_sections: bool,
    sect_no: usize,
    /// document.xml 顶层段落（不含表格里的）依次是否在受保护分节里，给排完结构后的段前分页检查用
    top_protected: Vec<bool>,
}

impl Walker<'_> {
    fn n(&self, local: &str) -> String {
        q(&self.w, local)
    }

    fn block(&mut self, el: &mut El, in_table: bool) {
        let (p, tbl, sect) = (self.n("p"), self.n("tbl"), self.n("sectPr"));
        for i in 0..el.children.len() {
            let xml::Node::El(child) = &mut el.children[i] else {
                continue;
            };
            if child.name == p {
                self.paragraph(child, in_table);
            } else if child.name == tbl {
                self.block(child, true);
            } else if child.name == sect {
                self.section(child);
            } else if !child.name.starts_with(&format!("{}:", self.m)) {
                self.block(child, in_table);
            }
        }
    }

    fn pstyle(&self, p: &El) -> Option<String> {
        let w = &self.w;
        p.child(&q(w, "pPr"))
            .and_then(|pp| pp.child(&q(w, "pStyle")))
            .and_then(|s| s.attr(&q(w, "val")))
            .map(String::from)
    }

    /// 按排版计划把段落改到目标样式（文字规则优先于样式映射）
    fn remap(&mut self, p: &mut El) {
        if self.plan.style_map.is_empty() && self.plan.paragraph_rules.is_empty() {
            return;
        }
        let w = self.w.clone();
        let sid = self
            .pstyle(p)
            .unwrap_or_else(|| self.book.normal_id.clone());
        let name = self
            .book
            .styles
            .get(&sid)
            .map(|s| s.0.clone())
            .unwrap_or_default();
        let mut text = String::new();
        text_of(p, &w, &mut text);
        let (target, how) = match self.plan.rule_for(&text) {
            Some(t) => (t, "文字规则"),
            None => match self.plan.style_map.get(&name) {
                Some(t) => (t.clone(), "样式映射"),
                None => return,
            },
        };
        if target == name {
            return;
        }
        let Some(id) = self.book.id_by_name(&target) else {
            return;
        };
        let ppr = p.ensure_child(&q(&w, "pPr"), &w, &["pPr"]);
        if id == self.book.normal_id {
            ppr.remove_children(&q(&w, "pStyle"));
        } else {
            ppr.ensure_child(&q(&w, "pStyle"), &w, P_ORDER)
                .set_attr(&q(&w, "val"), &id);
        }
        *self
            .rep
            .remapped
            .entry(format!("{name} → {target}（{how}）"))
            .or_default() += 1;
    }

    fn paragraph(&mut self, p: &mut El, in_table: bool) {
        let w = self.w.clone();
        let protected = self.track_sections && self.plan.is_protected(self.sect_no);
        if self.track_sections && !in_table {
            self.top_protected.push(protected);
        }
        if protected {
            self.freeze_paragraph(p);
        } else {
            self.remap(p);
            self.format_paragraph(p, in_table);
        }
        if let Some(sect) = p
            .child_mut(&q(&w, "pPr"))
            .and_then(|pp| pp.child_mut(&q(&w, "sectPr")))
        {
            self.section(sect);
            if self.track_sections {
                self.sect_no += 1;
            }
        }
    }

    fn format_paragraph(&mut self, p: &mut El, in_table: bool) {
        let w = self.w.clone();
        let style_id = self.pstyle(p);
        let is_code = style_id
            .as_ref()
            .map(|s| self.book.code_ids.contains(s))
            .unwrap_or(false);
        let has_num = p
            .child(&q(&w, "pPr"))
            .map(|pp| pp.child(&q(&w, "numPr")).is_some())
            .unwrap_or(false);
        let is_bib = style_id.is_some() && style_id == self.bib_style;
        let drawing = q(&w, "drawing");
        let pict = q(&w, "pict");
        let has_figure = p.has_descendant(&|e: &El| e.name == drawing || e.name == pict)
            || p.child(&q(&self.m, "oMathPara")).is_some();
        let plain = style_id.is_none() || style_id.as_deref() == Some(self.book.normal_id.as_str());
        // 表格里用参考文献样式的段落按表格文字排：参考文献的缩进放进窄单元格，字会被挤得一个个断开
        let cell_text = in_table && (plain || is_bib);
        let df = &self.spec.direct_formatting;

        if is_code {
            self.rep.code_paragraphs_kept += 1;
        } else {
            if let Some(ppr) = p.child_mut(&q(&w, "pPr")) {
                let mut removed = 0;
                if df.strip_paragraph_spacing {
                    removed += ppr.remove_children(&q(&w, "spacing"));
                    removed += ppr.remove_children(&q(&w, "jc"));
                    if has_num || (is_bib && !in_table) {
                        if ppr.child(&q(&w, "ind")).is_some() {
                            self.rep.list_paragraphs_kept_indent += 1;
                        }
                    } else {
                        removed += ppr.remove_children(&q(&w, "ind"));
                    }
                }
                if let Some(mark) = ppr.child_mut(&q(&w, "rPr")) {
                    removed += clean_rpr(mark, &w, self.spec);
                }
                if (has_num || (is_bib && !in_table))
                    && let Some(ind) = ppr.child_mut(&q(&w, "ind"))
                    && guard_own_indent(
                        ind,
                        &w,
                        &self.old.para(style_id.as_deref()),
                        &self.new.para(style_id.as_deref()),
                    )
                {
                    self.rep.own_indent_paragraphs += 1;
                }
                if removed > 0 {
                    self.rep.paragraphs_cleaned += 1;
                }
            }
            let target = if cell_text {
                self.table_style.clone()
            } else if has_figure && plain {
                self.figure_style.clone()
            } else {
                None
            };
            if let Some(sid) = target {
                let ppr = p.ensure_child(&q(&w, "pPr"), &w, &["pPr"]);
                ppr.ensure_child(&q(&w, "pStyle"), &w, P_ORDER)
                    .set_attr(&q(&w, "val"), &sid);
                if in_table {
                    self.rep.table_paragraphs += 1;
                    if is_bib {
                        self.rep.table_bib_paragraphs += 1;
                    }
                } else {
                    self.rep.figure_paragraphs += 1;
                }
            }
        }
        self.relax_picture_lines(p);
        self.runs(p, is_code);
    }

    /// 含嵌入式图片的段：生效的行距是固定值的改成「最小值」（字的行距照旧，有图的那一行跟着图高）
    fn relax_picture_lines(&mut self, p: &mut El) {
        if !has_inline_picture(p, &self.w) {
            return;
        }
        let w = self.w.clone();
        let mut now = self.new.para(self.pstyle(p).as_deref());
        merge(&mut now, &props_of(p.child(&q(&w, "pPr")), &["spacing"]));
        let get = |k: &str| now.get("spacing").and_then(|a| a.get(k));
        if get("lineRule").map(String::as_str) != Some("exact") {
            return;
        }
        let line = get("line").cloned().unwrap_or_else(|| "240".into());
        let sp = p.ensure_child(&q(&w, "pPr"), &w, &["pPr"]).ensure_child(
            &q(&w, "spacing"),
            &w,
            P_ORDER,
        );
        sp.set_attr(&q(&w, "line"), &line);
        sp.set_attr(&q(&w, "lineRule"), "atLeast");
        self.rep.picture_lines_relaxed += 1;
    }

    /// 受保护段落：不清理、不映射；样式改动若会改变它的外观，就把旧外观写成直接格式。
    fn freeze_paragraph(&mut self, p: &mut El) {
        let w = self.w.clone();
        self.rep.protected_paragraphs += 1;
        let pstyle = self.pstyle(p);
        let direct = props_of(p.child(&q(&w, "pPr")), FREEZE_P);
        let (mut old, mut new) = (
            self.old.para(pstyle.as_deref()),
            self.new.para(pstyle.as_deref()),
        );
        merge(&mut old, &direct);
        merge(&mut new, &direct);
        for key in FREEZE_P {
            if let Some(attrs) = frozen(key, old.get(*key), new.get(*key)) {
                let ppr = p.ensure_child(&q(&w, "pPr"), &w, &["pPr"]);
                ppr.put_child(build(&w, key, &attrs), &w, P_ORDER);
                self.rep.frozen_properties += 1;
            }
        }
        // 段落标记（决定空段落的行高）
        let had_ppr = p.child(&q(&w, "pPr")).is_some();
        let mark_rstyle = p
            .child(&q(&w, "pPr"))
            .and_then(|pp| pp.child(&q(&w, "rPr")))
            .and_then(|r| r.child(&q(&w, "rStyle")))
            .and_then(|s| s.attr(&q(&w, "val")))
            .map(String::from);
        let ppr = p.ensure_child(&q(&w, "pPr"), &w, &["pPr"]);
        let n = self.freeze_rpr(ppr, pstyle.as_deref(), mark_rstyle.as_deref(), true);
        if n == 0 && !had_ppr && ppr.children.is_empty() {
            p.remove_children(&q(&w, "pPr"));
        }
        self.freeze_runs(p, pstyle.as_deref());
    }

    fn freeze_runs(&mut self, el: &mut El, pstyle: Option<&str>) {
        let w = self.w.clone();
        for i in 0..el.children.len() {
            let xml::Node::El(child) = &mut el.children[i] else {
                continue;
            };
            if child.prefix() == self.m || child.local() == "pPr" {
                continue;
            }
            if child.name == q(&w, "r") {
                let rstyle = child
                    .child(&q(&w, "rPr"))
                    .and_then(|r| r.child(&q(&w, "rStyle")))
                    .and_then(|s| s.attr(&q(&w, "val")))
                    .map(String::from);
                self.freeze_rpr(child, pstyle, rstyle.as_deref(), false);
                self.freeze_nested(child);
            } else if child.name != q(&w, "p") {
                self.freeze_runs(child, pstyle);
            }
        }
    }

    /// 文本框里的段落同样冻结
    fn freeze_nested(&mut self, el: &mut El) {
        let (txbx, p) = (q(&self.w, "txbxContent"), q(&self.w, "p"));
        for i in 0..el.children.len() {
            let xml::Node::El(child) = &mut el.children[i] else {
                continue;
            };
            if child.name == txbx {
                for j in 0..child.children.len() {
                    if let xml::Node::El(para) = &mut child.children[j]
                        && para.name == p
                    {
                        self.freeze_paragraph(para);
                    }
                }
            } else {
                self.freeze_nested(child);
            }
        }
    }

    /// owner 是 w:r（is_mark = false）或 w:pPr（段落标记）。返回写入个数。
    fn freeze_rpr(
        &mut self,
        owner: &mut El,
        pstyle: Option<&str>,
        rstyle: Option<&str>,
        is_mark: bool,
    ) -> usize {
        let w = self.w.clone();
        let direct = props_of(owner.child(&q(&w, "rPr")), FREEZE_R);
        let (mut old, mut new) = (self.old.run(pstyle, rstyle), self.new.run(pstyle, rstyle));
        merge(&mut old, &direct);
        merge(&mut new, &direct);
        let mut n = 0;
        for key in FREEZE_R {
            if let Some(attrs) = frozen(key, old.get(*key), new.get(*key)) {
                let rpr = if is_mark {
                    owner.ensure_child(&q(&w, "rPr"), &w, P_ORDER)
                } else {
                    owner.ensure_child(&q(&w, "rPr"), &w, &["rPr"])
                };
                rpr.put_child(build(&w, key, &attrs), &w, R_ORDER);
                n += 1;
            }
        }
        self.rep.frozen_properties += n;
        n
    }

    fn runs(&mut self, el: &mut El, code: bool) {
        let w = self.w.clone();
        for i in 0..el.children.len() {
            let xml::Node::El(child) = &mut el.children[i] else {
                continue;
            };
            if child.prefix() == self.m {
                continue; // 公式内部的 run（含 Cambria Math 字体）不动
            }
            match child.local() {
                "pPr" => {}
                "r" if child.prefix() == w => {
                    if !code
                        && let Some(rpr) = child.child_mut(&q(&w, "rPr"))
                        && clean_rpr(rpr, &w, self.spec) > 0
                    {
                        self.rep.runs_cleaned += 1;
                    }
                    self.nested(child);
                }
                "p" if child.prefix() == w => self.paragraph(child, false),
                _ => self.runs(child, code),
            }
        }
    }

    /// run 里的文本框（w:txbxContent）按正文处理
    fn nested(&mut self, el: &mut El) {
        let txbx = q(&self.w, "txbxContent");
        for i in 0..el.children.len() {
            let xml::Node::El(child) = &mut el.children[i] else {
                continue;
            };
            if child.name == txbx {
                self.block(child, false);
            } else {
                self.nested(child);
            }
        }
    }

    fn section(&mut self, sect: &mut El) {
        let w = self.w.clone();
        let page = &self.spec.page;
        if page.paper.is_some() {
            let sz = sect.ensure_child(&q(&w, "pgSz"), &w, SECT_ORDER);
            let num = |k: &str, e: &El| e.attr(&q(&w, k)).and_then(|v| v.parse::<i64>().ok());
            let landscape = sz.attr(&q(&w, "orient")) == Some("landscape")
                || matches!((num("w", sz), num("h", sz)), (Some(a), Some(b)) if a > b);
            let (pw, ph) = if landscape {
                (A4_TWIPS.1, A4_TWIPS.0)
            } else {
                A4_TWIPS
            };
            sz.set_attr(&q(&w, "w"), &pw.to_string());
            sz.set_attr(&q(&w, "h"), &ph.to_string());
        }
        // 规范没写的边距保留原值
        let settings = page.margin_settings();
        if !settings.is_empty() {
            let missing = sect.child(&q(&w, "pgMar")).is_none();
            let mar = sect.ensure_child(&q(&w, "pgMar"), &w, SECT_ORDER);
            // 新加的七项都要有（schema 必填），规范没写的照 Word 的空白文档
            if missing {
                for (k, v) in [
                    ("top", "1440"),
                    ("right", "1440"),
                    ("bottom", "1440"),
                    ("left", "1440"),
                    ("header", "720"),
                    ("footer", "720"),
                    ("gutter", "0"),
                ] {
                    mar.set_attr(&q(&w, k), v);
                }
            }
            for (k, cm) in settings {
                let (key, new) = (q(&w, k), cm_to_twips(cm));
                // 原来没写的按 0 算
                let old = mar.attr(&key).and_then(|v| v.parse::<i64>().ok());
                self.margins_moved |= old.unwrap_or(0) != new;
                mar.set_attr(&key, &new.to_string());
            }
            if mar.attr(&q(&w, "gutter")).is_none() {
                mar.set_attr(&q(&w, "gutter"), "0");
            }
        }
        self.rep.sections += 1;
    }
}

/// VML 里画得出来的形状
const SHAPES: &[&str] = &[
    "shape",
    "rect",
    "roundrect",
    "oval",
    "line",
    "polyline",
    "curve",
    "arc",
    "image",
    "group",
];

/// VML 形状的 `style` 里某一项的值
fn vml_style<'a>(style: &'a str, key: &str) -> Option<&'a str> {
    style.split(';').find_map(|kv| {
        let (k, v) = kv.split_once(':')?;
        k.trim().eq_ignore_ascii_case(key).then(|| v.trim())
    })
}

/// 段里自己的（不进文本框里的段）画：`f` 看一个 `wp:inline`、`wp:anchor` 或 VML 形状。兼容写法只看 Word 用的那一支
fn any_drawing(e: &El, w: &str, f: &dyn Fn(&El) -> bool) -> bool {
    e.els().any(|c| match c.local() {
        "p" | "pPr" | "rPr" if c.prefix() == w => false,
        "drawing" if c.prefix() == w => c.els().any(f),
        "pict" | "object" if c.prefix() == w => {
            c.els().filter(|s| SHAPES.contains(&s.local())).any(f) || any_drawing(c, w, f)
        }
        "Fallback" if e.els().any(|x| x.local() == "Choice") => false,
        _ => any_drawing(c, w, f),
    })
}

/// 段里有没有嵌入式的图（图片、图表、画布，VML 图，公式预览）；浮动的不受行距影响，不算
fn has_inline_picture(p: &El, w: &str) -> bool {
    any_drawing(p, w, &|d| match d.local() {
        "inline" => true,
        "anchor" => false,
        _ => vml_style(d.attr("style").unwrap_or(""), "position") != Some("absolute"),
    })
}

/// 按固定位置放的浮动图形：两个方向都按对齐放的（水印这类）跟着边距走，不算
fn placed_by_offset(d: &El) -> bool {
    match d.local() {
        "inline" => false,
        "anchor" => d
            .els()
            .filter(|c| matches!(c.local(), "positionH" | "positionV"))
            .any(|c| !c.els().any(|x| x.local() == "align")),
        _ => {
            let s = d.attr("style").unwrap_or("");
            let aligned = |k: &str| vml_style(s, k).is_some_and(|v| v != "absolute");
            vml_style(s, "position") == Some("absolute")
                && !(aligned("mso-position-horizontal") && aligned("mso-position-vertical"))
        }
    }
}

/// 分节用着的页眉页脚里按固定位置放的图形、文本框：（几处，哪几个部件）
fn fixed_header_drawings(pkg: &Package) -> Result<(usize, Vec<String>)> {
    let main = xml::parse(&pkg.get_str("word/document.xml")?)?;
    let Some(w) = main.prefix_of(NS_W) else {
        return Ok((0, Vec::new()));
    };
    fn refs(e: &El, w: &str, out: &mut HashSet<String>) {
        for c in e.els() {
            if c.prefix() == w && matches!(c.local(), "headerReference" | "footerReference") {
                out.extend(
                    c.attrs
                        .iter()
                        .filter(|(k, _)| k.ends_with(":id"))
                        .map(|(_, v)| unescape(v)),
                );
            }
            refs(c, w, out);
        }
    }
    let mut used = HashSet::new();
    refs(&main.root, &w, &mut used);
    let targets: HashSet<String> = relationships(pkg, "word/_rels/document.xml.rels")
        .into_iter()
        .filter(|r| used.contains(&r.0))
        .map(|r| match r.2.strip_prefix('/') {
            Some(p) => p.to_string(),
            None => format!("word/{}", r.2),
        })
        .collect();
    let (mut n, mut parts) = (0, Vec::new());
    for part in story_parts(pkg).into_iter().filter(|p| targets.contains(p)) {
        let doc = xml::parse(&pkg.get_str(&part)?)?;
        let Some(w) = doc.prefix_of(NS_W) else {
            continue;
        };
        let seen = std::cell::Cell::new(0);
        fn paras(e: &El, w: &str, f: &dyn Fn(&El) -> bool) {
            for c in e.els() {
                if c.name == q(w, "p") {
                    any_drawing(c, w, f);
                } else {
                    paras(c, w, f);
                }
            }
        }
        paras(&doc.root, &w, &|d| {
            seen.set(seen.get() + usize::from(placed_by_offset(d)));
            false
        });
        if seen.get() > 0 {
            n += seen.get();
            parts.push(part);
        }
    }
    Ok((n, parts))
}

fn build(w: &str, key: &str, attrs: &BTreeMap<String, String>) -> El {
    let mut e = El::new(q(w, key));
    for (k, v) in attrs {
        e.set_attr(&q(w, k), v);
    }
    e
}

/// 去掉 run 属性里与样式冲突的直接格式；加粗、斜体、上下标、下划线等有含义的格式保留。返回删除个数。
fn clean_rpr(rpr: &mut El, w: &str, spec: &Spec) -> usize {
    let df = &spec.direct_formatting;
    let mut n = 0;
    if df.strip_fonts {
        let keep = rpr.child(&q(w, "rFonts")).is_some_and(|f| {
            f.attrs.iter().any(|(k, v)| {
                !k.ends_with("Theme")
                    && !k.ends_with("cstheme")
                    && !k.ends_with(":hint")
                    && df.keep_fonts.iter().any(|kf| same_font(kf, &unescape(v)))
            })
        });
        if !keep {
            n += rpr.remove_children(&q(w, "rFonts"));
        }
    }
    if df.strip_sizes {
        n += rpr.remove_children(&q(w, "sz"));
        n += rpr.remove_children(&q(w, "szCs"));
    }
    if df.strip_colors {
        n += rpr.remove_children(&q(w, "color"));
    }
    n
}

// ---------- 自带的缩进不被继承来的字符缩进盖掉 ----------
//
// Word 里按字符计的缩进（firstLineChars / hangingChars）优先于按磅值写的（firstLine / hanging），
// 而且 ind 的各个属性是分别继承的。正文 Normal 改成「首行缩进 2 字符」以后，参考文献、编号列表这类
// 自带悬挂缩进（磅值）的样式和段落会继承到 firstLineChars，自己的悬挂缩进就失效了（W5 在 Word 里看到
// 参考文献变成首行缩进）。只在字符缩进是这次排版新带来的时候，给它们写明 0 字符。

fn chars_of(p: &Props, k: &str) -> i64 {
    p.get("ind")
        .and_then(|a| a.get(k))
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0)
}

/// 自己用磅值写了首行 / 悬挂缩进、没写字符缩进，而这次排版让它继承到了字符缩进：写明 0 字符。返回改没改。
fn guard_own_indent(ind: &mut El, w: &str, old: &Props, new: &Props) -> bool {
    let has = |k: &str| ind.attr(&q(w, k)).is_some();
    if !(has("firstLine") || has("hanging")) || has("firstLineChars") || has("hangingChars") {
        return false;
    }
    let mut changed = false;
    for k in ["firstLineChars", "hangingChars"] {
        if chars_of(new, k) != 0 && chars_of(old, k) == 0 {
            ind.set_attr(&q(w, k), "0");
            changed = true;
        }
    }
    changed
}

/// 样式这一层：自带磅值缩进的段落样式写明 0 字符；规范没定参考文献的对齐时，参考文献保持原来的对齐。
fn keep_own_indents(
    pkg: &mut Package,
    old: &Resolver,
    spec: &Spec,
    rep: &mut Report,
) -> Result<()> {
    let mut doc = xml::parse(&pkg.get_str("word/styles.xml")?)?;
    let Some(w) = doc.prefix_of(NS_W) else {
        return Ok(());
    };
    let new = Resolver::read(&doc, &w);
    let bib_align_free = spec
        .bibliography
        .as_ref()
        .and_then(|b| b.align.as_ref())
        .is_none();
    let jc_of = |p: &Props| {
        p.get("jc")
            .and_then(|a| a.get("val"))
            .cloned()
            .unwrap_or_else(|| "left".into())
    };
    for s in doc
        .root
        .els_mut()
        .filter(|e| e.local() == "style" && e.attr(&q(&w, "type")) == Some("paragraph"))
    {
        let id = s.attr(&q(&w, "styleId")).unwrap_or("").to_string();
        let name = s
            .child(&q(&w, "name"))
            .and_then(|n| n.attr(&q(&w, "val")))
            .unwrap_or("")
            .to_string();
        let (o, n) = (old.para(Some(&id)), new.para(Some(&id)));
        if let Some(ind) = s
            .child_mut(&q(&w, "pPr"))
            .and_then(|pp| pp.child_mut(&q(&w, "ind")))
            && guard_own_indent(ind, &w, &o, &n)
        {
            rep.own_indent_styles.push(name.clone());
        }
        if bib_align_free && name.eq_ignore_ascii_case("bibliography") && jc_of(&o) != jc_of(&n) {
            let keep = jc_of(&o);
            let ppr = s.ensure_child(&q(&w, "pPr"), &w, STYLE_ORDER);
            ppr.put_child(
                El::new(q(&w, "jc")).with_attr(&q(&w, "val"), &keep),
                &w,
                P_ORDER,
            );
            rep.bibliography_align_kept = Some(keep);
        }
    }
    if !rep.own_indent_styles.is_empty() || rep.bibliography_align_kept.is_some() {
        pkg.set("word/styles.xml", doc.to_xml().into_bytes());
    }
    Ok(())
}

// ---------- 已经另起一页的段落不再加段前分页 ----------
//
// 规范常要求「每章另起一页」（一级标题段前分页）。W5 在 Word 里看到两种问题：
// - 很多论文原来就用分节符或分页符让每章另起一页，后面往往还跟着一两个空段落。再加段前分页，
//   空段落单独占一页，标题被挤到下一页：多出空白页。
// - 一个标题分两段写（题目太长、主副标题），两段都段前分页，标题被拆到两页。
// 这样的段落直接写「段前不分页」，版面和原稿一样。

/// document.xml 里顶层段落（按文档顺序；表格是隔断）与「另起一页」有关的情况
enum Flow {
    Para {
        /// 没有任何看得见的内容
        empty: bool,
        /// 最后一样看得见的东西是分页符：段落标记会落到下一页第一行
        trailing_break: bool,
        /// 实际生效的段前分页
        pbb: bool,
        /// 段落里带的分节符是第几个
        sect: Option<usize>,
    },
    Table,
}

fn toggle_on(attrs: Option<&BTreeMap<String, String>>) -> bool {
    attrs.is_some_and(|a| {
        !matches!(
            a.get("val").map(String::as_str),
            Some("0" | "false" | "off")
        )
    })
}

/// 段落里最后一样看得见的东西：Some(true) 分页符，Some(false) 别的内容，None 什么都没有
fn last_visible(e: &El, w: &str, last: &mut Option<bool>) {
    for c in e.els() {
        let local = c.local();
        if local == "oMath" || local == "oMathPara" {
            *last = Some(false);
            continue;
        }
        if c.prefix() == w {
            match local {
                "pPr" | "rPr" | "txbxContent" | "instrText" | "delText" => continue,
                "br" => {
                    *last = Some(c.attr(&q(w, "type")) == Some("page"));
                    continue;
                }
                "t" => {
                    let has_text = c
                        .children
                        .iter()
                        .any(|n| matches!(n, xml::Node::Raw(r) if !unescape(r).trim().is_empty()));
                    if has_text {
                        *last = Some(false);
                    }
                    continue;
                }
                "tab" | "ptab" | "sym" | "drawing" | "pict" | "object" => {
                    *last = Some(false);
                    continue;
                }
                _ => {}
            }
        }
        last_visible(c, w, last);
    }
}

/// 分节符开始的那一节是否另起一页（连续、分栏的不算）
fn starts_page(sect: &El, w: &str) -> bool {
    !matches!(
        sect.child(&q(w, "type")).and_then(|t| t.attr(&q(w, "val"))),
        Some("continuous" | "nextColumn")
    )
}

fn flow(e: &El, w: &str, m: &str, styles: &Resolver, out: &mut Vec<Flow>, sects: &mut Vec<bool>) {
    for c in e.els() {
        if c.name == q(w, "p") {
            let ppr = c.child(&q(w, "pPr"));
            let style = ppr
                .and_then(|pp| pp.child(&q(w, "pStyle")))
                .and_then(|s| s.attr(&q(w, "val")));
            let direct = props_of(ppr, &["pageBreakBefore"]);
            let pbb = match direct.get("pageBreakBefore") {
                Some(a) => toggle_on(Some(a)),
                None => toggle_on(styles.para(style).get("pageBreakBefore")),
            };
            let mut last = None;
            last_visible(c, w, &mut last);
            let sect = ppr.and_then(|pp| pp.child(&q(w, "sectPr"))).map(|s| {
                sects.push(starts_page(s, w));
                sects.len() - 1
            });
            out.push(Flow::Para {
                empty: last.is_none(),
                trailing_break: last == Some(true),
                pbb,
                sect,
            });
        } else if c.name == q(w, "tbl") {
            out.push(Flow::Table);
        } else if c.name == q(w, "sectPr") {
            sects.push(starts_page(c, w));
        } else if c.prefix() != m {
            flow(c, w, m, styles, out, sects);
        }
    }
}

/// 第 i 项的段前分页是否多余：和前面已有的分页叠在一起（多出一页），或会把一个标题拆到两页
fn doubled(items: &[Flow], sects: &[bool], i: usize) -> bool {
    if !matches!(items[i], Flow::Para { pbb: true, .. }) {
        return false;
    }
    let mut blanks = 0;
    for item in items[..i].iter().rev() {
        match item {
            Flow::Table => return false,
            // 新的一节另起一页；标题正好是这一节第一段时 Word 不会再分一次页，前面隔着空段落才会
            Flow::Para { sect: Some(k), .. } => {
                return blanks > 0 && sects.get(k + 1).copied().unwrap_or(true);
            }
            Flow::Para {
                trailing_break: true,
                ..
            } => return true,
            Flow::Para {
                empty: true, pbb, ..
            } => {
                if *pbb {
                    return true;
                }
                blanks += 1;
            }
            // 紧挨着的上一段自己也段前分页：一个标题分两段写，不拆开
            Flow::Para { pbb: true, .. } if blanks == 0 => return true,
            Flow::Para { .. } => return false,
        }
    }
    false
}

fn mark_no_break(e: &mut El, w: &str, m: &str, targets: &HashSet<usize>, n: &mut usize) {
    for i in 0..e.children.len() {
        let xml::Node::El(c) = &mut e.children[i] else {
            continue;
        };
        if c.name == q(w, "p") {
            if targets.contains(n) {
                let ppr = c.ensure_child(&q(w, "pPr"), w, &["pPr"]);
                ppr.put_child(
                    El::new(q(w, "pageBreakBefore")).with_attr(&q(w, "val"), "0"),
                    w,
                    P_ORDER,
                );
            }
            *n += 1;
        } else if c.name != q(w, "tbl") && c.name != q(w, "sectPr") && c.prefix() != m {
            mark_no_break(c, w, m, targets, n);
        }
    }
}

/// 排完格式和结构以后：已经另起一页的段落写「段前不分页」。受保护分节里的不动。返回改了几处。
fn keep_single_page_breaks(pkg: &mut Package, protected: &[bool]) -> Result<usize> {
    let sdoc = xml::parse(&pkg.get_str("word/styles.xml")?)?;
    let Some(sw) = sdoc.prefix_of(NS_W) else {
        return Ok(0);
    };
    let styles = Resolver::read(&sdoc, &sw);
    let mut doc = xml::parse(&pkg.get_str("word/document.xml")?)?;
    let Some(w) = doc.prefix_of(NS_W) else {
        return Ok(0);
    };
    let m = doc.prefix_of(NS_M).unwrap_or_else(|| "m".into());
    let (mut items, mut sects) = (Vec::new(), Vec::new());
    flow(&doc.root, &w, &m, &styles, &mut items, &mut sects);
    let paras = items
        .iter()
        .filter(|f| matches!(f, Flow::Para { .. }))
        .count();
    if paras != protected.len() {
        // 段落数对不上（不该发生：排版不增删段落）就不动，交给核对器报出来
        return Ok(0);
    }
    let mut targets = HashSet::new();
    let mut n = 0;
    for i in 0..items.len() {
        if let Flow::Para { .. } = items[i] {
            if !protected[n] && doubled(&items, &sects, i) {
                targets.insert(n);
            }
            n += 1;
        }
    }
    if !targets.is_empty() {
        let mut n = 0;
        mark_no_break(&mut doc.root, &w, &m, &targets, &mut n);
        pkg.set("word/document.xml", doc.to_xml().into_bytes());
    }
    Ok(targets.len())
}

fn count(xml: &str, needle: &str) -> usize {
    xml.matches(needle).count()
}

pub fn apply(pkg: &mut Package, spec: &Spec) -> Result<Report> {
    apply_with_plan(pkg, spec, &Plan::default())
}

pub fn apply_with_plan(pkg: &mut Package, spec: &Spec, plan: &Plan) -> Result<Report> {
    apply_inner(pkg, spec, plan, &Cancel::new())
}

/// 双面对称页边距（`w:mirrorMargins`）照 `want` 开、关；本来就是那样的不动 `settings.xml`。返回改没改
fn mirror_margins(pkg: &mut Package, want: bool, notes: &mut Vec<String>) -> Result<bool> {
    const PART: &str = "word/settings.xml";
    if !want && pkg.get(PART).is_none() {
        return Ok(false);
    }
    let mut doc = xml::parse(&pkg.get_str(PART)?)?;
    let w = doc
        .prefix_of(NS_W)
        .ok_or_else(|| Error::damaged("没有 WordprocessingML 命名空间").in_part(PART))?;
    // Word 的「多页」只能选一样
    let on = |name: &str| {
        doc.root
            .child(&q(&w, name))
            .is_some_and(|e| !matches!(e.attr(&q(&w, "val")), Some("0" | "false" | "off")))
    };
    if want
        && ["bookFoldPrinting", "bookFoldRevPrinting", "printTwoOnOne"]
            .into_iter()
            .any(on)
    {
        notes.push("文档还开着「书籍折页」或「拼页」，Word 里它和对称页边距只能选一样；没有替你关，请在 Word 的页面设置「多页」里选".into());
    }
    if on("mirrorMargins") == want {
        return Ok(false);
    }
    let tag = q(&w, "mirrorMargins");
    if want {
        doc.root.put_child(El::new(tag), &w, SETTINGS_ORDER);
    } else {
        doc.root.remove_children(&tag);
    }
    pkg.set(PART, doc.to_xml().into_bytes());
    Ok(true)
}

/// 最简的文档没有样式、设置部件：补空白的，连同关系和内容类型（核对在 `verify::structure`）。
/// 关系指到别处的不补，照旧报缺部件
fn complete(pkg: &mut Package, settings: bool) -> Result<()> {
    const RELS: &str = "word/_rels/document.xml.rels";
    const TYPES: &str = "[Content_Types].xml";
    const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let known = crate::package::relationships(pkg, RELS);
    let lacks = |kind: &str| {
        pkg.get(&format!("word/{kind}.xml")).is_none()
            && !known.iter().any(|r| r.1.ends_with(&format!("/{kind}")))
    };
    let mut add = Vec::new();
    if lacks("styles") {
        add.push(("styles", r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#));
    }
    if settings && lacks("settings") {
        add.push(("settings", ""));
    }
    if add.is_empty() {
        return Ok(());
    }
    let mut rels = match pkg.get(RELS) {
        Some(_) => pkg.get_str(RELS)?,
        None => r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"></Relationships>"#.into(),
    };
    let mut types = pkg.get_str(TYPES)?;
    let used: HashSet<_> = known.iter().map(|r| r.0.as_str()).collect();
    let mut free = (1..)
        .map(|n| format!("rIdBase{n}"))
        .filter(|id| !used.contains(id.as_str()));
    for (kind, body) in add {
        let id = free.next().expect("关系号有限");
        rels = crate::patch::append_child(
            &rels,
            &format!(r#"<Relationship Id="{id}" Type="{OFFICE}/{kind}" Target="{kind}.xml"/>"#),
        )?;
        types = crate::patch::append_child(
            &types,
            &format!(
                r#"<Override PartName="/word/{kind}.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#
            ),
        )?;
        pkg.set(
            &format!("word/{kind}.xml"),
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:{kind} xmlns:w="{NS_W}">{body}</w:{kind}>"#).into_bytes(),
        );
    }
    pkg.set(RELS, rels.into_bytes());
    pkg.set(TYPES, types.into_bytes());
    Ok(())
}

/// 同 [`apply_with_plan`]，逐部件查 `cancel`。取消时 `pkg` 可能排了一半：调用方交的是副本（`run_cancellable`）
fn apply_inner(pkg: &mut Package, spec: &Spec, plan: &Plan, cancel: &Cancel) -> Result<Report> {
    cancel.check()?;
    let mut rep = Report {
        spec: spec.name.clone(),
        ..Report::default()
    };
    complete(
        pkg,
        spec.update_fields_on_open
            || spec.page.mirror_margins == Some(true)
            || !spec.structure.is_empty(),
    )?;
    let styles_resolver = |pkg: &Package| -> Result<Resolver> {
        let doc = xml::parse(&pkg.get_str("word/styles.xml")?)?;
        let w = doc.prefix_of(NS_W).ok_or_else(|| {
            Error::damaged("没有 WordprocessingML 命名空间").in_part("word/styles.xml")
        })?;
        Ok(Resolver::read(&doc, &w))
    };
    let old = styles_resolver(pkg)?;
    let book = format_styles(pkg, spec, plan, &mut rep)?;
    keep_own_indents(pkg, &old, spec, &mut rep)?;
    let new = styles_resolver(pkg)?;
    let table_style = spec
        .table_text
        .as_ref()
        .and_then(|_| book.id_by_name(&TABLE_TEXT_STYLE.1.to_lowercase()));
    let figure_style = spec
        .figure
        .as_ref()
        .and_then(|_| book.id_by_name(&FIGURE_STYLE.1.to_lowercase()));
    let bib_style = book.id_by_name("bibliography");
    let mut top_protected = Vec::new();
    let mut margins_moved = false;

    for part in story_parts(pkg) {
        cancel.check()?;
        if part.ends_with("comments.xml") {
            continue; // 批注不排版
        }
        let src = pkg.get_str(&part)?;
        let mut doc = xml::parse(&src)?;
        let Some(w) = doc.prefix_of(NS_W) else {
            continue;
        };
        let m = doc.prefix_of(NS_M).unwrap_or_else(|| "m".into());
        for (needle, label) in [
            (format!("<{w}:ins "), "修订（插入）"),
            (format!("<{w}:del "), "修订（删除）"),
            (format!("<{w}:txbxContent"), "文本框（已按正文排版）"),
            (format!("<{w}:object"), "嵌入对象"),
            ("drawingml/2006/chart".to_string(), "图表"),
            ("drawingml/2006/diagram".to_string(), "SmartArt"),
            (format!("<{w}:altChunk"), "外部内容块"),
        ] {
            let c = count(&src, &needle);
            if c > 0 {
                *rep.untouched.entry(label.to_string()).or_default() += c;
            }
        }
        if part == "word/document.xml" {
            let c = count(&src, &format!("<{w}:commentReference "));
            if c > 0 {
                rep.untouched.insert("批注".into(), c);
            }
            if src.contains(" TOC ") || src.contains("PAGEREF") {
                rep.notes.push("文档含目录或页码引用：显示的页码是缓存值，排版后可能变化。在 Word 里全选后按 F9 更新域，或在规范里打开 update_fields_on_open".into());
            }
        }
        // 最简的文档末尾没有分节属性，页面设置没处写：补一个空的
        if part == "word/document.xml"
            && (spec.page.paper.is_some() || !spec.page.margin_settings().is_empty())
            && let Some(body) = doc.root.child_mut(&q(&w, "body"))
            && body.child(&q(&w, "sectPr")).is_none()
        {
            body.children.push(xml::Node::El(El::new(q(&w, "sectPr"))));
        }
        let mut walker = Walker {
            w: w.clone(),
            m,
            spec,
            plan,
            book: &book,
            old: &old,
            new: &new,
            rep: &mut rep,
            table_style: table_style.clone(),
            figure_style: figure_style.clone(),
            bib_style: bib_style.clone(),
            margins_moved: false,
            track_sections: part == "word/document.xml",
            sect_no: 1,
            top_protected: Vec::new(),
        };
        walker.block(&mut doc.root, false);
        if part == "word/document.xml" {
            top_protected = std::mem::take(&mut walker.top_protected);
            margins_moved = walker.margins_moved;
        }
        pkg.set(&part, doc.to_xml().into_bytes());
    }
    if !plan.protect_sections.is_empty() {
        rep.notes.push(format!(
            "受保护的分节 {:?}：段落不清理、不映射，样式改动波及处已写回原外观（{} 处）",
            plan.protect_sections, rep.frozen_properties
        ));
    }

    if spec.update_fields_on_open {
        let src = pkg.get_str("word/settings.xml")?;
        let mut doc = xml::parse(&src)?;
        if let Some(w) = doc.prefix_of(NS_W) {
            // updateFields 在 settings 里的位置很靠前之后的元素多，放到末尾之前也可被 Word 接受；这里放在 compat 之前
            let tag = q(&w, "updateFields");
            if doc.root.child(&tag).is_none() {
                let pos = doc.root.children.iter().position(|n| matches!(n, xml::Node::El(e) if e.local() == "compat" || e.local() == "rsids")).unwrap_or(doc.root.children.len());
                doc.root.children.insert(
                    pos,
                    xml::Node::El(El::new(tag).with_attr(&q(&w, "val"), "true")),
                );
            }
            pkg.set("word/settings.xml", doc.to_xml().into_bytes());
        }
    }
    if let Some(want) = spec.page.mirror_margins {
        margins_moved |= mirror_margins(pkg, want, &mut rep.notes)?;
        rep.mirror_margins = Some(want);
    }
    // 结构类要求（页眉、页码、三线表等）在格式排完之后做
    cancel.check()?;
    rep.structure = crate::structure::apply(pkg, spec, plan)?;
    if let Some(s) = &mut rep.structure {
        rep.para_map = ParaMap::new(std::mem::take(&mut s.para_edits));
    }
    if margins_moved {
        let (n, parts) = fixed_header_drawings(pkg)?;
        if n > 0 {
            rep.notes.push(format!(
                "页边距改了，页眉页脚里有 {n} 处按固定位置放的图形或文本框（{}），位置和长短还是照旧边距画的，可能压到正文或对不齐版心。没有自动挪，请用 word_pages 看页图，要挪的在 Word 里调",
                parts.join("、")
            ));
        }
    }
    // 目录插进、删掉了段落：受保护的标记跟着挪（目录不在受保护的分节里）
    // 几个目录时从后往前挪（前面的位置不受影响）
    for fe in rep.structure.iter().flat_map(|s| s.flow_edit.iter().rev()) {
        let at = fe.at.min(top_protected.len());
        let end = (at + fe.removed).min(top_protected.len());
        top_protected.splice(at..end, std::iter::repeat_n(false, fe.added));
    }
    // 分节符都定下来以后，再看哪些段落已经另起一页
    rep.page_breaks_not_doubled = keep_single_page_breaks(pkg, &top_protected)?;
    rep.parts_changed = pkg.changed_parts().into_iter().map(String::from).collect();
    Ok(rep)
}

/// 排一份文档的全部结果（`run`）：报告总有；保真核对不过时不交文件
#[derive(Debug, Serialize)]
pub struct Formatted {
    /// 排好的新文件；保真核对不过（有不该变的变了）时是 `None`
    #[serde(skip)]
    pub bytes: Option<Vec<u8>>,
    /// 排版做了什么
    pub report: Report,
    /// 保真问题（空的才交文件）
    pub problems: Vec<crate::verify::Problem>,
    /// 规范逐项是否生效（有不符合的照样交文件，报告里写清）
    pub checks: Vec<crate::verify::Check>,
    /// 中文报告（`report::markdown`）
    #[serde(skip)]
    pub markdown: String,
}

impl Formatted {
    /// 规范核对里不符合的项数
    pub fn failed(&self) -> usize {
        self.checks.iter().filter(|c| !c.ok).count()
    }
}

/// 按规范和计划排一份文档，照 Pith 排版 Agent 的顺序：排格式和结构 → 写出 → 读回 → 另一个解析器核对（`verify_all`）→ 报告。
/// 原文档不动；保真核对不过时 `bytes` 是 `None`（不交文件），报告照样有。
pub fn run(doc: &crate::Document, spec: &Spec, plan: &Plan) -> Result<Formatted> {
    run_cancellable(doc, spec, plan, &Cancel::new())
}

/// 同 [`run`]，逐部件查 `cancel`（工具包用）：取消了报 `Cancelled`，不交文件
pub fn run_cancellable(
    doc: &crate::Document,
    spec: &Spec,
    plan: &Plan,
    cancel: &Cancel,
) -> Result<Formatted> {
    spec.validate()?;
    let original = doc.package();
    let mut pkg = original.clone();
    let report = apply_inner(&mut pkg, spec, plan, cancel)?;
    cancel.check()?;
    let bytes = pkg.write()?;
    let after = crate::verify::pkg::read(&bytes)?;
    let (mut problems, checks) = crate::verify::verify_all(original, &after, spec, plan)?;
    problems.extend(crate::verify::check_para_map(
        original,
        &after,
        &report.para_map,
    )?);
    let markdown = crate::report::markdown(Some(&report), &problems, &checks);
    Ok(Formatted {
        bytes: problems.is_empty().then_some(bytes),
        report,
        problems,
        checks,
        markdown,
    })
}

#[cfg(test)]
#[test]
fn prefixed_registration() {
    let mut p = Package::new();
    let rels = "word/_rels/document.xml.rels";
    p.set(rels,br#"<r:Relationships xmlns:r="http://schemas.openxmlformats.org/package/2006/relationships"><r:Relationship Id='rIdBase1' Type="link" Target="a"/></r:Relationships>"#.to_vec());
    p.set(
        "[Content_Types].xml",
        br#"<ct:Types xmlns:ct="http://schemas.openxmlformats.org/package/2006/content-types"/>"#
            .to_vec(),
    );
    complete(&mut p, true).unwrap();
    assert_eq!(crate::package::relationships(&p, rels)[1].0, "rIdBase2");
    for part in [rels, "[Content_Types].xml"] {
        let xml = p.get_str(part).unwrap();
        let d = roxmltree::Document::parse(&xml).unwrap();
        let root = d.root_element();
        assert!(
            root.children()
                .filter(|n| n.is_element())
                .all(|n| n.tag_name().namespace() == root.tag_name().namespace())
        );
    }
}
