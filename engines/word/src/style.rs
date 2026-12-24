//! 改样式和页面（`word_style`；站主定的范围见 `docs/decisions.md`「排版」）。
//!
//! - 样式：按内置名（Normal、heading 1、caption）或 Word 里显示的名字（正文、标题 1、题注）找，也认样式 ID 和别名；
//!   改字体、字号、粗斜、颜色、对齐、行距、段前段后、首行缩进、段前分页。文档里没有的内置样式按名字新建（和 `format` 一样）。
//! - 用这些样式的段落里，和这次改的项冲突的直接格式清掉（照 `format` 的规矩：有含义的加粗、斜体、上下标、下划线不动，
//!   黑体、楷体这类有意为之的字体不动，编号列表和参考文献的缩进不动），不然样式改了也看不出来。
//! - 页面：纸张（A4、A3、A5、B5、Letter、Legal）、方向、页边距、页眉页脚距边界、装订线，每一节都改。
//! - 不对点名的段直接改格式（会留下手动格式，以后按规范排版时又被清掉）。
//!
//! - 样式设了固定行距、用它的段里有嵌入式图时照做（样式是用户点名要的），在 `warnings` 里说哪几段的图会被裁。
//!
//! 写出前用另一个解析器核对：文字、域、图片、公式一个不差（`verify::compare`），子元素顺序没排错，
//! 每个样式的每一项、每一节的页面都生效，冲突的直接格式清干净；核对不过不交文件。

use std::collections::{BTreeMap, BTreeSet};

use engine_core::Cancel;
use roxmltree::Node;
use serde::{Deserialize, Serialize};

use crate::dom::{is, wattr, yes};
use crate::format::{Resolver, apply_text_style, create_builtin, q, style_mut};
use crate::package::{Package, story_parts};
use crate::spec::{DirectFormatting, Margins, TextStyle, cm_to_twips, same_font};
use crate::structure::SECT_ORDER;
use crate::verify::{self, Check};
use crate::xml::{self, El, unescape};
use crate::{Document, Error, NS_M, NS_W, Result};

/// 改一个样式
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct StyleSet {
    /// 样式：内置名（Normal、heading 1、caption）或 Word 里显示的名字（正文、标题 1、题注），不分大小写
    pub style: String,
    #[serde(flatten)]
    pub set: TextStyle,
}

/// 改页面；每一项都可以不写，不写就不动
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PageSet {
    /// A4、A3、A5、B5（JIS，182×257 mm，Word 里的 B5）、Letter、Legal
    pub paper: Option<String>,
    /// portrait 纵向、landscape 横向；不写就保持每一节原来的方向
    pub orientation: Option<String>,
    #[serde(default)]
    pub margins_cm: Margins,
    pub header_cm: Option<f64>,
    pub footer_cm: Option<f64>,
    pub gutter_cm: Option<f64>,
}

impl PageSet {
    fn is_empty(&self) -> bool {
        *self == PageSet::default()
    }

    fn margin_settings(&self) -> Vec<(&'static str, f64)> {
        let m = &self.margins_cm;
        [
            ("top", m.top),
            ("right", m.right),
            ("bottom", m.bottom),
            ("left", m.left),
            ("header", self.header_cm),
            ("footer", self.footer_cm),
            ("gutter", self.gutter_cm),
        ]
        .into_iter()
        .filter_map(|(k, v)| v.map(|v| (k, v)))
        .collect()
    }
}

/// 认得的纸张：名字、宽、高（缇，纵向）
pub const PAPERS: &[(&str, i64, i64)] = &[
    ("A4", 11906, 16838),
    ("A3", 16838, 23811),
    ("A5", 8391, 11906),
    ("B5", 10319, 14571),
    ("Letter", 12240, 15840),
    ("Legal", 12240, 20160),
];

fn paper(name: &str) -> Option<(i64, i64)> {
    PAPERS
        .iter()
        .find(|(n, _, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, w, h)| (*w, *h))
}

/// 改了的一个样式
#[derive(Clone, Debug, Serialize)]
pub struct StyleDone {
    /// 交来的名字
    pub asked: String,
    /// 文档里的样式名（内置样式是英文内置名）和 ID
    pub name: String,
    pub id: String,
    /// 文档里原来没有、这次新建的
    pub created: bool,
    /// 用这个样式的段落数（正文、脚注、页眉页脚里一起算）
    pub paragraphs: usize,
}

