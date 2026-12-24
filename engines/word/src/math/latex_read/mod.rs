//! LaTeX → 树（设计稿 §12.2）：`latex_write` 的镜子，它写得出的每种写法都读回同样的记号；另认论文常见的写法。
//!
//! - 字母、数字、标点一个字一样东西（上下标只挂前一样），最后同样式的连成一串（和 `omml_read` 一样）；`-` 写成
//!   U+2212，`'` 写成撇号 U+2032，`~` 是不断行的空格。汉字这类写成正文字。
//! - 函数名 `\sin`：后面跟 `{…}` 的是函数（`m:func`）；没跟花括号的取下一样东西当自变量（一个带上下标的字、分数、
//!   根号、`\left…\right`、一对圆括号、另一个函数……，`\sin x` 是 `\sin{x}`）；后面什么都没有、或是关系符号、
//!   运算符、标点、右括号时，带上下标的自变量是空的，光秃秃的是正体字。`\lim`、`\max` 这类带下标的是下限
//!   （`\lim_{x \to 0}`），光秃秃的是正体字，不取自变量。
//! - 大型运算符的作用对象：后面是 `{…}` 就是它；不然一律贪心，一直取到关系符号、加减号、逗号分号、`\quad`、
//!   正文字、`\\`、`&`、右括号 / `\right` 或这一层的末尾（`\int_0^1 f(x)\,dx` 装 `f(x)\,dx`；细空白不截断）；
//!   什么都没有是空的。`latex_write` 只在作用对象是一样东西、后面又正好截断时不加花括号，读回来一样。
//! - `{}_{a}^{b}x`（上下都有）是左上下标；用户写的 `{…}/…`、`…/{…}` 是线性分数，别的 `/`（包括字体命令后面的）
//!   是普通字。
//! - `\tag{X}`：整个公式写成一行方程组，行末接 `#(X)`（Word 自己编号的写法，`latex_write::split_tag` 反过来）；
//!   `\tag*{X}` 接 `#` 和正文字 X。`aligned` 这类环境里的 `\tag` 跟着那一行。
//!   几行各带编号时 `latex_write` 写成「行 `\qquad` `\left(X\right)`」（全角括号、带「式」的写成 `\text{…}`）：
//!   是编号的样子（`equations::number_re`）才当编号读回来。编号那一截也不能有 `\&`、`\#`。
//! - `gathered`、`gather` 是整个公式时写成几行（换行），套在别的东西里时写成方程组；`\\` 只能在最外层（换行）
//!   和认行的环境里，`\\[2pt]` 这种方括号里是长度的才当行距去掉。
//! - 会写成方程组（`m:eqArr`）的行里，Word 把 `&` 当对齐点、`#` 后面当编号，`\&`、`\#` 写不成，报错。
//! - 不认的不猜：不认的命令、环境、字，括号不配对，空的必填参数，都报 [`LatexError`]，`at` 指到那个命令或字。
//! - 防爆栈：嵌套超过 [`MAX_DEPTH`] 层、输入超过 [`MAX_CHARS`] 个字都报错（App 在 2 MB 栈的线程里调）。

use std::fmt;

mod commands;
mod env;

pub(crate) use env::amp_gap;

use super::ast::{ColJc, FracKind, Node, Prose, Row, Style, Weight};
use super::symbols::{self, Font};

/// LaTeX 读不成树
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LatexError {
    /// 出错处在输入里是第几个字（Unicode 字符，从 0 起）
    pub at: usize,
    /// 一句中文
    pub what: String,
}

impl fmt::Display for LatexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "第 {} 个字：{}", self.at + 1, self.what)
    }
}

impl std::error::Error for LatexError {}

type Res<T> = std::result::Result<T, LatexError>;

/// 嵌套层数的上限（花括号、命令的参数各算一层）：在 2 MB 栈的线程里，debug 构建解析、写 OMML、读回都不溢出
pub const MAX_DEPTH: usize = 100;

/// 输入的字数上限
pub const MAX_CHARS: usize = 20_000;

fn err<T>(at: usize, what: impl Into<String>) -> Res<T> {
    Err(LatexError {
        at,
        what: what.into(),
    })
}

/// 读一个公式；两头的 `$…$`、`$$…$$`、`\(…\)`、`\[…\]` 去掉
pub fn parse(latex: &str) -> Res<Row> {
    let cs: Vec<char> = latex.chars().collect();
    if cs.len() > MAX_CHARS {
        return err(
            MAX_CHARS,
            format!("公式太长：超过 {MAX_CHARS} 个字，拆成几个再写"),
        );
    }
    let (start, end) = shell(&cs)?;
    let mut p = Parser {
        cs,
        pos: start,
        end,
        style: None,
        tag: None,
        stops: Stops::default(),
        depth: 0,
        rows: 0,
        escapes: Vec::new(),
    };
    p.top(start)
}

