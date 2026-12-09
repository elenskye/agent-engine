//! 公式编号（v0.4.0 Phase 5、7，`docs/decisions/0011`；1.2.0 第 14 期，`0028`）：规范要求「公式居中、编号靠右」
//! （`structure.equation_numbers`）时，单独一行的公式后面带「（3.5）」这类编号的，排成公式居中、编号靠到行最右。
//!
//! - 认几种排法（`Kind`）。编号是括号里的「（3.5）」「(2-1)」「（公式 4.1）」，可以是域；书签、批注的起止和批注标记
//!   不算看得见的东西；计划能排除个别段（`layout.skip_equations`，写公式那一段的编号）。
//!   - **同一段**（`Inline`）：正文里（不在表格、文本框里）的一段，只有公式（Word 公式、MathType 这类嵌入对象、图片）
//!     和后面的编号，中间、前后只隔着空白。独立公式段（`m:oMathPara`，Word 自己排）不算。
//!   - **编号在下一段**（`Hidden`，Phase 7）：公式段的段落标记隐藏（样式分隔符，`vanish` / `specVanish`），只有公式；
//!     下一段只有编号。Word 把两段显示成一行；这一行的制表位、对齐在带 `specVanish` 时看公式那一段，只有 `vanish`
//!     时看编号那一段（2026-12-01 在 Word 里试过），所以两段都写。
//!   - **表格排的**（`Table`，Phase 7）：最外层表格的一行里，一格只有公式（独立公式也算）、
//!     一格只有编号，别的格空着。
//!   - **两个公式中间有字的**（`Words`，第 14 期）：同一段的那样，只是公式和公式中间夹着几个字（「，」「和」「其中」），
//!     每处去掉空白最多 [`WORDS_MAX`] 个字、没有句末标点和括号、不夹制表符。中间的字和它前后的空白原样留着。
//!   - **手打点线的**（`Leader`，第 14 期，南开）：同一段的那样，只是公式和编号之间除了空白还有「…」「．」「.」「·」；
//!     点线连同空白删掉、换成制表符（报告里写删了几个字）。
//!   - **Word 自己的编号写法**（`Native`，第 14 期）：独立公式（`m:oMathPara`）里只有一个方程组（`m:eqArr`），行末 `#`
//!     后面是编号（`word_math_edit`、`word_create` 写的就是这种）。Word 自己排，认出来、列进报告，一点不改。
//! - 改什么（站主 2026-12-01 定）：公式、编号前后的空白（空格、全角空格、原来的制表符）删掉，别的字一个不动，
//!   公式本身不动。同一段的：公式前面、公式和编号之间各一个制表符，段落上直接写居中、靠右两个制表位（按这一节的
//!   版心宽度算，样式自带的别的制表位清掉）、左对齐、缩进都是 0。编号在下一段的：公式段照这样写（制表符在公式前后），
//!   编号段删空白、段落上写同样的制表位、对齐、缩进。表格排的：公式那格的段居中、编号那格的段靠右，缩进都是 0。
//! - 认段落的办法排版器和核对器共用（`targets`，按排版前的文档）；改得对不对由 `verify_extras` 另外核对。

use regex::Regex;
use roxmltree::{Document, Node as RNode};

use crate::outline::Outline;
use crate::package::Package;
use crate::plan::Plan;
use crate::structure::{P_ORDER, StructReport};
use crate::toc::{at, at_mut, para_paths, text_of, width_at};
use crate::xml::{self, El, Node, escape_text};
use crate::{NS_M, NS_W, Result};

/// 编号：括号里的（可带「式」「公式」）数字，如 （3.5）、(2-1)、（公式4.17)、（A.1）
pub fn number_re() -> Regex {
    Regex::new(
        r"^[（(]\s*(?:公?式\s*)?(?:[A-Za-z]\s*[.．\-－–—‑]?\s*)?\d+(?:\s*[.．\-－–—‑]\s*\d+)*\s*[a-z]?\s*[)）]$",
    )
        .expect("正则")
}

/// 空白：空格、全角空格、不换行空格、制表符
pub fn is_blank(c: char) -> bool {
    c.is_whitespace() || c == '\u{3000}'
}

/// 编号公式的排法
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 公式和编号在同一段
    Inline,
    /// 公式段的段落标记隐藏，编号在下一段（两段显示成一行）
    Hidden,
    /// 表格排的：一格公式、一格编号
    Table,
    /// 同一段、两个公式中间有字的（第 14 期）
    Words,
    /// 同一段、公式和编号之间是手打的点线（第 14 期）
    Leader,
    /// Word 自己的编号写法：独立公式里 `#` 后面是编号（第 14 期，认出来不改）
    Native,
}

/// 一个编号公式
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// 公式所在的段落编号（排版前的）
    pub paragraph: usize,
    /// 编号（去掉前后空白）
    pub number: String,
    pub kind: Kind,
    /// 编号所在的段落编号（同一段的就是 `paragraph`）
    pub number_para: usize,
}

/// 段落里的一样东西
#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Formula,
    /// 独立公式（`m:oMathPara`）：只在表格排的那一格里算公式
    Display,
    Text(String),
    Tab,
    /// 段落里有别的看得见的东西（换行、符号、脚注引用……）：不是编号公式段
    Other,
}

fn is(n: &RNode, ns: &str, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && n.tag_name().namespace() == Some(ns)
}

