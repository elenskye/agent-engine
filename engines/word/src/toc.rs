//! 目录（v0.4.0 Phase 5，`docs/decisions/0011`）：规范要排目录（`structure.toc`）时，
//! 有目录的按现在的标题更新条目，没有的在计划指定的位置（`layout.toc_at`）生成目录域。
//!
//! - 目录是一个 `TOC \o "1-N" \h \z \u` 域；条目照 Word 的写法：目录样式（toc 1–9）、靠右带点的制表位、
//!   跳到标题的链接（标题上的 `_Toc` 书签，没有就加）、`PAGEREF` 页码域。
//! - 页码交给 Word 更新域时填，引擎不猜：页码域的结果留空，并打开「打开时更新域」。
//! - 新生成的目录前面加一个标题段（「TOC Heading」样式，跟一级标题一个样子，自己不进目录），另起一页。
//! - 已有的目录只在它整段整段地占着几个相邻段落时更新（第一段在域开始前、最后一段在域结束后没有别的字）；
//!   样子没把握就不动，写进报告。最后一段带的分节符挪到新的最后一段上。
//! - 改的只是目录那几段、标题上的书签、目录样式和「打开时更新域」；`verify_structure` 独立核对。

use std::collections::{BTreeMap, BTreeSet};

use regex::Regex;
use serde::Serialize;

use crate::outline::Outline;
use crate::package::Package;
use crate::plan::Plan;
use crate::spec::TocBuild;
use crate::structure::{P_ORDER, check_anchor};
use crate::xml::{self, El, Node, escape_attr, escape_text, unescape};
use crate::{Error, NS_M, NS_W, Result};

/// 目录标题用的内置样式（小写名）
pub const TOC_HEADING: &str = "toc heading";
/// 新生成的目录收几级标题
pub const DEFAULT_DEPTH: u8 = 3;
/// 新加的书签名的起点：`_Toc` 加九位数（和 Word 的写法一样，Word 把 `_` 开头的书签当隐藏书签）
const MARK_BASE: u64 = 900_000_001;

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TocReport {
    /// generated（新生成）| updated（更新已有的）
    pub action: String,
    /// 收到几级标题
    pub depth: u8,
    /// 条目数
    pub entries: usize,
    /// 新加的书签（标题上原来没有 `_Toc` 书签的）
    pub bookmarks_added: usize,
    /// 新生成时加的标题
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// 目录（含标题）排版后从第几段起、占几段
    pub first: usize,
    pub paragraphs: usize,
    /// 带自动编号的标题：目录里的编号要 Word 更新域后才有
    pub numbered_headings: usize,
}

/// 目录改动前后的段落编号：排版前编号 >= `from` 的段落挪了 `delta` 段
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shift {
    pub from: usize,
    pub delta: isize,
}

impl Shift {
    /// 排版前的段落编号 → 排版后的
    pub fn map(&self, n: usize) -> usize {
        if n >= self.from {
            n.saturating_add_signed(self.delta)
        } else {
            n
        }
    }
}

/// 「段前分页」那一步用的：目录在不进表格的段落里从第几个起、删掉几个、加了几个
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FlowEdit {
    pub at: usize,
    pub removed: usize,
    pub added: usize,
}

// ---------- 域代码 ----------

/// 是不是正文的目录（`TOC` 域，不是 `\c`、`\a` 的图表目录）
pub fn is_main_toc(code: &str) -> bool {
    let mut words = code.split_whitespace();
    words.next().is_some_and(|k| k.eq_ignore_ascii_case("TOC"))
        && !words.any(|s| s.eq_ignore_ascii_case("\\c") || s.eq_ignore_ascii_case("\\a"))
}

