//! 目录（`docs/decisions.md`「排版」）：规范要排目录（`structure.toc`）时，
//! 有目录的按现在的标题更新条目，没有的在计划指定的位置（`layout.toc_at`）生成目录域。
//!
//! - 目录是一个 `TOC \o "1-N" \h \z \u` 域；条目照 Word 的写法：目录样式（toc 1–9）、靠右带点的制表位、
//!   跳到标题的链接（标题上的 `_Toc` 书签，没有就加）、`PAGEREF` 页码域。
//! - 页码交给 Word 更新域时填，引擎不猜：页码域的结果留空，并打开「打开时更新域」。
//! - 新生成的目录前面加一个标题段（「TOC Heading」样式，跟一级标题一个样子，自己不进目录），另起一页。
//! - 已有的目录只在它整段整段地占着几个相邻段落时更新（第一段在域开始前、最后一段在域结束后没有别的字）；
//!   样子没把握就不动，写进报告。最后一段带的分节符挪到新的最后一段上。
//! - 几个正文目录都更新；简单域（`w:fldSimple`）的目录换成复杂域再更新；
//!   中间夹着分节符的照更新，分节符放回链到同一个标题的那一条（找不到照原来是第几段）；条目写上标题的自动编号
//!   （`numbering`，照 Word 更新目录的写法：编号、制表符或空格、标题的字）。夹着表格的照旧不动。
//! - 改的只是目录那几段、标题上的书签、目录样式和「打开时更新域」；`verify::structure` 独立核对。

use std::collections::{BTreeMap, BTreeSet};

use regex::Regex;
use serde::Serialize;

use crate::dom::yes;
use crate::outline::Outline;
use crate::package::Package;
use crate::para_map::ParaEdit;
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
    /// 条目里写上了标题自动编号的条数（照 Word 的写法写进条目）
    pub numbered_headings: usize,
    /// 原来是简单域（`w:fldSimple`），换成了复杂域
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub converted: bool,
    /// 中间夹着、留下来的分节符个数
    #[serde(skip_serializing_if = "is_zero")]
    pub section_breaks: usize,
    /// `\t` 里的「标题 N」（中文版 Word 才认）改成了不随界面语言变的写法
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub headings_neutral: bool,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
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

/// 引擎排不了的目录：收 TC 域的（`\f`）、只收一段书签里的（`\b`）。交回说明
pub(crate) fn unsupported(code: &str) -> Option<&'static str> {
    let words: Vec<&str> = code.split_whitespace().collect();
    if words.iter().any(|s| s.eq_ignore_ascii_case("\\f")) {
        Some("目录收 TC 域（\\f），引擎不认")
    } else if words.iter().any(|s| s.eq_ignore_ascii_case("\\b")) {
        Some("目录只收一段书签里的标题（\\b），引擎不认")
    } else {
        None
    }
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