/// 段落拆成一串东西（只认简单的写法；有超链接、修订、内容控件这类包着的就是 Other）
pub fn tokens(p: RNode) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut depth = 0usize; // 域：开始以后、分隔符以前是代码
    let mut in_code = Vec::new();
    for c in p.children().filter(|c| c.is_element()) {
        let (ns, name) = (c.tag_name().namespace().unwrap_or(""), c.tag_name().name());
        match (ns, name) {
            (
                NS_W,
                "pPr" | "bookmarkStart" | "bookmarkEnd" | "proofErr" | "permStart" | "permEnd"
                | "commentRangeStart" | "commentRangeEnd",
            ) => {}
            (NS_M, "oMath") => out.push(Tok::Formula),
            (NS_M, "oMathPara") => out.push(Tok::Display),
            (NS_W, "fldSimple") => {
                for r in c.children().filter(|r| is(r, NS_W, "r")) {
                    run_tokens(r, &mut out, &mut depth, &mut in_code);
                }
            }
            (NS_W, "r") => run_tokens(c, &mut out, &mut depth, &mut in_code),
            _ => out.push(Tok::Other),
        }
    }
    out
}

fn run_tokens(r: RNode, out: &mut Vec<Tok>, depth: &mut usize, in_code: &mut Vec<bool>) {
    for c in r.children().filter(|c| c.is_element()) {
        if c.tag_name().namespace() != Some(NS_W) {
            out.push(Tok::Other);
            continue;
        }
        match c.tag_name().name() {
            "rPr" | "instrText" | "lastRenderedPageBreak" | "softHyphen" | "commentReference" => {}
            "fldChar" => match c.attribute((NS_W, "fldCharType")) {
                Some("begin") => {
                    *depth += 1;
                    in_code.push(true);
                }
                Some("separate") => {
                    if let Some(x) = in_code.last_mut() {
                        *x = false;
                    }
                }
                Some("end") => {
                    *depth = depth.saturating_sub(1);
                    in_code.pop();
                }
                _ => {}
            },
            "t" if !in_code.last().copied().unwrap_or(false) => {
                out.push(Tok::Text(c.text().unwrap_or("").to_string()))
            }
            "t" => {}
            "tab" => out.push(Tok::Tab),
            // 不间断连字符（「（1‑1）」这类编号里有）
            "noBreakHyphen" => out.push(Tok::Text(NB_HYPHEN.into())),
            "object" | "drawing" | "pict" => out.push(Tok::Formula),
            _ => out.push(Tok::Other),
        }
    }
}

/// `w:noBreakHyphen` 显示的字
pub const NB_HYPHEN: &str = "\u{2011}";

fn blank_tok(t: &Tok) -> bool {
    match t {
        Tok::Tab => true,
        Tok::Text(s) => s.chars().all(is_blank),
        _ => false,
    }
}

/// 第一个、最后一个公式在哪：没有别的看得见的东西、没有独立公式，第一个公式前面只有空白
fn formula_span(toks: &[Tok]) -> Option<(usize, usize)> {
    let first = toks.iter().position(|t| *t == Tok::Formula)?;
    let last = toks.iter().rposition(|t| *t == Tok::Formula)?;
    if toks.iter().any(|t| matches!(t, Tok::Other | Tok::Display))
        || !toks[..first].iter().all(blank_tok)
    {
        return None;
    }
    Some((first, last))
}

/// 公式和公式中间只有空白
fn only_blank_between(toks: &[Tok], first: usize, last: usize) -> bool {
    toks[first..=last]
        .iter()
        .all(|t| *t == Tok::Formula || blank_tok(t))
}

/// 最后一个公式后面的字（制表符写成 `\t`）；有别的东西就是 None
fn tail_text(toks: &[Tok], last: usize) -> Option<String> {
    let mut rest = String::new();
    for t in &toks[last + 1..] {
        match t {
            Tok::Text(s) => rest.push_str(s),
            Tok::Tab => rest.push('\t'),
            _ => return None,
        }
    }
    Some(rest)
}

/// 去掉前后空白以后是不是编号
fn as_number(s: &str) -> Option<String> {
    let number = s.trim_matches(is_blank).to_string();
    (number_re().is_match(&number) && !number.contains('\t')).then_some(number)
}

/// 这串东西是不是「空白、公式、空白、编号、空白」：是就交回编号
pub fn number_of(toks: &[Tok]) -> Option<String> {
    let (first, last) = formula_span(toks)?;
    if !only_blank_between(toks, first, last) {
        return None;
    }
    as_number(&tail_text(toks, last)?)
}

/// 两个公式中间夹的字，每处去掉空白最多几个（第 14 期，`docs/decisions/0028`）
pub const WORDS_MAX: usize = 6;

/// 公式中间夹的一截能不能算「短、不成句」：None 是不行，Some(true) 是有字、Some(false) 是只有空白
fn words_gap(gap: &str, tab: bool) -> Option<bool> {
    let words: String = gap.chars().filter(|c| !is_blank(*c)).collect();
    if words.is_empty() {
        return Some(false);
    }
    let ok = !tab
        && words.chars().count() <= WORDS_MAX
        && !words.contains(['。', '！', '？', '!', '?', '(', ')', '（', '）']);
    ok.then_some(true)
}

/// 两个公式中间有字的（「公式，公式（3.1）」「公式 和 公式 （4.8）」）：交回编号
pub fn number_words(toks: &[Tok]) -> Option<String> {
    let (first, last) = formula_span(toks)?;
    let (mut gap, mut tab, mut worded) = (String::new(), false, false);
    for t in &toks[first + 1..=last] {
        match t {
            Tok::Formula => {
                worded |= words_gap(&gap, tab)?;
                gap.clear();
                tab = false;
            }
            Tok::Text(s) => gap.push_str(s),
            Tok::Tab => tab = true,
            _ => return None,
        }
    }
    if !worded {
        return None;
    }
    as_number(&tail_text(toks, last)?)
}