/// 改的结果
#[derive(Debug, Serialize)]
pub struct Styled {
    #[serde(skip)]
    pub bytes: Vec<u8>,
    pub styles: Vec<StyleDone>,
    /// 改了页面的分节数
    pub sections: usize,
    /// 清掉冲突的直接格式：run、段落各几处
    pub runs_cleaned: usize,
    pub paragraphs_cleaned: usize,
    /// 核对：每个样式的每一项、每一节的页面
    pub checks: Vec<Check>,
    /// 改了的部件
    pub parts: Vec<String>,
    /// 照做了、但要告诉用户的（固定行距会裁掉图）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Word 中文版里显示的内置样式名 → 内置名
const ALIASES: &[(&str, &str)] = &[
    ("正文", "normal"),
    ("题注", "caption"),
    ("页眉", "header"),
    ("页脚", "footer"),
    ("脚注文本", "footnote text"),
    ("尾注文本", "endnote text"),
    ("书目", "bibliography"),
    ("参考文献", "bibliography"),
    ("标题", "title"),
    ("副标题", "subtitle"),
    ("列表段落", "list paragraph"),
    ("引用", "quote"),
    ("明显引用", "intense quote"),
    ("无间隔", "no spacing"),
];

/// 交来的名字 → 内置名（小写）。「标题 1」「标题1」→ heading 1，「目录 2」→ toc 2
fn builtin_name(asked: &str) -> String {
    let t = asked.trim();
    let lower = t.to_lowercase();
    for (prefix, en) in [("标题", "heading"), ("目录", "toc")] {
        if let Some(n) = t.strip_prefix(prefix).map(str::trim)
            && !n.is_empty()
            && n.chars().all(|c| c.is_ascii_digit())
        {
            return format!("{en} {n}");
        }
    }
    if let Some(n) = lower.strip_prefix("heading").map(str::trim)
        && !n.is_empty()
        && n.chars().all(|c| c.is_ascii_digit())
    {
        return format!("heading {n}");
    }
    ALIASES
        .iter()
        .find(|(zh, _)| *zh == t)
        .map(|(_, en)| en.to_string())
        .unwrap_or(lower)
}

struct Entry {
    id: String,
    name: String,
    ty: String,
    aliases: Vec<String>,
}

fn entries(root: &El, w: &str) -> Vec<Entry> {
    root.els()
        .filter(|e| e.name == q(w, "style"))
        .map(|s| {
            let val = |k: &str| {
                s.child(&q(w, k))
                    .and_then(|n| n.attr(&q(w, "val")))
                    .map(unescape)
                    .unwrap_or_default()
            };
            Entry {
                id: s.attr(&q(w, "styleId")).map(unescape).unwrap_or_default(),
                name: val("name"),
                ty: s.attr(&q(w, "type")).unwrap_or("").to_string(),
                aliases: val("aliases")
                    .split(',')
                    .map(|a| a.trim().to_lowercase())
                    .filter(|a| !a.is_empty())
                    .collect(),
            }
        })
        .collect()
}

/// 按名字找样式：内置名、显示名、别名、样式 ID 都认。找到了交 Ok(Some(下标))；有同名但不是段落样式的报错
fn find(list: &[Entry], asked: &str) -> Result<Option<usize>> {
    let want = builtin_name(asked);
    let raw = asked.trim().to_lowercase();
    let hit = |e: &Entry| {
        let name = e.name.to_lowercase();
        name == want || name == raw || e.aliases.contains(&raw) || e.id.to_lowercase() == raw
    };
    if let Some(i) = list.iter().position(|e| e.ty == "paragraph" && hit(e)) {
        return Ok(Some(i));
    }
    if let Some(e) = list.iter().find(|e| hit(e)) {
        return Err(Error::BadSpec(format!(
            "「{asked}」是{}样式，这里只改段落样式",
            match e.ty.as_str() {
                "character" => "字符",
                "table" => "表格",
                "numbering" => "列表",
                _ => "别的",
            }
        )));
    }
    Ok(None)
}

fn not_found(list: &[Entry], asked: &str) -> Error {
    let names: Vec<&str> = list
        .iter()
        .filter(|e| e.ty == "paragraph" && !e.name.is_empty())
        .map(|e| e.name.as_str())
        .take(40)
        .collect();
    Error::BadSpec(format!(
        "文档里没有段落样式「{asked}」，也不是能新建的内置样式（标题 1–9、题注、目录 1–9、页眉、页脚、脚注文本、尾注文本、参考文献）。文档里有：{}",
        names.join("、")
    ))
}

fn validate(styles: &[StyleSet], page: Option<&PageSet>) -> Result<()> {
    if styles.is_empty() && page.is_none_or(PageSet::is_empty) {
        return Err(Error::BadSpec(
            "没有要改的：styles 和 page 至少写一样".into(),
        ));
    }
    let mut seen = BTreeSet::new();
    for s in styles {
        if s.style.trim().is_empty() {
            return Err(Error::BadSpec("有一项没写 style（要改哪个样式）".into()));
        }
        if s.set.is_empty() {
            return Err(Error::BadSpec(format!("样式「{}」没写要改什么", s.style)));
        }
        if !seen.insert(builtin_name(&s.style)) {
            return Err(Error::BadSpec(format!("样式「{}」写了两遍", s.style)));
        }
        s.set.validate()?;
        if let Some(c) = &s.set.color
            && !(c.len() == 6 && c.chars().all(|x| x.is_ascii_hexdigit()))
        {
            return Err(Error::BadSpec(format!(
                "颜色写成六位十六进制（如 000000），收到 {c}"
            )));
        }
        for (k, v) in [
            ("size_pt", s.set.size_pt),
            ("line_spacing", s.set.line_spacing),
            ("line_spacing_exact_pt", s.set.line_spacing_exact_pt),
        ] {
            if v.is_some_and(|v| v <= 0.0) {
                return Err(Error::BadSpec(format!("{k} 要大于 0")));
            }
        }
        for (k, v) in [
            ("space_before_pt", s.set.space_before_pt),
            ("space_after_pt", s.set.space_after_pt),
            ("first_line_indent_chars", s.set.first_line_indent_chars),
        ] {
            if v.is_some_and(|v| v < 0.0) {
                return Err(Error::BadSpec(format!("{k} 不能是负数")));
            }
        }
    }
    if let Some(p) = page {
        if let Some(n) = p.paper.as_deref()
            && paper(n).is_none()
        {
            return Err(Error::BadSpec(format!(
                "纸张只能是 A4、A3、A5、B5、Letter、Legal，收到 {n}"
            )));
        }
        if let Some(o) = p.orientation.as_deref()
            && !matches!(o, "portrait" | "landscape")
        {
            return Err(Error::BadSpec(format!(
                "方向只能是 portrait（纵向）或 landscape（横向），收到 {o}"
            )));
        }
        if p.margin_settings().iter().any(|(_, v)| *v < 0.0) {
            return Err(Error::BadSpec(
                "页边距、页眉页脚距离、装订线不能是负数".into(),
            ));
        }
    }
    Ok(())
}

/// 这次改的项里，段落、run 上哪些直接格式会和样式冲突
#[derive(Clone, Copy, Default)]
struct Strip {
    fonts: bool,
    sizes: bool,
    colors: bool,
    jc: bool,
    spacing: bool,
    ind: bool,
    page_break: bool,
}

impl Strip {
    fn of(ts: &TextStyle) -> Strip {
        Strip {
            fonts: ts.font_latin.is_some() || ts.font_east_asia.is_some(),
            sizes: ts.size_pt.is_some(),
            colors: ts.color.is_some(),
            jc: ts.align.is_some(),
            spacing: ts.line_spacing.is_some()
                || ts.line_spacing_exact_pt.is_some()
                || ts.space_before_pt.is_some()
                || ts.space_after_pt.is_some(),
            ind: ts.first_line_indent_chars.is_some(),
            page_break: ts.page_break_before.is_some(),
        }
    }
}

struct Cleaner<'a> {
    w: String,
    m: String,
    /// 样式 ID → 要清的项
    targets: &'a BTreeMap<String, Strip>,
    /// 没写段落样式的段落用的样式
    default_id: String,
    bib_id: Option<String>,
    keep_fonts: Vec<String>,
    used: BTreeMap<String, usize>,
    runs: usize,
    paras: usize,
}