fn levels_re() -> Regex {
    Regex::new(r#"\\o\s*"?\s*(\d)\s*-\s*(\d)\s*"?"#).expect("正则")
}

/// 目录域收到几级（`\o "1-3"` 的 3）；没写 `\o` 是 None
pub fn depth_of(code: &str) -> Option<u8> {
    rule_of(code).range.map(|r| r.1)
}

/// 新生成的目录域代码
pub fn field_code(depth: u8) -> String {
    format!(" TOC \\o \"1-{depth}\" \\h \\z \\u ")
}

/// 把已有目录域的 `\o` 改成收到 depth 级（没有 `\o` 就加一个）
pub(crate) fn with_depth(code: &str, depth: u8) -> String {
    let re = levels_re();
    if re.is_match(code) {
        re.replace(code, format!("\\o \"1-{depth}\"").as_str())
            .into_owned()
    } else {
        format!("{} \\o \"1-{depth}\" ", code.trim_end())
    }
}

/// 目录域收哪些段：`\o "a-b"` 内置标题的级别范围，`\t "样式,级别,…"` 另加的样式，`\u` 大纲级别
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rule {
    pub range: Option<(u8, u8)>,
    /// (样式名，小写；「标题 1」这类中文名换成 heading 1, 级别)
    pub styles: Vec<(String, u8)>,
    pub outline: bool,
}

/// 样式名的比较用写法：小写；Word 中文版界面里的「标题 N」就是内置的 heading N
fn style_key(name: &str) -> String {
    let n = name.trim().to_lowercase();
    match n.strip_prefix("标题").map(str::trim) {
        Some(d) if d.len() == 1 && d.chars().all(|c| c.is_ascii_digit()) => format!("heading {d}"),
        _ => n,
    }
}

pub fn rule_of(code: &str) -> Rule {
    let range = levels_re()
        .captures(code)
        .and_then(|c| Some((c[1].parse::<u8>().ok()?, c[2].parse::<u8>().ok()?)))
        .filter(|(a, b)| (1..=9).contains(a) && (1..=9).contains(b) && a <= b);
    let styles = Regex::new(r#"\\t\s*"([^"]*)""#)
        .expect("正则")
        .captures(code)
        .map(|c| {
            let parts: Vec<&str> = c[1].split([',', ';', '，']).map(str::trim).collect();
            parts
                .chunks(2)
                .filter_map(|x| match x {
                    [name, level] if !name.is_empty() => {
                        Some((style_key(name), level.parse::<u8>().ok()?))
                    }
                    _ => None,
                })
                .filter(|(_, l)| (1..=9).contains(l))
                .collect()
        })
        .unwrap_or_default();
    Rule {
        range,
        styles,
        outline: code.split_whitespace().any(|s| s == "\\u"),
    }
}

impl Rule {
    /// 这一段进不进目录、第几级
    pub fn level(&self, style: &str, outline_level: Option<u8>) -> Option<u8> {
        let key = style_key(style);
        if let Some((_, l)) = self.styles.iter().find(|(n, _)| *n == key) {
            return Some(*l);
        }
        // 什么开关都没写时 Word 收 1–9 级内置标题；只写了 \t 时只收那几个样式
        let (lo, hi) = self.range.or(self.styles.is_empty().then_some((1, 9)))?;
        let by_name = key
            .strip_prefix("heading ")
            .and_then(|n| n.parse::<u8>().ok());
        by_name
            .or(if self.outline { outline_level } else { None })
            .filter(|l| (lo..=hi).contains(l))
    }

    /// 最深收到几级
    pub fn depth(&self) -> u8 {
        self.range
            .map(|r| r.1)
            .into_iter()
            .chain(self.styles.iter().map(|s| s.1))
            .max()
            .unwrap_or(DEFAULT_DEPTH)
    }
}

// ---------- 条目 ----------

/// 一条目录：标题在第几段、第几级、目录里写的字
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub paragraph: usize,
    pub level: u8,
    pub text: String,
}

/// 目录里写的字：标题的字，换行换成空格，去掉首尾空白
pub fn entry_text(text: &str) -> String {
    text.replace('\n', " ").trim().to_string()
}

/// 照 Word 更新目录的办法从文档里挑条目（`Rule`）：有字、不在文本框里；`skip` 是目录自己的那几段。
pub fn entries(o: &Outline, rule: &Rule, skip: &dyn Fn(usize) -> bool) -> Vec<Entry> {
    o.paragraphs
        .iter()
        // 「TOC Heading」的大纲级别是正文（Word 不收它），`outline` 顺着它基于的一级标题读成了 1 级
        .filter(|p| !p.in_textbox && !skip(p.index) && !p.style.eq_ignore_ascii_case(TOC_HEADING))
        .filter_map(|p| {
            let level = rule.level(&p.style, p.outline_level)?;
            let text = entry_text(&p.text);
            (!text.is_empty()).then_some(Entry {
                paragraph: p.index,
                level,
                text,
            })
        })
        .collect()
}

// ---------- 在可编辑的树上找目录 ----------

fn q(w: &str, local: &str) -> String {
    format!("{w}:{local}")
}

pub(crate) fn text_of(el: &El) -> String {
    el.children
        .iter()
        .map(|n| match n {
            Node::Raw(r) => unescape(r),
            Node::El(e) => text_of(e),
        })
        .collect()
}

/// 每段在树里的位置（body 下的子元素下标链），按段落编号排（和 `outline` 的编号一样）
pub(crate) fn para_paths(body: &El, w: &str) -> Vec<Vec<usize>> {
    let mut s = Scan {
        w,
        ord: 0,
        stack: Vec::new(),
        spans: Vec::new(),
        paths: Vec::new(),
    };
    scan(body, 0, &mut Vec::new(), &mut s);
    s.paths
}

/// 一个目录域：从第几段开始、到第几段结束（段落编号），域代码
#[derive(Clone, Debug)]
struct Span {
    first: usize,
    last: usize,
    code: String,
    simple: bool,
}

struct Scan<'a> {
    w: &'a str,
    ord: usize,
    stack: Vec<(usize, String)>,
    spans: Vec<Span>,
    /// 每段在树里的位置（body 下的子元素下标链）
    paths: Vec<Vec<usize>>,
}