/// 手打点线的字（第 14 期，南开）：公式和编号之间只有这些和空白
pub fn is_leader(c: char) -> bool {
    matches!(c, '…' | '．' | '.' | '·')
}

fn blank_or_leader(c: char) -> bool {
    is_blank(c) || is_leader(c)
}

/// 手打点线的（「公式……………（3.2）」）：交回编号、点线有几个字
pub fn number_leader(toks: &[Tok]) -> Option<(String, usize)> {
    let (first, last) = formula_span(toks)?;
    if !only_blank_between(toks, first, last) {
        return None;
    }
    let rest = tail_text(toks, last)?;
    let body = rest.trim_start_matches(blank_or_leader);
    let dropped = rest[..rest.len() - body.len()]
        .chars()
        .filter(|c| is_leader(*c))
        .count();
    if dropped == 0 {
        return None;
    }
    Some((as_number(body)?, dropped))
}

/// Word 自己的编号写法：段里只有一个独立公式，里面只有一个方程组（`m:eqArr`），某几行 `#` 后面是编号。
/// 交回编号（几行各带编号的用「、」连起来）。编号可以是几个 `m:r`，也可以带 Word 自己打的括号（`m:d`）
pub fn native_number(p: RNode) -> Option<String> {
    let toks = tokens(p);
    if toks.iter().filter(|t| **t == Tok::Display).count() != 1
        || !toks.iter().all(|t| *t == Tok::Display || blank_tok(t))
    {
        return None;
    }
    let para = p.children().find(|c| is(c, NS_M, "oMathPara"))?;
    let maths: Vec<RNode> = para.children().filter(|c| is(c, NS_M, "oMath")).collect();
    let [math] = maths.as_slice() else {
        return None;
    };
    let kids: Vec<RNode> = math
        .children()
        .filter(|c| c.is_element() && !is(c, NS_M, "ctrlPr"))
        .collect();
    let [arr] = kids.as_slice() else {
        return None;
    };
    if !is(arr, NS_M, "eqArr") {
        return None;
    }
    let mut numbers = Vec::new();
    for e in arr.children().filter(|c| is(c, NS_M, "e")) {
        if let Some(n) = row_number(e)? {
            numbers.push(n);
        }
    }
    (!numbers.is_empty()).then(|| numbers.join("、"))
}

/// 方程组一行里 `#` 后面的编号：这一行没有 `#` 是 Some(None)，`#` 后面不是编号（或 `#` 套在别的东西里）是 None
fn row_number(e: RNode) -> Option<Option<String>> {
    let texts = |n: RNode| -> String {
        n.descendants()
            .filter(|d| is(d, NS_M, "t"))
            .filter_map(|d| d.text())
            .collect()
    };
    let mut number: Option<String> = None;
    for c in e.children().filter(|c| c.is_element()) {
        match &mut number {
            None if is(&c, NS_M, "r") => {
                if let Some((_, after)) = texts(c).split_once('#') {
                    number = Some(after.to_string());
                }
            }
            None => {
                if texts(c).contains('#') {
                    return None;
                }
            }
            Some(n) if is(&c, NS_M, "r") => n.push_str(&texts(c)),
            Some(n) if is(&c, NS_M, "d") => {
                let pr = c.children().find(|x| is(x, NS_M, "dPr"));
                let chr = |k: &str, dflt: &str| {
                    pr.and_then(|pr| pr.children().find(|x| is(x, NS_M, k)))
                        .map_or(dflt.to_string(), |x| {
                            x.attribute((NS_M, "val")).unwrap_or("").to_string()
                        })
                };
                let (open, close) = (chr("begChr", "("), chr("endChr", ")"));
                n.push_str(&open);
                n.push_str(&texts(c));
                n.push_str(&close);
            }
            Some(_) if is(&c, NS_M, "ctrlPr") => {}
            Some(_) => return None,
        }
    }
    match number {
        None => Some(None),
        Some(n) if n.contains('#') => None,
        Some(n) => as_number(&n).map(Some),
    }
}

/// 方程组写了 `m:maxDist`（不写的话 Word 把编号挤在公式后面）
pub fn native_spread(p: RNode) -> bool {
    p.descendants().filter(|d| is(d, NS_M, "eqArr")).any(|a| {
        a.children()
            .find(|c| is(c, NS_M, "eqArrPr"))
            .and_then(|pr| pr.children().find(|c| is(c, NS_M, "maxDist")))
            .is_some_and(|m| !matches!(m.attribute((NS_M, "val")), Some("0" | "off" | "false")))
    })
}

/// 只有公式（和空白）。`display`：独立公式也算
pub fn formula_only(toks: &[Tok], display: bool) -> bool {
    let formula = |t: &Tok| *t == Tok::Formula || (display && *t == Tok::Display);
    toks.iter().any(formula) && toks.iter().all(|t| formula(t) || blank_tok(t))
}

/// 只有编号（和空白）：交回编号
pub fn number_only(toks: &[Tok]) -> Option<String> {
    let mut all = String::new();
    for t in toks {
        match t {
            Tok::Text(s) => all.push_str(s),
            Tok::Tab => all.push('\t'),
            _ => return None,
        }
    }
    let number = all.trim_matches(is_blank).to_string();
    (number_re().is_match(&number) && !number.contains('\t')).then_some(number)
}