/// 去掉两头的空白和数学外壳：交回里面的起止
fn shell(cs: &[char]) -> Res<(usize, usize)> {
    let (mut s, mut e) = (0, cs.len());
    while s < e && cs[s].is_whitespace() {
        s += 1;
    }
    while e > s && cs[e - 1].is_whitespace() {
        e -= 1;
    }
    let t = &cs[s..e];
    let starts = |p: &str| {
        let p: Vec<char> = p.chars().collect();
        t.len() >= p.len() && t[..p.len()] == p[..]
    };
    // 结尾是 p，且前面不是转义它的反斜杠（`\$`）
    let ends = |p: &str| {
        let p: Vec<char> = p.chars().collect();
        t.len() >= p.len()
            && t[t.len() - p.len()..] == p[..]
            && (p[0] == '\\' || t.len() == p.len() || t[t.len() - p.len() - 1] != '\\')
    };
    for (open, close) in [("$$", "$$"), (r"\[", r"\]"), (r"\(", r"\)"), ("$", "$")] {
        let (a, b) = (open.chars().count(), close.chars().count());
        if t.len() >= a + b && starts(open) && ends(close) {
            return Ok((s + a, e - b));
        }
    }
    if starts("$") {
        return err(s, "开头的 $ 没有配对的 $");
    }
    if ends("$") {
        return err(e - 1, "结尾的 $ 没有配对的 $");
    }
    Ok((s, e))
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    /// 命令名，不带反斜杠（`frac`、`,`、`\`）
    Cmd(String),
    Ch(char),
    Open,
    Close,
    Sup,
    Sub,
    Amp,
    Eof,
}

/// 一行在哪些记号处停
#[derive(Clone, Copy, Default)]
struct Stops {
    /// `\\` 结束这一行（环境里）
    rows: bool,
    /// `&` 结束这一格（矩阵）
    cells: bool,
    /// `&` 是对齐点，照字留着（aligned、cases）
    amp_char: bool,
    /// `]` 结束（`\sqrt[…]`）
    bracket: bool,
}

/// 一行停在哪
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Term {
    Eof,
    Close,
    End,
    Right,
    Middle,
    Amp,
    Newline,
    Bracket,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Plain,
    /// `{…}`：几样东西当一个底
    Group,
    /// 光秃秃的函数名：不和旁边同样式的字连成一串
    Sealed,
    /// `gathered` 环境（整个公式时写成几行）
    Gathered,
    /// `\qquad`：对齐的几行里，它后面只跟 `\left( … \right)` 的是编号（`latex_write` 几行各带编号的写法）
    Qquad,
    /// 对齐的几行里的 `&`（对齐点）
    Align,
    /// 字体命令读出的几样：和花括号一样摊开，但后面的 `/` 不算线性分数
    Styled,
}

/// 一行里的一样东西（花括号里的是几样）
struct Item {
    nodes: Vec<Node>,
    kind: Kind,
}

impl Item {
    fn plain(nodes: Vec<Node>) -> Item {
        Item {
            nodes,
            kind: Kind::Plain,
        }
    }
}

/// 一个记号读成的东西，后面的上下标还没接
enum Prim {
    Nodes {
        nodes: Vec<Node>,
        kind: Kind,
    },
    /// 函数名；`limits`：带下标时是下限（`\lim_{…}`）
    Name {
        name: String,
        limits: bool,
    },
    /// 大型运算符
    Nary(char),
    /// `\overbrace`、`\underbrace`：后面的 `^`、`_` 是上限、下限
    Brace {
        node: Node,
        top: bool,
    },
    /// 不出东西的命令（`\displaystyle`、`\label{…}`、`\!`）
    Nothing,
}

impl Prim {
    fn one(node: Node) -> Prim {
        Prim::Nodes {
            nodes: vec![node],
            kind: Kind::Plain,
        }
    }
}

const PLAIN: Style = Style {
    font: Font::Roman,
    weight: Weight::Plain,
};

/// 带下标是下限的函数名（LaTeX 里 `\limits` 的那些）
pub(crate) const LIMITS: &[&str] = &[
    "lim", "liminf", "limsup", "max", "min", "sup", "inf", "det", "gcd", "Pr",
];

/// 大型运算符的作用对象到这些字为止：关系、加减、逗号
pub(crate) const REL: &str =
    "=<>+-−,;±∓≤≥≠≈≡∼≃≅∝≪≫≺≻⪯⪰⊂⊃⊆⊇⊊⊋∈∉∋∣⊢⊨≐≜≔≮≯≰≱⩽⩾≲≳≍→←↔⇒⇐⇔↦⟶⟵⟷⟹⟸⟺↪⇌∌⊄⊅⊈⊉≢≁≄≇≉∤∦⊀⊁⊬⊭↚↛↮⇍⇏⇎";

