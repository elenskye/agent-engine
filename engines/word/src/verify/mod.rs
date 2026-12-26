//! 独立校验器：用 roxmltree（与排版器不同的解析器）抽取文档内容与结构，比较排版前后。
//! 「只改格式」意味着：各故事部件的文字、删除文字、域代码、公式文字逐字相同；结构计数与 ID 相同；
//! 不该动的部件（图片、数据部件、关系、内容类型等）逐字节相同。
//!
//! 从 Pith docx-engine 搬来：抽取和比对（`snapshot`、`compare`、`may_change`），
//! 核对规范是否生效（`check_spec` 等）和 `verify_all`，行为不变。

pub(crate) mod clean;
pub mod extras;
pub(crate) mod moves;
pub(crate) mod pkg;
pub(crate) mod revisions;
pub(crate) mod strict;
pub mod structure;
pub(crate) mod track;

use std::collections::BTreeMap;

use roxmltree::{Document, Node};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::dom::{child, is_ns as is};
pub(crate) use crate::outline::parse;
use crate::package::{Package, relationships, story_parts};
use crate::plan::Plan;
use crate::spec::{A4_TWIPS, Spec, TextStyle, cm_to_twips, same_font};
use crate::{NS_A, NS_M, NS_V, NS_W, Result};

pub use extras::check_para_map;

use crate::dom::NS_MC;

/// 统计的结构：(命名空间, 元素名, 报告用中文名)
const COUNTED: &[(&str, &str, &str)] = &[
    (NS_W, "p", "段落"),
    (NS_W, "tbl", "表格"),
    (NS_W, "tr", "表格行"),
    (NS_W, "tc", "单元格"),
    (NS_W, "drawing", "DrawingML 对象"),
    (NS_W, "pict", "VML 对象"),
    (NS_A, "blip", "图片引用"),
    (NS_V, "imagedata", "VML 图片"),
    (NS_M, "oMath", "公式"),
    (NS_M, "oMathPara", "独立公式段"),
    (NS_W, "fldSimple", "简单域"),
    (NS_W, "footnoteReference", "脚注引用"),
    (NS_W, "endnoteReference", "尾注引用"),
    (NS_W, "footnote", "脚注"),
    (NS_W, "endnote", "尾注"),
    (NS_W, "comment", "批注"),
    (NS_W, "commentReference", "批注引用"),
    (NS_W, "commentRangeStart", "批注范围"),
    (NS_W, "bookmarkStart", "书签"),
    (NS_W, "hyperlink", "超链接"),
    (NS_W, "sdt", "内容控件"),
    (NS_W, "ins", "修订：插入"),
    (NS_W, "del", "修订：删除"),
    (NS_W, "moveFrom", "修订：移出"),
    (NS_W, "moveTo", "修订：移入"),
    (NS_W, "sectPr", "分节"),
    (NS_W, "txbxContent", "文本框"),
    (NS_W, "numPr", "列表编号"),
    (NS_W, "object", "嵌入对象"),
    (NS_W, "altChunk", "外部内容块"),
    (NS_MC, "AlternateContent", "兼容替代内容"),
];

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Story {
    pub text: String,
    pub deleted: String,
    pub field_codes: Vec<String>,
    pub math: String,
    pub counts: BTreeMap<String, usize>,
    pub ids: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Snapshot {
    pub stories: BTreeMap<String, Story>,
    /// 部件名 → SHA-256
    pub parts: BTreeMap<String, String>,
    pub rels: BTreeMap<String, Vec<(String, String, String, String)>>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Problem {
    pub part: String,
    pub kind: String,
    pub detail: String,
}

fn wattr<'a>(n: &Node<'a, 'a>, name: &str) -> Option<&'a str> {
    n.attribute((NS_W, name))
}

struct Walk<'m> {
    story: Story,
    fields: Vec<String>,
    /// 核对目录、编号公式时略过、放宽的段落（只用在 document.xml）
    mask: Option<&'m Mask>,
    para: usize,
}

/// 保真核对时略过、放宽的段落（排版新补的目录、编号公式）：排版前后各一份，按各自的段落编号
#[derive(Clone, Debug, Default)]
pub(crate) struct Mask {
    /// 整段不比（目录那几段）；里面的分节符照样数
    pub skip: std::collections::BTreeSet<usize>,
    /// 比文字时去掉空白（编号公式：空白换成了制表符）
    pub squash: std::collections::BTreeSet<usize>,
    /// 比文字时连手打点线的字（「…」「．」「.」「·」）也去掉（点线换成了制表符的编号公式）
    pub dots: std::collections::BTreeSet<usize>,
    /// 不算的书签（排版给标题新加的 `_Toc` 书签）
    pub marks: std::collections::BTreeSet<String>,
}

impl Walk<'_> {
    fn id(&mut self, key: &str, v: impl Into<String>) {
        self.story
            .ids
            .entry(key.to_string())
            .or_default()
            .push(v.into());
    }

    fn node(&mut self, n: Node) {
        for c in n.children().filter(|c| c.is_element()) {
            let name = c.tag_name().name();
            let ns = c.tag_name().namespace().unwrap_or("");
            let mut squash_from: Option<(usize, bool)> = None;
            if let Some(mask) = self.mask {
                if ns == NS_W && name == "p" {
                    self.para += 1;
                    if mask.skip.contains(&self.para) {
                        let inner = c.descendants().skip(1).filter(|d| is(d, NS_W, "p")).count();
                        self.para += inner;
                        let sects = c.descendants().filter(|d| is(d, NS_W, "sectPr")).count();
                        if sects > 0 {
                            *self.story.counts.entry("分节".into()).or_default() += sects;
                        }
                        continue;
                    }
                    if mask.squash.contains(&self.para) {
                        squash_from = Some((self.story.text.len(), mask.dots.contains(&self.para)));
                    }
                }
                if ns == NS_W
                    && name == "bookmarkStart"
                    && wattr(&c, "name").is_some_and(|x| mask.marks.contains(x))
                {
                    continue;
                }
            }
            for (cns, cname, label) in COUNTED {
                if ns == *cns && name == *cname {
                    *self.story.counts.entry(label.to_string()).or_default() += 1;
                }
            }
            let parent_is_run = is(&n, NS_W, "r");
            match (ns, name) {
                (NS_W, "t") => self.story.text.push_str(c.text().unwrap_or("")),
                (NS_W, "delText") => self.story.deleted.push_str(c.text().unwrap_or("")),
                (NS_W, "instrText") | (NS_M, "t") if ns == NS_W || crate::math::instruction(c) => {
                    if let Some(top) = self.fields.last_mut() {
                        top.push_str(c.text().unwrap_or(""));
                    }
                }
                (NS_W, "tab") if parent_is_run => self.story.text.push('\t'),
                (NS_W, "br") | (NS_W, "cr") if parent_is_run => self.story.text.push('\n'),
                (NS_W, "noBreakHyphen") => self.story.text.push('\u{2011}'),
                (NS_W, "softHyphen") => self.story.text.push('\u{ad}'),
                (NS_W, "sym") => self
                    .story
                    .text
                    .push_str(&format!("[sym {}]", wattr(&c, "char").unwrap_or(""))),
                (NS_M, "t") => self.story.math.push_str(c.text().unwrap_or("")),
                (NS_W, "fldChar") => match wattr(&c, "fldCharType") {
                    Some("begin") => {
                        self.fields.push(String::new());
                        *self.story.counts.entry("复杂域".into()).or_default() += 1;
                    }
                    Some("end") => {
                        if let Some(code) = self.fields.pop() {
                            self.story.field_codes.push(code.trim().to_string());
                        }
                    }
                    _ => {}
                },
                (NS_W, "fldSimple") => self
                    .story
                    .field_codes
                    .push(wattr(&c, "instr").unwrap_or("").trim().to_string()),
                (NS_W, "bookmarkStart") => self.id("书签", wattr(&c, "name").unwrap_or("")),
                (NS_W, "tag") => self.id("内容控件 tag", wattr(&c, "val").unwrap_or("")),
                (NS_W, "hyperlink") => {
                    let target = c
                        .attribute((
                            "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
                            "id",
                        ))
                        .map(|s| format!("rel:{s}"));
                    self.id(
                        "超链接",
                        target
                            .or_else(|| wattr(&c, "anchor").map(|a| format!("#{a}")))
                            .unwrap_or_default(),
                    );
                }
                (NS_A, "blip") => self.id(
                    "图片",
                    c.attribute((
                        "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
                        "embed",
                    ))
                    .unwrap_or(""),
                ),
                (NS_W, "footnoteReference")
                | (NS_W, "endnoteReference")
                | (NS_W, "commentReference") => self.id(name, wattr(&c, "id").unwrap_or("")),
                (NS_W, "numPr") => {
                    let get = |k: &str| {
                        c.children()
                            .find(|x| is(x, NS_W, k))
                            .and_then(|x| wattr(&x, "val"))
                            .unwrap_or("")
                            .to_string()
                    };
                    self.id("列表", format!("{}:{}", get("numId"), get("ilvl")));
                }
                _ => {}
            }
            self.node(c);
            if let Some((from, dots)) = squash_from {
                let kept: String = self.story.text[from..]
                    .chars()
                    .filter(|ch| !crate::equation_numbers::is_blank(*ch))
                    .filter(|ch| !(dots && crate::equation_numbers::is_leader(*ch)))
                    .collect();
                self.story.text.truncate(from);
                self.story.text.push_str(&kept);
            }
            if ns == NS_W && name == "p" {
                self.story.text.push('\n');
            }
        }
    }
}