fn scan(el: &El, cur: usize, path: &mut Vec<usize>, s: &mut Scan) {
    for (i, n) in el.children.iter().enumerate() {
        let Node::El(c) = n else { continue };
        path.push(i);
        let local = c.local();
        if c.prefix() == s.w {
            match local {
                "p" => {
                    s.ord += 1;
                    s.paths.push(path.clone());
                    let me = s.ord;
                    scan(c, me, path, s);
                    path.pop();
                    continue;
                }
                "fldChar" => {
                    match c.attr(&q(s.w, "fldCharType")) {
                        Some("begin") => s.stack.push((cur, String::new())),
                        Some("end") => {
                            if let Some((first, code)) = s.stack.pop()
                                && is_main_toc(&code)
                            {
                                s.spans.push(Span {
                                    first,
                                    last: cur,
                                    code,
                                    simple: false,
                                });
                            }
                        }
                        _ => {}
                    }
                    path.pop();
                    continue;
                }
                "instrText" => {
                    if let Some(top) = s.stack.last_mut() {
                        top.1.push_str(&text_of(c));
                    }
                    path.pop();
                    continue;
                }
                "fldSimple" => {
                    if let Some(code) = c.attr(&q(s.w, "instr")).map(unescape)
                        && is_main_toc(&code)
                    {
                        s.spans.push(Span {
                            first: cur,
                            last: cur,
                            code,
                            simple: true,
                        });
                    }
                }
                _ => {}
            }
        }
        scan(c, cur, path, s);
        path.pop();
    }
}

pub(crate) fn at<'a>(body: &'a El, path: &[usize]) -> Option<&'a El> {
    let mut cur = body;
    for i in path {
        match cur.children.get(*i)? {
            Node::El(e) => cur = e,
            Node::Raw(_) => return None,
        }
    }
    Some(cur)
}

pub(crate) fn at_mut<'a>(body: &'a mut El, path: &[usize]) -> Option<&'a mut El> {
    let mut cur = body;
    for i in path {
        match cur.children.get_mut(*i)? {
            Node::El(e) => cur = e,
            Node::Raw(_) => return None,
        }
    }
    Some(cur)
}

/// 段落里看得见的东西（字、制表符、图、公式……），按出现的先后：(是不是域字符, 看得见)
fn visible_marks(p: &El, w: &str, out: &mut Vec<bool>) {
    for c in p.els() {
        if c.prefix() == w {
            match c.local() {
                "pPr" | "rPr" | "instrText" | "delText" | "del" => continue,
                "fldChar" => {
                    out.push(true);
                    continue;
                }
                "t" => {
                    if !text_of(c).trim().is_empty() {
                        out.push(false);
                    }
                    continue;
                }
                "tab" | "ptab" | "sym" | "drawing" | "pict" | "object" | "br" => {
                    out.push(false);
                    continue;
                }
                _ => {}
            }
        } else if c.local() == "oMath" || c.local() == "oMathPara" {
            out.push(false);
            continue;
        }
        visible_marks(c, w, out);
    }
}

/// 已有的目录能不能整段换掉：(父元素的位置, 子元素下标的范围, 第一段是不是留着)。不能就说为什么。
/// 第一段留着：目录域从「目录」那一段的末尾开始（标题、域开始、域代码、分隔都在那一段，条目从下一段起），
/// 这种只换后面那几段。
fn replaceable(
    body: &El,
    paths: &[Vec<usize>],
    span: &Span,
    w: &str,
) -> std::result::Result<(Vec<usize>, usize, usize, bool), String> {
    if span.simple {
        return Err("目录是简单域（fldSimple），没把握".into());
    }
    let mine: Vec<&Vec<usize>> = (span.first..=span.last)
        .filter_map(|n| paths.get(n - 1))
        .collect();
    let parent = &mine[0][..mine[0].len() - 1];
    if mine
        .iter()
        .any(|p| p.len() != mine[0].len() || &p[..p.len() - 1] != parent)
    {
        return Err("目录的段落不在同一层（夹着表格、文本框）".into());
    }
    let holder = at(body, parent).ok_or("目录的位置读不了")?;
    let idx: Vec<usize> = mine.iter().map(|p| p[p.len() - 1]).collect();
    for pair in idx.windows(2) {
        let between_ok = holder.children[pair[0] + 1..pair[1]]
            .iter()
            .all(|n| match n {
                Node::Raw(r) => r.trim().is_empty(),
                Node::El(e) => matches!(
                    e.local(),
                    "bookmarkStart" | "bookmarkEnd" | "proofErr" | "permStart" | "permEnd"
                ),
            });
        if !between_ok {
            return Err("目录的段落之间夹着别的东西".into());
        }
    }
    let para = |k: usize| at(body, mine[k]).expect("段落");
    let mut first = Vec::new();
    visible_marks(para(0), w, &mut first);
    let host = first.first() != Some(&true);
    if host {
        let fields = first.iter().skip_while(|x| !**x).count();
        let tail_only_fields = first.iter().skip_while(|x| !**x).all(|x| *x);
        if !(tail_only_fields && fields >= 2 && mine.len() > 1) {
            return Err("目录的第一段在目录域前面还有字".into());
        }
    }
    let mut last = Vec::new();
    visible_marks(para(mine.len() - 1), w, &mut last);
    if last.last() != Some(&true) {
        return Err("目录的最后一段在目录域后面还有字".into());
    }
    let sect = q(w, "sectPr");
    for k in 0..mine.len() - 1 {
        if para(k)
            .child(&q(w, "pPr"))
            .is_some_and(|pp| pp.child(&sect).is_some())
        {
            return Err("目录中间有分节符".into());
        }
    }
    let from = if host { idx[1] } else { idx[0] };
    Ok((parent.to_vec(), from, idx[idx.len() - 1], host))
}