impl Cleaner<'_> {
    fn n(&self, local: &str) -> String {
        q(&self.w, local)
    }

    /// 找出所有段落（公式里的不算），用了目标样式的清掉冲突的直接格式
    fn walk(&mut self, el: &mut El) {
        for i in 0..el.children.len() {
            let xml::Node::El(c) = &mut el.children[i] else {
                continue;
            };
            if c.prefix() == self.m {
                continue;
            }
            if c.name == self.n("p") {
                self.paragraph(c);
            }
            self.walk(c);
        }
    }

    fn paragraph(&mut self, p: &mut El) {
        let sid = p
            .child(&self.n("pPr"))
            .and_then(|pp| pp.child(&self.n("pStyle")))
            .and_then(|s| s.attr(&self.n("val")))
            .map(unescape)
            .unwrap_or_else(|| self.default_id.clone());
        let Some(strip) = self.targets.get(&sid).copied() else {
            return;
        };
        *self.used.entry(sid.clone()).or_default() += 1;
        let w = self.w.clone();
        let mut removed = 0;
        if let Some(ppr) = p.child_mut(&q(&w, "pPr")) {
            let keeps_ind = ppr.child(&q(&w, "numPr")).is_some()
                || self.bib_id.as_deref() == Some(sid.as_str());
            if strip.jc {
                removed += ppr.remove_children(&q(&w, "jc"));
            }
            if strip.spacing {
                removed += ppr.remove_children(&q(&w, "spacing"));
            }
            if strip.ind && !keeps_ind {
                removed += ppr.remove_children(&q(&w, "ind"));
            }
            if strip.page_break {
                removed += ppr.remove_children(&q(&w, "pageBreakBefore"));
            }
            if let Some(mark) = ppr.child_mut(&q(&w, "rPr")) {
                removed += self.clean_rpr(mark, strip);
            }
        }
        if removed > 0 {
            self.paras += 1;
        }
        self.runs(p, strip);
    }

    /// 这一段自己的 run（不进嵌在里面的段落、公式）
    fn runs(&mut self, el: &mut El, strip: Strip) {
        let w = self.w.clone();
        for i in 0..el.children.len() {
            let xml::Node::El(c) = &mut el.children[i] else {
                continue;
            };
            if c.prefix() == self.m || c.name == q(&w, "p") || c.name == q(&w, "pPr") {
                continue;
            }
            if c.name == q(&w, "r") {
                if let Some(rpr) = c.child_mut(&q(&w, "rPr"))
                    && self.clean_rpr(rpr, strip) > 0
                {
                    self.runs += 1;
                }
                continue;
            }
            self.runs(c, strip);
        }
    }

    fn clean_rpr(&self, rpr: &mut El, strip: Strip) -> usize {
        let w = &self.w;
        let mut n = 0;
        if strip.fonts {
            let keep = rpr.child(&q(w, "rFonts")).is_some_and(|f| {
                f.attrs.iter().any(|(k, v)| {
                    !k.ends_with("Theme")
                        && !k.ends_with("cstheme")
                        && !k.ends_with(":hint")
                        && self.keep_fonts.iter().any(|kf| same_font(kf, &unescape(v)))
                })
            });
            if !keep {
                n += rpr.remove_children(&q(w, "rFonts"));
            }
        }
        if strip.sizes {
            n += rpr.remove_children(&q(w, "sz"));
            n += rpr.remove_children(&q(w, "szCs"));
        }
        if strip.colors {
            n += rpr.remove_children(&q(w, "color"));
        }
        n
    }
}