pub fn story_of(xml: &str) -> Result<Story> {
    story_masked(xml, None)
}

/// 同上，按 `mask` 略过、放宽一些段落（目录、编号公式的保真核对）
pub(crate) fn story_masked(xml: &str, mask: Option<&Mask>) -> Result<Story> {
    let doc = parse(xml)?;
    let mut w = Walk {
        story: Story::default(),
        fields: Vec::new(),
        mask,
        para: 0,
    };
    w.node(doc.root());
    Ok(w.story)
}

pub fn snapshot(pkg: &Package) -> Result<Snapshot> {
    let mut snap = Snapshot::default();
    for name in pkg.names() {
        let bytes = pkg.get(name).unwrap_or(&[]);
        snap.parts
            .insert(name.to_string(), hex(&Sha256::digest(bytes)));
        if name.ends_with(".rels") {
            snap.rels.insert(name.to_string(), relationships(pkg, name));
        }
    }
    for part in story_parts(pkg) {
        snap.stories
            .insert(part.clone(), story_of(&pkg.get_str(&part)?)?);
    }
    Ok(snap)
}

pub(crate) fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// 排版可以改的部件；其余部件必须逐字节不变。
pub fn may_change(part: &str) -> bool {
    matches!(
        part,
        "word/document.xml"
            | "word/styles.xml"
            | "word/settings.xml"
            | "word/footnotes.xml"
            | "word/endnotes.xml"
            | "word/stylesWithEffects.xml"
    ) || (part.starts_with("word/header") && part.ends_with(".xml"))
        || (part.starts_with("word/footer") && part.ends_with(".xml"))
}

fn first_diff(a: &str, b: &str) -> String {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let i = ac
        .iter()
        .zip(&bc)
        .position(|(x, y)| x != y)
        .unwrap_or(ac.len().min(bc.len()));
    let from = i.saturating_sub(12);
    let snip = |v: &[char]| {
        v[from.min(v.len())..(i + 12).min(v.len())]
            .iter()
            .collect::<String>()
            .replace('\n', "⏎")
    };
    format!(
        "第 {i} 个字符起不同：原「{}」→ 现「{}」",
        snip(&ac),
        snip(&bc)
    )
}

pub fn compare(before: &Snapshot, after: &Snapshot) -> Vec<Problem> {
    let mut out = Vec::new();
    let mut push = |part: &str, kind: &str, detail: String| {
        out.push(Problem {
            part: part.to_string(),
            kind: kind.to_string(),
            detail,
        })
    };
    for (name, hash) in &before.parts {
        match after.parts.get(name) {
            None => push(name, "部件丢失", "排版后的文档里没有这个部件".into()),
            Some(h) if h != hash && !may_change(name) => {
                push(name, "部件被改动", "这个部件不该被排版改动".into())
            }
            _ => {}
        }
    }
    for name in after
        .parts
        .keys()
        .filter(|n| !before.parts.contains_key(*n))
    {
        push(name, "新增部件", "排版前没有这个部件".into());
    }
    for (name, rels) in &before.rels {
        if after.rels.get(name) != Some(rels) {
            push(name, "关系变化", "部件之间的引用关系变了".into());
        }
    }
    for (part, b) in &before.stories {
        let Some(a) = after.stories.get(part) else {
            push(part, "故事丢失", "正文 / 脚注 / 页眉等部件不见了".into());
            continue;
        };
        if a.text != b.text {
            push(part, "正文文字变化", first_diff(&b.text, &a.text));
        }
        if a.deleted != b.deleted {
            push(part, "修订删除文字变化", first_diff(&b.deleted, &a.deleted));
        }
        if a.math != b.math {
            push(part, "公式文字变化", first_diff(&b.math, &a.math));
        }
        if a.field_codes != b.field_codes {
            push(
                part,
                "域代码变化",
                format!(
                    "原 {} 个 → 现 {} 个",
                    b.field_codes.len(),
                    a.field_codes.len()
                ),
            );
        }
        for (k, v) in &b.counts {
            let n = a.counts.get(k).copied().unwrap_or(0);
            if n != *v {
                push(part, "结构数量变化", format!("{k}：{v} → {n}"));
            }
        }
        for (k, v) in &a.counts {
            if !b.counts.contains_key(k) {
                push(part, "结构数量变化", format!("{k}：0 → {v}"));
            }
        }
        for (k, v) in &b.ids {
            if a.ids.get(k) != Some(v) {
                push(part, "标识变化", format!("{k} 不一致"));
            }
        }
    }
    out
}

// ---------- 规范是否生效 ----------

#[derive(Clone, Debug, Serialize)]
pub struct Check {
    pub item: String,
    pub ok: bool,
    pub detail: String,
}

pub(crate) struct StyleInfo<'a> {
    name: String,
    based_on: Option<String>,
    pub(crate) node: Node<'a, 'a>,
}

pub(crate) struct Styles<'a> {
    pub(crate) by_id: BTreeMap<String, StyleInfo<'a>>,
    pub(crate) defaults_rpr: Option<Node<'a, 'a>>,
    pub(crate) defaults_ppr: Option<Node<'a, 'a>>,
}

impl<'a> Styles<'a> {
    pub(crate) fn new(doc: &'a Document<'a>) -> Self {
        let mut by_id = BTreeMap::new();
        for s in doc.descendants().filter(|n| is(n, NS_W, "style")) {
            let id = wattr(&s, "styleId").unwrap_or("").to_string();
            let name = s
                .children()
                .find(|c| is(c, NS_W, "name"))
                .and_then(|c| wattr(&c, "val"))
                .unwrap_or("")
                .to_lowercase();
            let based_on = s
                .children()
                .find(|c| is(c, NS_W, "basedOn"))
                .and_then(|c| wattr(&c, "val"))
                .map(String::from);
            by_id.insert(
                id,
                StyleInfo {
                    name,
                    based_on,
                    node: s,
                },
            );
        }
        let find = |outer: &str, inner: &str| {
            doc.descendants()
                .find(|n| is(n, NS_W, outer))
                .and_then(|d| d.children().find(|c| is(c, NS_W, inner)))
        };
        Styles {
            by_id,
            defaults_rpr: find("rPrDefault", "rPr"),
            defaults_ppr: find("pPrDefault", "pPr"),
        }
    }