/// 段落标记隐藏（`pPr/rPr/vanish`）：Word 把它和下一段显示成一段
pub fn hidden_mark(p: RNode) -> bool {
    p.children()
        .find(|c| is(c, NS_W, "pPr"))
        .and_then(|pp| pp.children().find(|c| is(c, NS_W, "rPr")))
        .and_then(|r| r.children().find(|c| is(c, NS_W, "vanish")))
        .is_some_and(|v| !matches!(v.attribute((NS_W, "val")), Some("0" | "false" | "off")))
}

/// 表格的一行是不是「一格公式、一格编号、别的空着」：交回公式段、编号段、编号
pub(crate) fn table_row<'a, 'i>(
    tr: RNode<'a, 'i>,
) -> Option<(RNode<'a, 'i>, RNode<'a, 'i>, String)> {
    let (mut formula, mut number) = (None, None);
    for tc in tr.children().filter(|c| is(c, NS_W, "tc")) {
        // 格子里只认段落（嵌套表格、内容控件这类不认）
        if tc
            .children()
            .filter(|c| c.is_element())
            .any(|c| !is(&c, NS_W, "tcPr") && !is(&c, NS_W, "p"))
        {
            return None;
        }
        let filled: Vec<(RNode, Vec<Tok>)> = tc
            .children()
            .filter(|c| is(c, NS_W, "p"))
            .map(|p| (p, tokens(p)))
            .filter(|(_, t)| !t.iter().all(blank_tok))
            .collect();
        match filled.as_slice() {
            [] => {}
            [(p, t)] if formula.is_none() && formula_only(t, true) => formula = Some(*p),
            [(p, t)] if number.is_none() => number = Some((*p, number_only(t)?)),
            _ => return None,
        }
    }
    let (n, s) = number?;
    Some((formula?, n, s))
}

/// 规范要排编号公式时，这份文档（排版前的）里要排哪些、计划里说不排的有哪些（公式段的编号）。排版器和核对器共用。
pub fn targets(pkg: &Package, plan: &Plan, o: &Outline) -> Result<(Vec<Target>, Vec<usize>)> {
    let xml = pkg.get_str("word/document.xml")?;
    let doc = crate::verify::parse(&xml)?;
    let Some(body) = doc.descendants().find(|n| is(n, NS_W, "body")) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let paras: Vec<RNode> = body.descendants().filter(|n| is(n, NS_W, "p")).collect();
    let free = |i: usize| {
        o.paragraphs
            .get(i)
            .is_some_and(|x| !x.in_textbox && !plan.is_protected(x.section))
    };
    let in_table = |i: usize| o.paragraphs.get(i).is_some_and(|x| x.in_table);
    let mut found = Vec::new();
    for (i, p) in paras.iter().enumerate() {
        if !free(i) || in_table(i) {
            continue;
        }
        let n = i + 1;
        let toks = tokens(*p);
        let same = |number, kind| Target {
            paragraph: n,
            number,
            kind,
            number_para: n,
        };
        if let Some(number) = number_of(&toks) {
            found.push(same(number, Kind::Inline));
        } else if let Some(number) = number_words(&toks) {
            found.push(same(number, Kind::Words));
        } else if let Some((number, _)) = number_leader(&toks) {
            found.push(same(number, Kind::Leader));
        } else if let Some(number) = native_number(*p) {
            found.push(same(number, Kind::Native));
        } else if hidden_mark(*p)
            && formula_only(&toks, false)
            && let Some(q) = paras.get(i + 1)
            && free(i + 1)
            && !in_table(i + 1)
            && !hidden_mark(*q)
            && let Some(number) = number_only(&tokens(*q))
        {
            found.push(Target {
                paragraph: n,
                number,
                kind: Kind::Hidden,
                number_para: n + 1,
            });
        }
    }
    let index: std::collections::HashMap<_, usize> = paras
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id(), i + 1))
        .collect();
    for tr in body.descendants().filter(|n| is(n, NS_W, "tr")) {
        if tr.ancestors().filter(|a| is(a, NS_W, "tbl")).count() != 1 {
            continue;
        }
        let Some((f, q, number)) = table_row(tr) else {
            continue;
        };
        let (fi, qi) = (index[&f.id()], index[&q.id()]);
        if free(fi - 1) && free(qi - 1) {
            found.push(Target {
                paragraph: fi,
                number,
                kind: Kind::Table,
                number_para: qi,
            });
        }
    }
    found.sort_by_key(|t| t.paragraph);
    let (skipped, yes): (Vec<Target>, Vec<Target>) = found
        .into_iter()
        .partition(|t| plan.layout.skip_equations.contains(&t.paragraph));
    Ok((yes, skipped.into_iter().map(|t| t.paragraph).collect()))
}

/// 样式（连同它基于的）自带的制表位：要在段落上清掉，不然第一个制表符跳不到居中的位置
pub fn style_tabs(styles: &Document, id: Option<&str>) -> Vec<i64> {
    let mut out = Vec::new();
    let mut cur = id.map(String::from);
    for _ in 0..20 {
        let Some(sid) = cur else { break };
        let Some(st) = styles
            .descendants()
            .find(|n| is(n, NS_W, "style") && n.attribute((NS_W, "styleId")) == Some(sid.as_str()))
        else {
            break;
        };
        for t in st.descendants().filter(|n| is(n, NS_W, "tab")) {
            if t.attribute((NS_W, "val")) != Some("clear")
                && let Some(pos) = t.attribute((NS_W, "pos")).and_then(|v| v.parse().ok())
            {
                out.push(pos);
            }
        }
        cur = st
            .children()
            .find(|c| is(c, NS_W, "basedOn"))
            .and_then(|b| b.attribute((NS_W, "val")))
            .map(String::from);
    }
    out.sort();
    out.dedup();
    out
}