/// `\big` 一族：只当普通括号
const BIGS: &[&str] = &[
    "big", "Big", "bigg", "Bigg", "bigl", "Bigl", "biggl", "Biggl", "bigr", "Bigr", "biggr",
    "Biggr", "bigm", "Bigm", "biggm", "Biggm",
];

/// 不出东西的命令
const IGNORED: &[&str] = &[
    "displaystyle",
    "textstyle",
    "scriptstyle",
    "scriptscriptstyle",
    "nonumber",
    "notag",
    "limits",
    "nolimits",
    "!",
    "negthinspace",
    "negmedspace",
    "negthickspace",
    "allowbreak",
];

pub(super) fn is_cjk_punct(c: char) -> bool {
    matches!(c, '\u{3000}'..='\u{303F}' | '\u{FF00}'..='\u{FFEF}' | '\u{2018}'..='\u{201F}')
}

/// 字体命令的样式
fn font_style(name: &str) -> Option<Style> {
    let (font, weight) = match name {
        "mathrm" | "mathup" => (Font::Roman, Weight::Plain),
        "mathbf" => (Font::Roman, Weight::Bold),
        "mathit" | "mathnormal" => (Font::Roman, Weight::Italic),
        "boldsymbol" | "bm" => (Font::Roman, Weight::BoldItalic),
        "mathbb" | "mathbbm" => (Font::DoubleStruck, Weight::Plain),
        "mathcal" | "mathscr" => (Font::Script, Weight::Plain),
        "mathfrak" => (Font::Fraktur, Weight::Plain),
        "mathsf" => (Font::SansSerif, Weight::Plain),
        "mathtt" => (Font::Monospace, Weight::Plain),
        _ => return None,
    };
    Some(Style { font, weight })
}

/// `\left` 后面的括号写法 → 字（`.` 是 None）
fn delim_of(tok: &Tok) -> Option<Option<char>> {
    match tok {
        Tok::Ch('.') => Some(None),
        Tok::Ch('<') => Some(Some('⟨')),
        Tok::Ch('>') => Some(Some('⟩')),
        Tok::Ch(c) => symbols::delim_char(&c.to_string()).map(Some),
        Tok::Cmd(n) => match n.as_str() {
            "lvert" | "rvert" => Some(Some('|')),
            "lVert" | "rVert" => Some(Some('‖')),
            n => symbols::delim_char(&format!("\\{n}")).map(Some),
        },
        _ => None,
    }
}

fn tok_text(tok: &Tok) -> String {
    match tok {
        Tok::Cmd(n) => format!("\\{n}"),
        Tok::Ch(c) => c.to_string(),
        Tok::Open => "{".into(),
        Tok::Close => "}".into(),
        Tok::Sup => "^".into(),
        Tok::Sub => "_".into(),
        Tok::Amp => "&".into(),
        Tok::Eof => "结尾".into(),
    }
}

/// 加一串普通字：和前一串样式一样就接上（「lim」拆成几个 run 也认得出函数名）
pub(super) fn push_run(out: &mut Row, text: String, style: Style) {
    if let Some(Node::Run { text: t, style: s }) = out.last_mut()
        && *s == style
    {
        t.push_str(&text);
        return;
    }
    out.push(Node::Run { text, style });
}

/// 加一样东西：字和前面同样的字接上
fn push(out: &mut Row, n: Node) {
    match n {
        Node::Run { text, style } => push_run(out, text, style),
        Node::Text(t, p) => {
            if let Some(Node::Text(prev, q)) = out.last_mut()
                && *q == p
            {
                prev.push_str(&t);
            } else {
                out.push(Node::Text(t, p));
            }
        }
        n => out.push(n),
    }
}

/// 一行的几样东西 → 树：花括号摊开，同样式的字连成一串；光秃秃的函数名要是会和旁边的字连上，就放进不画框的组
fn finish(items: Vec<Item>) -> Row {
    let mut flat: Vec<(Node, bool)> = Vec::new();
    for it in items {
        let sealed = it.kind == Kind::Sealed;
        for n in it.nodes {
            flat.push((n, sealed));
        }
    }
    let style_at = |j: usize| match flat.get(j) {
        Some((Node::Run { style, .. }, _)) => Some(*style),
        _ => None,
    };
    let mut out: Row = Vec::new();
    for (i, (node, sealed)) in flat.iter().enumerate() {
        let node = node.clone();
        if *sealed && let Node::Run { style, .. } = &node {
            let clash =
                (i > 0 && style_at(i - 1) == Some(*style)) || style_at(i + 1) == Some(*style);
            out.push(if clash {
                Node::Bundle(vec![node])
            } else {
                node
            });
            continue;
        }
        push(&mut out, node);
    }
    out
}

/// 行末接编号：`#` 和编号（`(X)` 或正文字）
fn push_tag(row: &mut Row, tag: Vec<Node>) {
    push_run(row, "#".into(), Style::default());
    row.extend(tag);
}