    fn id_by_name(&self, name: &str) -> Option<&str> {
        self.by_id
            .iter()
            .find(|(_, s)| s.name == name.to_lowercase())
            .map(|(id, _)| id.as_str())
    }

    /// 沿 basedOn 链找 pPr / rPr 下某个元素（最近的优先），最后看文档默认值。
    fn resolve(&self, id: &str, container: &str, el: &str) -> Option<Node<'a, 'a>> {
        let mut cur = Some(id.to_string());
        let mut guard = 0;
        while let Some(i) = cur {
            guard += 1;
            if guard > 20 {
                break;
            }
            let s = self.by_id.get(&i)?;
            if let Some(found) = s
                .node
                .children()
                .find(|c| is(c, NS_W, container))
                .and_then(|c| c.children().find(|x| is(x, NS_W, el)))
            {
                return Some(found);
            }
            cur = s.based_on.clone();
        }
        let d = if container == "rPr" {
            self.defaults_rpr
        } else {
            self.defaults_ppr
        };
        d.and_then(|d| d.children().find(|x| is(x, NS_W, el)))
    }
}

pub(crate) fn check_style(
    styles: &Styles,
    label: &str,
    id: &str,
    ts: &TextStyle,
    out: &mut Vec<Check>,
) {
    let mut add = |what: &str, ok: bool, detail: String| {
        out.push(Check {
            item: format!("{label}：{what}"),
            ok,
            detail,
        })
    };
    let fonts = styles.resolve(id, "rPr", "rFonts");
    let font_attr = |k: &str| fonts.and_then(|f| wattr(&f, k));
    let themed = fonts
        .map(|f| {
            f.attributes()
                .any(|a| a.name().ends_with("Theme") || a.name() == "cstheme")
        })
        .unwrap_or(false);
    if let Some(want) = &ts.font_east_asia {
        let got = font_attr("eastAsia").unwrap_or("（未设置）");
        add(
            "中文字体",
            same_font(got, want) && !themed,
            format!(
                "期望 {want}，实际 {got}{}",
                if themed {
                    "（仍有主题字体覆盖）"
                } else {
                    ""
                }
            ),
        );
    }
    if let Some(want) = &ts.font_latin {
        let got = font_attr("ascii").unwrap_or("（未设置）");
        add(
            "西文字体",
            same_font(got, want) && !themed,
            format!("期望 {want}，实际 {got}"),
        );
    }
    if let Some(pt) = ts.size_pt {
        let got = styles
            .resolve(id, "rPr", "sz")
            .and_then(|n| wattr(&n, "val"))
            .and_then(|v| v.parse::<f64>().ok())
            .map(|v| v / 2.0);
        add(
            "字号",
            got == Some(pt),
            format!(
                "期望 {pt} 磅，实际 {}",
                got.map(|g| format!("{g} 磅"))
                    .unwrap_or("（未设置）".into())
            ),
        );
    }
    if let Some(b) = ts.bold {
        let got = toggled(styles.resolve(id, "rPr", "b"));
        add("加粗", got == b, format!("期望 {b}，实际 {got}"));
    }
    if let Some(i) = ts.italic {
        let got = toggled(styles.resolve(id, "rPr", "i"));
        add("斜体", got == i, format!("期望 {i}，实际 {got}"));
    }
    if let Some(a) = &ts.align {
        let got = styles
            .resolve(id, "pPr", "jc")
            .and_then(|n| wattr(&n, "val"))
            .unwrap_or("left");
        add("对齐", got == a, format!("期望 {a}，实际 {got}"));
    }
    if let Some(m) = ts.line_spacing {
        let sp = styles.resolve(id, "pPr", "spacing");
        let line = sp
            .and_then(|n| wattr(&n, "line"))
            .and_then(|v| v.parse::<f64>().ok());
        let rule = sp.and_then(|n| wattr(&n, "lineRule")).unwrap_or("auto");
        let want = (240.0 * m).round();
        add(
            "行距",
            line == Some(want) && rule == "auto",
            format!(
                "期望 {m} 倍（{want}），实际 {}",
                line.map(|l| format!("{} {rule}", l))
                    .unwrap_or("（未设置）".into())
            ),
        );
    }
    if let Some(pt) = ts.line_spacing_exact_pt {
        let sp = styles.resolve(id, "pPr", "spacing");
        let line = sp
            .and_then(|n| wattr(&n, "line"))
            .and_then(|v| v.parse::<f64>().ok());
        let rule = sp.and_then(|n| wattr(&n, "lineRule")).unwrap_or("auto");
        let want = (pt * 20.0).round();
        add(
            "行距",
            line == Some(want) && rule == "exact",
            format!(
                "期望固定值 {pt} 磅（{want} exact），实际 {}",
                line.map(|l| format!("{l} {rule}"))
                    .unwrap_or("（未设置）".into())
            ),
        );
    }
    if let Some(b) = ts.page_break_before {
        let got = toggled(styles.resolve(id, "pPr", "pageBreakBefore"));
        add("段前分页", got == b, format!("期望 {b}，实际 {got}"));
    }
    if let Some(c) = ts.first_line_indent_chars {
        let ind = styles.resolve(id, "pPr", "ind");
        let chars = ind
            .and_then(|n| wattr(&n, "firstLineChars"))
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0)
            / 100.0;
        let hanging = ind.and_then(|n| wattr(&n, "hanging")).is_some();
        add(
            "首行缩进",
            (chars - c).abs() < 0.01 && !hanging,
            format!("期望 {c} 字符，实际 {chars} 字符"),
        );
    }
}

/// 核对排版规范在样式层与页面设置上是否生效，以及正文里冲突的直接格式是否已清除。
pub fn check_spec(pkg: &Package, spec: &Spec) -> Result<Vec<Check>> {
    check_spec_with_plan(pkg, spec, &Plan::default())
}

/// 同上；受保护分节里的段落不算「残留直接格式」，并核对排版计划是否落实。
pub fn check_spec_with_plan(pkg: &Package, spec: &Spec, plan: &Plan) -> Result<Vec<Check>> {
    check_spec_skipping(pkg, spec, plan, &|_| false)
}