/// 默认段落样式的 ID
pub fn default_style(styles: &Document) -> Option<String> {
    styles
        .descendants()
        .find(|n| {
            is(n, NS_W, "style")
                && n.attribute((NS_W, "type")) == Some("paragraph")
                && n.attribute((NS_W, "default")) == Some("1")
        })
        .and_then(|n| n.attribute((NS_W, "styleId")).map(String::from))
}

// ---------- 改 ----------

fn q(w: &str, local: &str) -> String {
    format!("{w}:{local}")
}

/// 段落里一样东西在树里的位置：(段落的第几个子元素, 在 run 里的第几个子元素)
#[derive(Clone, Copy, Debug)]
struct Loc {
    child: usize,
    inner: Option<usize>,
}

/// 和 `tokens` 一样的拆法，在可编辑的树上，带位置
fn el_tokens(p: &El, w: &str, m: &str) -> Vec<(Tok, Loc)> {
    let mut out = Vec::new();
    let mut in_code: Vec<bool> = Vec::new();
    for (i, n) in p.children.iter().enumerate() {
        let Node::El(c) = n else { continue };
        let loc = |inner| Loc { child: i, inner };
        if c.prefix() == m && c.local() == "oMath" {
            out.push((Tok::Formula, loc(None)));
            continue;
        }
        if c.prefix() == m && c.local() == "oMathPara" {
            out.push((Tok::Display, loc(None)));
            continue;
        }
        if c.prefix() != w {
            out.push((Tok::Other, loc(None)));
            continue;
        }
        match c.local() {
            "pPr" | "bookmarkStart" | "bookmarkEnd" | "proofErr" | "permStart" | "permEnd"
            | "commentRangeStart" | "commentRangeEnd" => {}
            "r" => {
                for (j, x) in c.children.iter().enumerate() {
                    let Node::El(x) = x else { continue };
                    if x.prefix() != w {
                        out.push((Tok::Other, loc(Some(j))));
                        continue;
                    }
                    match x.local() {
                        "rPr"
                        | "instrText"
                        | "lastRenderedPageBreak"
                        | "softHyphen"
                        | "commentReference" => {}
                        "fldChar" => match x.attr(&q(w, "fldCharType")) {
                            Some("begin") => in_code.push(true),
                            Some("separate") => {
                                if let Some(v) = in_code.last_mut() {
                                    *v = false;
                                }
                            }
                            Some("end") => {
                                in_code.pop();
                            }
                            _ => {}
                        },
                        "t" if !in_code.last().copied().unwrap_or(false) => {
                            out.push((Tok::Text(text_of(x)), loc(Some(j))))
                        }
                        "t" => {}
                        "tab" => out.push((Tok::Tab, loc(Some(j)))),
                        "noBreakHyphen" => out.push((Tok::Text(NB_HYPHEN.into()), loc(Some(j)))),
                        "object" | "drawing" | "pict" => out.push((Tok::Formula, loc(Some(j)))),
                        _ => out.push((Tok::Other, loc(Some(j)))),
                    }
                }
            }
            // 简单域里的编号：不拆开改，前后的空白在外面
            "fldSimple" => {
                let mut t = String::new();
                for r in c.els().filter(|r| r.local() == "r") {
                    for x in r.els().filter(|x| x.local() == "t") {
                        t.push_str(&text_of(x));
                    }
                }
                out.push((
                    Tok::Text(t),
                    Loc {
                        child: i,
                        inner: None,
                    },
                ));
            }
            _ => out.push((Tok::Other, loc(None))),
        }
    }
    out
}

fn el_at(p: &mut El, loc: Loc) -> Option<&mut El> {
    let Node::El(c) = p.children.get_mut(loc.child)? else {
        return None;
    };
    match loc.inner {
        None => Some(c),
        Some(j) => match c.children.get_mut(j)? {
            Node::El(x) => Some(x),
            Node::Raw(_) => None,
        },
    }
}

fn set_text(t: &mut El, text: &str) {
    t.children = vec![Node::Raw(escape_text(text))];
}

/// 一段该是什么样子
#[derive(Clone, Copy, Debug)]
enum Want {
    /// 公式 + 编号（同一段的）
    Inline,
    /// 只有公式；`display`：独立公式也算（表格里）
    Formula { display: bool },
    /// 只有编号
    Number,
    /// 公式 + 编号，两个公式中间有字（第 14 期）
    Words,
    /// 公式 + 点线 + 编号（第 14 期）
    Leader,
}

fn fits(only: &[Tok], want: Want) -> bool {
    match want {
        Want::Inline => number_of(only).is_some(),
        Want::Formula { display } => formula_only(only, display),
        Want::Number => number_only(only).is_some(),
        Want::Words => number_words(only).is_some(),
        Want::Leader => number_leader(only).is_some(),
    }
}

/// 公式和编号之间删掉的字：点线的段是空白和点线，别的只是空白
fn droppable(want: Want) -> fn(char) -> bool {
    match want {
        Want::Leader => blank_or_leader,
        _ => is_blank,
    }
}

/// 认得出，而且删得掉：点线不能在简单域里（简单域整个不拆）
fn fits_toks(toks: &[(Tok, Loc)], want: Want) -> bool {
    let only: Vec<Tok> = toks.iter().map(|(t, _)| t.clone()).collect();
    if !fits(&only, want) {
        return false;
    }
    if !matches!(want, Want::Leader) {
        return true;
    }
    let Some(last) = only.iter().rposition(|t| *t == Tok::Formula) else {
        return false;
    };
    for (t, loc) in &toks[last + 1..] {
        let Tok::Text(s) = t else { continue };
        let head: Vec<char> = s.chars().take_while(|c| blank_or_leader(*c)).collect();
        if head.iter().any(|c| is_leader(*c)) && loc.inner.is_none() {
            return false;
        }
        if head.len() < s.chars().count() {
            break; // 编号从这里起
        }
    }
    true
}