fn set_page(sect: &mut El, w: &str, page: &PageSet) {
    let num = |e: &El, k: &str| e.attr(&q(w, k)).and_then(|v| v.parse::<i64>().ok());
    if page.paper.is_some() || page.orientation.is_some() {
        let sz = sect.ensure_child(&q(w, "pgSz"), w, SECT_ORDER);
        let (cw, ch) = (num(sz, "w"), num(sz, "h"));
        let was_landscape = sz.attr(&q(w, "orient")) == Some("landscape")
            || matches!((cw, ch), (Some(a), Some(b)) if a > b);
        let landscape = match page.orientation.as_deref() {
            Some(o) => o == "landscape",
            None => was_landscape,
        };
        let (short, long) = match page.paper.as_deref().and_then(paper) {
            Some(p) => p,
            None => {
                let (a, b) = (cw.unwrap_or(11906), ch.unwrap_or(16838));
                (a.min(b), a.max(b))
            }
        };
        let (pw, ph) = if landscape {
            (long, short)
        } else {
            (short, long)
        };
        sz.set_attr(&q(w, "w"), &pw.to_string());
        sz.set_attr(&q(w, "h"), &ph.to_string());
        if landscape {
            sz.set_attr(&q(w, "orient"), "landscape");
        } else {
            sz.remove_attr(&q(w, "orient"));
        }
        // 方向变了，页边距跟着纸转（和 Word 一样）；规范里写了的边距下面再照写的改
        if landscape != was_landscape
            && let Some(mar) = sect.child_mut(&q(w, "pgMar"))
        {
            let old: Vec<Option<String>> = ["top", "right", "bottom", "left"]
                .iter()
                .map(|k| mar.attr(&q(w, k)).map(str::to_string))
                .collect();
            for (k, from) in rotated_margins(landscape) {
                let i = ["top", "right", "bottom", "left"]
                    .iter()
                    .position(|x| *x == from)
                    .unwrap();
                if let Some(v) = &old[i] {
                    // 上下的负值（「正文不让开页眉」）挪到左右没有意义，取绝对值
                    let v = v.trim_start_matches('-');
                    mar.set_attr(&q(w, k), v);
                }
            }
        }
    }
    let settings = page.margin_settings();
    if !settings.is_empty() {
        let mar = sect.ensure_child(&q(w, "pgMar"), w, SECT_ORDER);
        for (k, cm) in settings {
            mar.set_attr(&q(w, k), &cm_to_twips(cm).to_string());
        }
        if mar.attr(&q(w, "gutter")).is_none() {
            mar.set_attr(&q(w, "gutter"), "0");
        }
    }
}