/// 同上；`made` 认出的段（排版生成的目录，编号从 1 起）不照计划的样式映射和文字规则查
fn check_spec_skipping(
    pkg: &Package,
    spec: &Spec,
    plan: &Plan,
    made: &dyn Fn(usize) -> bool,
) -> Result<Vec<Check>> {
    let mut out = Vec::new();
    let styles_xml = pkg.get_str("word/styles.xml")?;
    let sdoc = parse(&styles_xml)?;
    let styles = Styles::new(&sdoc);
    let named = |label: &str, name: &str, ts: &TextStyle, out: &mut Vec<Check>| match styles
        .id_by_name(name)
    {
        Some(id) => check_style(&styles, label, id, ts, out),
        None => out.push(Check {
            item: format!("{label}：样式存在"),
            ok: false,
            detail: format!("找不到样式 {name}"),
        }),
    };
    named("正文", "Normal", &spec.body, &mut out);
    for h in &spec.headings {
        named(
            &format!("{} 级标题", h.level),
            &format!("heading {}", h.level),
            &h.style,
            &mut out,
        );
    }
    if let Some(c) = &spec.caption {
        named("题注", "caption", c, &mut out);
    }
    if let Some(f) = &spec.footnote {
        named("脚注", "footnote text", f, &mut out);
    }
    if let Some(t) = &spec.table_text {
        named("表格文字", "RL Table Text", t, &mut out);
    }
    if let Some(b) = &spec.bibliography {
        named("参考文献", "bibliography", b, &mut out);
    }
    // 页面设置
    let doc_xml = pkg.get_str("word/document.xml")?;
    let ddoc = parse(&doc_xml)?;
    let want = spec.page.margin_settings();
    for (i, sect) in ddoc
        .descendants()
        .filter(|n| is(n, NS_W, "sectPr"))
        .enumerate()
    {
        let mar = sect.children().find(|c| is(c, NS_W, "pgMar"));
        let bad: Vec<String> = want
            .iter()
            .filter(|(k, cm)| {
                mar.and_then(|n| wattr(&n, k))
                    .and_then(|v| v.parse::<i64>().ok())
                    != Some(cm_to_twips(*cm))
            })
            .map(|(k, _)| k.to_string())
            .collect();
        if !want.is_empty() {
            out.push(Check {
                item: format!("第 {} 节：页边距", i + 1),
                ok: bad.is_empty(),
                detail: if bad.is_empty() {
                    "符合".into()
                } else {
                    format!("不符：{}", bad.join("、"))
                },
            });
        }
        if spec.page.paper.is_none() {
            continue;
        }
        let sz = sect.children().find(|c| is(c, NS_W, "pgSz"));
        let w = sz
            .and_then(|n| wattr(&n, "w"))
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        let h = sz
            .and_then(|n| wattr(&n, "h"))
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        let ok = (w, h) == A4_TWIPS || (h, w) == A4_TWIPS;
        out.push(Check {
            item: format!("第 {} 节：纸张", i + 1),
            ok,
            detail: format!("{w}×{h}（{}）", if w > h { "横向" } else { "纵向" }),
        });
    }
    if let Some(want) = spec.page.mirror_margins {
        let got = mirrored(pkg)?;
        let label = |on: bool| if on { "开着" } else { "关着" };
        out.push(Check {
            item: "双面对称页边距".into(),
            ok: got == want,
            detail: if got == want {
                label(got).into()
            } else {
                format!("应是{}的，实际{}", label(want), label(got))
            },
        });
    }
    // 正文里残留的冲突直接格式（代码段落除外）
    let code_names: Vec<String> = spec
        .code
        .as_ref()
        .map(|c| c.style_names.iter().map(|s| s.to_lowercase()).collect())
        .unwrap_or_default();
    let is_code = |id: &str| {
        styles
            .by_id
            .get(id)
            .map(|s| {
                code_names.contains(&s.name) || s.name.contains("code") || s.name.contains("代码")
            })
            .unwrap_or(false)
            || id.to_lowercase().contains("code")
    };
    let sections = section_map(&ddoc);
    let keep = |f: &Node| {
        f.attributes().any(|a| {
            !a.name().ends_with("Theme")
                && a.name() != "cstheme"
                && a.name() != "hint"
                && spec
                    .direct_formatting
                    .keep_fonts
                    .iter()
                    .any(|k| same_font(k, a.value()))
        })
    };
    let mut leftovers = 0;
    let mut stale: BTreeMap<String, usize> = BTreeMap::new();
    let mut rule_misses = 0;
    let normal_name = styles
        .by_id
        .iter()
        .find(|(_, s)| s.name == "normal")
        .map(|(id, _)| id.clone())
        .unwrap_or_default();
    for (i, p) in ddoc.descendants().filter(|n| is(n, NS_W, "p")).enumerate() {
        if plan.is_protected(section_of(&p, &sections)) {
            continue;
        }
        let sid = p
            .children()
            .find(|c| is(c, NS_W, "pPr"))
            .and_then(|pp| pp.children().find(|c| is(c, NS_W, "pStyle")))
            .and_then(|s| wattr(&s, "val"))
            .unwrap_or("");
        let sname = styles
            .by_id
            .get(if sid.is_empty() {
                normal_name.as_str()
            } else {
                sid
            })
            .map(|s| s.name.clone())
            .unwrap_or_default();
        let text: String = p
            .descendants()
            .filter(|n| is(n, NS_W, "t") && !n.ancestors().any(|a| is(&a, NS_W, "txbxContent")))
            .filter_map(|n| n.text())
            .collect();
        match plan.rule_for(&text) {
            _ if made(i + 1) => {}
            Some(t) if t != sname => rule_misses += 1,
            Some(_) => {}
            None if plan.style_map.contains_key(&sname)
                && !plan.style_map.values().any(|v| *v == sname) =>
            {
                *stale.entry(sname.clone()).or_default() += 1
            }
            None => {}
        }
        if is_code(sid) {
            continue;
        }
        for r in p.children().flat_map(|c| {
            if is(&c, NS_W, "r") {
                vec![c]
            } else {
                c.descendants()
                    .filter(|d| is(d, NS_W, "r") && !d.ancestors().any(|a| is(&a, NS_M, "oMath")))
                    .collect()
            }
        }) {
            if let Some(rpr) = r.children().find(|c| is(c, NS_W, "rPr")) {
                let has = |n: &str| rpr.children().any(|c| is(&c, NS_W, n));
                let fonts_left = rpr
                    .children()
                    .find(|c| is(c, NS_W, "rFonts"))
                    .is_some_and(|f| !keep(&f));
                if (spec.direct_formatting.strip_fonts && fonts_left)
                    || (spec.direct_formatting.strip_sizes && (has("sz") || has("szCs")))
                {
                    leftovers += 1;
                }
            }
        }
    }
    out.push(Check {
        item: "正文：冲突的直接字体 / 字号已清除".into(),
        ok: leftovers == 0,
        detail: format!("残留 {leftovers} 处"),
    });
    out.extend(check_picture_lines(pkg, &styles, plan)?);
    if !plan.style_map.is_empty() {
        out.push(Check {
            item: "排版计划：需映射的样式已不再使用".into(),
            ok: stale.is_empty(),
            detail: if stale.is_empty() {
                "符合".into()
            } else {
                stale
                    .iter()
                    .map(|(k, v)| format!("{k} 仍有 {v} 段"))
                    .collect::<Vec<_>>()
                    .join("、")
            },
        });
    }
    if !plan.paragraph_rules.is_empty() {
        out.push(Check {
            item: "排版计划：按文字识别的段落已套用目标样式".into(),
            ok: rule_misses == 0,
            detail: format!("未套用 {rule_misses} 段"),
        });
    }
    Ok(out)
}

