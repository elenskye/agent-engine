//! 公式写回（设计稿 §12.2）：`word_math_edit` 的实现。LaTeX 写成 Word 公式，插入、替换、删、改编号。
//!
//! - **位置都按改之前的文档算**：插入用「段落编号 + 开头几个字」，换、删、改编号用 `word_math` 列的「公式 N」加
//!   它现在的 LaTeX（`was`，开头一截，对不上不改）。一处不行别的照做；同一个公式上两处改动、改到同一块字节整次拒绝。
//! - **插入**：独立公式是这一段后面新加的一段（`m:oMathPara`，缩进 0）；带编号的用 Word 自己的编号写法：公式写成
//!   一行方程组（`m:eqArr`，带 `m:maxDist`），行末 `#` 后面是编号（默认写字，number_mode:seq 写域），`auto` 照前一个
//!   编号公式接着编。行内公式放在段里某几个字的前面或后面，落在 run 中间就切开（`patch::put_at`）。
//! - **改编号**：公式外面的字（排版认的三种排法）改那几个字；写在公式里的（`#` 后面）只换 `#` 后面那一截。
//! - **删**：行内的只去掉公式；独立公式整段删，编号在下一段的两段一起删；段里有书签、批注、分节符，或删了会让
//!   格子空掉、两张表格连起来的，留一个空段。表格排的编号公式不删（要删表格的一行）。
//! - **核对**两层：`patch::verify_change`（只有说好的段变、加、删，别的部件逐字节一样，元素个数正好是说好的增减），
//!   再把新文件的公式逐段读回 LaTeX，和说好的（位置、LaTeX、编号）比。不过不交文件。

use std::collections::{BTreeMap, BTreeSet};

use engine_core::Cancel;
use roxmltree::Node as X;
use serde::{Deserialize, Serialize};

use super::omml_read::is_m;
use super::omml_write::{self, Ns};
use super::{
    Formula, Kind, Own, Written, bare, compile, compile_numbered, latex_of, number_nodes, own,
    tag_of, tokens,
};
use crate::document::Document;
use crate::dom::is as is_w;
use crate::equation_numbers as equations;
use crate::outline;
use crate::patch::{
    self, Analyzed, Batch, Expect, Piece, Refused, Shift, Side, Slot, byte_of_char, find_nth,
};
use crate::read::{Container, Para, Reading};
use crate::verify;
use crate::{Error, NS_M, NS_W, Result};

/// 改动的种类
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OpKind {
    Insert,
    Replace,
    Delete,
    Number,
}

impl OpKind {
    pub fn name(self) -> &'static str {
        match self {
            OpKind::Insert => "insert",
            OpKind::Replace => "replace",
            OpKind::Delete => "delete",
            OpKind::Number => "number",
        }
    }
}

/// 一处改动（`word_math_edit` 的 `ops` 每项）；哪种要哪些字段见 [`check`]
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MathOp {
    pub op: OpKind,
    #[serde(default)]
    pub latex: Option<String>,
    /// insert：正文段落编号
    #[serde(default)]
    pub para: Option<usize>,
    #[serde(default)]
    pub starts_with: Option<String>,
    /// insert：独立公式（默认）还是行内
    #[serde(default)]
    pub display: Option<bool>,
    /// insert：编号或 `auto`；number：新编号
    #[serde(default)]
    pub number: Option<String>,
    #[serde(default)]
    pub number_mode: Option<String>,
    /// 行内 insert：插在这几个字后面
    #[serde(default)]
    pub after: Option<String>,
    /// 行内 insert：插在这几个字前面
    #[serde(default)]
    pub before: Option<String>,
    #[serde(default)]
    pub occurrence: Option<usize>,
    /// replace、delete、number：全文第几个公式（参数名 `math`）
    #[serde(default, rename = "math")]
    pub index: Option<usize>,
    /// replace、delete、number：这个公式现在的 LaTeX（开头一截）
    #[serde(default)]
    pub was: Option<String>,
}

impl MathOp {
    fn new(op: OpKind) -> MathOp {
        MathOp {
            op,
            latex: None,
            para: None,
            starts_with: None,
            display: None,
            number: None,
            number_mode: None,
            after: None,
            before: None,
            occurrence: None,
            index: None,
            was: None,
        }
    }

    /// 在第 `para` 段后面加一个独立公式段；`number` 是编号或 `auto`
    pub fn display(para: usize, starts_with: &str, latex: &str, number: Option<&str>) -> MathOp {
        MathOp {
            para: Some(para),
            starts_with: Some(starts_with.into()),
            latex: Some(latex.into()),
            number: number.map(String::from),
            ..MathOp::new(OpKind::Insert)
        }
    }

    /// 在第 `para` 段里 `after` 这几个字后面（None：段末）插一个行内公式
    pub fn inline(para: usize, starts_with: &str, latex: &str, after: Option<&str>) -> MathOp {
        MathOp {
            para: Some(para),
            starts_with: Some(starts_with.into()),
            latex: Some(latex.into()),
            display: Some(false),
            after: after.map(String::from),
            ..MathOp::new(OpKind::Insert)
        }
    }

    pub fn replace(index: usize, was: &str, latex: &str) -> MathOp {
        MathOp {
            index: Some(index),
            was: Some(was.into()),
            latex: Some(latex.into()),
            ..MathOp::new(OpKind::Replace)
        }
    }

    pub fn delete(index: usize, was: &str) -> MathOp {
        MathOp {
            index: Some(index),
            was: Some(was.into()),
            ..MathOp::new(OpKind::Delete)
        }
    }

    pub fn renumber(index: usize, was: &str, number: &str) -> MathOp {
        MathOp {
            index: Some(index),
            was: Some(was.into()),
            number: Some(number.into()),
            ..MathOp::new(OpKind::Number)
        }
    }

    fn is_display(&self) -> bool {
        self.display.unwrap_or(true)
    }
}

/// 照做了的一处
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MathDone {
    /// 第几处改动（`ops` 里的下标，从 0 起）
    pub op: usize,
    pub what: &'static str,
    /// 给人看的位置
    pub label: String,
    /// 独立公式
    pub display: bool,
    /// 写进去以后读回来的 LaTeX（删、改编号时是原来的）
    pub latex: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
}

/// `word_math_edit` 的结果
#[derive(Clone, Debug, Serialize)]
pub struct MathApplied {
    /// 新文件；一处都没做时是空的
    #[serde(skip)]
    pub bytes: Vec<u8>,
    pub changed: Vec<MathDone>,
    pub rejected: Vec<Refused>,
    /// 改了的部件
    pub parts: Vec<String>,
    /// 段落编号的变化（按改之前的编号）
    pub shifts: Vec<Shift>,
    /// 提醒：编号重了、后面的编号没顺延……
    pub warnings: Vec<String>,
    /// 加删了编号是 SEQ 域的公式以后引擎重算、改了的域结果（`fields::refresh`）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<crate::fields::Change>,
}

fn blank(s: &Option<String>) -> bool {
    s.as_deref().is_none_or(|x| x.trim().is_empty())
}

/// 没写 LaTeX（只有 `$$` 这样的空壳也算）
fn no_latex(s: &Option<String>) -> bool {
    s.as_deref().is_none_or(|x| bare(x).is_empty())
}

/// 每处改动该有的字段都有：不行交回一句原因（工具报 `bad_args`）
pub fn check(ops: &[MathOp]) -> std::result::Result<(), String> {
    if ops.is_empty() {
        return Err("ops 是空的，至少给一处改动".into());
    }
    for (k, o) in ops.iter().enumerate() {
        let miss = |what: &str| Err(format!("第 {} 处（{}）{what}", k + 1, o.op.name()));
        if let Some(mode) = &o.number_mode
            && (mode != "seq"
                || o.number.is_none()
                || !o.display.unwrap_or(true)
                || !matches!(o.op, OpKind::Insert | OpKind::Number))
        {
            return miss("number_mode 只支持独立公式编号的 seq");
        }
        match o.op {
            OpKind::Insert => {
                if o.para.is_none() {
                    return miss("没写 para（段落编号，照 word_read）");
                }
                if o.starts_with.is_none() {
                    return miss(
                        "没写 starts_with（这一段开头的几个字，照 word_read 抄；只有公式、没有字的段写空字符串）",
                    );
                }
                if no_latex(&o.latex) {
                    return miss("没写 latex");
                }
                if o.is_display() {
                    if o.after.is_some() || o.before.is_some() {
                        return miss(
                            "是独立公式，after、before 只用在行内公式上（display: false）",
                        );
                    }
                    if o.number.as_deref().is_some_and(|n| n.trim().is_empty()) {
                        return miss("的 number 是空的：不要编号就不写这一项");
                    }
                } else {
                    if o.number.is_some() {
                        return miss(
                            "是行内公式，不带编号；要带编号就写成独立公式（display: true）",
                        );
                    }
                    if o.after.is_some() && o.before.is_some() {
                        return miss("的 after 和 before 只写一个");
                    }
                    if o.after.as_deref().is_some_and(str::is_empty)
                        || o.before.as_deref().is_some_and(str::is_empty)
                    {
                        return miss("的 after、before 是空的：放在段末就都不写");
                    }
                }
            }
            OpKind::Replace | OpKind::Delete | OpKind::Number => {
                if o.index.is_none() {
                    return miss("没写 math（word_math 列的「公式 N」的 N）");
                }
                if blank(&o.was) {
                    return miss("没写 was（这个公式现在的 LaTeX，照 word_math 抄开头一截）");
                }
                if o.op == OpKind::Replace && no_latex(&o.latex) {
                    return miss("没写 latex");
                }
                if o.op == OpKind::Number {
                    match o.number.as_deref().map(str::trim) {
                        None | Some("") => return miss("没写 number（新编号，如「（3.2）」）"),
                        Some("auto") if o.number_mode.is_none() => {
                            return miss("的 number 不能写 auto，直接写新编号");
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    Ok(())
}

// ---------- 改之前的文档 ----------

/// 一个公式在哪：第几段（`ps` 的下标）、元素（嵌入对象是 None）
struct Spot<'a, 'i> {
    pi: usize,
    node: Option<X<'a, 'i>>,
}

struct Cx<'a, 'i> {
    src: &'a str,
    w: &'a str,
    main: &'a str,
    reading: &'a Reading,
    ps: Vec<X<'a, 'i>>,
    listed: Vec<Formula>,
    spots: Vec<Spot<'a, 'i>>,
    root: X<'a, 'i>,
}

fn next_el<'a, 'i>(n: X<'a, 'i>) -> Option<X<'a, 'i>> {
    n.next_siblings().skip(1).find(|x| x.is_element())
}

/// 第几个字前面有几个字：公式元素在段里的位置（`byte` 前面的字数）
fn offset_of(a: &Analyzed, byte: usize) -> usize {
    a.slots
        .iter()
        .filter(|s| match s {
            Slot::Text(n, _) => a.nodes[*n].tag.0 < byte,
            Slot::Fixed { at, .. } => at.0 < byte,
        })
        .count()
}

/// 比 LaTeX 用的写法：记号连起来
fn toks(latex: &str) -> String {
    tokens(latex).join(" ")
}

/// 修订：插入、删除、移动
const REVISIONS: [&str; 4] = ["ins", "del", "moveFrom", "moveTo"];

/// 这个元素外面有没有不能碰的：文本框、内容控件、修订。带公式的段「读」只标「公式」（`read.rs` 里公式排在
/// 修订前面），这几样要自己看
fn outside(n: X) -> Option<&'static str> {
    n.ancestors().skip(1).find_map(|a| {
        if is_w(&a, "txbxContent") {
            Some("文本框")
        } else if is_w(&a, "sdt") || is_w(&a, "sdtContent") {
            Some("内容控件")
        } else if REVISIONS.iter().any(|r| is_w(&a, r)) {
            Some("修订")
        } else {
            None
        }
    })
}

/// 里面有没有修订（格式的修订也算）
fn revised(n: X) -> bool {
    n.descendants().any(|d| {
        REVISIONS.iter().any(|r| is_w(&d, r)) || is_w(&d, "pPrChange") || is_w(&d, "rPrChange")
    })
}

/// 比编号重不重用的写法：括号、点、连字符的全角半角当一样，空白不算
fn number_key(n: &str) -> String {
    n.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '（' => '(',
            '）' => ')',
            '．' | '。' => '.',
            '－' | '—' | '–' => '-',
            c => c,
        })
        .collect()
}

/// LaTeX 里的 `\tag{…}` / `\tag*{…}` 原文
fn tag_src(latex: &str) -> Option<&str> {
    let at = latex.find(r"\tag")?;
    let rest = &latex[at..];
    let open = rest.find('{')?;
    let mut depth = 0;
    for (i, c) in rest[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&rest[..open + i + 1]);
                }
            }
            _ => {}
        }
    }
    None
}