/// 换方向时每条边距从哪条来（Word 的做法）：转成横向时上←右、右←下、下←左、左←上，转回纵向反过来
fn rotated_margins(landscape: bool) -> [(&'static str, &'static str); 4] {
    if landscape {
        [
            ("top", "right"),
            ("right", "bottom"),
            ("bottom", "left"),
            ("left", "top"),
        ]
    } else {
        [
            ("top", "left"),
            ("right", "top"),
            ("bottom", "right"),
            ("left", "bottom"),
        ]
    }
}

fn sections(el: &mut El, w: &str, page: &PageSet, n: &mut usize) {
    for c in el.els_mut() {
        if c.name == q(w, "sectPr") {
            set_page(c, w, page);
            *n += 1;
        } else if c.prefix() == w {
            sections(c, w, page, n);
        }
    }
}

/// 改样式和页面，交回新文件的字节。核对不过报 `VerifyFailed`，不交文件。
pub fn apply(doc: &Document, styles: &[StyleSet], page: Option<&PageSet>) -> Result<Styled> {
    apply_cancellable(doc, styles, page, &Cancel::new())
}

/// 同 [`apply`]，逐个样式、逐部件查 `cancel`（工具包用）：取消了报 `Cancelled`，不交文件
pub fn apply_cancellable(
    doc: &Document,
    styles: &[StyleSet],
    page: Option<&PageSet>,
    cancel: &Cancel,
) -> Result<Styled> {
    cancel.check()?;
    validate(styles, page)?;
    let page = page.filter(|p| !p.is_empty());
    let original = doc.package();
    let mut pkg = original.clone();
    let mut done = Vec::new();
    let mut targets: BTreeMap<String, Strip> = BTreeMap::new();
    let mut default_id = String::new();
    let mut bib_id = None;

    if !styles.is_empty() {
        let mut sdoc = xml::parse(&pkg.get_str("word/styles.xml")?)
            .map_err(|e| e.in_part("word/styles.xml"))?;
        let w = sdoc.prefix_of(NS_W).ok_or_else(|| {
            Error::damaged("没有 WordprocessingML 命名空间").in_part("word/styles.xml")
        })?;
        let old = Resolver::read(&sdoc, &w);
        let mut list = entries(&sdoc.root, &w);
        default_id = sdoc
            .root
            .els()
            .find(|e| {
                e.name == q(&w, "style")
                    && e.attr(&q(&w, "type")) == Some("paragraph")
                    && yes(e.attr(&q(&w, "default")))
            })
            .or_else(|| {
                sdoc.root.els().find(|e| {
                    e.name == q(&w, "style")
                        && e.child(&q(&w, "name")).and_then(|n| n.attr(&q(&w, "val")))
                            == Some("Normal")
                })
            })
            .and_then(|e| e.attr(&q(&w, "styleId")))
            .unwrap_or("Normal")
            .to_string();
        for s in styles {
            cancel.check()?;
            let (idx, created) = match find(&list, &s.style)? {
                Some(i) => (i, false),
                None => {
                    let existing: BTreeMap<String, (String, String, Option<String>)> = list
                        .iter()
                        .map(|e| (e.id.clone(), (e.name.to_lowercase(), e.ty.clone(), None)))
                        .collect();
                    let name = builtin_name(&s.style);
                    if create_builtin(&mut sdoc.root, &w, &name, &default_id, &existing).is_none() {
                        return Err(not_found(&list, &s.style));
                    }
                    list = entries(&sdoc.root, &w);
                    (list.len() - 1, true)
                }
            };
            let (id, name) = (list[idx].id.clone(), list[idx].name.clone());
            // 首行缩进按字符写，同时按这个样式的字号换算成磅值（Word 两个都认，字符的优先）
            let size = s.set.size_pt.unwrap_or_else(|| {
                old.run(Some(&id), None)
                    .get("sz")
                    .and_then(|a| a.get("val"))
                    .and_then(|v| v.parse::<f64>().ok())
                    .map_or(10.0, |v| v / 2.0)
            });
            let el = style_mut(&mut sdoc.root, &w, &id)
                .ok_or_else(|| Error::Internal(format!("样式 {id} 找不到")))?;
            apply_text_style(el, &w, &s.set, size);
            targets.insert(id.clone(), Strip::of(&s.set));
            if name.eq_ignore_ascii_case("bibliography") {
                bib_id = Some(id.clone());
            }
            done.push(StyleDone {
                asked: s.style.clone(),
                name,
                id,
                created,
                paragraphs: 0,
            });
        }
        if bib_id.is_none() {
            bib_id = list
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case("bibliography"))
                .map(|e| e.id.clone());
        }
        pkg.set("word/styles.xml", sdoc.to_xml().into_bytes());
    }

    let mut cleaner_runs = 0;
    let mut cleaner_paras = 0;
    let mut used: BTreeMap<String, usize> = BTreeMap::new();
    let mut n_sections = 0;
    for part in story_parts(&pkg) {
        cancel.check()?;
        if part.ends_with("comments.xml") {
            continue;
        }
        let is_main = part == doc.main_part();
        if targets.is_empty() && !(is_main && page.is_some()) {
            continue;
        }
        let src = pkg.get_str(&part)?;
        let mut x = xml::parse(&src).map_err(|e| e.in_part(&part))?;
        let Some(w) = x.prefix_of(NS_W) else { continue };
        let m = x.prefix_of(NS_M).unwrap_or_else(|| "m".into());
        if !targets.is_empty() {
            let mut c = Cleaner {
                w: w.clone(),
                m,
                targets: &targets,
                default_id: default_id.clone(),
                bib_id: bib_id.clone(),
                keep_fonts: DirectFormatting::default().keep_fonts,
                used: BTreeMap::new(),
                runs: 0,
                paras: 0,
            };
            c.walk(&mut x.root);
            cleaner_runs += c.runs;
            cleaner_paras += c.paras;
            for (k, v) in c.used {
                *used.entry(k).or_default() += v;
            }
        }
        if let (true, Some(p)) = (is_main, page) {
            sections(&mut x.root, &w, p, &mut n_sections);
        }
        let out = x.to_xml();
        if out != src {
            pkg.set(&part, out.into_bytes());
        }
    }
    for d in &mut done {
        d.paragraphs = used.get(&d.id).copied().unwrap_or(0);
    }

    cancel.check()?;
    let bytes = pkg.write()?;
    let after = Package::read(&bytes)?;
    let checks = check(
        original,
        &after,
        styles,
        &done,
        page,
        &targets,
        &default_id,
        bib_id.as_deref(),
    )?;
    let warnings = clipped_pictures(original, &after, styles, &done)?
        .into_iter()
        .collect();
    let parts = after
        .entries
        .iter()
        .filter(|e| original.get(&e.name) != Some(e.data.as_slice()))
        .map(|e| e.name.clone())
        .collect();
    Ok(Styled {
        bytes,
        styles: done,
        sections: n_sections,
        runs_cleaned: cleaner_runs,
        paragraphs_cleaned: cleaner_paras,
        checks,
        parts,
        warnings,
    })
}