struct Parser {
    cs: Vec<char>,
    pos: usize,
    end: usize,
    /// 字体命令里：普通字的样式
    style: Option<Style>,
    /// 读到还没放下的 `\tag`：编号那几样和它的位置
    tag: Option<(Vec<Node>, usize)>,
    stops: Stops,
    /// 现在套了几层（`primary`、花括号各算一层）
    depth: usize,
    /// 现在套了几层 `row`：最外层是 1
    rows: usize,
    /// 读到的 `\&`、`\#` 的位置（方程组的行里写不成，查出来时指到这里）
    escapes: Vec<usize>,
}

impl Parser {
    fn skip_space(&self, mut i: usize) -> usize {
        while i < self.end {
            let c = self.cs[i];
            if c.is_ascii_whitespace() {
                i += 1;
            } else if c == '%' {
                while i < self.end && self.cs[i] != '\n' {
                    i += 1;
                }
            } else {
                break;
            }
        }
        i
    }

    /// 下一个记号：(记号, 位置, 读完后的位置)；不挪 `pos`
    fn lex(&self) -> Res<(Tok, usize, usize)> {
        let i = self.skip_space(self.pos);
        if i >= self.end {
            return Ok((Tok::Eof, self.end, self.end));
        }
        let c = self.cs[i];
        Ok(match c {
            '\\' => {
                let mut j = i + 1;
                if j >= self.end {
                    return err(i, "末尾多了一个反斜杠");
                }
                if self.cs[j].is_ascii_alphabetic() {
                    while j < self.end && self.cs[j].is_ascii_alphabetic() {
                        j += 1;
                    }
                } else {
                    j += 1;
                }
                (Tok::Cmd(self.cs[i + 1..j].iter().collect()), i, j)
            }
            '{' => (Tok::Open, i, i + 1),
            '}' => (Tok::Close, i, i + 1),
            '^' => (Tok::Sup, i, i + 1),
            '_' => (Tok::Sub, i, i + 1),
            '&' => (Tok::Amp, i, i + 1),
            c => (Tok::Ch(c), i, i + 1),
        })
    }

    /// 下一个记号是 `tok` 就读掉
    fn eat(&mut self, tok: &Tok) -> Res<bool> {
        let (t, _, next) = self.lex()?;
        if t == *tok {
            self.pos = next;
            return Ok(true);
        }
        Ok(false)
    }

    fn run(&self, c: char) -> Node {
        Node::Run {
            text: c.to_string(),
            style: self.style.unwrap_or_default(),
        }
    }

    fn top(&mut self, start: usize) -> Res<Row> {
        let (items, term, at) = self.row(Stops::default())?;
        match term {
            Term::Eof => {}
            Term::Close => return err(at, "多了右花括号"),
            Term::End => return err(at, "多了 \\end（前面没有配对的 \\begin）"),
            Term::Right => return err(at, "\\right 没有配对的 \\left"),
            Term::Middle => return err(at, "\\middle 不在 \\left … \\right 里"),
            _ => return err(at, "这里多了东西"),
        }
        let real: Vec<&Item> = items.iter().filter(|i| !i.nodes.is_empty()).collect();
        let mut row = match real.as_slice() {
            [
                Item {
                    nodes,
                    kind: Kind::Gathered,
                },
            ] => match nodes.as_slice() {
                [Node::Lines { rows }] => {
                    let mut out = Vec::new();
                    for (i, r) in rows.iter().enumerate() {
                        if i > 0 {
                            out.push(Node::Break);
                        }
                        out.extend(r.iter().cloned());
                    }
                    out
                }
                _ => finish(items),
            },
            _ => finish(items),
        };
        if let Some((tag, tag_at)) = self.tag.take() {
            // 带编号的整式写成一行方程组：`\&`、`\#` 写不成，编号那一截也是
            if !matches!(row.as_slice(), [Node::Lines { rows }] if rows.len() == 1) {
                self.no_marks(&row, 0)?;
            }
            self.tag_marks(&tag, tag_at)?;
            row = match row.as_slice() {
                [Node::Lines { rows }] if rows.len() == 1 => {
                    let mut r = rows[0].clone();
                    push_tag(&mut r, tag);
                    vec![Node::Lines { rows: vec![r] }]
                }
                _ => {
                    let mut r = row;
                    push_tag(&mut r, tag);
                    vec![Node::Lines { rows: vec![r] }]
                }
            };
        }
        if row.is_empty() {
            return err(start, "公式是空的");
        }
        Ok(row)
    }

    /// 读一行，到 `stops` 说的记号或这一层的末尾为止：交回几样东西、停在哪、停处的位置
    fn row(&mut self, stops: Stops) -> Res<(Vec<Item>, Term, usize)> {
        let saved = std::mem::replace(&mut self.stops, stops);
        self.rows += 1;
        let r = self.row_inner();
        self.rows -= 1;
        self.stops = saved;
        r
    }