impl<'a, 'i> Cx<'a, 'i> {
    fn refuse(
        &self,
        op: usize,
        what: OpKind,
        kind: &'static str,
        why: impl Into<String>,
    ) -> Refused {
        Refused {
            op,
            what: what.name(),
            kind,
            why: why.into(),
        }
    }

    /// 写公式用的前缀：`at` 处看得见数学命名空间的前缀就用它，不然自己声明
    fn ns(&self, at: X<'a, 'i>) -> (String, bool) {
        match at.lookup_prefix(NS_M) {
            Some(p) if !p.is_empty() => (p.to_string(), false),
            _ => ("m".to_string(), true),
        }
    }

    fn omath(&self, at: X<'a, 'i>, w: &Written) -> String {
        let (m, declare_m) = self.ns(at);
        omml_write::omath(
            &w.row,
            &Ns {
                m: &m,
                w: self.w,
                declare_m,
            },
        )
    }

    fn omath_para(&self, at: X<'a, 'i>, w: &Written) -> String {
        let (m, declare_m) = self.ns(at);
        omml_write::omath_para(
            &w.row,
            &Ns {
                m: &m,
                w: self.w,
                declare_m,
            },
        )
    }

    /// 一段 XML 单独拿出来数（包上根元素的开始标签，命名空间才认得）
    fn story(&self, frag: &str) -> std::result::Result<verify::Story, String> {
        let open = &self.src[self.root.range().start..patch::start_tag_end(self.src, self.root)];
        let name = open
            .trim_start_matches('<')
            .split(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .next()
            .unwrap_or("w:document");
        verify::story_of(&format!("{open}{frag}</{name}>")).map_err(|e| e.to_string())
    }

    /// 把 `old` 这一段 XML 换成 `new`：元素个数的增减记进 `ex`；里面夹着书签、超链接这类有 id 的、或修订删除的字
    /// 会变，就不能换（交原因）
    fn swap(&self, ex: &mut Expect, old: &str, new: &str) -> std::result::Result<(), String> {
        let (a, b) = (self.story(old)?, self.story(new)?);
        if a.ids != b.ids {
            let keys: Vec<&str> = a
                .ids
                .keys()
                .chain(b.ids.keys())
                .filter(|k| a.ids.get(*k) != b.ids.get(*k))
                .map(String::as_str)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            return Err(format!(
                "这里夹着{}，动了会丢，请用户在 Word 里改",
                keys.join("、")
            ));
        }
        if a.deleted != b.deleted {
            return Err("这里夹着修订，请用户先在 Word 里接受或拒绝修订".into());
        }
        if a.field_codes != b.field_codes {
            ex.fields = true;
        }
        let keys: BTreeSet<&String> = a.counts.keys().chain(b.counts.keys()).collect();
        for k in keys {
            let d = *b.counts.get(k).unwrap_or(&0) as i64 - *a.counts.get(k).unwrap_or(&0) as i64;
            if d != 0 {
                ex.count(self.main, k, d);
            }
        }
        Ok(())
    }

    /// 新的独立公式段：样式跟着前一段（标题、列表不跟），缩进 0；带编号的编号已经在 `w` 里（`#` 后面）
    fn display_para(&self, anchor: X<'a, 'i>, info: &Para, w: &Written) -> String {
        let p = self.w;
        let ppr = patch::child(anchor, "pPr");
        let style = ppr
            .and_then(|pp| patch::child(pp, "pStyle"))
            .and_then(patch::wval)
            .filter(|_| {
                info.heading == 0
                    && info.list.is_none()
                    && ppr.and_then(|pp| patch::child(pp, "numPr")).is_none()
            });
        let mut kids: Vec<(String, String)> = Vec::new();
        if let Some(s) = style {
            kids.push((
                "pStyle".into(),
                format!(r#"<{p}:pStyle {p}:val="{}"/>"#, patch::esc(s)),
            ));
        }
        kids.push(("ind".into(), zero_ind(p)));
        format!(
            "<{p}:p>{}{}</{p}:p>",
            patch::props(p, "pPr", kids, patch::PPR_ORDER),
            self.omath_para(anchor, w)
        )
    }

    /// 删掉内容、留一个空段：开始标签、段落属性和书签、批注的起止原样留着
    fn emptied(&self, p: X<'a, 'i>) -> String {
        let open = &self.src[p.range().start..patch::start_tag_end(self.src, p)];
        let mut out = open.to_string();
        for c in p.children().filter(|c| c.is_element()) {
            let keep = [
                "pPr",
                "bookmarkStart",
                "bookmarkEnd",
                "commentRangeStart",
                "commentRangeEnd",
            ]
            .iter()
            .any(|n| is_w(&c, n))
                || (is_w(&c, "r") && patch::child(c, "commentReference").is_some());
            if keep {
                out.push_str(&self.src[c.range()]);
            }
        }
        out + &format!("</{}:p>", self.w)
    }

    /// 第 `index` 个公式（从 1 起）和它的位置；`was` 对不上、是嵌入对象的交原因
    fn pick(
        &self,
        index: usize,
        was: &str,
    ) -> std::result::Result<(&Formula, &Spot<'a, 'i>, X<'a, 'i>), (&'static str, String)> {
        let (Some(f), Some(s)) = (
            index.checked_sub(1).and_then(|k| self.listed.get(k)),
            index.checked_sub(1).and_then(|k| self.spots.get(k)),
        ) else {
            return Err((
                "bad_range",
                format!("没有公式 {index}：全文一共 {} 个公式", self.listed.len()),
            ));
        };
        let Some(node) = s.node.filter(|_| f.kind == Kind::Omml) else {
            return Err((
                "not_editable",
                format!(
                    "公式 {index} 是 {} 对象（嵌入对象），改不了；请用户在 Word 里改",
                    f.program.as_deref().unwrap_or("公式")
                ),
            ));
        };
        if let Some(why) = outside(node) {
            return Err((
                "not_editable",
                match why {
                    "修订" => format!("公式 {index} 在修订里，请用户先在 Word 里接受或拒绝修订"),
                    why => format!("公式 {index} 在{why}里，改不了；请用户在 Word 里改"),
                },
            ));
        }
        if revised(node) {
            return Err((
                "not_editable",
                format!("公式 {index} 里有修订，请用户先在 Word 里接受或拒绝修订"),
            ));
        }
        let (now, want) = (tokens(&f.latex), tokens(bare(was)));
        if want.is_empty() || !now.starts_with(&want) {
            return Err((
                "para_mismatch",
                format!(
                    "公式 {index}（{}）现在是 `${}$`，和 was 对不上；重新 word_math 再改",
                    f.label,
                    outline::snippet(&f.latex, 60)
                ),
            ));
        }
        Ok((f, s, node))
    }
}

pub(crate) fn seq_value(n: &str) -> std::result::Result<i64, String> {
    let digits = n
        .trim_end_matches([')', '）'])
        .trim_end()
        .rsplit(|x: char| !x.is_ascii_digit())
        .next()
        .unwrap_or("");
    digits
        .parse::<i32>()
        .ok()
        .filter(|v| *v > 0 && v.to_string() == digits)
        .map(i64::from)
        .ok_or_else(|| "SEQ 要正整数编号".into())
}

fn next_number(prev: &str, crossed: usize) -> Option<String> {
    let re = regex::Regex::new(r"^([（(]\s*(?:公?式\s*)?)(.*?)(\d+)(\s*[)）])$").expect("正则");
    let c = re.captures(prev.trim())?;
    let (head, mid, last, tail) = (&c[1], &c[2], &c[3], &c[4]);
    let n: u64 = last.parse().ok()?;
    if crossed == 0 || mid.is_empty() {
        return Some(format!("{head}{mid}{}{tail}", n.checked_add(1)?));
    }
    // 章号.序号：章号是数字才会算
    let cre = regex::Regex::new(r"^(\d+)(\D+)$").expect("正则");
    let m = cre.captures(mid)?;
    let chapter: u64 = m[1].parse().ok()?;
    Some(format!(
        "{head}{}{}1{tail}",
        chapter.checked_add(crossed as u64)?,
        &m[2]
    ))
}

/// 想好了、还没写的一处
enum Planned<'a, 'i> {
    Display {
        pi: usize,
        /// 用户写的 LaTeX（两头的 `$` 去掉）：定了编号再写一遍
        src: String,
        written: Written,
        /// 定下来的编号
        number: Option<String>,
    },
    Inline {
        pi: usize,
        at: usize,
        side: Side,
        /// 没写 after、before：放在段里所有东西的后面
        end: bool,
        written: Written,
    },
    Replace {
        k: usize,
        node: X<'a, 'i>,
        written: Written,
    },
    Delete {
        k: usize,
        how: Removal<'a, 'i>,
    },
    /// 改公式里的编号（`#` 后面）
    Retag {
        k: usize,
        /// `#` 所在的字后面那一截的字节（去掉）
        cut: (usize, usize),
        /// `#` 那个 run 后面、这一行结尾前的字节（换成新编号）
        tail: (usize, usize),
        node: X<'a, 'i>,
        number: String,
    },
    Number {
        k: usize,
        /// 编号所在的段（`ps` 的下标）
        qi: usize,
        /// 编号在那一段里是第几个字到第几个字
        range: (usize, usize),
        number: String,
    },
}

/// 怎么删
enum Removal<'a, 'i> {
    /// 只去掉公式元素（行内的；`m:oMathPara` 里只剩它时连外面一起）
    Node(X<'a, 'i>),
    /// 整段删；`also` 是编号在下一段时的那一段
    Paras { pi: usize, also: Option<usize> },
    /// 留一个空段
    Empty { pi: usize },
}

/// 这一段后面能不能加段、段里能不能插公式：不能交原因
fn anchor_ok(info: &Para, inline: bool) -> std::result::Result<(), String> {
    if info.container == Container::TextBox {
        return Err(format!("{}在文本框里，文本框里的不改", info.label));
    }
    match info.closed() {
        None | Some("公式" | "空段" | "只有图片" | "只有公式对象" | "表格里的表格") => {
            Ok(())
        }
        Some("修订") => Err(format!(
            "{}里有修订，请用户先在 Word 里接受或拒绝修订",
            info.label
        )),
        Some(why) if inline => Err(format!("{}是{why}，里面不能插公式", info.label)),
        Some(why) => Err(format!("{}是{why}，后面不能加公式段；换一段", info.label)),
    }
}

/// 独立公式段的缩进：全是 0（`w` 是 WordprocessingML 的前缀）
pub(crate) fn zero_ind(w: &str) -> String {
    format!(
        r#"<{w}:ind {w}:left="0" {w}:leftChars="0" {w}:right="0" {w}:rightChars="0" {w}:firstLine="0" {w}:firstLineChars="0"/>"#
    )
}

/// 改公式（`word_math_edit`）：`ops` 都按 `doc`（改之前）定位。一处都没做成时 `bytes` 是空的、`changed` 是空的，
/// 原因在 `rejected`；同一个公式上两处改动、两处改到同一块字节报 `BadRange`；核对不过报 `VerifyFailed`
pub fn apply(doc: &Document, ops: &[MathOp]) -> Result<MathApplied> {
    apply_cancellable(doc, ops, &Cancel::new())
}

/// 同 [`apply`]，逐段、逐处查 `cancel`（工具包用）：取消了报 `Cancelled`，不交文件
pub fn apply_cancellable(doc: &Document, ops: &[MathOp], cancel: &Cancel) -> Result<MathApplied> {
    cancel.check()?;
    check(ops).map_err(Error::BadRange)?;
    let reading = patch::read_all(doc)?;
    let main = doc.main_part().to_string();
    let src = doc.package().get_str(&main)?;
    let tree = outline::parse(&src).map_err(|e| e.in_part(&main))?;
    let root = tree.root_element();
    let ps = patch::body_paras(&tree);
    let listed = super::list_cancellable(doc, cancel)?;
    let mut spots = Vec::new();
    for (pi, p) in ps.iter().enumerate() {
        cancel.check()?;
        if reading.paras.get(pi).is_none_or(|i| i.copy) {
            continue;
        }
        for f in own(*p) {
            spots.push(Spot {
                pi,
                node: match f {
                    Own::Omml { node, .. } => Some(node),
                    Own::Ole { .. } => None,
                },
            });
        }
    }
    if spots.len() != listed.len() || ps.len() < reading.paras.len() {
        return Err(Error::BadDoc("正文的段落、公式数不上，没法定位".into()));
    }
    let cx = Cx {
        src: &src,
        w: root
            .lookup_prefix(NS_W)
            .filter(|p| !p.is_empty())
            .unwrap_or("w"),
        main: &main,
        reading: &reading,
        ps,
        listed,
        spots,
        root,
    };

    // 同一个公式一次只做一种改动
    let mut touched: BTreeMap<usize, usize> = BTreeMap::new();
    for (k, o) in ops.iter().enumerate() {
        if let (Some(i), true) = (o.index, o.op != OpKind::Insert)
            && let Some(first) = touched.insert(i, k)
        {
            return Err(Error::BadRange(format!(
                "第 {} 处和第 {} 处都在改公式 {i}：同一个公式一次只做一种改动",
                first + 1,
                k + 1
            )));
        }
    }

    let mut rejected: Vec<Refused> = Vec::new();
    let mut plans: Vec<(usize, Planned)> = Vec::new();
    // 要编号的独立公式：（段、第几处、auto 还是写明的）
    let mut numbering: Vec<(usize, usize, Option<String>)> = Vec::new();

    for (k, o) in ops.iter().enumerate() {
        cancel.check()?;
        match plan(&cx, k, o) {
            Ok(p) => {
                if let (Planned::Display { pi, .. }, Some(n)) = (&p, o.number.as_deref()) {
                    let n = n.trim();
                    numbering.push((*pi, k, (n != "auto").then(|| n.to_string())));
                }
                plans.push((k, p));
            }
            Err(r) => rejected.push(r),
        }
    }

    // 定编号：按位置的先后，auto 照前一个（原有的或这一批前面插的）接着编

    let mut warnings: Vec<String> = Vec::new();
    let mut last: Option<(usize, String)> = None;
    // 这一批里要删的、要改编号的公式：auto 照改完以后的样子接
    let mut cut: BTreeSet<usize> = BTreeSet::new();
    let mut renamed: BTreeMap<usize, String> = BTreeMap::new();
    for (op, p) in &plans {
        match p {
            Planned::Delete { k, .. } => {
                cut.insert(*k);
            }
            Planned::Number { k, number, .. } | Planned::Retag { k, number, .. } => {
                if ops[*op].number_mode.is_some() || cx.listed[*k].number_mode == Some("seq") {
                    if !matches!(p, Planned::Retag { .. }) {
                        return Err(Error::BadRange("公式外的编号先用字编号".into()));
                    }
                    numbering.push((
                        cx.spots[*k].pi,
                        *op,
                        (number != "auto").then(|| number.clone()),
                    ));
                }
                renamed.insert(*k, number.clone());
            }
            _ => {}
        }
    }
    numbering.sort();
    let mut occupied: BTreeSet<_> = cx
        .listed
        .iter()
        .enumerate()
        .filter(|(i, _)| !cut.contains(i))
        .filter_map(|(i, f)| renamed.get(&i).or(f.number.as_ref()))
        .map(|n| number_key(n))
        .collect();
    occupied.extend(
        numbering
            .iter()
            .filter_map(|(_, _, n)| n.as_deref().map(number_key)),
    );
    let explicit_dynamic = ops.iter().any(|o| o.number_mode.is_some());
    let mut previous_counts = BTreeMap::new();
    for n in cx.listed.iter().filter_map(|f| f.number.as_ref()) {
        *previous_counts.entry(number_key(n)).or_insert(0usize) += 1;
    }
    // 已有序列按物理段顺序消费。跳过本批删除和改号的旧域；字编号只占号。
    let mut seq = BTreeMap::new();
    let mut counters = BTreeMap::new();
    let skip_paras: BTreeSet<_> = cut
        .iter()
        .chain(renamed.keys())
        .map(|i| cx.spots[*i].pi)
        .collect();
    let nums = if numbering.is_empty() {
        Default::default()
    } else {
        crate::wordcount::numbers(doc.package()).unwrap_or_default()
    };
    let mut ambiguous = BTreeSet::new();
    let mut series = BTreeMap::new();
    for (i, spot) in cx.spots.iter().enumerate() {
        if cut.contains(&i) || numbering.is_empty() || cx.listed[i].number.is_none() {
            continue;
        }
        for code in crate::fields::codes_in(cx.ps[spot.pi]) {
            if let Some(name) = crate::fields::seq_name(&code)
                && let Some(old) = series.insert(i, name.to_string())
                && !old.eq_ignore_ascii_case(name)
            {
                ambiguous.insert(i);
            }
        }
    }
    let names: BTreeSet<_> = series.values().collect();
    for (pi, k, given) in numbering {
        let at = plans.iter().position(|(x, _)| *x == k).expect("这一处在");
        let retag = match plans[at].1 {
            Planned::Retag { k: fk, .. } => Some(fk),
            _ => None,
        };
        let current = retag.and_then(|fk| series.get(&fk));
        if retag.is_some_and(|fk| ambiguous.contains(&fk)) {
            return Err(Error::BadRange("同段有多个 SEQ 序列，不能安全改号".into()));
        }
        let retag = retag.is_some();
        let dynamic = ops[k].number_mode.is_some() || retag;
        if current.is_none() && (names.len() > 1 || !ambiguous.is_empty()) && dynamic {
            return Err(Error::BadRange(
                "公式使用不同 SEQ 序列，无法决定该接哪一组".into(),
            ));
        }
        let name = current
            .or_else(|| names.first().copied())
            .map(String::as_str)
            .unwrap_or("Equation");
        let key = name.to_ascii_lowercase();
        let (mut counter, mut cursor, mut chapter_start, mut last_seq) =
            counters.get(&key).copied().unwrap_or((0i64, 0, 0, 0));
        let automatic = given.is_none();
        let para = if retag { pi } else { pi + 1 };
        let number = match given {
            Some(n) => Ok(n),
            None => {
                let before = cx
                    .listed
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|(i, f)| f.para <= para && !cut.contains(i))
                    .find_map(|(i, f)| {
                        renamed
                            .get(&i)
                            .or(f.number.as_ref())
                            .map(|n| (f.para, n.clone()))
                    });
                let prev = match (before, &last) {
                    (Some(b), Some(l)) if l.0 >= b.0 => Some(l.clone()),
                    (None, Some(l)) => Some(l.clone()),
                    (b, _) => b,
                };
                match prev {
                    None if dynamic => Ok("(1)".to_string()),
                    None => Err(
                        "前面没有带编号的公式，照不出编号的写法；请直接写编号，如「（1）」「（3.1）」"
                            .to_string(),
                    ),
                    Some((from, prev)) => {
                        let crossed = cx
                            .reading
                            .paras
                            .iter()
                            .filter(|i| i.heading == 1 && !i.copy && i.para > from && i.para <= para)
                            .count();
                        match next_number(&prev, crossed) {
                            Some(n) => {
                                if crossed > 0 && !dynamic {
                                    warnings.push(format!(
                                        "第 {} 处：和前一个编号公式{prev}之间隔了 {crossed} 个一级标题，编成了{n}，请核对",
                                        k + 1
                                    ));
                                }
                                Ok(n)
                            }
                            None => Err(format!(
                                "前一个编号是{prev}，照不出下一个；请直接写编号"
                            )),
                        }
                    }
                }
            }
        };
        let number = if dynamic {
            while cursor <= pi {
                if cx.reading.paras[cursor].heading == 1 {
                    chapter_start = cursor + 1;
                }
                if !skip_paras.contains(&cursor) {
                    for code in crate::fields::codes_in(cx.ps[cursor]) {
                        if crate::fields::seq_name(&code)
                            .is_some_and(|x| x.eq_ignore_ascii_case(name))
                        {
                            let words: Vec<_> = code.split_whitespace().collect();
                            if let Some(i) = words.iter().position(|x| *x == r"\s") {
                                if words.get(i + 1) != Some(&"1") {
                                    return Err(Error::BadRange("公式只支持按一级标题重编".into()));
                                }
                                if last_seq < chapter_start {
                                    counter = 0;
                                }
                            }
                            if words.iter().any(|s| {
                                s.starts_with('\\') && !matches!(*s, r"\s" | r"\r" | r"\*" | r"\n")
                            }) || words.windows(2).any(|w| {
                                w[0] == r"\*"
                                    && !matches!(
                                        w[1].to_ascii_uppercase().as_str(),
                                        "ARABIC" | "MERGEFORMAT" | "CHARFORMAT"
                                    )
                            }) {
                                return Err(Error::BadRange(
                                    "序列里有隐藏号或重复号，不能安全续编".into(),
                                ));
                            }
                            if let Some(i) = words.iter().position(|v| *v == r"\r") {
                                counter =
                                    words.get(i + 1).and_then(|x| x.parse().ok()).ok_or_else(
                                        || Error::BadRange("SEQ Equation 重置号读不出".into()),
                                    )?;
                            } else {
                                counter = counter
                                    .checked_add(1)
                                    .ok_or_else(|| Error::BadRange("SEQ 号超出范围".into()))?;
                            }
                            last_seq = cursor + 1;
                        }
                    }
                }
                cursor += 1;
            }
            number.and_then(|mut n| {
                if automatic {
                    while occupied.contains(&number_key(&n)) {
                        n = next_number(&n, 0).ok_or("自动号超出范围")?;
                    }
                }
                let value = seq_value(&n)?;
                let digits = value.to_string();
                let prefix = n.rsplit_once(&digits).ok_or("编号格式不明")?.0;
                let chapter = prefix.chars().any(|x| x.is_ascii_digit());
                if chapter {
                    let expected = nums
                        .get(&chapter_start)
                        .ok_or("章号需要前面有自动编号的一级标题")?;
                    let actual = prefix.trim_matches(|x: char| !x.is_ascii_digit());
                    if actual != expected.core.trim().trim_end_matches(['.', '．', '。']) {
                        return Err("章号和最近一级标题的自动编号不符".into());
                    }
                    if last_seq < chapter_start {
                        counter = 0;
                    }
                }
                last_seq = pi + 1;
                seq.insert(k, (n.clone(), Some(value) != counter.checked_add(1), name));
                counters.insert(key, (value, cursor, chapter_start, last_seq));
                Ok(n)
            })
        } else {
            number
        };
        if retag {
            match number {
                Ok(n) => {
                    if let Planned::Retag { k: fk, number, .. } = &mut plans[at].1 {
                        *number = n.clone();
                        renamed.insert(*fk, n.clone());
                        occupied.insert(number_key(&n));
                    }
                }
                Err(e) => {
                    plans.remove(at);
                    rejected.push(cx.refuse(k, OpKind::Number, "bad_range", e));
                }
            }
            continue;
        }
        // 编号写进公式：再写一遍
        let number = number
            .map_err(|why| ("bad_range", why))
            .and_then(|n| match &plans[at].1 {
                Planned::Display { src, .. } => compile_numbered(src, &n)
                    .map(|w| (n, w))
                    .map_err(|e| ("bad_latex", e.to_string())),
                _ => Err(("bad_range", "不是独立公式".to_string())),
            });
        match number {
            Ok((n, w)) => {
                occupied.insert(number_key(&n));
                last = Some((para, n.clone()));
                if let Planned::Display {
                    number, written, ..
                } = &mut plans[at].1
                {
                    *number = Some(n);
                    *written = w;
                }
            }
            Err((kind, why)) => {
                plans.remove(at);
                rejected.push(cx.refuse(k, OpKind::Insert, kind, why));
            }
        }
    }

    // 写：收替换、说好的改动、读回来该是什么样
    let mut batch = Batch::default();
    let mut ex = Expect {
        math: true,
        ..Expect::default()
    };
    ex.part(&main);
    let mut changed: Vec<MathDone> = Vec::new();
    let mut shifts: Vec<Shift> = Vec::new();
    // 说好的公式：改之前第 pi 段里的增减；pi 段后面加的段（每段的公式和编号）
    let mut gone: BTreeSet<usize> = BTreeSet::new();
    let mut emptied: BTreeSet<usize> = BTreeSet::new();
    let mut dropped: BTreeSet<usize> = BTreeSet::new();
    let mut swapped: BTreeMap<usize, String> = BTreeMap::new();
    let mut inlined: BTreeMap<usize, Vec<Seat>> = BTreeMap::new();
    let mut added: BTreeMap<usize, Vec<(String, Option<String>)>> = BTreeMap::new();
    let mut renumbered: BTreeMap<usize, String> = BTreeMap::new();

    for (k, p) in plans {
        let o = &ops[k];
        match emit(&cx, k, p, &mut batch, &mut ex, seq.get(&k)) {
            Ok(done) => {
                match done.effect {
                    Effect::Added { pi, toks, number } => {
                        shifts.push(Shift {
                            after: pi + 1,
                            by: 1,
                        });
                        if cx.reading.paras[pi].keep == Some("分节符") {
                            warnings.push(format!(
                                "第 {} 处：{}带着分节符，新加的公式段落在分节符后面（下一节的开头）；要放在这一节里，para 写前一段",
                                k + 1,
                                cx.reading.paras[pi].label
                            ));
                        }
                        added.entry(pi).or_default().push((toks, number));
                    }
                    Effect::Inline { pi, at, rank, toks } => {
                        inlined.entry(pi).or_default().push((at, rank, k, toks));
                    }
                    Effect::Swapped { k, toks } => {
                        swapped.insert(k, toks);
                    }
                    Effect::Dropped { k } => {
                        dropped.insert(k);
                    }
                    Effect::Gone { pis } => {
                        for pi in pis {
                            shifts.push(Shift {
                                after: pi + 1,
                                by: -1,
                            });
                            gone.insert(pi);
                        }
                    }
                    Effect::Emptied { pi } => {
                        emptied.insert(pi);
                    }
                    Effect::Renumbered { k, number } => {
                        renumbered.insert(k, number);
                    }
                    Effect::Retagged { k, toks, number } => {
                        swapped.insert(k, toks);
                        renumbered.insert(k, number);
                    }
                }
                changed.push(done.done);
            }
            Err((kind, why)) => rejected.push(cx.refuse(k, o.op, kind, why)),
        }
    }
    rejected.sort_by_key(|r| r.op);
    changed.sort_by_key(|c| c.op);

    if changed.is_empty() {
        return Ok(MathApplied {
            bytes: Vec::new(),
            changed,
            rejected,
            parts: Vec::new(),
            shifts: Vec::new(),
            warnings: Vec::new(),
            fields: Vec::new(),
        });
    }
    if let Some((a, b)) = batch.clash() {
        return Err(Error::BadRange(format!(
            "第 {} 处和第 {} 处改到了同一处，分两次改",
            a + 1,
            b + 1
        )));
    }

    let mut pkg = doc.package().clone();
    for (part, xml) in batch.write(doc.package())? {
        pkg.set(&part, xml.into_bytes());
    }
    cancel.check()?;
    let bytes = pkg.write()?;
    patch::verify_change(doc, &reading, &bytes, &ex).map_err(Error::VerifyFailed)?;

    // 公式逐段读回来比：位置、LaTeX
    let new = crate::verify::pkg::open(&bytes)?;
    let new_src = new.package().get_str(&main)?;
    let new_tree = outline::parse(&new_src).map_err(|e| e.in_part(&main))?;
    let new_ps = patch::body_paras(&new_tree);
    // 每段的公式按先后：None 是文本框的兼容副本（不列、不改，不比）
    let mut want: Vec<Option<Vec<Seat>>> = Vec::new();
    // 改之前第 pi 段到了新文件第几段（下标）
    let mut moved: BTreeMap<usize, usize> = BTreeMap::new();
    let mut want_numbers: Vec<(usize, String)> = Vec::new();
    let by_para: BTreeMap<usize, Vec<usize>> =
        cx.spots
            .iter()
            .enumerate()
            .fold(BTreeMap::new(), |mut m, (k, s)| {
                m.entry(s.pi).or_default().push(k);
                m
            });
    for pi in 0..cx.reading.paras.len() {
        if !gone.contains(&pi) {
            let mut here: Vec<Seat> = Vec::new();
            if !emptied.contains(&pi) && (by_para.contains_key(&pi) || inlined.contains_key(&pi)) {
                let a = Analyzed::of(&src, cx.ps[pi]);
                for k in by_para.get(&pi).into_iter().flatten() {
                    let Some(node) = cx.spots[*k].node else {
                        continue;
                    };
                    if dropped.contains(k) {
                        continue;
                    }
                    let t = swapped
                        .get(k)
                        .cloned()
                        .unwrap_or_else(|| toks(&latex_of(node).0));
                    here.push((offset_of(&a, node.range().start), 1, *k, t));
                }
                here.extend(inlined.get(&pi).into_iter().flatten().cloned());
            }
            here.sort();
            moved.insert(pi, want.len());
            want.push((!cx.reading.paras[pi].copy).then_some(here));
        }
        for (t, number) in added.get(&pi).into_iter().flatten() {
            if let Some(n) = number {
                want_numbers.push((want.len() + 1, n.clone()));
            }
            want.push(Some(vec![(0, 1, 0, t.clone())]));
        }
    }
    for (k, n) in &renumbered {
        if let Some(at) = moved.get(&cx.spots[*k].pi) {
            want_numbers.push((at + 1, n.clone()));
        }
    }
    // 重读域代码，改号前后的序列名也必须一致。
    for (&index, original) in &series {
        if renumbered.contains_key(&index)
            && let Some(&pi) = moved.get(&cx.spots[index].pi)
        {
            let saved = new_ps
                .get(pi)
                .ok_or_else(|| Error::VerifyFailed("公式编号段丢失".into()))?;
            let mut instr = String::new();
            let mut code = false;
            for n in saved.descendants().filter(|n| n.is_element()) {
                if let Some(kind) = n.attribute((crate::NS_W, "fldCharType")) {
                    code = kind == "begin";
                    instr.push(' ');
                }
                if code
                    && (n.has_tag_name((crate::NS_M, "t"))
                        || n.has_tag_name((crate::NS_W, "instrText")))
                {
                    instr.push_str(n.text().unwrap_or(""));
                }
            }
            if !instr
                .split_whitespace()
                .collect::<Vec<_>>()
                .windows(2)
                .any(|pair| pair[0].eq_ignore_ascii_case("SEQ") && pair[1] == original)
            {
                return Err(Error::VerifyFailed(format!(
                    "第 {} 段的 SEQ 序列被改动",
                    pi + 1
                )));
            }
        }
    }
    if want.len() != new_ps.len() {
        return Err(Error::VerifyFailed(format!(
            "正文应该 {} 段，读回来 {} 段",
            want.len(),
            new_ps.len()
        )));
    }
    for (i, (w, p)) in want.iter().zip(&new_ps).enumerate() {
        let Some(w) = w else { continue };
        let found = own(*p);
        if w.is_empty() && !found.iter().any(|f| matches!(f, Own::Omml { .. })) {
            continue;
        }
        let a = Analyzed::of(&new_src, *p);
        // 读回来的按在文件里的先后排：同一个字后面的几个公式谁先谁后也要对
        let mut got: Vec<(usize, usize, String)> = found
            .iter()
            .filter_map(|f| match f {
                Own::Omml { node, .. } => {
                    let at = node.range().start;
                    Some((at, offset_of(&a, at), toks(&latex_of(*node).0)))
                }
                Own::Ole { .. } => None,
            })
            .collect();
        got.sort();
        let same =
            w.len() == got.len() && w.iter().zip(&got).all(|(w, g)| w.0 == g.1 && w.3 == g.2);
        if !same {
            return Err(Error::VerifyFailed(format!(
                "第 {} 段的公式读回来和说好的不一样",
                i + 1
            )));
        }
    }
    let after = super::list_cancellable(&new, cancel)?;
    for (para, n) in &want_numbers {
        if !after
            .iter()
            .any(|f| f.para == *para && f.number.as_deref() == Some(n.as_str()))
        {
            return Err(Error::VerifyFailed(format!(
                "第 {para} 段的公式编号读回来不是{n}"
            )));
        }
    }

    // 提醒：编号重了；删了带编号的
    let mut seen: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for f in &after {
        if let Some(n) = &f.number {
            let key = number_key(n);
            seen.entry(key).or_default().push(f.index);
        }
    }
    let dup: Vec<String> = after
        .iter()
        .filter_map(|f| {
            let n = f.number.as_ref()?;
            let key = number_key(n);
            let all = &seen[&key];
            (all.len() > 1 && all[0] == f.index).then(|| {
                format!(
                    "{n}（公式 {}）",
                    all.iter()
                        .map(usize::to_string)
                        .collect::<Vec<_>>()
                        .join("、")
                )
            })
        })
        .collect();
    if (!seq.is_empty() || explicit_dynamic)
        && seen.iter().any(|(key, indices)| {
            indices.len() > 1
                && previous_counts.get(key).copied().unwrap_or_default() < indices.len()
        })
    {
        return Err(Error::BadRange(format!(
            "新增的编号重复：{}",
            dup.join("、")
        )));
    }
    if !dup.is_empty() {
        warnings.push(format!(
            "编号重了：{}。后面的编号不会自动顺延：用 number 逐个改（公式编号按新文件重新 word_math），正文里引用编号的字用 word_edit 改。",
            dup.join("；")
        ));
    }
    // 改号会改域代码和引用目标，即使改前改后域数相同也要重算。
    let renumber =
        !seq.is_empty() || crate::fields::seq_count(doc)? != crate::fields::seq_count(&new)?;
    // 只计实际删掉的范围，同行保留下来的其他域不受牵连。
    let mut removed = BTreeSet::new();
    for node in gone
        .iter()
        .chain(&emptied)
        .map(|&pi| cx.ps[pi])
        .chain(dropped.iter().filter_map(|&i| cx.spots[i].node))
    {
        for code in crate::fields::codes_in(node) {
            if let Some(name) = crate::fields::seq_name(&code) {
                removed.insert(name.to_ascii_lowercase());
            }
        }
    }
    let cut: Vec<&str> = changed
        .iter()
        .filter(|c| c.what == "delete")
        .filter_map(|c| c.number.as_deref())
        .collect();
    if !cut.is_empty() && !renumber {
        warnings.push(format!(
            "删掉的公式带编号{}：后面的编号没有顺延，要改用 number 逐个改。",
            cut.join("、")
        ));
    }

    let mut parts = batch.parts();
    let (bytes, fields) = if renumber || !renamed.is_empty() && src.contains("REF ") {
        let updated = crate::fields::refresh_cancellable(&new, cancel)?;
        if updated.pending.iter().any(|p| {
            crate::fields::seq_name(&p.code).is_some_and(|v| {
                removed.contains(&v.to_ascii_lowercase())
                    || seq.values().any(|(_, _, n)| v.eq_ignore_ascii_case(n))
            })
        }) {
            return Err(Error::BadRange(
                "已有公式域算不出，不能保证重算后的编号".into(),
            ));
        }
        if let Some(msg) = updated.summary() {
            warnings.push(msg);
        }
        warnings.extend(updated.warnings);
        for c in &updated.changes {
            if !parts.contains(&c.part) {
                parts.push(c.part.clone());
            }
        }
        let result = if updated.bytes.is_empty() {
            bytes
        } else {
            updated.bytes
        };
        let mut taken = BTreeMap::new();
        for f in super::list_cancellable(&Document::open(&result)?, cancel)? {
            if let Some(n) = f.number {
                let key = number_key(&n);
                let count = taken.entry(key.clone()).or_insert(0);
                *count += 1;
                if *count > 1 && *count > previous_counts.get(&key).copied().unwrap_or_default() {
                    return Err(Error::BadRange(format!(
                        "重算后公式 {} 编号 {n} 重复，需改动其他编号",
                        f.index
                    )));
                }
            }
        }
        (result, updated.changes)
    } else {
        (bytes, Vec::new())
    };
    Ok(MathApplied {
        bytes,
        changed,
        rejected,
        parts,
        shifts,
        warnings,
        fields,
    })
}

/// 一处改动想好：定位、解析 LaTeX、看能不能做
fn plan<'a, 'i>(
    cx: &Cx<'a, 'i>,
    k: usize,
    o: &MathOp,
) -> std::result::Result<Planned<'a, 'i>, Refused> {
    let no = |kind: &'static str, why: String| cx.refuse(k, o.op, kind, why);
    let parse = |latex: &str| {
        compile(bare(latex)).map_err(|e| match e {
            Error::BadLatex { .. } => no("bad_latex", e.to_string()),
            e => no("bad_range", e.to_string()),
        })
    };
    match o.op {
        OpKind::Insert => {
            let para = o.para.unwrap_or(0);
            let info = patch::locate(cx.reading, para, o.starts_with.as_deref().unwrap_or(""))
                .map_err(|(kind, why)| no(kind, why))?;
            // 有字的段要写开头几个字（空的开头 `locate` 一律放行，防不住编号错位）
            if blank(&o.starts_with) && !info.plain.trim().is_empty() {
                return Err(no(
                    "para_mismatch",
                    format!(
                        "{}有字，starts_with 要写它开头的几个字：现在是「{}」",
                        info.label,
                        outline::snippet(&info.text, 20)
                    ),
                ));
            }
            let pi = para - 1;
            let p = cx.ps[pi];
            anchor_ok(info, !o.is_display()).map_err(|why| no("not_editable", why))?;
            match outside(p) {
                Some("修订") => {}
                Some(why) => {
                    return Err(no(
                        "not_editable",
                        format!("{}在{why}里，{why}里的不改", info.label),
                    ));
                }
                None => {}
            }
            if outside(p) == Some("修订") || revised(p) {
                return Err(no(
                    "not_editable",
                    format!("{}里有修订，请用户先在 Word 里接受或拒绝修订", info.label),
                ));
            }
            let written = parse(o.latex.as_deref().unwrap_or(""))?;
            if o.is_display() {
                if equations::hidden_mark(p) {
                    return Err(no(
                        "not_editable",
                        format!(
                            "{}和下一段在 Word 里显示成同一行（样式分隔符），中间不能加段；para 写下一段",
                            info.label
                        ),
                    ));
                }
                if let Some(n) = o.number.as_deref().map(str::trim) {
                    if tag_of(&written.latex).is_some() {
                        return Err(no(
                            "bad_range",
                            "latex 里已经有 \\tag，又写了 number：编号只写一处".into(),
                        ));
                    }
                    if !matches!(info.container, Container::Body) {
                        return Err(no(
                            "not_editable",
                            format!("{}在表格里，表格里的公式不排编号；去掉 number", info.label),
                        ));
                    }
                    if n != "auto" && !equations::number_re().is_match(n) {
                        return Err(no(
                            "bad_range",
                            format!(
                                "编号「{n}」的写法不认：写成括号里的数字，如「（3.2）」「(2-1)」「（式 4.1）」，或写 auto"
                            ),
                        ));
                    }
                }
                Ok(Planned::Display {
                    pi,
                    src: bare(o.latex.as_deref().unwrap_or("")).to_string(),
                    written,
                    number: None,
                })
            } else {
                // 独立公式段、编号所在的段：再插一个公式就不成一条编号公式了
                let here = equations::tokens(p);
                let pair = pi > 0
                    && equations::hidden_mark(cx.ps[pi - 1])
                    && equations::number_only(&here).is_some();
                let cell = p
                    .ancestors()
                    .find(|a| is_w(a, "tr"))
                    .and_then(equations::table_row)
                    .is_some_and(|(f, n, _)| f.id() == p.id() || n.id() == p.id());
                if equations::formula_only(&here, true)
                    || super::same_para_number(&here).is_some()
                    || pair
                    || cell
                {
                    return Err(no(
                        "not_editable",
                        format!(
                            "{}是独立公式（或它的编号）那一段，里面不再插行内公式；要换用 replace，要再加一个写 display: true",
                            info.label
                        ),
                    ));
                }
                let a = Analyzed::of(cx.src, p);
                let nth = o.occurrence.unwrap_or(1).max(1);
                let spot = |text: &str| {
                    find_nth(&a.plain, text, nth).map_err(|seen| {
                        no(
                            "bad_range",
                            if seen == 0 {
                                format!(
                                    "{}里没有「{text}」：照 word_read 读出的字原样抄（不带 ** 这类格式标记）",
                                    info.label
                                )
                            } else {
                                format!("{}里「{text}」只有 {seen} 处", info.label)
                            },
                        )
                    })
                };
                let (at, side, end) = match (o.after.as_deref(), o.before.as_deref()) {
                    (Some(t), _) => (spot(t)? + t.chars().count(), Side::After, false),
                    (None, Some(t)) => (spot(t)?, Side::Before, false),
                    (None, None) => (a.plain.len(), Side::After, true),
                };
                Ok(Planned::Inline {
                    pi,
                    at,
                    side,
                    end,
                    written,
                })
            }
        }
        OpKind::Replace => {
            let index = o.index.unwrap_or(0);
            let (f, _, node) = cx
                .pick(index, o.was.as_deref().unwrap_or(""))
                .map_err(|(kind, why)| no(kind, why))?;
            let mut written = parse(o.latex.as_deref().unwrap_or(""))?;
            if let (Some(n), None, Some(_)) = (&f.number, tag_of(&f.latex), tag_of(&written.latex))
            {
                return Err(no(
                    "bad_range",
                    format!(
                        "公式 {index} 的编号{n}是公式外面的字，latex 里不要再写 \\tag；改编号用 number"
                    ),
                ));
            }
            // 原来写在公式里的编号（`\tag`）：新的没写就照旧带上
            if tag_of(&written.latex).is_none()
                && let Some(tag) = tag_src(&f.latex)
            {
                written = parse(&format!("{} {tag}", bare(o.latex.as_deref().unwrap_or(""))))?;
            }
            Ok(Planned::Replace {
                k: index - 1,
                node,
                written,
            })
        }
        OpKind::Delete => {
            let index = o.index.unwrap_or(0);
            let (_, s, node) = cx
                .pick(index, o.was.as_deref().unwrap_or(""))
                .map_err(|(kind, why)| no(kind, why))?;
            if node.descendants().any(|d| {
                is_w(&d, "bookmarkStart")
                    || is_w(&d, "bookmarkEnd")
                    || is_w(&d, "commentRangeStart")
            }) {
                return Err(no(
                    "not_editable",
                    "公式里有书签或批注，请先核对引用并移除书签或批注".into(),
                ));
            }
            let how = removal(cx, s.pi, node).map_err(|why| no("not_editable", why))?;
            Ok(Planned::Delete { k: index - 1, how })
        }
        OpKind::Number => {
            let index = o.index.unwrap_or(0);
            let (f, s, node) = cx
                .pick(index, o.was.as_deref().unwrap_or(""))
                .map_err(|(kind, why)| no(kind, why))?;
            let number = o.number.as_deref().unwrap_or("").trim().to_string();
            if !(number == "auto" && o.number_mode.is_some()
                || equations::number_re().is_match(&number))
            {
                return Err(no(
                    "bad_range",
                    format!(
                        "编号「{number}」的写法不认：写成括号里的数字，如「（3.2）」「(2-1)」「（式 4.1）」"
                    ),
                ));
            }
            if f.number.is_some() && tag_of(&f.latex).is_some() {
                let (cut, tail) = tag_spot(cx.src, node)
                    .map_err(|why| no("not_editable", format!("公式 {index}的编号{why}")))?;
                return Ok(Planned::Retag {
                    k: index - 1,
                    cut,
                    tail,
                    node,
                    number,
                });
            }
            let (qi, range) = number_spot(cx, f, s.pi).map_err(|why| no("not_editable", why))?;
            Ok(Planned::Number {
                k: index - 1,
                qi,
                range,
                number,
            })
        }
    }
}

/// 删第 `pi` 段里的公式 `node`：怎么删
fn removal<'a, 'i>(
    cx: &Cx<'a, 'i>,
    pi: usize,
    node: X<'a, 'i>,
) -> std::result::Result<Removal<'a, 'i>, String> {
    let p = cx.ps[pi];
    let info = &cx.reading.paras[pi];
    let toks = equations::tokens(p);
    let alone = equations::formula_only(&toks, true) || super::same_para_number(&toks).is_some();
    let single = own(p).len() == 1;
    if !(alone && single) {
        return Ok(Removal::Node(node));
    }
    if revised(p) {
        return Err(format!(
            "{}里有修订，请用户先在 Word 里接受或拒绝修订",
            info.label
        ));
    }
    if let Some(tr) = p.ancestors().find(|a| is_w(a, "tr"))
        && let Some((f, _, _)) = equations::table_row(tr)
        && f.id() == p.id()
    {
        return Err(format!(
            "{}是表格排的编号公式，删它要删表格的这一行，请用户在 Word 里删",
            info.label
        ));
    }
    // 编号在下一段（段落标记隐藏）：两段一起删
    let mut also = None;
    if equations::formula_only(&toks, true)
        && equations::hidden_mark(p)
        && let Some(q) = cx.ps.get(pi + 1)
        && equations::number_only(&equations::tokens(*q)).is_some()
    {
        if next_el(p).map(|x| x.id()) != Some(q.id()) {
            return Err(format!(
                "{}的编号在下一段，可两段不挨着（中间隔着表格的边之类），删不了；请用户在 Word 里删",
                info.label
            ));
        }
        if let Some(why) = cx.reading.paras.get(pi + 1).and_then(|i| i.keep) {
            return Err(format!(
                "编号所在的下一段带着{why}，删不了；请用户在 Word 里删"
            ));
        }
        if revised(*q) {
            return Err("编号所在的下一段里有修订，请用户先在 Word 里接受或拒绝修订".into());
        }
        also = Some(pi + 1);
    }
    match info.keep {
        Some(why @ ("图片" | "脚注")) => {
            return Err(format!(
                "{}里还有{why}，删不了整段；请用户在 Word 里删",
                info.label
            ));
        }
        Some(_) if also.is_some() => {
            return Err(format!(
                "{}带着书签、批注或分节符，编号又在下一段，删不了；请用户在 Word 里删",
                info.label
            ));
        }
        Some(_) => return Ok(Removal::Empty { pi }),
        None => {}
    }
    // 删了以后格子里没有段、格子或正文以表格结尾、两张表格连到一起：留空段
    let last = also.map_or(p, |q| cx.ps[q]);
    let in_cell = p.parent().is_some_and(|x| is_w(&x, "tc"));
    if !in_cell && !p.parent().is_some_and(|x| is_w(&x, "body")) {
        return Err(format!(
            "{}在少见的容器里，删不了整段；请用户在 Word 里删",
            info.label
        ));
    }
    let block = |x: &X| ["p", "tbl", "sdt", "customXml"].iter().any(|t| is_w(x, t));
    let before = p.prev_siblings().skip(1).find(|x| block(x));
    let after = last.next_siblings().skip(1).find(|x| block(x));
    let stays = (in_cell && !last.next_siblings().skip(1).any(|x| is_w(&x, "p")))
        || (before.is_some_and(|x| is_w(&x, "tbl")) && !after.is_some_and(|x| is_w(&x, "p")));
    if stays {
        if also.is_some() {
            return Err(format!(
                "{}删了以后表格后面就没有段落了（或前后的表格连到一起），请用户在 Word 里删",
                info.label
            ));
        }
        return Ok(Removal::Empty { pi });
    }
    Ok(Removal::Paras { pi, also })
}

/// 公式 `f`（在第 `pi` 段）的编号在哪一段的第几个字到第几个字
fn number_spot(
    cx: &Cx<'_, '_>,
    f: &Formula,
    pi: usize,
) -> std::result::Result<(usize, (usize, usize)), String> {
    let Some(number) = f.number.as_deref() else {
        return Err(format!(
            "公式 {}没有编号；要加编号：delete 它，再 insert 一个带 number 的",
            f.index
        ));
    };
    let p = cx.ps[pi];
    let toks = equations::tokens(p);
    // 编号在哪：同一段；表格排的在另一格；段落标记隐藏的在紧挨着的下一段
    let (qi, next) = if super::same_para_number(&toks).is_some() {
        (pi, false)
    } else if let Some(tr) = p.ancestors().find(|a| is_w(a, "tr"))
        && let Some((fp, np, _)) = equations::table_row(tr)
        && fp.id() == p.id()
    {
        let qi = cx
            .ps
            .iter()
            .position(|x| x.id() == np.id())
            .ok_or("找不到编号所在的段")?;
        (qi, false)
    } else {
        (pi + 1, true)
    };
    let q = *cx.ps.get(qi).ok_or("找不到编号所在的段")?;
    if next && next_el(p).map(|x| x.id()) != Some(q.id()) {
        return Err(format!(
            "公式 {}的编号不在紧挨着的下一段里，请用户在 Word 里改",
            f.index
        ));
    }
    if revised(q) {
        return Err(format!(
            "公式 {}的编号所在的段里有修订，请用户先在 Word 里接受或拒绝修订",
            f.index
        ));
    }
    let a = Analyzed::of(cx.src, q);
    let want: Vec<char> = number.chars().collect();
    let start = (0..=a.plain.len().saturating_sub(want.len()))
        .rev()
        .find(|i| a.plain[*i..].starts_with(&want))
        .ok_or_else(|| {
            format!(
                "公式 {}的编号{number}在段里对不上，请用户在 Word 里改",
                f.index
            )
        })?;
    let range = (start, start + want.len());
    if a.broken || (range.0..range.1).any(|c| a.guard[c].is_some()) {
        return Err(format!(
            "公式 {}的编号{number}是域（自动编号），不能直接改字；请用户在 Word 里更新域",
            f.index
        ));
    }
    if (range.0..range.1).any(|c| !matches!(a.slots[c], Slot::Text(..)) || !a.direct[c]) {
        return Err(format!(
            "公式 {}的编号{number}里夹着不间断连字符这类特殊的字，请用户在 Word 里改",
            f.index
        ));
    }
    Ok((qi, range))
}

/// 做成的一处：给模型看的，和读回来该是什么样
struct Emitted {
    done: MathDone,
    effect: Effect,
}

enum Effect {
    /// 第 `pi` 段后面加了一段
    Added {
        pi: usize,
        toks: String,
        number: Option<String>,
    },
    Inline {
        pi: usize,
        at: usize,
        /// 和同一个字后面原有的公式比谁先：0 在它们前面，2 在后面，3 在段里所有东西后面
        rank: u8,
        toks: String,
    },
    Swapped {
        k: usize,
        toks: String,
    },
    /// 第 `k` 个公式去掉了（段还在）
    Dropped {
        k: usize,
    },
    Gone {
        pis: Vec<usize>,
    },
    Emptied {
        pi: usize,
    },
    Renumbered {
        k: usize,
        number: String,
    },
    /// 第 `k` 个公式里的编号换了：读回来的记号、新编号
    Retagged {
        k: usize,
        toks: String,
        number: String,
    },
}

/// 结束标签前面（元素内容的末尾）的字节位置
fn content_end(src: &str, n: X) -> usize {
    let r = n.range();
    src[r.clone()].rfind('<').map_or(r.end, |i| r.start + i)
}

/// 一段字节：起止
type Span = (usize, usize);

/// 公式（`m:oMath`）里 Word 自己的编号在哪：最外层方程组某一行里直接放着的 `m:r`，字里有 `#`；整个公式只能有一处。
/// 交回（`#` 后面同一个字里的字节，这个 run 后面到这一行结尾的字节）
fn tag_spot(src: &str, omath: X) -> std::result::Result<(Span, Span), String> {
    let mut found = Vec::new();
    for arr in omath.children().filter(|c| is_m(c, "eqArr")) {
        for e in arr.children().filter(|c| is_m(c, "e")) {
            for r in e.children().filter(|c| is_m(c, "r")) {
                for t in r.children().filter(|c| is_m(c, "t")) {
                    if t.text().is_some_and(|x| x.contains('#')) {
                        found.push((e, r, t));
                    }
                }
            }
        }
    }
    let [(e, r, t)] = found.as_slice() else {
        return Err(if found.is_empty() {
            "找不到（不在公式最外层的一行里）；请用 replace 重写这个公式".into()
        } else {
            "不止一处（几行各带编号）；请用 replace 重写这个公式".into()
        });
    };
    let start = patch::start_tag_end(src, *t);
    let end = content_end(src, *t);
    let raw = &src[start..end];
    if raw.contains("&#") || raw.contains('<') || raw.matches('#').count() != 1 {
        return Err("的写法少见，请用 replace 重写这个公式".into());
    }
    let hash = start + raw.find('#').unwrap_or(0) + 1;
    Ok(((hash, end), (r.range().end, content_end(src, *e))))
}

/// 一个公式在段里的座位：（前面有几个字，同一处的先后，第几处改动或第几个公式，记号）
type Seat = (usize, u8, usize, String);

/// 写一处：往 `batch` 里收替换，往 `ex` 里记说好的改动。做不了交（错误种类，原因），这一处什么都不留
fn emit<'a, 'i>(
    cx: &Cx<'a, 'i>,
    k: usize,
    p: Planned<'a, 'i>,
    batch: &mut Batch,
    ex: &mut Expect,
    seq: Option<&(String, bool, &str)>,
) -> std::result::Result<Emitted, (&'static str, String)> {
    let na = |why: String| ("not_editable", why);
    match p {
        Planned::Display {
            pi,
            written,
            number,
            ..
        } => {
            let (anchor, info) = (cx.ps[pi], &cx.reading.paras[pi]);
            let mut xml = cx.display_para(anchor, info, &written);
            if let Some((n, reset, name)) = seq {
                let (m, _) = cx.ns(anchor);
                let range =
                    omml_write::tag_range(&xml, &m).ok_or_else(|| na("编号行找不到".into()))?;
                xml.replace_range(range, &omml_write::seq_xml(&m, cx.w, n, *reset, name));
            }
            let mut trial = ex.clone();
            cx.swap(&mut trial, "", &xml).map_err(na)?;
            *ex = trial;
            let end = anchor.range().end;
            batch.push(cx.main, k, (end, end), xml);
            // 编号在公式里，段的字是空的
            ex.added.entry(pi + 1).or_default().push(String::new());
            Ok(Emitted {
                done: MathDone {
                    op: k,
                    what: "insert",
                    label: format!("{}后面新加的一段", info.label),
                    display: true,
                    latex: written.latex.clone(),
                    number: number.clone(),
                },
                effect: Effect::Added {
                    pi,
                    toks: toks(&written.latex),
                    number,
                },
            })
        }
        Planned::Inline {
            pi,
            at,
            side,
            end,
            written,
        } => {
            let (p, info) = (cx.ps[pi], &cx.reading.paras[pi]);
            let a = Analyzed::of(cx.src, p);
            let xml = cx.omath(p, &written);
            let n = a.plain.len();
            // 放在段末：段里最后一样东西的后面（段尾原有的公式、书签也在它前面）
            let (pieces, rank) = match p.last_child().filter(|_| end) {
                Some(_) if a.broken => {
                    return Err(na("这一段在一个跨段的域里，不能在里面放东西".into()));
                }
                Some(c) => {
                    let pos = c.range().end;
                    (vec![Piece::plain((pos, pos), xml.clone())], 3)
                }
                None => (
                    a.put_at(cx.src, cx.w, at, side, &xml).map_err(na)?,
                    // `put_at`：After 贴着前一个字的后面（在这一处原有的公式前面），Before 贴着这个字的前面
                    // （在它们后面）；到了头尾就反过来
                    match side {
                        Side::After if at > 0 || n == 0 => 0,
                        Side::After => 2,
                        Side::Before if at < n => 2,
                        Side::Before => 0,
                    },
                ),
            };
            let mut trial = ex.clone();
            cx.swap(&mut trial, "", &xml).map_err(na)?;
            *ex = trial;
            batch.extend(cx.main, k, pieces);
            Ok(Emitted {
                done: MathDone {
                    op: k,
                    what: "insert",
                    label: format!("{}里", info.label),
                    display: false,
                    latex: written.latex.clone(),
                    number: None,
                },
                effect: Effect::Inline {
                    pi,
                    at,
                    rank,
                    toks: toks(&written.latex),
                },
            })
        }
        Planned::Replace {
            k: fk,
            node,
            written,
        } => {
            let f = &cx.listed[fk];
            let at = node.parent_element().unwrap_or(node);
            let mut xml = cx.omath(at, &written);
            if node
                .descendants()
                .any(|c| is_w(&c, "fldChar") || is_w(&c, "bookmarkStart"))
            {
                let (_, tail) = tag_spot(cx.src, node).map_err(na)?;
                if tag_of(&written.latex) != f.number {
                    return Err(na("换公式要保留域编号，改号用 number".into()));
                }
                let (m, _) = cx.ns(at);
                let range =
                    omml_write::tag_range(&xml, &m).ok_or_else(|| na("新公式找不到编号".into()))?;
                xml.replace_range(range, &cx.src[tail.0..tail.1]);
            }
            let mut trial = ex.clone();
            cx.swap(&mut trial, &cx.src[node.range()], &xml)
                .map_err(na)?;
            *ex = trial;
            batch.push(cx.main, k, (node.range().start, node.range().end), xml);
            Ok(Emitted {
                done: MathDone {
                    op: k,
                    what: "replace",
                    label: format!("公式 {}（{}）", f.index, f.label),
                    display: f.display,
                    latex: written.latex.clone(),
                    number: tag_of(&written.latex).or_else(|| f.number.clone()),
                },
                effect: Effect::Swapped {
                    k: fk,
                    toks: toks(&written.latex),
                },
            })
        }
        Planned::Delete { k: fk, how } => {
            let f = &cx.listed[fk];
            let done = MathDone {
                op: k,
                what: "delete",
                label: format!("公式 {}（{}）", f.index, f.label),
                display: f.display,
                latex: f.latex.clone(),
                number: f.number.clone(),
            };
            let mut trial = ex.clone();
            let effect = match how {
                Removal::Node(node) => {
                    // 独立公式段里只剩它：连外面的 m:oMathPara 一起去掉
                    let outer = node
                        .parent_element()
                        .filter(|x| is_m(x, "oMathPara"))
                        .filter(|x| x.children().filter(|c| is_m(c, "oMath")).count() == 1)
                        .unwrap_or(node);
                    cx.swap(&mut trial, &cx.src[outer.range()], "")
                        .map_err(na)?;
                    batch.push(
                        cx.main,
                        k,
                        (outer.range().start, outer.range().end),
                        String::new(),
                    );
                    Effect::Dropped { k: fk }
                }
                Removal::Paras { pi, also } => {
                    let mut pis = vec![pi];
                    pis.extend(also);
                    for i in &pis {
                        let r = cx.ps[*i].range();
                        cx.swap(&mut trial, &cx.src[r.clone()], "").map_err(na)?;
                        trial.text.insert(i + 1, None);
                    }
                    for i in &pis {
                        let r = cx.ps[*i].range();
                        batch.push(cx.main, k, (r.start, r.end), String::new());
                    }
                    Effect::Gone { pis }
                }
                Removal::Empty { pi } => {
                    let p = cx.ps[pi];
                    let xml = cx.emptied(p);
                    cx.swap(&mut trial, &cx.src[p.range()], &xml).map_err(na)?;
                    trial.text.insert(pi + 1, Some(String::new()));
                    batch.push(cx.main, k, (p.range().start, p.range().end), xml);
                    Effect::Emptied { pi }
                }
            };
            *ex = trial;
            Ok(Emitted { done, effect })
        }
        Planned::Retag {
            k: fk,
            cut,
            tail,
            node,
            number,
        } => {
            let f = &cx.listed[fk];
            let (m, _) = cx.ns(node);
            let nodes = number_nodes(&number).map_err(|e| ("bad_range", e.to_string()))?;
            let mut xml = omml_write::fragment(
                &nodes,
                &Ns {
                    m: &m,
                    w: cx.w,
                    declare_m: false,
                },
            );
            if let Some((n, reset, name)) = seq {
                xml = omml_write::seq_xml(&m, cx.w, n, *reset, name);
            }
            let old = &cx.src[tail.0..tail.1];
            if old.contains(":bookmark") {
                let marks: Vec<_> = node
                    .descendants()
                    .filter(|c| {
                        c.range().start >= tail.0
                            && c.range().end <= tail.1
                            && (is_w(c, "bookmarkStart") || is_w(c, "bookmarkEnd"))
                    })
                    .collect();
                let runs: Vec<_> = node
                    .descendants()
                    .filter(|c| {
                        c.range().start >= tail.0
                            && c.range().end <= tail.1
                            && (is_m(c, "r") || is_w(c, "r"))
                    })
                    .collect();
                let mut inserts = Vec::new();
                for b in marks {
                    let pos = runs.partition_point(|r| r.range().end <= b.range().start);
                    let at = if pos == 0 {
                        0
                    } else if pos == runs.len() {
                        xml.len()
                    } else if seq.is_some() && pos == 1 && is_w(&b, "bookmarkStart") {
                        xml.find(&format!("</{m}:r>"))
                            .ok_or_else(|| na("编号开头不明".into()))?
                            + m.len()
                            + 5
                    } else if seq.is_some() && pos + 1 == runs.len() && is_w(&b, "bookmarkEnd") {
                        xml.rfind(&format!("<{m}:r>"))
                            .ok_or_else(|| na("编号结尾不明".into()))?
                    } else {
                        return Err(na("编号带局部书签，不能安全改范围".into()));
                    };
                    inserts.push((at, &cx.src[b.range()]));
                }
                for (at, raw) in inserts.into_iter().rev() {
                    xml.insert_str(at, raw);
                }
            }
            let mut trial = ex.clone();
            cx.swap(&mut trial, &cx.src[tail.0..tail.1], &xml)
                .map_err(na)?;
            *ex = trial;
            if cut.0 < cut.1 {
                batch.push(cx.main, k, cut, String::new());
            }
            batch.push(cx.main, k, tail, xml);
            // 读回来该是：原来的 LaTeX 换掉 \tag
            let new_tag = compile_numbered("x", &number)
                .ok()
                .and_then(|w| tag_src(&w.latex).map(str::to_string))
                .ok_or_else(|| ("bad_range", format!("编号{number}写不成公式里的编号")))?;
            let latex = match tag_src(&f.latex) {
                Some(old) => f.latex.replacen(old, &new_tag, 1),
                None => return Err(na("原来的编号找不到".into())),
            };
            Ok(Emitted {
                done: MathDone {
                    op: k,
                    what: "number",
                    label: format!("公式 {}（{}）", f.index, f.label),
                    display: f.display,
                    latex: latex.clone(),
                    number: Some(number.clone()),
                },
                effect: Effect::Retagged {
                    k: fk,
                    toks: toks(&latex),
                    number,
                },
            })
        }
        Planned::Number {
            k: fk,
            qi,
            range,
            number,
        } => {
            let f = &cx.listed[fk];
            let q = cx.ps[qi];
            let a = Analyzed::of(cx.src, q);
            // 编号的字可能分在几个 w:t 里：新编号写进第一个，后面几个里属于编号的字去掉
            let mut by_node: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
            for c in range.0..range.1 {
                if let Slot::Text(n, off) = a.slots[c] {
                    let e = by_node.entry(n).or_insert((off, off + 1));
                    e.0 = e.0.min(off);
                    e.1 = e.1.max(off + 1);
                }
            }
            let first = *by_node
                .keys()
                .next()
                .ok_or_else(|| na("编号找不到".into()))?;
            for (n, (from, to)) in &by_node {
                let nd = &a.nodes[*n];
                let raw = &cx.src[nd.content.0..nd.content.1];
                if raw.contains('<') {
                    return Err(na("编号的字写法少见（CDATA），请用户在 Word 里改".into()));
                }
                let (Some(b0), Some(b1)) = (byte_of_char(raw, *from), byte_of_char(raw, *to))
                else {
                    return Err(na("编号的字和原文对不上".into()));
                };
                let put = if *n == first {
                    patch::esc(&number)
                } else {
                    String::new()
                };
                let text = format!("{}{put}{}", &raw[..b0], &raw[b1..]);
                batch.push(cx.main, k, nd.content, text.clone());
                // 剩下的字两头是空格：w:t 要留空格
                if text.trim() != text
                    && let Some(tag) = patch::keep_space(&cx.src[nd.tag.0..nd.tag.1])
                {
                    batch.push(cx.main, k, nd.tag, tag);
                }
            }
            let mut plain: Vec<char> = a.plain.clone();
            plain.splice(range.0..range.1, number.chars());
            ex.text
                .insert(qi + 1, Some(plain.into_iter().collect::<String>()));
            Ok(Emitted {
                done: MathDone {
                    op: k,
                    what: "number",
                    label: format!("公式 {}（{}）", f.index, f.label),
                    display: f.display,
                    latex: f.latex.clone(),
                    number: Some(number.clone()),
                },
                effect: Effect::Renumbered { k: fk, number },
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_go_on() {
        assert_eq!(next_number("（3.5）", 0).as_deref(), Some("（3.6）"));
        assert_eq!(next_number("(2-9)", 0).as_deref(), Some("(2-10)"));
        assert_eq!(next_number("（式 4.1）", 0).as_deref(), Some("（式 4.2）"));
        assert_eq!(next_number("(12)", 2).as_deref(), Some("(13)"));
        assert_eq!(next_number("（3.5）", 1).as_deref(), Some("（4.1）"));
        assert_eq!(next_number("(2-9)", 2).as_deref(), Some("(4-1)"));
        assert_eq!(next_number("(A.3)", 0).as_deref(), Some("(A.4)"));
        assert_eq!(next_number("(A.3)", 1), None);
        assert_eq!(next_number("(3.2a)", 0), None);
        // 数字大到加不动：照不出来，不绕回 0
        assert_eq!(next_number("(18446744073709551615)", 0), None);
        assert_eq!(next_number("(18446744073709551615.3)", 2), None);
    }

    #[test]
    fn finds_the_nth() {
        let hay: Vec<char> = "其中 x 和 x 都是".chars().collect();
        assert_eq!(find_nth(&hay, "x", 1), Ok(3));
        assert_eq!(find_nth(&hay, "x", 2), Ok(7));
        assert_eq!(find_nth(&hay, "x", 3), Err(2));
        assert_eq!(find_nth(&hay, "y", 1), Err(0));
    }

    #[test]
    fn required_fields() {
        assert!(check(&[]).is_err());
        assert!(check(&[MathOp::display(3, "设", "x", Some("auto"))]).is_ok());
        assert!(check(&[MathOp::inline(3, "设", "x", Some("其中"))]).is_ok());
        let mut bad = MathOp::inline(3, "设", "x", None);
        bad.number = Some("（1）".into());
        assert!(check(&[bad]).unwrap_err().contains("行内公式"));
        assert!(
            check(&[MathOp::replace(1, "", "x")])
                .unwrap_err()
                .contains("was")
        );
        assert!(check(&[MathOp::renumber(1, "x", "auto")]).is_err());
        assert_eq!(bare("$$ x^2 $$"), "x^2");
        assert_eq!(bare("$x$"), "x");
        assert_eq!(bare(r"\[ a=b \]"), "a=b");
        assert_eq!(bare(r"\(a\)"), "a");
        assert!(check(&[MathOp::display(3, "设", "$$", None)]).is_err());
        assert_eq!(number_key("（1.12）"), "(1.12)");
        assert_ne!(number_key("（1.12）"), number_key("（11.2）"));
        assert_eq!(tag_src(r"a=b \tag{1.3}"), Some(r"\tag{1.3}"));
        assert_eq!(tag_src(r"a=b \tag*{式 {1}}"), Some(r"\tag*{式 {1}}"));
    }
}