/// 最多列几处有图会被裁的段
const CLIPPED_SHOWN: usize = 5;

/// 这次给样式设的固定行距会裁掉哪几段的嵌入式图：用这些样式的段，和跟着它们变成固定行距的（样式继承它们的）。
/// 图不比这一行高的不算
fn clipped_pictures(
    before: &Package,
    after: &Package,
    styles: &[StyleSet],
    done: &[StyleDone],
) -> Result<Option<String>> {
    let fixed: Vec<&StyleDone> = styles
        .iter()
        .zip(done)
        .filter(|(s, _)| s.set.line_spacing_exact_pt.is_some())
        .map(|(_, d)| d)
        .collect();
    if fixed.is_empty() {
        return Ok(None);
    }
    let read = |pkg: &Package| -> Result<Vec<verify::PictureLine>> {
        let sx = pkg.get_str("word/styles.xml")?;
        let sdoc = verify::parse(&sx)?;
        verify::picture_lines(pkg, &verify::Styles::new(&sdoc), &|_| false)
    };
    let was = read(before)?;
    let hit: Vec<String> = read(after)?
        .iter()
        .filter(|l| {
            let own = l.chain.last();
            let same = || {
                was.iter().any(|b| {
                    (&b.part, b.para, &b.rule, &b.line) == (&l.part, l.para, &l.rule, &l.line)
                })
            };
            let ours = fixed.iter().any(|d| Some(&d.id) == own)
                || (fixed.iter().any(|d| l.chain.contains(&d.id)) && !same());
            let line = l.line.as_deref().and_then(|v| v.parse::<f64>().ok());
            let taller = match (l.height, line) {
                (Some(h), Some(tw)) => h > tw / 20.0,
                _ => true,
            };
            l.exact() && ours && taller
        })
        .map(|l| match crate::outline::snippet(&l.text, 12) {
            t if t.is_empty() => l.label(),
            t => format!("{}「{t}」", l.label()),
        })
        .collect();
    if hit.is_empty() {
        return Ok(None);
    }
    let more = if hit.len() > CLIPPED_SHOWN {
        format!("等 {} 段", hit.len())
    } else {
        String::new()
    };
    Ok(Some(format!(
        "固定行距会裁掉嵌入式图片，只露出一行高：{}{more}有图。行距照用户要的设了；要图露全，建议这几段用「最小值」（atLeast）：请用户在 Word 的段落设置里改，或者样式改用倍数行距（line_spacing）。",
        hit[..hit.len().min(CLIPPED_SHOWN)].join("、")
    )))
}