    /// 进一层；太深报错
    fn enter(&mut self, at: usize) -> Res<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return err(at, format!("嵌套太深：超过 {MAX_DEPTH} 层"));
        }
        Ok(())
    }

    /// 进一层读 `f`。除了 `primary`、花括号，这几条也各算一层：函数名的自变量、大型运算符的作用对象（里面又是
    /// `item`）；环境、`\left`、`\sqrt[…]`（每层用的栈是花括号的两倍多，debug 构建一层二十几 KB，多算一层，
    /// 套到上限也在 2 MB 栈里）
    fn deeper<T>(&mut self, at: usize, f: impl FnOnce(&mut Parser) -> Res<T>) -> Res<T> {
        self.enter(at)?;
        let r = f(self);
        self.depth -= 1;
        r
    }

    fn row_inner(&mut self) -> Res<(Vec<Item>, Term, usize)> {
        let mut items: Vec<Item> = Vec::new();
        loop {
            let (tok, at, next) = self.lex()?;
            let stops = self.stops;
            match &tok {
                Tok::Eof => return Ok((items, Term::Eof, at)),
                Tok::Close => return Ok((items, Term::Close, at)),
                Tok::Amp if stops.cells => {
                    self.pos = next;
                    return Ok((items, Term::Amp, at));
                }
                Tok::Amp if stops.amp_char => {
                    self.pos = next;
                    items.push(Item {
                        nodes: vec![Node::Run {
                            text: "&".into(),
                            style: Style::default(),
                        }],
                        kind: Kind::Align,
                    });
                }
                Tok::Amp => return err(at, "& 只能用在矩阵、对齐的环境里"),
                Tok::Ch(']') if stops.bracket => {
                    self.pos = next;
                    return Ok((items, Term::Bracket, at));
                }
                Tok::Ch('/') if self.linear(&items, next)? => {
                    self.pos = next;
                    let num = items.pop().map(|i| finish(vec![i])).unwrap_or_default();
                    let (t, _, _) = self.lex()?;
                    if matches!(t, Tok::Eof | Tok::Close | Tok::Amp) {
                        return err(at, "/ 后面缺分母");
                    }
                    let den = self.item()?;
                    items.push(Item::plain(vec![Node::Frac {
                        kind: FracKind::Linear,
                        num,
                        den: finish(vec![den]),
                    }]));
                }
                Tok::Cmd(c) => match c.as_str() {
                    "\\" => {
                        self.pos = next;
                        self.skip_newline_arg()?;
                        if stops.rows {
                            return Ok((items, Term::Newline, at));
                        }
                        if self.rows != 1 {
                            return err(
                                at,
                                "这里不能换行：\\\\ 只能用在公式最外层和 aligned、cases、gathered 这类环境里",
                            );
                        }
                        items.push(Item::plain(vec![Node::Break]));
                    }
                    "end" => return Ok((items, Term::End, at)),
                    "right" => return Ok((items, Term::Right, at)),
                    "middle" => return Ok((items, Term::Middle, at)),
                    "tag" => {
                        self.pos = next;
                        self.read_tag(at)?;
                    }
                    "hline" if stops.cells => self.pos = next,
                    _ => {
                        let it = self.item()?;
                        items.push(it);
                    }
                },
                _ => {
                    let it = self.item()?;
                    items.push(it);
                }
            }
        }
    }

    /// `/` 是线性分数：前一样是用户写的花括号，或后面跟花括号
    fn linear(&mut self, items: &[Item], next: usize) -> Res<bool> {
        let Some(last) = items.last() else {
            return Ok(false);
        };
        if last.kind == Kind::Group {
            return Ok(true);
        }
        let saved = self.pos;
        self.pos = next;
        let (t, _, _) = self.lex()?;
        self.pos = saved;
        Ok(t == Tok::Open)
    }

    /// `\\` 后面的 `*`、`[2pt]` 读掉；方括号里不是长度的是内容，留着
    fn skip_newline_arg(&mut self) -> Res<()> {
        self.eat(&Tok::Ch('*'))?;
        let (t, _, next) = self.lex()?;
        if t == Tok::Ch('[') {
            let mut j = next;
            while j < self.end && self.cs[j] != ']' {
                j += 1;
            }
            if j < self.end && is_length(&self.cs[next..j].iter().collect::<String>()) {
                self.pos = j + 1;
            }
        }
        Ok(())
    }

    /// `\tag*{…}` 里有命令（转义正文字的除外）或上下标：照公式读
    fn tag_is_math(&self) -> Res<bool> {
        let (tok, _, next) = self.lex()?;
        if tok != Tok::Open {
            return Ok(false);
        }
        let (mut j, mut depth) = (next, 1);
        while j < self.end && depth > 0 {
            match self.cs[j] {
                '{' => depth += 1,
                '}' => depth -= 1,
                '^' | '_' => return Ok(true),
                '\\' => {
                    let mut k = j + 1;
                    while k < self.end && self.cs[k].is_ascii_alphabetic() {
                        k += 1;
                    }
                    let word: String = self.cs[j + 1..k].iter().collect();
                    if !word.is_empty()
                        && !matches!(
                            word.as_str(),
                            "textbackslash" | "textasciitilde" | "textasciicircum"
                        )
                    {
                        return Ok(true);
                    }
                    // 命令名读过了；`\_`、`\^` 这类转义跳过后面那个字
                    j = if word.is_empty() { j + 1 } else { k - 1 };
                }
                _ => {}
            }
            j += 1;
        }
        Ok(false)
    }

    /// `\tag{X}`、`\tag*{X}`：先记下，整行读完再接到行末
    fn read_tag(&mut self, at: usize) -> Res<()> {
        if self.tag.is_some() {
            return err(at, "\\tag 只能有一个");
        }
        let nodes = if self.eat(&Tok::Ch('*'))? {
            // 照字写的编号是正文字；带命令、上下标的（`latex_write` 写编号里的公式）照公式读
            if self.tag_is_math()? {
                self.required(at, "\\tag*")?
            } else {
                let text = self.text_arg(at, "\\tag*")?;
                if text.trim().is_empty() {
                    return err(at, "\\tag* 的参数是空的");
                }
                vec![Node::Text(text, Prose::default())]
            }
        } else {
            let row = self.required(at, "\\tag")?;
            vec![Node::Delim {
                open: Some('('),
                close: Some(')'),
                sep: '|',
                items: vec![row],
            }]
        };
        self.tag = Some((nodes, at));
        Ok(())
    }

    /// 一样东西连同后面的上下标
    fn item(&mut self) -> Res<Item> {
        let (tok, at, _) = self.lex()?;
        let prim = match tok {
            Tok::Sup | Tok::Sub => Prim::Nodes {
                nodes: Vec::new(),
                kind: Kind::Plain,
            },
            _ => self.primary()?,
        };
        match prim {
            Prim::Nothing => Ok(Item::plain(Vec::new())),
            // 作用对象、自变量里又是 `item`（`\sin\sin…`、`\int\int…`）：各算一层
            Prim::Nary(op) => self.deeper(at, |p| p.nary(op)),
            Prim::Name { name, limits } => self.deeper(at, |p| p.name(name, limits)),
            Prim::Brace { node, top } => {
                let (sub, sup) = self.scripts()?;
                Ok(Item::plain(vec![match (sub, sup) {
                    (None, None) => node,
                    (None, Some(lim)) if top => Node::Over {
                        body: vec![node],
                        lim,
                    },
                    (Some(lim), None) if !top => Node::Under {
                        body: vec![node],
                        lim,
                    },
                    (sub, sup) => Node::Scripts {
                        base: vec![node],
                        sub,
                        sup,
                    },
                }]))
            }
            Prim::Nodes { nodes, kind } => {
                let (sub, sup) = self.scripts()?;
                if sub.is_none() && sup.is_none() {
                    return Ok(Item { nodes, kind });
                }
                if kind == Kind::Group
                    && nodes.is_empty()
                    && let (Some(sub), Some(sup)) = (&sub, &sup)
                    && self.pre_base_next()?
                    && let Prim::Nodes { nodes: base, .. } = self.primary()?
                {
                    return Ok(Item::plain(vec![Node::Pre {
                        sub: sub.clone(),
                        sup: sup.clone(),
                        base,
                    }]));
                }
                Ok(Item::plain(vec![Node::Scripts {
                    base: nodes,
                    sub,
                    sup,
                }]))
            }
        }
    }

    /// `{}_{a}^{b}` 后面是一样能当底的东西（字母、数字、符号、花括号）
    fn pre_base_next(&self) -> Res<bool> {
        let (t, _, _) = self.lex()?;
        Ok(match t {
            Tok::Ch(c) => c.is_alphanumeric(),
            Tok::Open => true,
            Tok::Cmd(n) => {
                symbols::char_of(&format!("\\{n}")).is_some()
                    && symbols::nary_char(&format!("\\{n}")).is_none()
            }
            _ => false,
        })
    }

    /// 后面的 `^`、`_`（顺序不限，各一个）
    fn scripts(&mut self) -> Res<(Option<Row>, Option<Row>)> {
        let (mut sub, mut sup) = (None, None);
        loop {
            let (tok, at, next) = self.lex()?;
            match tok {
                Tok::Sup => {
                    self.pos = next;
                    if sup.is_some() {
                        return err(at, "重复的上标：一样东西只能有一个 ^");
                    }
                    sup = Some(self.required(at, "^")?);
                }
                Tok::Sub => {
                    self.pos = next;
                    if sub.is_some() {
                        return err(at, "重复的下标：一样东西只能有一个 _");
                    }
                    sub = Some(self.required(at, "_")?);
                }
                _ => break,
            }
        }
        Ok((sub, sup))
    }

    /// 必填的参数，不能是空的
    fn required(&mut self, at: usize, cmd: &str) -> Res<Row> {
        let row = self.arg(at, cmd)?;
        if row.is_empty() {
            return err(at, format!("{cmd} 的参数是空的"));
        }
        Ok(row)
    }

    /// 一个参数：`{…}` 或一个记号（`x^2`、`\frac12`、`\hat\alpha`）
    fn arg(&mut self, at: usize, cmd: &str) -> Res<Row> {
        let (tok, tat, next) = self.lex()?;
        match &tok {
            Tok::Open => {
                self.pos = next;
                self.group(tat)
            }
            Tok::Eof | Tok::Close | Tok::Amp | Tok::Sup | Tok::Sub => {
                err(at, format!("{cmd} 缺参数"))
            }
            Tok::Ch(']') if self.stops.bracket => err(at, format!("{cmd} 缺参数")),
            Tok::Cmd(c) if matches!(c.as_str(), "\\" | "end" | "right" | "middle" | "tag") => {
                err(at, format!("{cmd} 缺参数"))
            }
            _ => match self.primary()? {
                Prim::Nodes { nodes, .. } => Ok(nodes),
                Prim::Brace { node, .. } => Ok(vec![node]),
                Prim::Name { name, .. } => Ok(vec![Node::Run {
                    text: name,
                    style: PLAIN,
                }]),
                Prim::Nary(op) => Ok(vec![Node::Nary {
                    op,
                    sub: None,
                    sup: None,
                    under_over: !is_integral(op),
                    body: Vec::new(),
                }]),
                Prim::Nothing => err(at, format!("{cmd} 缺参数")),
            },
        }
    }

    /// `{` 读过了：读到配对的 `}`
    fn group(&mut self, open_at: usize) -> Res<Row> {
        self.enter(open_at)?;
        let r = self.group_inner(open_at);
        self.depth -= 1;
        r
    }

    fn group_inner(&mut self, open_at: usize) -> Res<Row> {
        let (items, term, at) = self.row(Stops::default())?;
        match term {
            Term::Close => {
                self.pos = at + 1;
                Ok(finish(items))
            }
            Term::Right => err(at, "\\right 没有配对的 \\left"),
            Term::Middle => err(at, "\\middle 不在 \\left … \\right 里"),
            _ => err(open_at, "缺右花括号（这个左花括号没配上）"),
        }
    }

    /// 读一个记号成东西（不接上下标）
    fn primary(&mut self) -> Res<Prim> {
        let (_, at, _) = self.lex()?;
        self.enter(at)?;
        let r = self.primary_inner();
        self.depth -= 1;
        r
    }

    fn primary_inner(&mut self) -> Res<Prim> {
        let (tok, at, next) = self.lex()?;
        self.pos = next;
        match tok {
            Tok::Open => Ok(Prim::Nodes {
                nodes: self.group(at)?,
                kind: Kind::Group,
            }),
            Tok::Ch(c) => self.char_prim(c, at),
            Tok::Cmd(name) => self.command(&name, at),
            t => err(at, format!("这里不该是 {}", tok_text(&t))),
        }
    }

    /// 要写成方程组一行的 `row`：最外层的字里不能有 `&`、`#`（Word 当对齐点、编号）；`from`：这一行的 `\&`、`\#`
    /// 从 `escapes` 的第几个记起
    fn no_marks(&self, row: &[Node], from: usize) -> Res<()> {
        let bad = row.iter().any(
            |n| matches!(n, Node::Run { text, .. } | Node::Text(text, _) if text.contains(['&', '#'])),
        );
        if bad {
            let at = self.escapes.get(from).copied().unwrap_or(0);
            return err(
                at,
                "多行公式里写不了 & / #：Word 把方程组里的 & 当对齐点、# 当编号，改用文字（如 and、No.）",
            );
        }
        Ok(())
    }

    /// 编号那一截（`\tag{…}` 的括号里、`\tag*{…}`）也接在方程组那一行末尾：同样不能有 `&`、`#`
    fn tag_marks(&self, tag: &[Node], tag_at: usize) -> Res<()> {
        let mut flat: Row = Vec::new();
        for n in tag {
            match n {
                Node::Delim { items, .. } => flat.extend(items.iter().flatten().cloned()),
                n => flat.push(n.clone()),
            }
        }
        let from = self
            .escapes
            .iter()
            .position(|e| *e > tag_at)
            .unwrap_or(usize::MAX);
        self.no_marks(&flat, from).map_err(|mut e| {
            if from == usize::MAX {
                e.at = tag_at;
            }
            e
        })
    }

    fn char_prim(&mut self, c: char, at: usize) -> Res<Prim> {
        let node = match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' => self.run(c),
            '-' => self.run('−'),
            '\'' => self.run('′'),
            '~' => self.run('\u{00A0}'),
            '#' => return err(at, "不认的字 #（编号写 \\tag{…}）"),
            '$' => return err(at, "公式中间不能有 $"),
            c if c.is_ascii_graphic() => self.run(c),
            c if symbols::latex_of(c).is_some()
                || symbols::math_alnum(c).is_some()
                || symbols::space_latex(c).is_some() =>
            {
                self.run(c)
            }
            c if c.is_alphabetic() || is_cjk_punct(c) => {
                Node::Text(c.to_string(), Prose::default())
            }
            c => return err(at, format!("不认的字 {c}（U+{:04X}）", c as u32)),
        };
        Ok(Prim::one(node))
    }
}