/// 这一段是不是 `want` 那样（改之前先看，几段要一起改的不会只改一半）
fn fits_el(p: &El, w: &str, m: &str, want: Want) -> bool {
    fits_toks(&el_tokens(p, w, m), want)
}

/// 改一段：公式、编号前后的空白删掉（点线的段连点线一起）；`tabs` 时公式前后各加一个制表符。
/// 交回 false 表示这段和认的时候对不上（没改）。
fn tidy(p: &mut El, w: &str, m: &str, want: Want, tabs: bool) -> bool {
    let toks = el_tokens(p, w, m);
    if !fits_toks(&toks, want) {
        return false;
    }
    let only: Vec<Tok> = toks.iter().map(|(t, _)| t.clone()).collect();
    let drop = droppable(want);
    let formula = |t: &Tok| matches!(t, Tok::Formula | Tok::Display);
    let first = only.iter().position(formula);
    let last = only.iter().rposition(formula);
    let after = last.map_or(0, |l| l + 1);
    let filled = |i: &usize| matches!(&only[*i], Tok::Text(s) if !s.chars().all(is_blank));
    let starts = |i: &usize| matches!(&only[*i], Tok::Text(s) if !s.chars().all(drop));
    // 编号头尾在哪一样东西里（只有公式的段没有）
    let num_first = (after..only.len()).find(starts);
    let num_last = (after..only.len()).rfind(filled);
    let (Some(start), Some(end)) = (first.or(num_first), num_last.or(last)) else {
        return false;
    };
    // 从后往前删，位置不乱：头尾的空白、公式和编号之间的
    let mut removals: Vec<Loc> = Vec::new();
    for (i, (t, loc)) in toks.iter().enumerate().rev() {
        let between = matches!((last, num_first), (Some(l), Some(nf)) if i > l && i < nf);
        if !(i < start || i > end || between) {
            continue;
        }
        match t {
            Tok::Tab => removals.push(*loc),
            Tok::Text(s)
                if s.chars().all(if between { drop } else { is_blank }) && loc.inner.is_some() =>
            {
                removals.push(*loc)
            }
            _ => {}
        }
    }
    // 编号那几样自己头尾的空白
    if let (Some(nf), Some(nl)) = (num_first, num_last) {
        for (i, trim_start) in [(nl, false), (nf, true)] {
            let (Tok::Text(s), loc) = &toks[i] else {
                continue;
            };
            if loc.inner.is_none() {
                continue; // 简单域里的不动（编号前后的空白在外面已经删了）
            }
            let new = if trim_start {
                s.trim_start_matches(drop)
            } else {
                s.trim_end_matches(is_blank)
            };
            let new = if nf == nl {
                new.trim_matches(is_blank)
            } else {
                new
            };
            if new != s
                && let Some(t) = el_at(p, *loc)
                && t.local() == "t"
            {
                set_text(t, new);
            }
        }
    }
    let mut emptied = Vec::new();
    for loc in removals {
        let Node::El(c) = &mut p.children[loc.child] else {
            continue;
        };
        if let Some(j) = loc.inner {
            c.children.remove(j);
            // 只剩 run 属性的 run 一起删掉
            if c.els().all(|x| x.local() == "rPr") && !emptied.contains(&loc.child) {
                emptied.push(loc.child);
            }
        }
    }
    emptied.sort_unstable();
    for i in emptied.into_iter().rev() {
        p.children.remove(i);
    }
    if !tabs || first.is_none() {
        return true;
    }
    // 加制表符：公式后面、公式前面（先后面，前面的位置不变）
    let toks = el_tokens(p, w, m);
    let first = toks.iter().position(|(t, _)| formula(t)).expect("公式");
    let last = toks.iter().rposition(|(t, _)| formula(t)).expect("公式");
    let tab_run = || {
        let mut r = El::new(q(w, "r"));
        r.children.push(Node::El(El::new(q(w, "tab"))));
        Node::El(r)
    };
    for (loc, after) in [(toks[last].1, true), (toks[first].1, false)] {
        match loc.inner {
            Some(j) => {
                if let Node::El(c) = &mut p.children[loc.child] {
                    c.children
                        .insert(j + usize::from(after), Node::El(El::new(q(w, "tab"))));
                }
            }
            None => p.children.insert(loc.child + usize::from(after), tab_run()),
        }
    }
    true
}

/// 缩进全写成 0
fn zero_indent(ppr: &mut El, w: &str) {
    let mut ind = El::new(q(w, "ind"));
    for k in [
        "left",
        "leftChars",
        "right",
        "rightChars",
        "firstLine",
        "firstLineChars",
    ] {
        ind.set_attr(&q(w, k), "0");
    }
    ppr.put_child(ind, w, P_ORDER);
}

/// 表格里的一格：居中（公式）或靠右（编号），缩进 0
fn set_cell(p: &mut El, w: &str, jc: &str) {
    let ppr = p.ensure_child(&q(w, "pPr"), w, &["pPr"]);
    zero_indent(ppr, w);
    ppr.put_child(El::new(q(w, "jc")).with_attr(&q(w, "val"), jc), w, P_ORDER);
}