// ---------- 独立核对（roxmltree，和上面的 quick-xml 树分开） ----------

/// 用了目标样式的段落里还剩下的冲突直接格式
fn leftovers(
    pkg: &Package,
    targets: &BTreeMap<String, Strip>,
    default_id: &str,
    bib_id: Option<&str>,
) -> Result<usize> {
    let keep_fonts = DirectFormatting::default().keep_fonts;
    let mut left = 0;
    for part in story_parts(pkg) {
        if part.ends_with("comments.xml") {
            continue;
        }
        let src = pkg.get_str(&part)?;
        let doc = verify::parse(&src).map_err(|e| e.in_part(&part))?;
        for p in doc.descendants().filter(|n| is(n, "p")) {
            if p.ancestors()
                .any(|a| a.tag_name().namespace() == Some(NS_M))
            {
                continue;
            }
            let ppr = p.children().find(|c| is(c, "pPr"));
            let sid = ppr
                .and_then(|pp| pp.children().find(|c| is(c, "pStyle")))
                .and_then(|s| wattr(s, "val"))
                .unwrap_or(default_id);
            let Some(strip) = targets.get(sid) else {
                continue;
            };
            let has = |n: Option<Node>, k: &str| n.is_some_and(|n| n.children().any(|c| is(&c, k)));
            let keeps_ind = has(ppr, "numPr") || bib_id == Some(sid);
            left += usize::from(strip.jc && has(ppr, "jc"))
                + usize::from(strip.spacing && has(ppr, "spacing"))
                + usize::from(strip.ind && !keeps_ind && has(ppr, "ind"))
                + usize::from(strip.page_break && has(ppr, "pageBreakBefore"));
            // 这一段自己的 run 和段落标记（不进嵌在里面的段落）
            let own = p.descendants().filter(|r| {
                is(r, "rPr")
                    && !r
                        .parent()
                        .is_some_and(|x| x.tag_name().name().ends_with("Change"))
                    && r.ancestors().skip(1).find(|a| is(a, "p")).map(|a| a.id()) == Some(p.id())
                    && !r
                        .ancestors()
                        .any(|a| a.tag_name().namespace() == Some(NS_M))
            });
            for rpr in own {
                if strip.fonts
                    && let Some(f) = rpr.children().find(|c| is(c, "rFonts"))
                    && !f.attributes().any(|a| {
                        !a.name().ends_with("Theme")
                            && a.name() != "cstheme"
                            && a.name() != "hint"
                            && keep_fonts.iter().any(|k| same_font(k, a.value()))
                    })
                {
                    left += 1;
                }
                left +=
                    usize::from(strip.sizes && (has(Some(rpr), "sz") || has(Some(rpr), "szCs")))
                        + usize::from(strip.colors && has(Some(rpr), "color"));
            }
        }
    }
    Ok(left)
}