/// 几行各带编号时 `latex_write` 写成「行 `\qquad` `\left(X\right)`」：反过来拆出编号
fn qquad_tag(items: &mut Vec<Item>) -> Option<Vec<Node>> {
    while items.last().is_some_and(|i| i.nodes.is_empty()) {
        items.pop();
    }
    let n = items.len();
    if n < 2 || items[n - 2].kind != Kind::Qquad {
        return None;
    }
    // 全角括号、带「式」的编号：`\qquad \text{（2）}`
    if let [Node::Text(s, p)] = items[n - 1].nodes.as_slice()
        && *p == Prose::default()
        && crate::equation_numbers::number_re().is_match(s.trim())
    {
        let tag = items.pop()?.nodes;
        items.pop();
        return Some(tag);
    }
    let [
        Node::Delim {
            open: Some('('),
            close: Some(')'),
            items: inner,
            ..
        },
    ] = items[n - 1].nodes.as_slice()
    else {
        return None;
    };
    let [inner] = inner.as_slice() else {
        return None;
    };
    // 括号里是编号的样子（数字、点、连字符，可带「式」）才是编号；`\qquad \left(x>0\right)` 是内容
    let mut text = String::new();
    for n in inner {
        match n {
            Node::Run { text: t, .. } | Node::Text(t, _) => text.push_str(t),
            _ => return None,
        }
    }
    let text = text.replace('−', "-");
    if !crate::equation_numbers::number_re().is_match(&format!("({text})")) {
        return None;
    }
    let tag = items.pop()?.nodes;
    items.pop();
    Some(tag)
}