fn styles_re() -> Regex {
    Regex::new(r#"\s*\\t\s*"([^"]*)""#).expect("正则")
}

/// 中文版 Word 里内置标题的名字「标题 N」的 N（中间的空白不管）
pub(crate) fn chinese_heading(name: &str) -> Option<u8> {
    let d: String = name
        .trim()
        .strip_prefix("标题")?
        .split_whitespace()
        .collect();
    d.parse().ok().filter(|n| d.len() == 1 && *n > 0)
}

/// 文档里真有个样式就叫「标题 N」的几个 N（Word 自己存的内置标题叫 heading N）
pub(crate) fn literal_headings(pkg: &Package) -> Result<BTreeSet<u8>> {
    let (styles, _) = crate::outline::read_styles(pkg)?;
    Ok(styles
        .values()
        .filter_map(|s| chinese_heading(&s.name))
        .collect())
}

/// `\t "标题 1,1,…"`：「标题 N」只有中文版 Word 认得是内置标题，换成别的界面也认的写法。
/// 级别照它自己的（标题 N 收成第 N 级）并进 `\o`；并不进的（收成别的级、和原来的范围不挨着、条目会变）
/// 后面补一份英文内置名，两种界面各认各的。别的样式原样。没有「标题 N」的交回 `None`。
/// - `literal(n)`：文档里真有个样式就叫「标题 n」，不是内置标题，不动；
/// - `depth`：规范要改收到几级（原来不是）：范围就是 1–depth，照自己级别的「标题 N」不另写；
/// - `same(新代码)`：按新代码挑的条目和原来一样。
pub(crate) fn neutral_code(
    code: &str,
    depth: Option<u8>,
    literal: &dyn Fn(u8) -> bool,
    same: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let caps = styles_re().captures(code)?;
    let (whole, list) = (caps.get(0)?, caps.get(1)?.as_str());
    let sep = list.chars().find(|c| matches!(c, ',' | ';' | '，'))?;
    let parts: Vec<&str> = list.split([',', ';', '，']).collect();
    // 已经补过英文名的不再补
    let paired = |n: u8, l: u8| {
        parts.chunks(2).any(|x| {
            matches!(x, [name, level] if name.trim().eq_ignore_ascii_case(&format!("heading {n}"))
                && level.trim().parse() == Ok(l))
        })
    };
    // (原来的写法, 「标题 N」的 N 和收成第几级)
    let pairs: Vec<(String, Option<(u8, u8)>)> = parts
        .chunks(2)
        .map(|x| {
            let head = match x {
                [name, level] => chinese_heading(name)
                    .filter(|n| !literal(*n))
                    .zip(level.trim().parse::<u8>().ok())
                    .filter(|(n, l)| !paired(*n, *l)),
                _ => None,
            };
            (x.join(&sep.to_string()), head)
        })
        .collect();
    if pairs.iter().all(|(_, h)| h.is_none()) {
        return None;
    }
    // `\t` 重写一遍：`merged` 时照自己级别的不写了，别的「标题 N」后面补英文名；一对都不剩就整个去掉
    let rewrite = |merged: bool| {
        let left: Vec<String> = pairs
            .iter()
            .filter(|(_, h)| !(merged && h.is_some_and(|(n, l)| n == l)))
            .map(|(raw, h)| match h {
                Some((n, l)) => format!("{raw}{sep}heading {n}{sep}{l}"),
                None => raw.clone(),
            })
            .collect();
        let new = if left.is_empty() {
            String::new()
        } else {
            format!(" \\t \"{}\"", left.join(&sep.to_string()))
        };
        format!("{}{new}{}", &code[..whole.start()], &code[whole.end()..])
    };
    if let Some(d) = depth {
        return Some(with_depth(&rewrite(true), d));
    }
    let own: BTreeSet<u8> = pairs
        .iter()
        .filter_map(|(_, h)| h.filter(|(n, l)| n == l).map(|(n, _)| n))
        .collect();
    let rule = rule_of(code);
    let mut all = own.clone();
    all.extend(rule.range.iter().flat_map(|(a, b)| *a..=*b));
    if let (Some(&lo), Some(&hi)) = (all.first(), all.last())
        && !own.is_empty()
        && all.len() == usize::from(hi - lo) + 1
    {
        let widened = rule.range != Some((lo, hi));
        let merged = rewrite(true);
        let range = format!("\\o \"{lo}-{hi}\"");
        let new = match levels_re().find(&merged) {
            Some(m) => format!("{}{range}{}", &merged[..m.start()], &merged[m.end()..]),
            // `\o` 放在 TOC 后面，照 Word 平常的写法
            None => {
                let at = merged.to_ascii_uppercase().find("TOC").map_or(0, |i| i + 3);
                format!("{} {range}{}", &merged[..at], &merged[at..])
            }
        };
        // 范围大了，`\u` 收的大纲级别也跟着多：那样的不并
        if !(widened && rule.outline) && same(&new) {
            return Some(new);
        }
    }
    Some(rewrite(false))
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

    /// 同 [`Rule::level`]，另给两样：样式顺着「基于」定下来的大纲级别（`\o` 照它收），
    /// 段落上直接写了正文级别（`\u` 不收）
    pub(crate) fn level_with(
        &self,
        style: &str,
        outline_level: Option<u8>,
        based: Option<u8>,
        body: bool,
    ) -> Option<u8> {
        let key = style_key(style);
        if let Some((_, l)) = self.styles.iter().find(|(n, _)| *n == key) {
            return Some(*l);
        }
        let (lo, hi) = self.range.or(self.styles.is_empty().then_some((1, 9)))?;
        let fits = |l: &u8| (lo..=hi).contains(l);
        // 内置标题照名字，段落上另写的级别不管
        if let Some(n) = key
            .strip_prefix("heading ")
            .and_then(|n| n.parse::<u8>().ok())
        {
            return Some(n).filter(fits);
        }
        if !self.outline {
            return based.filter(fits);
        }
        // 有 `\u`：直接写成正文的不收；段落的级别在范围里就照它，不在时退回样式的级别
        if body {
            return None;
        }
        outline_level.filter(fits).or(based.filter(fits))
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

/// 段落里按先后的域字符和看得见的东西：Some(true) 域开始、Some(false) 域结束、None 看得见的东西
fn field_events(p: &El, w: &str, out: &mut Vec<Option<bool>>) {
    for c in p.els() {
        if c.prefix() == w {
            match c.local() {
                "pPr" | "rPr" | "instrText" | "delText" | "del" => continue,
                "fldChar" => {
                    match c.attr(&q(w, "fldCharType")) {
                        Some("begin") => out.push(Some(true)),
                        Some("end") => out.push(Some(false)),
                        _ => {}
                    }
                    continue;
                }
                "t" => {
                    if !text_of(c).trim().is_empty() {
                        out.push(None);
                    }
                    continue;
                }
                "tab" | "ptab" | "sym" | "drawing" | "pict" | "object" => {
                    out.push(None);
                    continue;
                }
                _ => {}
            }
        } else if c.local() == "oMath" || c.local() == "oMathPara" {
            out.push(None);
            continue;
        }
        field_events(c, w, out);
    }
}

/// 跨几段的域：第一段在域开始前有字（「目录」标题那一段），最后一段在域结束后有字（下一个标题接在域后面）。
/// 这两段的字不算目录里的，Word 更新目录时照样收它
fn outside_text(first: &El, last: &El, w: &str) -> (bool, bool) {
    let mut ev = Vec::new();
    field_events(first, w, &mut ev);
    // 这一段里没结束的最外层那个域开始
    let mut open = Vec::new();
    for (i, e) in ev.iter().enumerate() {
        match e {
            Some(true) => open.push(i),
            Some(false) => {
                open.pop();
            }
            None => {}
        }
    }
    let head = open
        .first()
        .is_some_and(|b| ev[..*b].iter().any(Option::is_none));
    let mut ev = Vec::new();
    field_events(last, w, &mut ev);
    // 这一段里第一个对不上开始的结束
    let mut depth = 0i32;
    let mut tail = false;
    for (i, e) in ev.iter().enumerate() {
        match e {
            Some(true) => depth += 1,
            Some(false) => {
                depth -= 1;
                if depth < 0 {
                    tail = ev[i + 1..].iter().any(Option::is_none);
                    break;
                }
            }
            None => {}
        }
    }
    (head, tail)
}

/// 一个能换掉的目录在树里的位置
struct Place {
    /// 父元素的位置、换掉的子元素下标范围
    parent: Vec<usize>,
    from: usize,
    to: usize,
    /// 第一段留着（目录域从「目录」那一段的末尾开始）
    host: bool,
    /// 中间的分节符：(在换掉的几段里是第几段（从 0 起）, 那一段条目的链接指的书签, 分节属性)
    mids: Vec<(usize, Option<String>, El)>,
}

/// 段落里第一个链接指的书签（目录条目跳到的标题）
fn anchor_of(p: &El, w: &str) -> Option<String> {
    if p.name == q(w, "hyperlink") {
        return p.attr(&q(w, "anchor")).map(unescape);
    }
    p.els().find_map(|c| anchor_of(c, w))
}

/// 简单域（`w:fldSimple`）的目录：那一段里只有这个域（和段落属性、书签这类）才换，整段换成复杂域的目录
fn simple_place(body: &El, path: &[usize], w: &str) -> std::result::Result<Place, String> {
    let p = at(body, path).ok_or("目录的位置读不了")?;
    let mut fields = 0;
    for n in &p.children {
        let ok = match n {
            Node::Raw(r) => r.trim().is_empty(),
            Node::El(e) if e.prefix() != w => false,
            Node::El(e) => match e.local() {
                "pPr" | "bookmarkStart" | "bookmarkEnd" | "proofErr" | "permStart" | "permEnd" => {
                    true
                }
                "fldSimple" => {
                    fields += 1;
                    true
                }
                // 空的 run（只有字的格式）
                "r" => e.els().all(|c| c.name == q(w, "rPr")),
                _ => false,
            },
        };
        if !ok {
            return Err("简单域的目录所在的段还有别的东西".into());
        }
    }
    if fields != 1 {
        return Err("简单域的目录所在的段还有别的域".into());
    }
    let (last, parent) = path.split_last().ok_or("目录的位置读不了")?;
    Ok(Place {
        parent: parent.to_vec(),
        from: *last,
        to: *last,
        host: false,
        mids: Vec::new(),
    })
}

/// 已有的目录能不能整段换掉，不能就说为什么。
/// 第一段留着：目录域从「目录」那一段的末尾开始（标题、域开始、域代码、分隔都在那一段，条目从下一段起），
/// 这种只换后面那几段。中间夹着分节符的记下来，换完放回去（`place_mids`）。
fn replaceable(
    body: &El,
    paths: &[Vec<usize>],
    span: &Span,
    w: &str,
) -> std::result::Result<Place, String> {
    if span.simple {
        return simple_place(body, &paths[span.first - 1], w);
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
    if last.last() != Some(&true)
        || (mine.len() > 1 && outside_text(para(0), para(mine.len() - 1), w).1)
    {
        return Err("目录的最后一段在目录域后面还有字".into());
    }
    let sect = q(w, "sectPr");
    let skip = usize::from(host);
    let mut mids = Vec::new();
    for k in skip..mine.len() - 1 {
        if let Some(s) = para(k).child(&q(w, "pPr")).and_then(|pp| pp.child(&sect)) {
            mids.push((k - skip, anchor_of(para(k), w), s.clone()));
        }
    }
    let from = if host { idx[1] } else { idx[0] };
    Ok(Place {
        parent: parent.to_vec(),
        from,
        to: idx[idx.len() - 1],
        host,
        mids,
    })
}

/// 中间的分节符放到新目录的哪几段（从 0 起）：先找条目链到同一个标题的那一段，找不到照原来是第几段；
/// 都在最后一段之前、一个比一个靠后。放不下（新目录的段太少）交 None。
fn place_mids(
    mids: &[(usize, Option<String>, El)],
    heading_of: &dyn Fn(&str) -> Option<usize>,
    items: &[Item],
    paragraphs: usize,
) -> Option<Vec<usize>> {
    let mut out: Vec<usize> = Vec::new();
    for (k, anchor, _) in mids {
        let by_heading = anchor
            .as_deref()
            .and_then(heading_of)
            .and_then(|h| items.iter().position(|it| it.heading == h));
        let mut j = by_heading.unwrap_or(*k);
        if let Some(prev) = out.last() {
            j = j.max(prev + 1);
        }
        let j = j.min(paragraphs.checked_sub(2)?);
        if out.last().is_some_and(|prev| j <= *prev) {
            return None;
        }
        out.push(j);
    }
    Some(out)
}

/// 留着的第一段里的域代码改成 `code`：从 `TOC` 开头的那个 instrText 起写新代码，后面的清空；
/// 前面别的域（索引项 `XE` 这类）不动
fn set_code(p: &mut El, w: &str, code: &str) {
    let mut first = true;
    fn walk(el: &mut El, w: &str, code: &str, first: &mut bool) {
        for c in el.els_mut() {
            if c.name == q(w, "instrText") {
                let own = text_of(c).trim_start().to_ascii_uppercase();
                if *first && !own.starts_with("TOC") {
                    continue;
                }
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
    /// 各级目录样式的左缩进（twips，顺着基于的样式找）
    left: BTreeMap<u8, i64>,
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
                        && yes(e.attr(&q(&w, "default")))
                })
                .and_then(|e| e.attr(&q(&w, "styleId")).map(String::from))
        })
        .unwrap_or_else(|| "Normal".into());
    let mut out = Styles {
        levels: BTreeMap::new(),
        left: BTreeMap::new(),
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
    out.left = out
        .levels
        .iter()
        .map(|(l, id)| (*l, style_left(&doc.root, &w, id)))
        .collect();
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

/// 段落样式的左缩进（twips）：样式自己没写就看基于的
fn style_left(root: &El, w: &str, id: &str) -> i64 {
    let mut cur = Some(id.to_string());
    for _ in 0..10 {
        let Some(i) = cur else { break };
        let Some(s) = root
            .els()
            .find(|e| e.name == q(w, "style") && e.attr(&q(w, "styleId")) == Some(i.as_str()))
        else {
            break;
        };
        if let Some(v) = s
            .child(&q(w, "pPr"))
            .and_then(|pp| pp.child(&q(w, "ind")))
            .and_then(|ind| ind.attr(&q(w, "left")).or(ind.attr(&q(w, "start"))))
            .and_then(|v| v.parse::<i64>().ok())
        {
            return v;
        }
        cur = s
            .child(&q(w, "basedOn"))
            .and_then(|b| b.attr(&q(w, "val")))
            .map(String::from);
    }
    0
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
    fn ppr(&self, level: u8, page_break: bool, tab: Option<i64>) -> String {
        let w = self.w;
        let id = self
            .styles
            .levels
            .get(&level)
            .or_else(|| self.styles.levels.values().next())
            .cloned()
            .unwrap_or_default();
        format!(
            r#"<{w}:pPr><{w}:pStyle {w}:val="{}"/>{}<{w}:tabs>{}<{w}:tab {w}:val="right" {w}:leader="dot" {w}:pos="{}"/></{w}:tabs></{w}:pPr>"#,
            escape_attr(&id),
            if page_break {
                format!("<{w}:pageBreakBefore/>")
            } else {
                String::new()
            },
            tab.map(|t| format!(r#"<{w}:tab {w}:val="left" {w}:pos="{t}"/>"#))
                .unwrap_or_default(),
            self.width
        )
    }

    /// 目录的几段：(标题, 条目)。第一条带域开始，最后一条带域结束；一条都没有时是一个空的目录域。
    fn paragraphs(&self, title: Option<&str>, list: &[Item]) -> String {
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
                self.ppr(1, page_break_first, None),
                fld(w, "end")
            ));
            return out;
        }
        let last = list.len() - 1;
        for (i, it) in list.iter().enumerate() {
            let (text, mark) = (&it.text, &it.mark);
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
                self.ppr(it.level, i == 0 && page_break_first, it.tab),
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
    /// 每个目录一份，按文档里的先后
    pub reports: Vec<TocReport>,
    /// 每个换了的目录挪了几段（排版前的编号，按先后；挪的时候从后往前挪）
    pub shifts: Vec<Shift>,
    pub flows: Vec<FlowEdit>,
    /// 每个目录删掉、插进了哪些段
    pub edits: Vec<ParaEdit>,
    pub styles_created: Vec<String>,
}

/// 排版前的编号挪到排版后：从后往前一个个挪（后面的目录挪了不影响前面的编号）
pub(crate) fn map_all(shifts: &[Shift], n: usize) -> usize {
    shifts.iter().rev().fold(n, |n, s| s.map(n))
}

/// 一个要换（或新生成）的目录：排之前都定好，换的时候从后往前换
struct Target {
    parent: Vec<usize>,
    from: usize,
    to: Option<usize>,
    /// 换掉（或插进）的第一段的编号、换掉几段
    first_para: usize,
    removed: usize,
    /// 第一段留着（域开始在「目录」那一段末尾）
    host: Option<usize>,
    code: String,
    /// 规范要改成收到几级（原来不是）
    depth: Option<u8>,
    code_changed: bool,
    headings_neutral: bool,
    title: Option<String>,
    action: &'static str,
    flow_path: Vec<usize>,
    /// 最后一段带的分节符
    sect: Option<El>,
    mids: Vec<(usize, Option<String>, El)>,
    simple: bool,
}

/// 一条要写的目录：级别、字（带编号）、链接的书签、标题在第几段、编号后面的制表位
struct Item {
    level: u8,
    text: String,
    mark: String,
    heading: usize,
    tab: Option<i64>,
}

/// 挑条目、写编号要从原文件里再读的几样（[`Rule`] 和 `outline` 读不出来的）
pub(crate) struct Heads {
    /// 每段自动编号在条目里的写法：编号（去掉尾巴上的空格）加制表符或空格；写不准的格式是 None
    pub(crate) pre: BTreeMap<usize, Option<String>>,
    /// 段落上直接写了「大纲级别：正文」（`outlineLvl` 9）的段：`\u` 不收它（`outline` 会退回去读样式的级别）
    pub(crate) body: BTreeSet<usize>,
    /// 样式不叫 heading N 的段：样式（顺着「基于」）的大纲级别，`\o` 照它收，段落上直接写的级别不管
    /// （真 Word 是这样，不只收内置标题）
    pub(crate) based: BTreeMap<usize, u8>,
}

pub(crate) fn prefixes(pkg: &Package) -> Result<Heads> {
    let pre = crate::numbering::numbers(pkg)?
        .into_iter()
        .map(|(k, n)| {
            let label = n.label.trim_end();
            let pre = (!n.rough && !label.is_empty())
                .then(|| format!("{label}{}", if n.suffix == Some('\t') { '\t' } else { ' ' }));
            (k, pre)
        })
        .collect();
    let (mut body, mut based) = (BTreeSet::new(), BTreeMap::new());
    let xml = pkg.get_str(&crate::document::main_part(pkg)?)?;
    let doc = crate::outline::parse(&xml)?;
    let sx = pkg.get_str("word/styles.xml").ok();
    let sdoc = sx.as_deref().map(crate::outline::parse).transpose()?;
    let ns = crate::NS_W;
    let el = |n: &roxmltree::Node, name: &str| {
        n.is_element() && n.tag_name().name() == name && n.tag_name().namespace() == Some(ns)
    };
    fn kid<'a, 'i>(n: roxmltree::Node<'a, 'i>, name: &str) -> Option<roxmltree::Node<'a, 'i>> {
        n.children().find(|c| {
            c.is_element()
                && c.tag_name().name() == name
                && c.tag_name().namespace() == Some(crate::NS_W)
        })
    }
    let wv = |n: roxmltree::Node| n.attribute((ns, "val")).map(String::from);
    // 样式：(名字的比较写法, 基于, 自己写的大纲级别)
    let mut styles: BTreeMap<String, (String, Option<String>, Option<String>)> = BTreeMap::new();
    let mut default = None;
    if let Some(sd) = &sdoc {
        for st in sd
            .descendants()
            .filter(|n| el(n, "style") && n.attribute((ns, "type")) == Some("paragraph"))
        {
            let Some(id) = st.attribute((ns, "styleId")) else {
                continue;
            };
            if yes(st.attribute((ns, "default"))) {
                default = Some(id.to_string());
            }
            let name = kid(st, "name")
                .and_then(wv)
                .unwrap_or_else(|| id.to_string());
            let outline = kid(st, "pPr")
                .and_then(|p| kid(p, "outlineLvl"))
                .and_then(wv);
            styles.insert(
                id.to_string(),
                (style_key(&name), kid(st, "basedOn").and_then(wv), outline),
            );
        }
    }
    let heading = |id: &str| {
        let (key, ..) = styles.get(id)?;
        key.strip_prefix("heading ")?.parse::<u8>().ok()
    };
    let Some(b) = doc.descendants().find(|n| el(n, "body")) else {
        return Ok(Heads { pre, body, based });
    };
    for (i, p) in b.descendants().filter(|n| el(n, "p")).enumerate() {
        let ppr = kid(p, "pPr");
        if ppr
            .and_then(|pp| kid(pp, "outlineLvl"))
            .and_then(wv)
            .and_then(|v| v.parse::<u8>().ok())
            .is_some_and(|v| v >= 9)
        {
            body.insert(i + 1);
        }
        let Some(sid) = ppr
            .and_then(|pp| kid(pp, "pStyle"))
            .and_then(wv)
            .or_else(|| default.clone())
        else {
            continue;
        };
        if heading(&sid).is_some() {
            continue;
        }
        // 从这个样式自己起顺着「基于」走：先碰到自己写的大纲级别就照它（正文级别的不收），碰到 heading N 就是 N
        let mut cur = Some(sid);
        for _ in 0..20 {
            let Some((id, s)) = cur.and_then(|id| styles.get(&id).map(|s| (id, s))) else {
                break;
            };
            if let Some(l) = heading(&id) {
                based.insert(i + 1, l);
                break;
            }
            if let Some(v) = s.2.as_deref().and_then(|v| v.trim().parse::<u8>().ok()) {
                if v < 9 {
                    based.insert(i + 1, v + 1);
                }
                break;
            }
            cur = s.1.clone();
        }
    }
    Ok(Heads { pre, body, based })
}

/// 同 [`entries`]，再照 [`Heads`] 改两处（`\o` 收样式带大纲级别的段、`\u` 不收直接写了正文级别的段），
/// 条目的字前面加上标题的自动编号
pub(crate) fn entries_numbered(
    o: &Outline,
    rule: &Rule,
    skip: &dyn Fn(usize) -> bool,
    heads: &Heads,
) -> Vec<Entry> {
    o.paragraphs
        .iter()
        .filter(|p| !p.in_textbox && !skip(p.index) && !p.style.eq_ignore_ascii_case(TOC_HEADING))
        .filter_map(|p| {
            let level = rule.level_with(
                &p.style,
                p.outline_level,
                heads.based.get(&p.index).copied(),
                heads.body.contains(&p.index),
            )?;
            let text = entry_text(&p.text);
            (!text.is_empty()).then(|| Entry {
                paragraph: p.index,
                level,
                text: match heads.pre.get(&p.index) {
                    Some(Some(pre)) => format!("{pre}{text}"),
                    _ => text,
                },
            })
        })
        .collect()
}

/// 编号后面跟制表符的条目：编号后面加一个靠左的制表位（不加的话制表符会跳到页码前面的点线上）。
/// Word 量了字宽再放，这里按 10.5 磅估：汉字一个字宽、别的半个，再空一个字。
fn number_tab(left: i64, label: &str, width: i64) -> i64 {
    let w: i64 = label
        .chars()
        .map(|c| if c as u32 >= 0x2E80 { 210 } else { 105 })
        .sum();
    (left + w + 210).min(width - 420).max(left + 105)
}

/// 排目录。`o` 是排之前的文档（格式已排好），`plan` 用排之前的段落编号。没动文档时交回 None（原因写进 `notes`）。
/// 一份文档里几个正文目录都更新；图表目录（`\c`、`\a`）不动。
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
    let pre = prefixes(pkg)?;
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
    let Scan {
        mut spans, paths, ..
    } = s;
    // 复杂域在结束时才记下：套着的按开始的先后排
    spans.sort_by_key(|s| (s.first, s.last));
    let many = spans.len() > 1;
    let label = |k: usize, span: &Span| {
        if many {
            format!("第 {} 个目录（第 {} 段起）", k + 1, span.first)
        } else {
            "目录".into()
        }
    };

    // 定下来：换掉哪几段（父元素、子元素下标范围）或插在哪；收几级；要不要标题
    let mut targets: Vec<Target> = Vec::new();
    if !spans.is_empty() {
        if plan.layout.toc_at.is_some() {
            notes.push("文档已经有目录，按原来的位置更新，没有用计划里的目录位置".into());
        }
        for (k, span) in spans.iter().enumerate() {
            if o.paragraphs
                .get(span.first - 1)
                .is_some_and(|p| plan.is_protected(p.section))
            {
                notes.push(format!("{}在受保护的分节里，没有更新", label(k, span)));
                continue;
            }
            if targets
                .last()
                .is_some_and(|t| t.first_para + t.removed > span.first)
            {
                notes.push(format!("{}套在别的目录里，没有更新", label(k, span)));
                continue;
            }
            let place = match unsupported(&span.code)
                .map(String::from)
                .map_or_else(|| replaceable(body, &paths, span, w), Err)
            {
                Ok(x) => x,
                Err(why) => {
                    notes.push(if many {
                        format!("{}：{why}，没有更新，请在 Word 里更新域", label(k, span))
                    } else {
                        format!("{why}，目录没有更新，请在 Word 里更新域")
                    });
                    continue;
                }
            };
            // 规范要改收到几级：下面定好条目怎么挑以后再改域代码
            let depth = tb.depth.filter(|d| depth_of(&span.code) != Some(*d));
            let last = at(body, &paths[span.last - 1]).expect("段落");
            let sect = last
                .child(&q(w, "pPr"))
                .and_then(|pp| pp.child(&q(w, "sectPr")))
                .cloned();
            let first_para = if place.host {
                span.first + 1
            } else {
                span.first
            };
            targets.push(Target {
                parent: place.parent,
                from: place.from,
                to: Some(place.to),
                first_para,
                removed: span.last - first_para + 1,
                host: place.host.then_some(span.first),
                code: span.code.clone(),
                depth,
                code_changed: false,
                headings_neutral: false,
                title: None,
                action: "updated",
                flow_path: paths[first_para - 1].clone(),
                sect,
                mids: place.mids,
                simple: span.simple,
            });
        }
        if targets.is_empty() {
            return Ok(None);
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
        targets.push(Target {
            parent: Vec::new(),
            from: path[0],
            to: None,
            first_para: a.paragraph,
            removed: 0,
            host: None,
            code: field_code(tb.depth.unwrap_or(DEFAULT_DEPTH)),
            depth: None,
            code_changed: false,
            headings_neutral: false,
            title: tb.title().map(String::from),
            action: "generated",
            flow_path: path.clone(),
            sect: None,
            mids: Vec::new(),
            simple: false,
        });
    } else {
        notes.push("文档里没有目录，计划里也没有指出目录放在哪（layout.toc_at），没有生成".into());
        return Ok(None);
    }

    // 1 每个目录的条目和标题上的书签（不改段落的位置，先做）。目录自己的段（几个目录的都算）不进条目；
    //   目录域从标题那一段末尾开始的，那个标题照样进（Word 也收它）
    //   目录域结束后面接着标题的（同一段），那个标题也进
    let hosts: BTreeSet<usize> = targets.iter().filter_map(|t| t.host).collect();
    let own: Vec<std::ops::RangeInclusive<usize>> = spans
        .iter()
        .map(|s| {
            let (head, tail) = match (paths.get(s.first - 1), paths.get(s.last - 1)) {
                (Some(a), Some(b)) if s.first < s.last => match (at(body, a), at(body, b)) {
                    (Some(a), Some(b)) => outside_text(a, b, w),
                    _ => (false, false),
                },
                _ => (false, false),
            };
            let from = s.first + usize::from(head || hosts.contains(&s.first));
            from..=s.last - usize::from(tail)
        })
        .collect();
    let skip = |n: usize| own.iter().any(|r| r.contains(&n));
    // 域代码：「标题 N」换成哪种界面都认的写法；规范写了级数的改成那几级
    let literal = literal_headings(pkg)?;
    for t in targets.iter_mut().filter(|t| t.action == "updated") {
        let before = entries_numbered(o, &rule_of(&t.code), &skip, &pre);
        let same = |code: &str| entries_numbered(o, &rule_of(code), &skip, &pre) == before;
        let neutral = neutral_code(&t.code, t.depth, &|n| literal.contains(&n), &same);
        t.headings_neutral = neutral.is_some();
        if let Some(code) = neutral.or_else(|| t.depth.map(|d| with_depth(&t.code, d))) {
            t.code = code;
            t.code_changed = true;
        }
    }
    let mut next = MARK_BASE;
    let mut lists: Vec<(Vec<Item>, usize, usize)> = Vec::new();
    for t in &targets {
        let rule = rule_of(&t.code);
        let list = entries_numbered(o, &rule, &skip, &pre);
        let mut added = 0;
        let mut items = Vec::new();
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
            items.push(Item {
                level: e.level,
                text: e.text.clone(),
                mark,
                heading: e.paragraph,
                tab: None,
            });
        }
        let numbered = list
            .iter()
            .filter(|e| matches!(pre.pre.get(&e.paragraph), Some(Some(_))))
            .count();
        let rough = list
            .iter()
            .filter(|e| matches!(pre.pre.get(&e.paragraph), Some(None)))
            .count();
        if rough > 0 {
            notes.push(format!(
                "{} 个标题的编号格式引擎写不准，目录里没写它们的编号，Word 更新域时会写上",
                rough
            ));
        }
        lists.push((items, added, numbered));
    }
    // 标题上的书签（链接指的书签 → 标题在第几段），中间的分节符找回原来那一条用
    let heading_marks: BTreeMap<String, usize> = lists
        .iter()
        .flat_map(|(items, ..)| items.iter().map(|it| it.heading))
        .collect::<BTreeSet<usize>>()
        .into_iter()
        .flat_map(|h| {
            let p = at(body, &paths[h - 1]).expect("段落");
            p.els()
                .filter(|e| e.name == q(w, "bookmarkStart"))
                .filter_map(|e| e.attr(&q(w, "name")).map(unescape))
                .map(move |n| (n, h))
                .collect::<Vec<_>>()
        })
        .collect();

    // 2 样式
    let max_level = lists
        .iter()
        .flat_map(|(items, ..)| items.iter().map(|it| it.level))
        .max()
        .unwrap_or(1);
    let titled = targets.iter().any(|t| t.title.is_some());
    let styles = ensure_styles(pkg, max_level, titled)?;

    // 3 每个目录的几段（还在原来的树上算位置）
    struct Built {
        nodes: Vec<Node>,
        flow_at: usize,
        added: usize,
    }
    let mut built: Vec<Option<Built>> = Vec::new();
    for (t, (items, ..)) in targets.iter().zip(lists.iter_mut()) {
        let mut flow_at = 0;
        flow_before(body, w, &m, &t.flow_path, 0, &mut flow_at);
        let width = width_at(body, w, t.flow_path[0]);
        for it in items.iter_mut() {
            if let Some((label, _)) = it.text.split_once('\t')
                && matches!(pre.pre.get(&it.heading), Some(Some(p)) if p.ends_with('\t'))
            {
                let left = styles.left.get(&it.level).copied().unwrap_or(0);
                it.tab = Some(number_tab(left, label, width));
            }
        }
        let maker = Gen {
            w,
            code: t.code.clone(),
            width,
            styles: &styles,
            new_page: t.action == "generated",
            begin: t.host.is_none(),
        };
        let mut nodes = fragment(w, &maker.paragraphs(t.title.as_deref(), items));
        if !t.mids.is_empty() {
            let heading_of = |name: &str| heading_marks.get(name).copied();
            match place_mids(&t.mids, &heading_of, items, nodes.len()) {
                Some(at_list) => {
                    for (j, (_, _, sect)) in at_list.iter().zip(&t.mids) {
                        if let Some(Node::El(p)) = nodes.get_mut(*j) {
                            p.ensure_child(&q(w, "pPr"), w, &["pPr"]).put_child(
                                sect.clone(),
                                w,
                                P_ORDER,
                            );
                        }
                    }
                }
                None => {
                    notes.push(format!(
                        "第 {} 段起的目录中间有 {} 个分节符，新目录的段太少放不下，没有更新",
                        t.host.unwrap_or(t.first_para),
                        t.mids.len()
                    ));
                    built.push(None);
                    continue;
                }
            }
        }
        if let Some(sect) = t.sect.clone()
            && let Some(Node::El(last)) = nodes.last_mut()
        {
            last.ensure_child(&q(w, "pPr"), w, &["pPr"])
                .put_child(sect, w, P_ORDER);
        }
        let added = nodes.len();
        built.push(Some(Built {
            nodes,
            flow_at,
            added,
        }));
    }
    if built.iter().all(Option::is_none) {
        return Ok(None);
    }

    // 4 从后往前换（前面的位置不受影响）
    for (t, b) in targets.iter().zip(built.iter_mut()).rev() {
        let Some(b) = b else { continue };
        if let Some(h) = t.host
            && t.code_changed
            && let Some(p) = at_mut(body, &paths[h - 1])
        {
            set_code(p, w, &t.code);
        }
        let nodes = std::mem::take(&mut b.nodes);
        let holder = at_mut(body, &t.parent).expect("目录的位置");
        match t.to {
            Some(to) => {
                holder.children.splice(t.from..=to, nodes);
            }
            None => {
                holder.children.splice(t.from..t.from, nodes);
            }
        }
    }

    update_fields_on_open(pkg)?;
    let mut done = Done {
        reports: Vec::new(),
        shifts: Vec::new(),
        flows: Vec::new(),
        edits: Vec::new(),
        styles_created: styles.created,
    };
    for ((t, b), (items, added, numbered)) in targets.iter().zip(&built).zip(&lists) {
        let Some(b) = b else { continue };
        let added_paras = b.added;
        let shift = Shift {
            from: t.first_para + t.removed,
            delta: added_paras as isize - t.removed as isize,
        };
        // 排版后从第几段起：前面换过的目录挪过的段算进去
        let first = map_all(&done.shifts, t.host.unwrap_or(t.first_para));
        done.reports.push(TocReport {
            action: t.action.into(),
            depth: rule_of(&t.code).depth(),
            entries: items.len(),
            bookmarks_added: *added,
            title: t.title.clone(),
            first,
            paragraphs: added_paras + usize::from(t.host.is_some()),
            numbered_headings: *numbered,
            converted: t.simple,
            section_breaks: t.mids.len(),
            headings_neutral: t.headings_neutral,
        });
        done.shifts.push(shift);
        done.edits.push(ParaEdit {
            at: t.first_para,
            removed: t.removed,
            added: added_paras,
        });
        done.flows.push(FlowEdit {
            at: b.flow_at,
            removed: t.removed,
            added: added_paras,
        });
    }
    Ok(Some(done))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 真 Word 量出来的：(样式名, 段落或样式的级别, 样式的级别, 直接写成正文) → 三种域代码各收第几级
    #[test]
    fn levels_follow_word() {
        let codes = [
            "TOC \\o \"1-3\"",
            "TOC \\o \"1-3\" \\u",
            "TOC \\o \"1-1\" \\u",
        ];
        let all = [
            // 内置标题：段落上写什么都照名字
            (("heading 1", Some(2), None, false), [Some(1); 3]),
            (("heading 1", Some(1), None, true), [Some(1); 3]),
            (("自带一级", Some(1), Some(1), false), [Some(1); 3]),
            (("自带一级", Some(1), Some(1), true), [Some(1), None, None]),
            (
                ("自带一级", Some(2), Some(1), false),
                [Some(1), Some(2), Some(1)],
            ),
            (
                ("自带二级", Some(3), Some(2), false),
                [Some(2), Some(3), None],
            ),
            // 基于标题、改成了正文级别的样式：只有段落上写了级别、又有 `\u` 才收
            (("改正文", None, None, false), [None; 3]),
            (("改正文", Some(1), None, false), [None, Some(1), Some(1)]),
        ];
        for ((style, own, based, body), want) in all {
            let got = codes.map(|c| rule_of(c).level_with(style, own, based, body));
            assert_eq!(got, want, "{style} {own:?} {based:?} {body}");
        }
    }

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