#[allow(clippy::too_many_arguments)]
fn check(
    before: &Package,
    after: &Package,
    styles: &[StyleSet],
    done: &[StyleDone],
    page: Option<&PageSet>,
    targets: &BTreeMap<String, Strip>,
    default_id: &str,
    bib_id: Option<&str>,
) -> Result<Vec<Check>> {
    // 保真：文字、域、图片、公式、结构一个不差，样式表和正文以外的部件没动，子元素顺序没排错
    let mut problems = verify::compare(&verify::snapshot(before)?, &verify::snapshot(after)?);
    problems.extend(crate::verify::structure::order_problems(before, after));
    if !problems.is_empty() {
        let detail: Vec<String> = problems
            .iter()
            .take(10)
            .map(|p| format!("{}：{}（{}）", p.part, p.kind, p.detail))
            .collect();
        return Err(Error::VerifyFailed(detail.join("；")));
    }
    let mut out = Vec::new();
    if !styles.is_empty() {
        let sx = after.get_str("word/styles.xml")?;
        let sdoc = verify::parse(&sx)?;
        let st = verify::Styles::new(&sdoc);
        for (s, d) in styles.iter().zip(done) {
            verify::check_style(&st, &s.style, &d.id, &s.set, &mut out);
        }
        let left = leftovers(after, targets, default_id, bib_id)?;
        out.push(Check {
            item: "用这些样式的段落：冲突的直接格式已清掉".into(),
            ok: left == 0,
            detail: format!("残留 {left} 处"),
        });
    }
    if let Some(p) = page {
        let dx = after.get_str("word/document.xml")?;
        let ddoc = verify::parse(&dx)?;
        let bx = before.get_str("word/document.xml")?;
        let bdoc = verify::parse(&bx)?;
        let olds: Vec<roxmltree::Node> = bdoc.descendants().filter(|n| is(n, "sectPr")).collect();
        let want = p.margin_settings();
        for (i, sect) in ddoc.descendants().filter(|n| is(n, "sectPr")).enumerate() {
            let num = |el: &str, k: &str| {
                sect.children()
                    .find(|c| is(c, el))
                    .and_then(|n| wattr(n, k))
                    .and_then(|v| v.parse::<i64>().ok())
            };
            // 方向变了：没写的边距是原来那几条转过来的（`rotated_margins`）
            if let Some(old) = olds.get(i) {
                let onum = |k: &str| {
                    old.children()
                        .find(|c| is(c, "pgMar"))
                        .and_then(|n| wattr(n, k))
                        .and_then(|v| v.parse::<i64>().ok())
                };
                let lands = |n: &roxmltree::Node| {
                    let sz = n.children().find(|c| is(c, "pgSz"));
                    let g = |k| {
                        sz.and_then(|s| wattr(s, k))
                            .and_then(|v| v.parse::<i64>().ok())
                    };
                    sz.and_then(|s| wattr(s, "orient")) == Some("landscape")
                        || matches!((g("w"), g("h")), (Some(a), Some(b)) if a > b)
                };
                let landscape = lands(&sect);
                if landscape != lands(old) {
                    let bad: Vec<&str> = rotated_margins(landscape)
                        .into_iter()
                        .filter(|(k, _)| !want.iter().any(|(x, _)| x == k))
                        .filter(|(k, from)| num("pgMar", k) != onum(from).map(i64::abs))
                        .map(|(k, _)| k)
                        .collect();
                    out.push(Check {
                        item: format!("第 {} 节：换方向后页边距跟着转", i + 1),
                        ok: bad.is_empty(),
                        detail: if bad.is_empty() {
                            "符合".into()
                        } else {
                            format!("不符：{}", bad.join("、"))
                        },
                    });
                }
            }
            let bad: Vec<&str> = want
                .iter()
                .filter(|(k, cm)| num("pgMar", k) != Some(cm_to_twips(*cm)))
                .map(|(k, _)| *k)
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
            if p.paper.is_none() && p.orientation.is_none() {
                continue;
            }
            let (w, h) = (num("pgSz", "w").unwrap_or(0), num("pgSz", "h").unwrap_or(0));
            let landscape = w > h;
            let orient_attr = sect
                .children()
                .find(|c| is(c, "pgSz"))
                .and_then(|n| wattr(n, "orient"))
                == Some("landscape");
            let mut ok = orient_attr == landscape;
            if let Some(o) = p.orientation.as_deref() {
                ok &= landscape == (o == "landscape");
            }
            if let Some((a, b)) = p.paper.as_deref().and_then(paper) {
                ok &= (w.min(h), w.max(h)) == (a, b);
            }
            out.push(Check {
                item: format!("第 {} 节：纸张和方向", i + 1),
                ok,
                detail: format!("{w}×{h}（{}）", if landscape { "横向" } else { "纵向" }),
            });
        }
    }
    if let Some(bad) = out.iter().find(|c| !c.ok) {
        return Err(Error::VerifyFailed(format!("{}：{}", bad.item, bad.detail)));
    }
    Ok(out)
}