/// 样式部件；原稿没有的（最简的文档）当成空的
fn styles_xml_of(pkg: &Package) -> Result<String> {
    if pkg.get("word/styles.xml").is_none() {
        return Ok(format!(r#"<w:styles xmlns:w="{NS_W}"/>"#));
    }
    pkg.get_str("word/styles.xml")
}

/// `settings.xml` 里开着双面对称页边距
fn mirrored(pkg: &Package) -> Result<bool> {
    let Ok(xml) = pkg.get_str("word/settings.xml") else {
        return Ok(false);
    };
    Ok(parse(&xml)?
        .root_element()
        .children()
        .any(|n| is(&n, NS_W, "mirrorMargins") && crate::dom::on(n)))
}

/// 段里自己的嵌入式图（`wp:inline`，没写 `position:absolute` 的 VML 形状；文本框里的归里面那一段，兼容副本不算）
fn inline_pictures<'a, 'i>(p: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    p.descendants().filter(move |d| {
        let shown = is(d, crate::images::NS_WP, "inline")
            || (d.tag_name().namespace() == Some(NS_V)
                && d.tag_name().name() != "shapetype"
                && d.parent()
                    .is_some_and(|x| is(&x, NS_W, "pict") || is(&x, NS_W, "object"))
                && !d
                    .attribute("style")
                    .unwrap_or("")
                    .replace(' ', "")
                    .contains("position:absolute"));
        shown && !crate::dom::in_fallback(*d) && d.ancestors().find(|a| is(a, NS_W, "p")) == Some(p)
    })
}

/// 嵌入式图的高（磅）；看不出来交 None
fn picture_height(d: Node) -> Option<f64> {
    if is(&d, crate::images::NS_WP, "inline") {
        let ext = d.children().find(|c| c.tag_name().name() == "extent")?;
        return Some(ext.attribute("cy")?.trim().parse::<f64>().ok()? / 12700.0);
    }
    let style = d.attribute("style")?;
    let (_, v) = style
        .split(';')
        .filter_map(|x| x.split_once(':'))
        .find(|(k, _)| k.trim() == "height")?;
    let v = v.trim();
    let unit = v.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    let n: f64 = v[..v.len() - unit.len()].parse().ok()?;
    match unit.trim() {
        "pt" => Some(n),
        "in" => Some(n * 72.0),
        "cm" => Some(n * 72.0 / 2.54),
        "mm" => Some(n * 72.0 / 25.4),
        "px" | "" => Some(n * 0.75),
        _ => None,
    }
}

/// 有嵌入式图的一段和它生效的行距
pub(crate) struct PictureLine {
    pub(crate) part: String,
    /// 部件里第几段（从 1 起，正文的和「读」的编号一样）
    pub(crate) para: usize,
    /// 段落样式和它继承的样式的 ID
    pub(crate) chain: Vec<String>,
    /// `w:lineRule`、`w:line`
    pub(crate) rule: Option<String>,
    pub(crate) line: Option<String>,
    /// 最高的那张图（磅）；有一张看不出来就是 None
    pub(crate) height: Option<f64>,
    /// 这一段的字
    pub(crate) text: String,
}

impl PictureLine {
    pub(crate) fn exact(&self) -> bool {
        self.rule.as_deref() == Some("exact")
    }

    /// 给人看的位置
    pub(crate) fn label(&self) -> String {
        if self.part == "word/document.xml" {
            format!("第 {} 段", self.para)
        } else {
            format!("{} 第 {} 段", self.part, self.para)
        }
    }
}

/// 有嵌入式图的段（批注里的不算；`skip` 说的正文分节不看）和各自生效的行距
pub(crate) fn picture_lines(
    pkg: &Package,
    styles: &Styles,
    skip: &dyn Fn(usize) -> bool,
) -> Result<Vec<PictureLine>> {
    let default_para = styles
        .by_id
        .iter()
        .find(|(_, s)| {
            wattr(&s.node, "type") == Some("paragraph") && flagged(wattr(&s.node, "default"))
        })
        .map(|(id, _)| id.as_str());
    let mut out = Vec::new();
    for part in story_parts(pkg) {
        if part.ends_with("comments.xml") {
            continue;
        }
        let xml = pkg.get_str(&part)?;
        let doc = parse(&xml)?;
        let main = part == "word/document.xml";
        let sections = section_map(&doc);
        for (i, p) in doc.descendants().filter(|n| is(n, NS_W, "p")).enumerate() {
            let mut pics = inline_pictures(p).peekable();
            if pics.peek().is_none() || (main && skip(section_of(&p, &sections))) {
                continue;
            }
            let height = pics.try_fold(0f64, |h, d| picture_height(d).map(|x| h.max(x)));
            let ppr = child(p, "pPr");
            let id = ppr
                .and_then(|pp| child(pp, "pStyle"))
                .and_then(|s| wattr(&s, "val"));
            let chain = style_chain(styles, id.or(default_para));
            let mut acc = BTreeMap::new();
            layer(&mut acc, styles.defaults_ppr, &["spacing"]);
            for s in &chain {
                layer(&mut acc, child(*s, "pPr"), &["spacing"]);
            }
            layer(&mut acc, ppr, &["spacing"]);
            let get = |k: &str| acc.get("spacing").and_then(|a| a.get(k)).cloned();
            let mut text = String::new();
            crate::outline::para_text(p, &mut text);
            out.push(PictureLine {
                part: part.clone(),
                para: i + 1,
                chain: chain
                    .iter()
                    .filter_map(|s| wattr(s, "styleId").map(str::to_string))
                    .collect(),
                rule: get("lineRule"),
                line: get("line"),
                height,
                text,
            });
        }
    }
    Ok(out)
}

/// 含嵌入式图的段（受保护的分节除外），生效的行距不能是固定值：图会被裁成一条
fn check_picture_lines(pkg: &Package, styles: &Styles, plan: &Plan) -> Result<Vec<Check>> {
    let lines = picture_lines(pkg, styles, &|sect| plan.is_protected(sect))?;
    let fixed = lines
        .iter()
        .any(|l| matches!(l.rule.as_deref(), Some("exact" | "atLeast")));
    let mut cut: Vec<String> = lines
        .iter()
        .filter(|l| l.exact())
        .map(PictureLine::label)
        .collect();
    // 没有图、或图所在的段没用磅值行距的不列这一项
    if !fixed {
        return Ok(Vec::new());
    }
    let more = cut.len().saturating_sub(10);
    Ok(vec![Check {
        item: "图片：所在段的行距不裁图".into(),
        ok: cut.is_empty(),
        detail: if cut.is_empty() {
            "有嵌入式图片的段都不是固定行距".into()
        } else {
            cut.truncate(10);
            format!(
                "固定行距会把图裁成一条：{}{}",
                cut.join("、"),
                if more > 0 {
                    format!("，还有 {more} 段")
                } else {
                    String::new()
                }
            )
        },
    }])
}

/// 按样式名核对几类样子（目录分级、表注……）：(报告里的名字, 样式名, 规范)
pub(crate) fn check_named(
    pkg: &Package,
    list: &[(String, String, &TextStyle)],
) -> Result<Vec<Check>> {
    let styles_xml = pkg.get_str("word/styles.xml")?;
    let sdoc = parse(&styles_xml)?;
    let styles = Styles::new(&sdoc);
    let mut out = Vec::new();
    for (label, name, ts) in list {
        match styles.id_by_name(name) {
            Some(id) => check_style(&styles, label, id, ts, &mut out),
            None => out.push(Check {
                item: format!("{label}：样式存在"),
                ok: false,
                detail: format!("找不到样式 {name}"),
            }),
        }
    }
    Ok(out)
}

/// 正文顶层元素 → 所在分节（从 1 开始）。分节符在段落属性里，属于该段所在的节。
fn section_map(doc: &Document) -> std::collections::HashMap<roxmltree::NodeId, usize> {
    let mut map = std::collections::HashMap::new();
    let Some(body) = doc.descendants().find(|n| is(n, NS_W, "body")) else {
        return map;
    };
    let mut no = 1;
    for c in body.children().filter(|c| c.is_element()) {
        map.insert(c.id(), no);
        if is(&c, NS_W, "p")
            && c.children()
                .any(|pp| is(&pp, NS_W, "pPr") && pp.children().any(|s| is(&s, NS_W, "sectPr")))
        {
            no += 1;
        }
    }
    map
}

fn section_of(n: &Node, map: &std::collections::HashMap<roxmltree::NodeId, usize>) -> usize {
    n.ancestors()
        .find_map(|a| map.get(&a.id()).copied())
        .unwrap_or(0)
}

// ---------- 受保护分节的外观核对（与排版器的冻结逻辑分开实现） ----------

pub(crate) type Attrs = BTreeMap<String, String>;

/// 默认值：缺省与写成默认值视为相同
fn default_of(el: &str, attr: &str) -> &'static str {
    match (el, attr) {
        ("spacing", "line") => "240",
        (_, "lineRule") => "auto",
        ("jc", "val") => "left",
        ("color", "val") => "auto",
        ("sz" | "szCs", "val") => "20",
        _ => "0",
    }
}

fn normalized(el: &str, attrs: Option<&Attrs>) -> String {
    const TOGGLE: &[&str] = &["b", "bCs", "pageBreakBefore"];
    if TOGGLE.contains(&el) {
        let on = attrs.is_some_and(|a| {
            !matches!(
                a.get("val").map(String::as_str),
                Some("0" | "false" | "off")
            )
        });
        return if on { "on".into() } else { "off".into() };
    }
    let Some(a) = attrs else { return String::new() };
    let mut parts: Vec<String> = a
        .iter()
        .filter(|(k, v)| v.as_str() != default_of(el, k) && !(el == "jc" && v.as_str() == "start"))
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    parts.sort();
    parts.join(",")
}

/// 一层属性叠到 acc 上；字体按槽位（ascii / hAnsi / eastAsia / cs）合并，主题字体与显式字体互相覆盖。
pub(crate) fn layer(acc: &mut BTreeMap<String, Attrs>, container: Option<Node>, keys: &[&str]) {
    let Some(c) = container else { return };
    for e in c.children().filter(|e| {
        e.is_element()
            && e.tag_name().namespace() == Some(NS_W)
            && keys.contains(&e.tag_name().name())
    }) {
        let name = e.tag_name().name().to_string();
        let slot = acc.entry(name.clone()).or_default();
        let is_theme = |n: &str| n.ends_with("Theme") || n == "cstheme";
        // 同一元素里主题字体优先于显式字体：先放显式，再放主题
        let mut attrs: Vec<_> = e
            .attributes()
            .filter(|a| a.namespace() == Some(NS_W))
            .collect();
        attrs.sort_by_key(|a| is_theme(a.name()));
        for a in attrs {
            if name == "rFonts" {
                let slot_name = if a.name() == "cstheme" {
                    "cs"
                } else {
                    a.name().trim_end_matches("Theme")
                };
                let v = if is_theme(a.name()) {
                    format!("theme:{}", a.value())
                } else {
                    a.value().to_string()
                };
                slot.insert(slot_name.to_string(), v);
            } else {
                slot.insert(a.name().to_string(), a.value().to_string());
            }
        }
    }
}

pub(crate) fn style_chain<'a>(styles: &Styles<'a>, id: Option<&str>) -> Vec<Node<'a, 'a>> {
    let mut out = Vec::new();
    let mut cur = id.map(String::from);
    while let Some(i) = cur {
        let Some(s) = styles.by_id.get(&i) else { break };
        if out.len() > 20 {
            break;
        }
        out.push(s.node);
        cur = s.based_on.clone();
    }
    out.reverse();
    out
}