/// 留着的第一段里的域代码改成 `code`（第一个 instrText 写新代码，别的清空）
fn set_code(p: &mut El, w: &str, code: &str) {
    let mut first = true;
    fn walk(el: &mut El, w: &str, code: &str, first: &mut bool) {
        for c in el.els_mut() {
            if c.name == q(w, "instrText") {
                let text = if *first { code } else { "" };
                c.children = vec![Node::Raw(escape_text(text))];
                c.set_attr("xml:space", "preserve");
                *first = false;
            } else {
                walk(c, w, code, first);
            }
        }
    }
    walk(p, w, code, &mut first);
}

/// 不进表格的段落里，`path` 那一段前面有几段（和排版器「段前分页」那一步的数法一样）
fn flow_before(el: &El, w: &str, m: &str, path: &[usize], depth: usize, n: &mut usize) -> bool {
    for (i, node) in el.children.iter().enumerate() {
        let Node::El(c) = node else { continue };
        let on_path = path.get(depth) == Some(&i);
        if on_path && depth + 1 == path.len() {
            return true;
        }
        if c.name == q(w, "p") {
            *n += 1;
        } else if c.name != q(w, "tbl") && c.name != q(w, "sectPr") && c.prefix() != m {
            let inside = if on_path { path } else { &[][..] };
            if flow_before(c, w, m, inside, depth + 1, n) && on_path {
                return true;
            }
        }
    }
    false
}

// ---------- 书签 ----------

fn marks(el: &El, w: &str, names: &mut BTreeSet<String>, max_id: &mut i64) {
    for c in el.els() {
        if c.name == q(w, "bookmarkStart") {
            if let Some(n) = c.attr(&q(w, "name")) {
                names.insert(unescape(n));
            }
            if let Some(id) = c.attr(&q(w, "id")).and_then(|v| v.parse::<i64>().ok()) {
                *max_id = (*max_id).max(id);
            }
        }
        marks(c, w, names, max_id);
    }
}

/// 段落自己带的 `_Toc` 书签
fn toc_mark(p: &El, w: &str) -> Option<String> {
    p.els()
        .filter(|e| e.name == q(w, "bookmarkStart"))
        .filter_map(|e| e.attr(&q(w, "name")).map(unescape))
        .find(|n| n.starts_with("_Toc"))
}

fn add_mark(p: &mut El, w: &str, id: i64, name: &str) {
    let at = p
        .children
        .iter()
        .position(|n| matches!(n, Node::El(e) if e.name == q(w, "pPr")))
        .map(|i| i + 1)
        .unwrap_or(0);
    p.children.insert(
        at,
        Node::El(
            El::new(q(w, "bookmarkStart"))
                .with_attr(&q(w, "id"), &id.to_string())
                .with_attr(&q(w, "name"), &escape_attr(name)),
        ),
    );
    p.children.push(Node::El(
        El::new(q(w, "bookmarkEnd")).with_attr(&q(w, "id"), &id.to_string()),
    ));
}

// ---------- 样式 ----------

type StyleBook = BTreeMap<String, (String, String, Option<String>)>;

fn style_book(root: &El, w: &str) -> StyleBook {
    root.els()
        .filter(|e| e.name == q(w, "style"))
        .map(|s| {
            let name = s
                .child(&q(w, "name"))
                .and_then(|n| n.attr(&q(w, "val")))
                .unwrap_or("")
                .to_lowercase();
            (
                s.attr(&q(w, "styleId")).unwrap_or("").to_string(),
                (
                    name,
                    s.attr(&q(w, "type")).unwrap_or("").to_string(),
                    s.child(&q(w, "basedOn"))
                        .and_then(|n| n.attr(&q(w, "val")))
                        .map(String::from),
                ),
            )
        })
        .collect()
}

fn id_by_name(book: &StyleBook, name: &str) -> Option<String> {
    book.iter()
        .find(|(_, (n, ty, _))| n == name && ty == "paragraph")
        .map(|(id, _)| id.clone())
}

fn free_id(book: &StyleBook, base: &str) -> String {
    let mut id = base.to_string();
    let mut k = 1;
    while book.contains_key(&id) {
        id = format!("{base}RL{k}");
        k += 1;
    }
    id
}