/// `\\[…]` 的方括号里是不是长度（`2pt`、`-0.5em`、`.3ex`……）
fn is_length(s: &str) -> bool {
    let s = s.trim();
    let s = s.strip_prefix(['-', '+']).unwrap_or(s).trim_start();
    let num_len = s
        .char_indices()
        .take_while(|(_, c)| c.is_ascii_digit() || *c == '.')
        .last()
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0);
    let (num, unit) = s.split_at(num_len);
    num.chars().any(|c| c.is_ascii_digit())
        && num.chars().filter(|c| *c == '.').count() <= 1
        && matches!(
            unit.trim(),
            "pt" | "em" | "ex" | "mm" | "cm" | "in" | "bp" | "mu" | "pc" | "sp" | "dd" | "cc"
        )
}

/// XML 1.0 不许出现的字
fn xml_forbidden(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{8}' | '\u{B}' | '\u{C}' | '\u{E}'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}')
}

/// 积分一类：上下限默认在旁边
fn is_integral(op: char) -> bool {
    matches!(op, '∫'..='∳' | '⨌')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(t: &str) -> Node {
        Node::Run {
            text: t.into(),
            style: Style::default(),
        }
    }

    #[test]
    fn letters_merge_and_scripts_take_one() {
        let row = parse("xy^2").unwrap();
        assert_eq!(
            row,
            vec![
                run("x"),
                Node::Scripts {
                    base: vec![run("y")],
                    sub: None,
                    sup: Some(vec![run("2")]),
                }
            ]
        );
        assert_eq!(parse("$a-b$").unwrap(), vec![run("a−b")]);
    }

    #[test]
    fn shells_and_errors() {
        assert_eq!(parse(r"\[x\]").unwrap(), vec![run("x")]);
        assert_eq!(parse("  ").unwrap_err().what, "公式是空的");
        let e = parse(r"a+\foo").unwrap_err();
        assert_eq!((e.at, e.what.as_str()), (2, r"不认的命令 \foo"));
        let e = parse("$x").unwrap_err();
        assert_eq!(e.at, 0);
    }

    #[test]
    fn bare_names_do_not_merge() {
        // 函数名取下一样东西当自变量，套着的函数也是；`\max`、`\lim` 这类没带上下限时一样
        let row = parse(r"\max\min").unwrap();
        assert!(matches!(row.as_slice(), [Node::Func { .. }]), "{row:?}");
        let row = parse(r"\sin\cos x").unwrap();
        let [Node::Func { body, .. }] = row.as_slice() else {
            panic!("{row:?}")
        };
        assert!(matches!(body.as_slice(), [Node::Func { .. }]), "{row:?}");
        // 后面是关系符号：照旧是正体字
        assert!(matches!(parse(r"\sin=1").unwrap()[0], Node::Run { .. }));
    }
}