/// 段落的有效外观签名：段落属性 + 段落标记 + 每个 run
fn appearance(p: Node, styles: &Styles, default_para: Option<&str>) -> String {
    const PK: &[&str] = &["spacing", "ind", "jc", "pageBreakBefore"];
    const RK: &[&str] = &["rFonts", "b", "bCs", "color", "sz", "szCs"];
    let ppr = child(p, "pPr");
    let pstyle = ppr
        .and_then(|pp| child(pp, "pStyle"))
        .and_then(|s| wattr(&s, "val"))
        .map(String::from);
    let pchain = style_chain(styles, pstyle.as_deref().or(default_para));
    let mut para = BTreeMap::new();
    layer(&mut para, styles.defaults_ppr, PK);
    for s in &pchain {
        layer(&mut para, child(*s, "pPr"), PK);
    }
    layer(&mut para, ppr, PK);
    let run_sig = |rpr: Option<Node>| {
        let rstyle = rpr
            .and_then(|r| child(r, "rStyle"))
            .and_then(|s| wattr(&s, "val"))
            .map(String::from);
        let mut acc = BTreeMap::new();
        layer(&mut acc, styles.defaults_rpr, RK);
        for s in &pchain {
            layer(&mut acc, child(*s, "rPr"), RK);
        }
        for s in style_chain(styles, rstyle.as_deref()) {
            layer(&mut acc, child(s, "rPr"), RK);
        }
        layer(&mut acc, rpr, RK);
        RK.iter()
            .map(|k| format!("{k}[{}]", fonts_norm(k, acc.get(*k))))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut sig = PK
        .iter()
        .map(|k| format!("{k}[{}]", normalized(k, para.get(*k))))
        .collect::<Vec<_>>()
        .join(" ");
    sig.push_str(&format!(
        " | 标记 {}",
        run_sig(ppr.and_then(|pp| child(pp, "rPr")))
    ));
    for r in p.descendants().filter(|n| {
        is(n, NS_W, "r")
            && !n
                .ancestors()
                .any(|a| is(&a, NS_W, "txbxContent") || is(&a, NS_M, "oMath"))
    }) {
        if r.ancestors()
            .skip(1)
            .find(|a| is(a, NS_W, "p"))
            .map(|a| a.id())
            != Some(p.id())
        {
            continue;
        }
        sig.push_str(&format!(" | {}", run_sig(child(r, "rPr"))));
    }
    sig
}

fn fonts_norm(k: &str, a: Option<&Attrs>) -> String {
    if k != "rFonts" {
        return normalized(k, a);
    }
    let Some(a) = a else { return String::new() };
    ["ascii", "hAnsi", "eastAsia", "cs"]
        .iter()
        .map(|slot| {
            let v = a.get(*slot).map(String::as_str).unwrap_or("");
            let canon = ["宋体", "黑体", "楷体", "仿宋", "新宋体", "微软雅黑", "等线"]
                .iter()
                .find(|zh| same_font(zh, v))
                .map(|s| s.to_string())
                .unwrap_or_else(|| v.to_string());
            format!("{slot}={canon}")
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// 受保护分节（如封面）排版前后的有效外观必须一致。
pub fn check_protected(before: &Package, after: &Package, plan: &Plan) -> Result<Vec<Problem>> {
    check_protected_mapped(before, after, plan, &|i| i)
}

/// 同上；`map` 把排版前的段落下标（从 0 起）换成排版后的（目录插进、删掉了段落时）
pub(crate) fn check_protected_mapped(
    before: &Package,
    after: &Package,
    plan: &Plan,
    map: &dyn Fn(usize) -> usize,
) -> Result<Vec<Problem>> {
    if plan.protect_sections.is_empty() {
        return Ok(Vec::new());
    }
    // 按段落在文档里的次序对：结构类排版可能在前面加分节符，分节号会变，段落的次序不变
    type Sig = (usize, usize, String, String);
    let sigs = |pkg: &Package, pick: &dyn Fn(usize, usize) -> bool| -> Result<Vec<Sig>> {
        let sx = styles_xml_of(pkg)?;
        let sdoc = parse(&sx)?;
        let styles = Styles::new(&sdoc);
        let default_para = sdoc
            .descendants()
            .find(|n| {
                is(n, NS_W, "style")
                    && wattr(n, "type") == Some("paragraph")
                    && flagged(wattr(n, "default"))
            })
            .and_then(|n| wattr(&n, "styleId"))
            .map(String::from);
        let dx = pkg.get_str("word/document.xml")?;
        let ddoc = parse(&dx)?;
        let map = section_map(&ddoc);
        Ok(ddoc
            .descendants()
            .filter(|n| is(n, NS_W, "p"))
            .enumerate()
            .filter(|(i, n)| pick(*i, section_of(n, &map)))
            .map(|(i, p)| {
                let text: String = p
                    .descendants()
                    .filter(|n| is(n, NS_W, "t"))
                    .filter_map(|n| n.text())
                    .collect();
                (
                    i,
                    section_of(&p, &map),
                    text.chars().take(20).collect(),
                    appearance(p, &styles, default_para.as_deref()),
                )
            })
            .collect())
    };
    let a = sigs(before, &|_, section| plan.is_protected(section))?;
    let wanted: std::collections::BTreeSet<usize> = a.iter().map(|x| map(x.0)).collect();
    let b = sigs(after, &|i, _| wanted.contains(&i))?;
    let mut out = Vec::new();
    if a.len() != b.len() {
        out.push(Problem {
            part: "word/document.xml".into(),
            kind: "保护区域外观变化".into(),
            detail: format!("受保护段落数 {} → {}", a.len(), b.len()),
        });
        return Ok(out);
    }
    for (i, (x, y)) in a.iter().zip(&b).enumerate() {
        if x.3 != y.3 {
            out.push(Problem {
                part: "word/document.xml".into(),
                kind: "保护区域外观变化".into(),
                detail: format!(
                    "第 {} 节第 {} 个受保护段落「{}」：{} → {}",
                    x.1,
                    i + 1,
                    x.2,
                    x.3,
                    y.3
                ),
            });
        }
    }
    Ok(out)
}

/// 排版结果的全部核对：保真（结构类排版允许的改动之外一概不许变）+ 受保护分节的外观 + 规范与结构逐项是否生效。
pub fn verify_all(
    before: &Package,
    after: &Package,
    spec: &Spec,
    plan: &Plan,
) -> Result<(Vec<Problem>, Vec<Check>)> {
    let mut problems = crate::verify::structure::compare(before, after, spec, plan)?;
    // 目录插进、删掉了段落时，受保护段落和段前分页按挪过的编号对
    let ex = crate::verify::extras::expect(before, after, spec, plan)?;
    if ex.shifted() {
        problems.extend(check_protected_mapped(before, after, plan, &|i| {
            ex.map(i + 1) - 1
        })?);
    } else {
        problems.extend(check_protected(before, after, plan)?);
    }
    // 规范没写对称页边距：文档原来的设置不许变
    if spec.page.mirror_margins.is_none() && mirrored(before)? != mirrored(after)? {
        problems.push(Problem {
            part: "word/settings.xml".into(),
            kind: "双面对称页边距变化".into(),
            detail: "规范没写 mirror_margins，文档的设置却变了".into(),
        });
    }
    let mut checks = check_spec_skipping(after, spec, plan, &|n| ex.in_toc(n))?;
    checks.extend(crate::verify::extras::style_checks(after, spec)?);
    checks.extend(crate::verify::structure::check(before, after, spec, plan)?);
    if ex.shifted() {
        checks.extend(check_page_breaks_mapped(before, after, &|n| ex.back(n))?);
    } else {
        checks.extend(check_page_breaks(before, after)?);
    }
    checks.extend(check_own_indents(before, after)?);
    Ok((problems, checks))
}

// ---------- 自带的缩进没有被继承来的字符缩进盖掉（W5；与排版器分开实现） ----------
//
// Word 里字符单位的缩进（firstLineChars / hangingChars）优先于磅值，ind 的属性又是一个个分别继承的。
// 样式或段落自己用磅值写了首行 / 悬挂缩进、没写字符缩进，排版后却继承到了原来没有的字符缩进，就被盖掉了。

/// 沿样式链找 ind 的某个属性（最近的优先），最后看文档默认值
fn ind_attr(styles: &Styles, id: Option<&str>, attr: &str) -> i64 {
    let parse = |n: Node| wattr(&n, attr).and_then(|v| v.parse::<i64>().ok());
    let mut cur = id.map(String::from);
    let mut guard = 0;
    while let Some(i) = cur {
        guard += 1;
        let Some(s) = styles.by_id.get(&i) else { break };
        if guard > 20 {
            break;
        }
        if let Some(v) = child(s.node, "pPr")
            .and_then(|pp| child(pp, "ind"))
            .and_then(parse)
        {
            return v;
        }
        cur = s.based_on.clone();
    }
    styles
        .defaults_ppr
        .and_then(|d| child(d, "ind"))
        .and_then(parse)
        .unwrap_or(0)
}

/// 自己用磅值写了首行 / 悬挂缩进、没写字符缩进
fn own_twips_indent(ind: Option<Node>) -> bool {
    ind.is_some_and(|i| {
        (wattr(&i, "firstLine").is_some() || wattr(&i, "hanging").is_some())
            && wattr(&i, "firstLineChars").is_none()
            && wattr(&i, "hangingChars").is_none()
    })
}

pub fn check_own_indents(before: &Package, after: &Package) -> Result<Vec<Check>> {
    let (bs, as_) = (styles_xml_of(before)?, styles_xml_of(after)?);
    if !as_.contains("Chars=\"") {
        return Ok(Vec::new());
    }
    let (bdoc, adoc) = (parse(&bs)?, parse(&as_)?);
    let (bst, ast) = (Styles::new(&bdoc), Styles::new(&adoc));
    let default_of = |d: &Document| {
        d.descendants()
            .find(|s| {
                is(s, NS_W, "style")
                    && wattr(s, "type") == Some("paragraph")
                    && flagged(wattr(s, "default"))
            })
            .and_then(|s| wattr(&s, "styleId").map(String::from))
    };
    let (bdef, adef) = (default_of(&bdoc), default_of(&adoc));
    // 这个样式（排版前后各自的样式表）是否让磅值缩进被新的字符缩进盖掉
    let leaked = |id: Option<&str>, before_id: Option<&str>| {
        ["firstLineChars", "hangingChars"]
            .iter()
            .any(|k| ind_attr(&ast, id, k) != 0 && ind_attr(&bst, before_id, k) == 0)
    };
    let mut bad = Vec::new();
    for (id, s) in &ast.by_id {
        if wattr(&s.node, "type") != Some("paragraph") {
            continue;
        }
        let ind = child(s.node, "pPr").and_then(|pp| child(pp, "ind"));
        if own_twips_indent(ind) && leaked(Some(id), Some(id)) {
            bad.push(format!("样式「{}」", s.name));
        }
    }
    let ddoc_xml = after.get_str("word/document.xml")?;
    let ddoc = parse(&ddoc_xml)?;
    let mut paras = 0;
    for p in ddoc.descendants().filter(|n| {
        is(n, NS_W, "p")
            && !n
                .ancestors()
                .skip(1)
                .any(|a| is(&a, NS_W, "tbl") || is(&a, NS_W, "txbxContent"))
    }) {
        let ppr = child(p, "pPr");
        let ind = ppr.and_then(|pp| child(pp, "ind"));
        if !own_twips_indent(ind) {
            continue;
        }
        let sid = ppr
            .and_then(|pp| child(pp, "pStyle"))
            .and_then(|s| wattr(&s, "val"))
            .map(String::from);
        let (a_id, b_id) = (sid.clone().or(adef.clone()), sid.or(bdef.clone()));
        if leaked(a_id.as_deref(), b_id.as_deref()) {
            paras += 1;
        }
    }
    if paras > 0 {
        bad.push(format!("段落 {paras} 个"));
    }
    Ok(vec![Check {
        item: "自带缩进：没有被继承来的字符缩进盖掉".into(),
        ok: bad.is_empty(),
        detail: if bad.is_empty() {
            "参考文献、编号列表等自己的悬挂 / 首行缩进照样生效".into()
        } else {
            format!("自己的磅值缩进会被正文的字符缩进盖掉：{}", bad.join("、"))
        },
    }])
}

// ---------- 段前分页不和已有的分页叠加（W5；与排版器分开实现） ----------
//
// 段落要「段前分页」，而它前面已经另起了一页（分节符后隔着空段落、上一段以分页符结尾、
// 空段落自己段前分页），Word 会再分一次页，多出一张空白页；紧挨着的上一段也段前分页（一个标题分两段写），
// 标题会被拆到两页。只算排版带来的：原文档里本来就这样的不算。

#[derive(Clone, Copy)]
enum Block {
    Para {
        blank: bool,
        ends_break: bool,
        pbb: bool,
        sect: Option<usize>,
    },
    Table,
}

/// 开关属性写的是开（核对这边自己的一份，不用 `dom::yes`）
pub(crate) fn flagged(v: Option<&str>) -> bool {
    matches!(v, Some("1" | "true" | "on"))
}

fn toggled(n: Option<Node>) -> bool {
    n.is_some_and(|n| !matches!(wattr(&n, "val"), Some("0" | "false" | "off")))
}

/// 段落里最后一样看得见的东西：Some(true) 分页符，Some(false) 别的，None 没有
fn last_seen(p: Node) -> Option<bool> {
    let mut last = None;
    for d in p.descendants().skip(1) {
        if d.ancestors().any(|a| {
            is(&a, NS_W, "txbxContent")
                || is(&a, NS_W, "pPr")
                || is(&a, NS_W, "rPr")
                || is(&a, NS_M, "oMath")
        }) {
            continue;
        }
        if is(&d, NS_M, "oMath") {
            last = Some(false);
        } else if is(&d, NS_W, "br") {
            last = Some(wattr(&d, "type") == Some("page"));
        } else if is(&d, NS_W, "t") {
            if d.text().is_some_and(|t| !t.trim().is_empty()) {
                last = Some(false);
            }
        } else if ["tab", "ptab", "sym", "drawing", "pict", "object"]
            .iter()
            .any(|k| is(&d, NS_W, k))
        {
            last = Some(false);
        }
    }
    last
}

fn blocks_of(
    n: Node,
    styles: &Styles,
    default_para: Option<&str>,
    out: &mut Vec<(Block, String, usize)>,
    sects: &mut Vec<bool>,
    ord: &mut usize,
) {
    let page_type = |s: Node| {
        !matches!(
            s.children()
                .find(|c| is(c, NS_W, "type"))
                .and_then(|t| wattr(&t, "val")),
            Some("continuous" | "nextColumn")
        )
    };
    for c in n.children().filter(|c| c.is_element()) {
        if is(&c, NS_W, "p") {
            *ord += 1;
            let me = *ord;
            *ord += c.descendants().skip(1).filter(|d| is(d, NS_W, "p")).count();
            let ppr = child(c, "pPr");
            let sid = ppr
                .and_then(|pp| child(pp, "pStyle"))
                .and_then(|s| wattr(&s, "val"))
                .or(default_para);
            let pbb = match ppr.and_then(|pp| child(pp, "pageBreakBefore")) {
                Some(direct) => toggled(Some(direct)),
                None => toggled(sid.and_then(|id| styles.resolve(id, "pPr", "pageBreakBefore"))),
            };
            let sect = ppr.and_then(|pp| child(pp, "sectPr")).map(|s| {
                sects.push(page_type(s));
                sects.len() - 1
            });
            let last = last_seen(c);
            let text: String = c
                .descendants()
                .filter(|d| is(d, NS_W, "t") && !d.ancestors().any(|a| is(&a, NS_W, "txbxContent")))
                .filter_map(|d| d.text())
                .collect();
            out.push((
                Block::Para {
                    blank: last.is_none(),
                    ends_break: last == Some(true),
                    pbb,
                    sect,
                },
                text.chars().take(20).collect(),
                me,
            ));
        } else if is(&c, NS_W, "tbl") {
            *ord += c.descendants().filter(|d| is(d, NS_W, "p")).count();
            out.push((Block::Table, String::new(), 0));
        } else if is(&c, NS_W, "sectPr") {
            sects.push(page_type(c));
        } else if c.tag_name().namespace() != Some(NS_M) {
            blocks_of(c, styles, default_para, out, sects, ord);
        }
    }
}

/// 按段落次序：每段的段前分页是否叠在已有的分页上；段落开头文字；段落编号
fn doubled_breaks(pkg: &Package) -> Result<Vec<(bool, String, usize)>> {
    let styles_xml = styles_xml_of(pkg)?;
    let sdoc = parse(&styles_xml)?;
    let styles = Styles::new(&sdoc);
    let default_para = sdoc
        .descendants()
        .find(|s| {
            is(s, NS_W, "style")
                && wattr(s, "type") == Some("paragraph")
                && flagged(wattr(s, "default"))
        })
        .and_then(|s| wattr(&s, "styleId"));
    let doc_xml = pkg.get_str("word/document.xml")?;
    let ddoc = parse(&doc_xml)?;
    let Some(body) = ddoc.descendants().find(|n| is(n, NS_W, "body")) else {
        return Ok(Vec::new());
    };
    let (mut items, mut sects) = (Vec::new(), Vec::new());
    blocks_of(body, &styles, default_para, &mut items, &mut sects, &mut 0);
    // 从前往后走：现在是不是在「刚另起的一页」上
    enum At {
        Flow,
        NewSection(usize),
        AfterBreak,
        /// 上一段有字并且段前分页
        AfterBrokenText,
    }
    let mut at = At::Flow;
    let mut out = Vec::new();
    for (b, text, ord) in items {
        let Block::Para {
            blank,
            ends_break,
            pbb,
            sect,
        } = b
        else {
            at = At::Flow;
            continue;
        };
        let doubled = pbb
            && match at {
                At::Flow => false,
                At::NewSection(blanks) => blanks > 0,
                At::AfterBreak | At::AfterBrokenText => true,
            };
        out.push((doubled, text, ord));
        // 段落带的分节符结束的是它所在的一节；下一节怎么开始看下一个分节符的类型
        at = if sect.is_some_and(|k| sects.get(k + 1).copied().unwrap_or(true)) {
            At::NewSection(0)
        } else if ends_break || (blank && pbb) {
            At::AfterBreak
        } else if blank {
            match at {
                At::NewSection(n) => At::NewSection(n + 1),
                At::AfterBrokenText => At::Flow,
                other => other,
            }
        } else if pbb {
            At::AfterBrokenText
        } else {
            At::Flow
        };
    }
    Ok(out)
}

/// 段前分页有没有叠在已有的分页上（会多出空白页）。文档里没有段前分页就不出这一项。
pub fn check_page_breaks(before: &Package, after: &Package) -> Result<Vec<Check>> {
    let b = doubled_breaks(before)?;
    let a = doubled_breaks(after)?;
    let any_pbb = {
        let styles_xml = styles_xml_of(after)?;
        styles_xml.contains("pageBreakBefore")
            || after
                .get_str("word/document.xml")?
                .contains("pageBreakBefore")
    };
    if !any_pbb {
        return Ok(Vec::new());
    }
    let same_count = a.len() == b.len();
    let bad: Vec<&String> = a
        .iter()
        .enumerate()
        .filter(|(i, (d, _, _))| *d && !(same_count && b[*i].0))
        .map(|(_, (_, t, _))| t)
        .collect();
    Ok(vec![page_break_check(&bad)])
}

/// 同上，目录插进、删掉了段落时：`back` 把排版后的段落编号换回排版前的（目录自己的那几段是 None，不比）
pub(crate) fn check_page_breaks_mapped(
    before: &Package,
    after: &Package,
    back: &dyn Fn(usize) -> Option<usize>,
) -> Result<Vec<Check>> {
    let any_pbb = styles_xml_of(after)?.contains("pageBreakBefore")
        || after
            .get_str("word/document.xml")?
            .contains("pageBreakBefore");
    if !any_pbb {
        return Ok(Vec::new());
    }
    let was: std::collections::BTreeSet<usize> = doubled_breaks(before)?
        .into_iter()
        .filter(|x| x.0)
        .map(|x| x.2)
        .collect();
    let a = doubled_breaks(after)?;
    let bad: Vec<&String> = a
        .iter()
        .filter(|(d, _, ord)| *d && back(*ord).is_some_and(|b| !was.contains(&b)))
        .map(|(_, t, _)| t)
        .collect();
    Ok(vec![page_break_check(&bad)])
}

fn page_break_check(bad: &[&String]) -> Check {
    Check {
        item: "段前分页：不多出空白页、不拆开标题".into(),
        ok: bad.is_empty(),
        detail: if bad.is_empty() {
            "没有多出的空白页".into()
        } else {
            format!(
                "{} 处段前分页多余（前面已经另起一页，或紧跟在另一段段前分页的段落后面）：{}",
                bad.len(),
                bad.iter()
                    .take(5)
                    .map(|t| format!("「{t}」"))
                    .collect::<Vec<_>>()
                    .join("、")
            )
        },
    }
}