/// 新建目录样式 toc N（文档里没有时）：照 Word 的样子逐级缩进两个字，不随正文首行缩进。返回样式 ID。
pub(crate) fn create_style(
    root: &mut El,
    w: &str,
    level: u8,
    normal: &str,
    book: &StyleBook,
) -> String {
    let id = free_id(book, &format!("TOC{level}"));
    let indent = i64::from(level.saturating_sub(1));
    let xml = format!(
        r#"<{w}:style {w}:type="paragraph" {w}:styleId="{id}"><{w}:name {w}:val="toc {level}"/><{w}:basedOn {w}:val="{normal}"/><{w}:next {w}:val="{normal}"/><{w}:uiPriority {w}:val="39"/><{w}:unhideWhenUsed/><{w}:pPr><{w}:ind {w}:leftChars="{}" {w}:left="{}" {w}:firstLineChars="0" {w}:firstLine="0"/></{w}:pPr></{w}:style>"#,
        indent * 200,
        indent * 420,
        id = escape_attr(&id),
        normal = escape_attr(normal),
    );
    root.children.extend(fragment(w, &xml));
    id
}

/// 新建「TOC Heading」：基于一级标题（同一个样子），大纲级别是正文（自己不进目录），不带一级标题的自动编号
fn create_heading_style(
    root: &mut El,
    w: &str,
    based: &str,
    normal: &str,
    book: &StyleBook,
) -> String {
    let id = free_id(book, "TOCHeading");
    let xml = format!(
        r#"<{w}:style {w}:type="paragraph" {w}:styleId="{id}"><{w}:name {w}:val="TOC Heading"/><{w}:basedOn {w}:val="{based}"/><{w}:next {w}:val="{normal}"/><{w}:uiPriority {w}:val="39"/><{w}:unhideWhenUsed/><{w}:qFormat/><{w}:pPr><{w}:numPr><{w}:ilvl {w}:val="0"/><{w}:numId {w}:val="0"/></{w}:numPr><{w}:outlineLvl {w}:val="9"/></{w}:pPr></{w}:style>"#,
        id = escape_attr(&id),
        based = escape_attr(based),
        normal = escape_attr(normal),
    );
    root.children.extend(fragment(w, &xml));
    id
}

struct Styles {
    levels: BTreeMap<u8, String>,
    heading: Option<String>,
    created: Vec<String>,
}

/// 目录要用的样式：toc 1–max，要标题时加 TOC Heading；缺的新建
fn ensure_styles(pkg: &mut Package, max: u8, title: bool) -> Result<Styles> {
    let src = pkg.get_str("word/styles.xml")?;
    let mut doc = xml::parse(&src)?;
    let w = doc.prefix_of(NS_W).ok_or_else(|| {
        Error::damaged("没有 WordprocessingML 命名空间").in_part("word/styles.xml")
    })?;
    let mut book = style_book(&doc.root, &w);
    let normal = book
        .iter()
        .find(|(_, (n, ty, _))| ty == "paragraph" && n == "normal")
        .map(|(id, _)| id.clone())
        .or_else(|| {
            doc.root
                .els()
                .find(|e| {
                    e.name == q(&w, "style")
                        && e.attr(&q(&w, "type")) == Some("paragraph")
                        && e.attr(&q(&w, "default")) == Some("1")
                })
                .and_then(|e| e.attr(&q(&w, "styleId")).map(String::from))
        })
        .unwrap_or_else(|| "Normal".into());
    let mut out = Styles {
        levels: BTreeMap::new(),
        heading: None,
        created: Vec::new(),
    };
    for level in 1..=max.max(1) {
        let name = format!("toc {level}");
        let id = match id_by_name(&book, &name) {
            Some(id) => id,
            None => {
                let id = create_style(&mut doc.root, &w, level, &normal, &book);
                out.created.push(format!("{name}（{id}）"));
                book = style_book(&doc.root, &w);
                id
            }
        };
        out.levels.insert(level, id);
    }
    if title {
        out.heading = Some(match id_by_name(&book, TOC_HEADING) {
            Some(id) => id,
            None => {
                let based = id_by_name(&book, "heading 1").unwrap_or_else(|| normal.clone());
                let id = create_heading_style(&mut doc.root, &w, &based, &normal, &book);
                out.created.push(format!("TOC Heading（{id}）"));
                id
            }
        });
    }
    if !out.created.is_empty() {
        pkg.set("word/styles.xml", doc.to_xml().into_bytes());
    }
    Ok(out)
}