/// 段落上直接写：居中、靠右两个制表位（样式自带的别的清掉）、左对齐、缩进 0
fn set_layout(p: &mut El, w: &str, width: i64, clear: &[i64]) {
    let (center, right) = (width / 2, width);
    let ppr = p.ensure_child(&q(w, "pPr"), w, &["pPr"]);
    let mut tabs = El::new(q(w, "tabs"));
    let mut stops: Vec<(i64, &str)> = clear
        .iter()
        .filter(|x| **x != center && **x != right)
        .map(|x| (*x, "clear"))
        .collect();
    stops.push((center, "center"));
    stops.push((right, "right"));
    stops.sort();
    for (pos, val) in stops {
        tabs.children.push(Node::El(
            El::new(q(w, "tab"))
                .with_attr(&q(w, "val"), val)
                .with_attr(&q(w, "pos"), &pos.to_string()),
        ));
    }
    ppr.put_child(tabs, w, P_ORDER);
    zero_indent(ppr, w);
    ppr.put_child(
        El::new(q(w, "jc")).with_attr(&q(w, "val"), "left"),
        w,
        P_ORDER,
    );
}

/// 排编号公式（排版前的段落编号，目录插段落之前做）
pub(crate) fn apply(
    doc: &mut xml::XmlDoc,
    w: &str,
    pkg: &Package,
    plan: &Plan,
    o: &Outline,
    rep: &mut StructReport,
) -> Result<()> {
    let (list, skipped) = targets(pkg, plan, o)?;
    rep.equations_skipped = skipped;
    if list.is_empty() {
        rep.notes
            .push("规范要排编号公式，文档里没找到「公式 + 括号里的编号」单独一行的段、编号在下一段的、表格排的".into());
        return Ok(());
    }
    // Word 自己排的编号公式里写了 m:maxDist 的（段落编号）
    let spread: Vec<usize> = if list.iter().any(|t| t.kind == Kind::Native) {
        let xml = pkg.get_str("word/document.xml")?;
        let d = crate::verify::parse(&xml)?;
        d.descendants()
            .filter(|n| is(n, NS_W, "p"))
            .enumerate()
            .filter(|(_, p)| native_spread(*p))
            .map(|(i, _)| i + 1)
            .collect()
    } else {
        Vec::new()
    };
    let sx = pkg.get_str("word/styles.xml").unwrap_or_default();
    let sdoc = crate::verify::parse(&sx).ok();
    let default = sdoc.as_ref().and_then(default_style);
    let m = doc.prefix_of(NS_M).unwrap_or_else(|| "m".into());
    let pstyle = q(w, "pStyle");
    let body = doc
        .root
        .child_mut(&q(w, "body"))
        .ok_or_else(|| crate::Error::Missing("word/document.xml 的 body".into()))?;
    let paths = para_paths(body, w);
    for t in list {
        let path = &paths[t.paragraph - 1];
        let qpath = &paths[t.number_para - 1];
        let done = match t.kind {
            Kind::Inline | Kind::Hidden | Kind::Words | Kind::Leader => {
                let width = width_at(body, w, path[0]);
                // 段落样式自带的制表位（要清掉的）
                let clear_of = |body: &El, path: &[usize]| {
                    let sid = at(body, path)
                        .and_then(|p| p.child(&q(w, "pPr")))
                        .and_then(|pp| pp.child(&pstyle))
                        .and_then(|s| s.attr(&q(w, "val")))
                        .map(String::from)
                        .or(default.clone());
                    sdoc.as_ref()
                        .map(|d| style_tabs(d, sid.as_deref()))
                        .unwrap_or_default()
                };
                let clear = clear_of(body, path);
                let want = match t.kind {
                    Kind::Inline => Want::Inline,
                    Kind::Words => Want::Words,
                    Kind::Leader => Want::Leader,
                    _ => Want::Formula { display: false },
                };
                let ready = at(body, path).is_some_and(|p| fits_el(p, w, &m, want))
                    && (t.kind != Kind::Hidden
                        || at(body, qpath).is_some_and(|p| fits_el(p, w, &m, Want::Number)));
                if ready && t.kind == Kind::Leader {
                    let p = at(body, path).expect("段落");
                    let only: Vec<Tok> = el_tokens(p, w, &m).into_iter().map(|(t, _)| t).collect();
                    let dropped = number_leader(&only).map_or(0, |x| x.1);
                    rep.equations_leader.push((t.paragraph, dropped));
                }
                if ready {
                    if t.kind == Kind::Hidden {
                        // 两段显示成一行：只有 vanish 时 Word 用编号段的制表位、对齐，带 specVanish 时用公式段的
                        // （2026-12-01 在 Word 里试过），所以两段都写
                        let clear_q = clear_of(body, qpath);
                        let q = at_mut(body, qpath).expect("段落");
                        tidy(q, w, &m, Want::Number, false);
                        set_layout(q, w, width, &clear_q);
                    }
                    let p = at_mut(body, path).expect("段落");
                    tidy(p, w, &m, want, true);
                    set_layout(p, w, width, &clear);
                }
                ready
            }
            Kind::Table => {
                let want = Want::Formula { display: true };
                let ready = at(body, path).is_some_and(|p| fits_el(p, w, &m, want))
                    && at(body, qpath).is_some_and(|p| fits_el(p, w, &m, Want::Number));
                if ready {
                    let p = at_mut(body, path).expect("段落");
                    tidy(p, w, &m, want, false);
                    set_cell(p, w, "center");
                    let p = at_mut(body, qpath).expect("段落");
                    tidy(p, w, &m, Want::Number, false);
                    set_cell(p, w, "right");
                }
                ready
            }
            // Word 自己排的：一点不改
            Kind::Native => {
                rep.equations_native.push(t.paragraph);
                if !spread.contains(&t.paragraph) {
                    rep.notes.push(format!(
                        "第 {} 段（编号「{}」）是 Word 自己的编号写法，但方程组没写 m:maxDist，Word 里编号会挤在公式后面；可以用 word_math_edit 重写这个公式",
                        t.paragraph, t.number
                    ));
                }
                continue;
            }
        };
        if done {
            rep.equations.push(t.paragraph);
            match t.kind {
                Kind::Inline | Kind::Native => {}
                Kind::Hidden => rep.equations_hidden.push(t.paragraph),
                Kind::Table => rep.equations_table.push(t.paragraph),
                Kind::Words => rep.equations_words.push(t.paragraph),
                Kind::Leader => {}
            }
        } else {
            rep.notes
                .push(format!("第 {} 段像编号公式，但拆不开，没有动", t.paragraph));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        let re = number_re();
        for ok in [
            "（3.5）",
            "(2-1)",
            "（公式4.17)",
            "（ 3.5 ）",
            "(A.1)",
            "（式 2.3）",
            "(12)",
            "（1\u{2011}1）",
        ] {
            assert!(re.is_match(ok), "{ok}");
        }
        for bad in ["(a)", "（见表 3）", "3.5", "（3.5）。", "(x+1)"] {
            assert!(!re.is_match(bad), "{bad}");
        }
    }

    #[test]
    fn shapes() {
        use Tok::*;
        let t = |s: &str| Text(s.into());
        assert_eq!(
            number_of(&[t("   "), Formula, t("      （3.5）")]),
            Some("（3.5）".into())
        );
        assert_eq!(
            number_of(&[Tab, Formula, Tab, t("("), t("5.1"), t(")")]),
            Some("(5.1)".into())
        );
        assert_eq!(
            number_of(&[Formula, t(" 和 "), Formula, t("（4.8）")]),
            None
        );
        assert_eq!(number_of(&[t("设"), Formula, t("（4.8）")]), None);
        assert_eq!(number_of(&[Formula, t("（4.8）"), Other]), None);
        assert_eq!(number_of(&[t("（4.8）")]), None);
        assert_eq!(number_of(&[Display, t("（4.8）")]), None);
        // 编号在下一段、表格排的
        assert!(formula_only(&[Tab, Formula, Tab], false));
        assert!(!formula_only(&[Display], false));
        assert!(formula_only(&[t(" "), Display], true));
        assert!(!formula_only(&[Formula, t("和")], true));
        assert!(!formula_only(&[t("  ")], true));
        assert_eq!(
            number_only(&[t(" "), t("（"), t("2.1"), t("）")]),
            Some("（2.1）".into())
        );
        assert_eq!(number_only(&[Formula, t("(2.1)")]), None);
        assert_eq!(number_only(&[t("见式（2.1）")]), None);
    }

    /// 第 14 期：两个公式中间有字的、手打点线的
    #[test]
    fn words_and_leaders() {
        use Tok::*;
        let t = |s: &str| Text(s.into());
        let words = |v: &[Tok]| number_words(v);
        assert_eq!(
            words(&[Formula, t("  和  "), Formula, t(" （公式4.8）")]),
            Some("（公式4.8）".into())
        );
        assert_eq!(
            words(&[
                t(" "),
                Formula,
                t("，"),
                Formula,
                t("其中"),
                Formula,
                t("(1)")
            ]),
            Some("(1)".into())
        );
        assert_eq!(
            words(&[Formula, t(", and "), Formula, t("(1)")]),
            Some("(1)".into())
        );
        // 只有空白的归「同一段的」；太长、带句号、带括号、夹制表符、前面有字的不算
        assert_eq!(words(&[Formula, t("  "), Formula, t("(1)")]), None);
        assert_eq!(
            words(&[Formula, t("其中各个符号"), Formula, t("(1)")]),
            Some("(1)".into())
        );
        assert_eq!(
            words(&[Formula, t("其中各个符号是"), Formula, t("(1)")]),
            None
        );
        assert_eq!(words(&[Formula, t("。"), Formula, t("(1)")]), None);
        assert_eq!(words(&[Formula, t("（1.1）"), Formula, t("(1.2)")]), None);
        assert_eq!(words(&[Formula, t("和"), Tab, Formula, t("(1)")]), None);
        assert_eq!(words(&[t("设"), Formula, t("和"), Formula, t("(1)")]), None);
        assert_eq!(words(&[Formula, t("和"), Formula, t("(1)"), Other]), None);
        assert_eq!(number_of(&[Formula, t("和"), Formula, t("(1)")]), None);

        let lead = |v: &[Tok]| number_leader(v);
        assert_eq!(
            lead(&[t("  "), Formula, t("……………"), t("（3.2）")]),
            Some(("（3.2）".into(), 5))
        );
        assert_eq!(
            lead(&[Formula, t(" . . ·· ．"), Tab, t("(3.2) ")]),
            Some(("(3.2)".into(), 5))
        );
        assert_eq!(
            lead(&[Formula, t("．．．(3.2)")]),
            Some(("(3.2)".into(), 3))
        );
        // 没有点线的归「同一段的」；点线后面还有别的字、公式中间有字、点线在编号后面的不算
        assert_eq!(lead(&[Formula, t("  (3.2)")]), None);
        assert_eq!(lead(&[Formula, t("……见(3.2)")]), None);
        assert_eq!(lead(&[Formula, t("和"), Formula, t("……(3.2)")]), None);
        assert_eq!(lead(&[Formula, t("(3.2)……")]), None);
        assert_eq!(lead(&[Formula, t("—— (3.2)")]), None);
        assert_eq!(number_of(&[Formula, t("……(3.2)")]), None);
    }
}