/// 打开「打开时更新域」（已经开着就不动）。返回改没改。
fn update_fields_on_open(pkg: &mut Package) -> Result<bool> {
    let src = pkg.get_str("word/settings.xml")?;
    let mut doc = xml::parse(&src)?;
    let Some(w) = doc.prefix_of(NS_W) else {
        return Ok(false);
    };
    let tag = q(&w, "updateFields");
    match doc.root.child_mut(&tag) {
        Some(e) if !matches!(e.attr(&q(&w, "val")), Some("false" | "0" | "off")) => {
            return Ok(false);
        }
        Some(e) => e.set_attr(&q(&w, "val"), "true"),
        None => doc.root.put_child(
            El::new(tag).with_attr(&q(&w, "val"), "true"),
            &w,
            crate::structure::SETTINGS_ORDER,
        ),
    }
    pkg.set("word/settings.xml", doc.to_xml().into_bytes());
    Ok(true)
}

// ---------- 生成段落 ----------

/// 一段 XML 片段（几个段落）解析成节点
fn fragment(w: &str, inner: &str) -> Vec<Node> {
    let src = format!(r#"<{w}:frag xmlns:{w}="{NS_W}">{inner}</{w}:frag>"#);
    xml::parse(&src).expect("生成的片段").root.children
}

fn text_runs(w: &str, text: &str) -> String {
    text.split('\t')
        .map(|part| {
            if part.is_empty() {
                String::new()
            } else {
                format!(
                    r#"<{w}:r><{w}:t xml:space="preserve">{}</{w}:t></{w}:r>"#,
                    escape_text(part)
                )
            }
        })
        .collect::<Vec<_>>()
        .join(&format!("<{w}:r><{w}:tab/></{w}:r>"))
}

fn fld(w: &str, kind: &str) -> String {
    format!(r#"<{w}:r><{w}:fldChar {w}:fldCharType="{kind}"/></{w}:r>"#)
}

fn instr(w: &str, code: &str) -> String {
    format!(
        r#"<{w}:r><{w}:instrText xml:space="preserve">{}</{w}:instrText></{w}:r>"#,
        escape_text(code)
    )
}

struct Gen<'a> {
    w: &'a str,
    code: String,
    width: i64,
    styles: &'a Styles,
    /// 新生成的目录另起一页（有标题时标题段前分页，没有时第一条）
    new_page: bool,
    /// 域开始写在第一条里（留着第一段的不写，域开始在那一段）
    begin: bool,
}

impl Gen<'_> {
    fn ppr(&self, level: u8, page_break: bool) -> String {
        let w = self.w;
        let id = self
            .styles
            .levels
            .get(&level)
            .or_else(|| self.styles.levels.values().next())
            .cloned()
            .unwrap_or_default();
        format!(
            r#"<{w}:pPr><{w}:pStyle {w}:val="{}"/>{}<{w}:tabs><{w}:tab {w}:val="right" {w}:leader="dot" {w}:pos="{}"/></{w}:tabs></{w}:pPr>"#,
            escape_attr(&id),
            if page_break {
                format!("<{w}:pageBreakBefore/>")
            } else {
                String::new()
            },
            self.width
        )
    }

    /// 目录的几段：(标题, 条目)。第一条带域开始，最后一条带域结束；一条都没有时是一个空的目录域。
    fn paragraphs(&self, title: Option<&str>, list: &[(u8, String, String)]) -> String {
        let w = self.w;
        let mut out = String::new();
        if let (Some(t), Some(hid)) = (title, &self.styles.heading) {
            out.push_str(&format!(
                r#"<{w}:p><{w}:pPr><{w}:pStyle {w}:val="{}"/><{w}:pageBreakBefore/></{w}:pPr>{}</{w}:p>"#,
                escape_attr(hid),
                text_runs(w, t)
            ));
        }
        let begin = if self.begin {
            format!(
                "{}{}{}",
                fld(w, "begin"),
                instr(w, &self.code),
                fld(w, "separate")
            )
        } else {
            String::new()
        };
        let page_break_first = self.new_page && (title.is_none() || self.styles.heading.is_none());
        if list.is_empty() {
            out.push_str(&format!(
                "<{w}:p>{}{begin}{}</{w}:p>",
                self.ppr(1, page_break_first),
                fld(w, "end")
            ));
            return out;
        }
        let last = list.len() - 1;
        for (i, (level, text, mark)) in list.iter().enumerate() {
            let link = format!(
                r#"<{w}:hyperlink {w}:anchor="{m}" {w}:history="1">{}<{w}:r><{w}:tab/></{w}:r>{}{}{}{}</{w}:hyperlink>"#,
                text_runs(w, text),
                fld(w, "begin"),
                instr(w, &format!(" PAGEREF {mark} \\h ")),
                fld(w, "separate"),
                fld(w, "end"),
                m = escape_attr(mark),
            );
            out.push_str(&format!(
                "<{w}:p>{}{}{link}{}</{w}:p>",
                self.ppr(*level, i == 0 && page_break_first),
                if i == 0 { begin.as_str() } else { "" },
                if i == last {
                    fld(w, "end")
                } else {
                    String::new()
                }
            ));
        }
        out
    }
}

/// 版心宽度：管着 body 第 `k` 个子元素的那一节
pub(crate) fn width_at(body: &El, w: &str, k: usize) -> i64 {
    let sect = q(w, "sectPr");
    let governing = body.children[k..].iter().find_map(|n| match n {
        Node::El(e) if e.name == q(w, "p") => e.child(&q(w, "pPr")).and_then(|pp| pp.child(&sect)),
        _ => None,
    });
    match governing.or_else(|| body.child(&sect)) {
        Some(s) => crate::structure::text_width(s, w),
        None => crate::structure::text_width(&El::new(sect), w),
    }
}

// ---------- 排 ----------

pub(crate) struct Done {
    pub report: TocReport,
    pub shift: Shift,
    pub flow: FlowEdit,
    pub styles_created: Vec<String>,
}

/// 排目录。`o` 是排之前的文档（格式已排好），`plan` 用排之前的段落编号。没动文档时交回 None（原因写进 `notes`）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply(
    doc: &mut xml::XmlDoc,
    w: &str,
    pkg: &mut Package,
    tb: &TocBuild,
    plan: &Plan,
    o: &Outline,
    notes: &mut Vec<String>,
) -> Result<Option<Done>> {
    let m = doc.prefix_of(NS_M).unwrap_or_else(|| "m".into());
    let (mut names, mut max_id) = (BTreeSet::new(), 0i64);
    marks(&doc.root, w, &mut names, &mut max_id);
    let body = doc
        .root
        .child_mut(&q(w, "body"))
        .ok_or_else(|| Error::Missing("word/document.xml 的 body".into()))?;
    let mut s = Scan {
        w,
        ord: 0,
        stack: Vec::new(),
        spans: Vec::new(),
        paths: Vec::new(),
    };
    scan(body, 0, &mut Vec::new(), &mut s);
    let Scan { spans, paths, .. } = s;
    if spans.len() > 1 {
        notes.push(format!("文档里有 {} 个目录域，只更新了第一个", spans.len()));
    }

    // 定下来：换掉哪几段（父元素、子元素下标范围）或插在哪；收几级；要不要标题
    struct Target {
        parent: Vec<usize>,
        from: usize,
        to: Option<usize>,
        /// 换掉（或插进）的第一段的编号、换掉几段
        first_para: usize,
        removed: usize,
        /// 目录自己的那几段（挑条目时跳过）
        own: Option<std::ops::RangeInclusive<usize>>,
        /// 第一段留着（域开始在「目录」那一段末尾）
        host: Option<usize>,
        code: String,
        code_changed: bool,
        title: Option<String>,
        action: &'static str,
        flow_path: Vec<usize>,
        sect: Option<El>,
    }
    let target = if let Some(span) = spans.first() {
        if plan.layout.toc_at.is_some() {
            notes.push("文档已经有目录，按原来的位置更新，没有用计划里的目录位置".into());
        }
        if o.paragraphs
            .get(span.first - 1)
            .is_some_and(|p| plan.is_protected(p.section))
        {
            notes.push("目录在受保护的分节里，没有更新".into());
            return Ok(None);
        }
        let (parent, from, to, host) = match replaceable(body, &paths, span, w) {
            Ok(x) => x,
            Err(why) => {
                notes.push(format!("{why}，目录没有更新，请在 Word 里更新域"));
                return Ok(None);
            }
        };
        let (code, code_changed) = match tb.depth {
            Some(d) if depth_of(&span.code) != Some(d) => (with_depth(&span.code, d), true),
            _ => (span.code.clone(), false),
        };
        let last = at(body, &paths[span.last - 1]).expect("段落");
        let sect = last
            .child(&q(w, "pPr"))
            .and_then(|pp| pp.child(&q(w, "sectPr")))
            .cloned();
        let first_para = if host { span.first + 1 } else { span.first };
        Target {
            parent,
            from,
            to: Some(to),
            first_para,
            removed: span.last - first_para + 1,
            own: Some(span.first..=span.last),
            host: host.then_some(span.first),
            code,
            code_changed,
            title: None,
            action: "updated",
            flow_path: paths[first_para - 1].clone(),
            sect,
        }
    } else if let Some(a) = &plan.layout.toc_at {
        check_anchor(o, a, "目录的位置")?;
        let p = &o.paragraphs[a.paragraph - 1];
        if plan.is_protected(p.section) {
            return Err(Error::BadSpec(format!(
                "目录的位置：第 {} 段在受保护的分节里",
                a.paragraph
            )));
        }
        let path = &paths[a.paragraph - 1];
        if path.len() != 1 {
            return Err(Error::BadSpec(format!(
                "目录的位置：第 {} 段不是正文里独立的一段",
                a.paragraph
            )));
        }
        Target {
            parent: Vec::new(),
            from: path[0],
            to: None,
            first_para: a.paragraph,
            removed: 0,
            own: None,
            host: None,
            code: field_code(tb.depth.unwrap_or(DEFAULT_DEPTH)),
            code_changed: false,
            title: tb.title().map(String::from),
            action: "generated",
            flow_path: path.clone(),
            sect: None,
        }
    } else {
        notes.push("文档里没有目录，计划里也没有指出目录放在哪（layout.toc_at），没有生成".into());
        return Ok(None);
    };

    let rule = rule_of(&target.code);
    let depth = rule.depth();
    let own = target.own.clone();
    let list = entries(o, &rule, &|n| own.as_ref().is_some_and(|r| r.contains(&n)));

    // 1 标题上的书签（不改段落的位置，先做）
    let mut added = 0;
    let mut items = Vec::new();
    let mut next = MARK_BASE;
    for e in &list {
        let p = at_mut(body, &paths[e.paragraph - 1]).expect("段落");
        let mark = match toc_mark(p, w) {
            Some(m) => m,
            None => {
                while names.contains(&format!("_Toc{next}")) {
                    next += 1;
                }
                let name = format!("_Toc{next}");
                names.insert(name.clone());
                max_id += 1;
                add_mark(p, w, max_id, &name);
                added += 1;
                name
            }
        };
        items.push((e.level, e.text.clone(), mark));
    }

    // 2 样式
    let max_level = list.iter().map(|e| e.level).max().unwrap_or(1);
    let styles = ensure_styles(pkg, max_level, target.title.is_some())?;

    // 3 目录的几段
    let mut flow_at = 0;
    flow_before(body, w, &m, &target.flow_path, 0, &mut flow_at);
    let top = target.flow_path[0];
    let width = width_at(body, w, top);
    let maker = Gen {
        w,
        code: target.code.clone(),
        width,
        styles: &styles,
        new_page: target.action == "generated",
        begin: target.host.is_none(),
    };
    let mut nodes = fragment(w, &maker.paragraphs(target.title.as_deref(), &items));
    if let Some(sect) = target.sect.clone()
        && let Some(Node::El(last)) = nodes.last_mut()
    {
        last.ensure_child(&q(w, "pPr"), w, &["pPr"])
            .put_child(sect, w, P_ORDER);
    }
    let added_paras = nodes.len();
    if let Some(h) = target.host
        && target.code_changed
        && let Some(p) = at_mut(body, &paths[h - 1])
    {
        set_code(p, w, &target.code);
    }
    let holder = at_mut(body, &target.parent).expect("目录的位置");
    match target.to {
        Some(to) => {
            holder.children.splice(target.from..=to, nodes);
        }
        None => {
            holder.children.splice(target.from..target.from, nodes);
        }
    }

    update_fields_on_open(pkg)?;
    let shift = Shift {
        from: target.first_para + target.removed,
        delta: added_paras as isize - target.removed as isize,
    };
    let numbered = list
        .iter()
        .filter(|e| o.paragraphs[e.paragraph - 1].numbered)
        .count();
    Ok(Some(Done {
        report: TocReport {
            action: target.action.into(),
            depth,
            entries: list.len(),
            bookmarks_added: added,
            title: target.title,
            first: target.host.unwrap_or(target.first_para),
            paragraphs: added_paras + usize::from(target.host.is_some()),
            numbered_headings: numbered,
        },
        shift,
        flow: FlowEdit {
            at: flow_at,
            removed: target.removed,
            added: added_paras,
        },
        styles_created: styles.created,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_codes() {
        assert!(is_main_toc(r#" TOC \o "1-3" \h \z \u "#));
        assert!(!is_main_toc(r#" TOC \h \z \c "图" "#));
        assert!(!is_main_toc(" PAGEREF _Toc1 \\h "));
        assert_eq!(depth_of(r#" TOC \o "1-3" \h "#), Some(3));
        assert_eq!(depth_of(r#" TOC \o 1-2 "#), Some(2));
        assert_eq!(depth_of(r#" TOC \h \z \u "#), None);
        assert_eq!(
            with_depth(r#" TOC \o "1-3" \h \z \u "#, 2),
            r#" TOC \o "1-2" \h \z \u "#
        );
        assert_eq!(depth_of(&field_code(4)), Some(4));
        assert!(rule_of(&field_code(3)).outline);
        let r = rule_of(r#" TOC \o "2-3" \h \z \t "标题 1,1,目录索引标题,1" "#);
        assert_eq!(r.range, Some((2, 3)));
        assert_eq!(
            r.styles,
            [("heading 1".into(), 1), ("目录索引标题".into(), 1)]
        );
        assert_eq!(r.level("heading 1", None), Some(1));
        assert_eq!(r.level("Heading 3", None), Some(3));
        assert_eq!(r.level("heading 4", Some(4)), None);
        assert_eq!(r.level("目录索引标题", None), Some(1));
        let t = rule_of(r#" TOC \h \z \t "标题 1,1,标题 2,2,正文其他标题,1" "#);
        assert_eq!((t.range, t.depth()), (None, 2));
        assert_eq!(t.level("heading 3", None), None);
        assert_eq!(t.level("正文其他标题", None), Some(1));
        let s = Shift { from: 10, delta: 5 };
        assert_eq!((s.map(9), s.map(10)), (9, 15));
    }
}
