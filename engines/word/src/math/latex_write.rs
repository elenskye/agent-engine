//! 树 → LaTeX（设计稿 §12.2）。写法的约定（`samples::math_cases` 照这个写期望，LaTeX → 树照这个认）：
//!
//! - 上下标、分数、根号的参数都带花括号：`x^{2}`、`\frac{a}{b}`、`\sqrt[n]{x}`；底是一样东西时不加括号，几样的加
//!   （`{x+y}^{2}`）。左上下标写成 `{}_{a}^{b}x`。
//! - 斜分数 `\sfrac{a}{b}`，线性分数 `a/b`，没有分数线的 `\genfrac{}{}{0pt}{}{a}{b}`（圆括号里的是 `\binom{a}{b}`）。
//! - 括号一律 `\left( … \right)`，一边不画是 `\left.`，中间的分隔符 `\middle|`；括号里只有矩阵（全居中）的写成
//!   `pmatrix`、`bmatrix`、`Bmatrix`、`vmatrix`、`Vmatrix`；只有左花括号加几行、每行值和条件之间已有空白（或逗号）
//!   的写成 `cases`，没有的写成 `\left\{\begin{aligned} … \end{aligned}\right.`（`cases` 读的时候会补空白）。
//! - 矩阵的列不是全居中的写成 `array`，列格式 `l c r`。
//! - 方程组、对齐的几行（`m:eqArr`）写成 `aligned`，行里的 `&` 照原样是对齐点。
//! - 大型运算符 `\sum_{i=1}^{n} x`（上下限在旁边还是上下不分）：作用对象是一样东西、后面又是读的时候会截断的
//!   （关系、加减、逗号、`\quad`、正文字、右括号、末尾）才不加花括号，不然加（读的时候作用对象一律贪心）；
//!   作用对象空、后面又不截断的写 `{}`（`\int_{0}^{1}{}f`）。
//! - 函数 `\sin{x}`（自变量总带花括号），LaTeX 没有的函数名写成 `\operatorname{…}`；`\lim_{x \to 0}`、`\max^{n}`；
//!   下限、上限的底不是函数名时写成 `\underset`、`\overset`。不在 `m:func` 里的正体函数名后面跟着读的时候会被当成
//!   自变量的东西时写成 `\mathrm{sin}`（`\sin x` 读的时候是函数）。
//! - 箭头上写字 `\xrightarrow{…}`、`\xleftarrow{…}`；粗、斜的正文字 `\textbf{…}`、`\textit{…}`。
//! - 字体：正体 `\mathrm`、粗体 `\mathbf`、粗斜体 `\boldsymbol`、`\mathbb`、`\mathcal`、`\mathfrak`、`\mathsf`、`\mathtt`；
//!   正文字、汉字 `\text{…}`；命令后面紧跟字母时空一格。
//! - 认不出的符号写成 `\text{符号}`（字留着）、认不出的元素写成 `\text{?}`，都记进 unsure。

use super::ast::{ColJc, FracKind, Node, Prose, Row, Style, Weight};
use super::latex_read::{REL, amp_gap, is_cjk_punct};
use super::symbols::{self, Font};

/// 一个公式写成 LaTeX；交回 LaTeX 和写的时候认不准的符号
pub fn latex(row: &Row) -> (String, Vec<String>) {
    let mut w = Writer::default();
    // 最外层有换行（不在方程组里）：分成几行套 gathered；只有换行的是空的
    let pieces: Vec<Row> = row
        .split(|n| *n == Node::Break)
        .filter(|p| !p.is_empty())
        .map(|p| p.to_vec())
        .collect();
    if row.contains(&Node::Break) {
        let body = pieces
            .iter()
            .map(|p| w.render(p).trim().to_string())
            .collect::<Vec<_>>()
            .join(r" \\ ");
        if pieces.len() > 1 {
            w.env("gathered", &body);
        } else {
            w.push(&body);
        }
    } else {
        w.row(row);
    }
    (w.out.trim().to_string(), w.unsure)
}

#[derive(Default)]
struct Writer {
    out: String,
    unsure: Vec<String>,
    /// 在 `aligned`、`cases` 的行里：`&` 是对齐点
    in_lines: bool,
    /// 正在写的这样东西后面是什么
    next: Follow,
    /// 这一行写完以后后面是什么（不画框的组里的一行接着外面）
    tail: Follow,
}

/// 一样东西后面接着的，读的时候会怎么样
#[derive(Clone, Copy)]
struct Follow {
    /// 大型运算符的作用对象到这里截断
    stops: bool,
    /// 函数名会把它当自变量
    takes: bool,
}

impl Default for Follow {
    /// 一行的末尾
    fn default() -> Follow {
        Follow {
            stops: true,
            takes: false,
        }
    }
}

/// `buf` 后面接 `s`：前面是命令（`\alpha`）、后面是字母时空一格
fn join(buf: &mut String, s: &str) {
    if s.starts_with(|c: char| c.is_ascii_alphabetic()) {
        let t = buf.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        if t.len() < buf.len() && t.ends_with('\\') && !t.ends_with("\\\\") {
            buf.push(' ');
        }
    }
    buf.push_str(s);
}

/// 和拉丁字母同形的希腊大写（LaTeX 没有 `\Alpha`）
fn latin_twin(c: char) -> Option<char> {
    Some(match c {
        'Α' => 'A',
        'Β' => 'B',
        'Ε' => 'E',
        'Ζ' => 'Z',
        'Η' => 'H',
        'Ι' => 'I',
        'Κ' => 'K',
        'Μ' => 'M',
        'Ν' => 'N',
        'Ο' => 'O',
        'Ρ' => 'P',
        'Τ' => 'T',
        'Χ' => 'X',
        'ο' => 'o',
        _ => return None,
    })
}

fn weight_of(bold: bool, italic: bool) -> Weight {
    match (bold, italic) {
        (true, true) => Weight::BoldItalic,
        (true, false) => Weight::Bold,
        (false, true) => Weight::Italic,
        (false, false) => Weight::Plain,
    }
}

/// 字母的字体命令（默认的斜体是 None）
fn letter_wrapper(font: Font, weight: Weight) -> Option<&'static str> {
    match font {
        Font::Roman => match weight {
            Weight::Italic => None,
            Weight::Plain => Some(r"\mathrm"),
            Weight::Bold => Some(r"\mathbf"),
            Weight::BoldItalic => Some(r"\boldsymbol"),
        },
        Font::Script => Some(r"\mathcal"),
        Font::Fraktur => Some(r"\mathfrak"),
        Font::DoubleStruck => Some(r"\mathbb"),
        Font::SansSerif => Some(r"\mathsf"),
        Font::Monospace => Some(r"\mathtt"),
    }
}

/// 数字的字体命令
fn digit_wrapper(font: Font, weight: Weight) -> Option<&'static str> {
    match font {
        Font::Roman | Font::Script | Font::Fraktur => {
            matches!(weight, Weight::Bold | Weight::BoldItalic).then_some(r"\mathbf")
        }
        f => letter_wrapper(f, weight),
    }
}

/// 正文字（`\text` 里）的转义
fn text_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' => out.push_str(r"\textbackslash{}"),
            '{' | '}' | '#' | '$' | '%' | '&' | '_' => {
                out.push('\\');
                out.push(c);
            }
            '^' => out.push_str(r"\^{}"),
            '~' => out.push_str(r"\~{}"),
            c => out.push(c),
        }
    }
    out
}

/// 一行在第一个 `#` 处分成公式和编号（`#` 后面空的不算编号）
fn split_tag(row: &Row) -> (Row, Option<Row>) {
    for (i, n) in row.iter().enumerate() {
        if let Node::Run { text, style } = n
            && let Some((a, b)) = text.split_once('#')
        {
            let mut head: Row = row[..i].to_vec();
            if !a.is_empty() {
                head.push(Node::Run {
                    text: a.to_string(),
                    style: *style,
                });
            }
            let mut tail: Row = Vec::new();
            if !b.trim().is_empty() {
                tail.push(Node::Run {
                    text: b.to_string(),
                    style: *style,
                });
            }
            tail.extend(row[i + 1..].iter().cloned());
            if tail.is_empty() {
                return (row.clone(), None);
            }
            return (head, Some(tail));
        }
    }
    (row.clone(), None)
}

/// 一行只有字（普通字、正文字、一对圆括号里的字）：交回连起来的字
fn plain_text(row: &Row) -> Option<String> {
    let mut out = String::new();
    for n in row {
        match n {
            Node::Run { text, .. } | Node::Text(text, _) => out.push_str(text),
            Node::Delim {
                open: Some('('),
                close: Some(')'),
                items,
                ..
            } if items.len() == 1 => {
                out.push('(');
                out.push_str(&plain_text(&items[0])?);
                out.push(')');
            }
            _ => return None,
        }
    }
    Some(out)
}

/// 一行是不是一样东西（做上下标的底、运算符的作用对象时不用加花括号）
fn is_atom(row: &Row) -> bool {
    match row.as_slice() {
        [Node::Run { text, .. }] => {
            text.chars()
                .filter(|c| !matches!(c, '\u{2061}'..='\u{2064}' | ' '))
                .count()
                == 1
        }
        [n] => matches!(
            n,
            Node::Text(..)
                | Node::Frac { .. }
                | Node::Root { .. }
                | Node::Delim { .. }
                | Node::Matrix { .. }
                | Node::Accent { .. }
                | Node::Bar { .. }
                | Node::Boxed(_)
                | Node::Phantom(_)
        ),
        _ => false,
    }
}

/// 一行只是一个函数名（`sin`、`lim`、`max`）：交回 LaTeX 命令；`strict`：只认 LaTeX 自带的
fn op_of(row: &Row, strict: bool) -> Option<String> {
    let [Node::Run { text, style }] = row.as_slice() else {
        return None;
    };
    let name = text.trim();
    if name.is_empty()
        || !name.chars().all(|c| c.is_ascii_alphabetic())
        || style.font != Font::Roman
    {
        return None;
    }
    if let Some(cmd) = symbols::operator_name(name) {
        return Some(cmd.to_string());
    }
    (!strict && (style.weight == Weight::Plain || name.len() > 1))
        .then(|| format!(r"\operatorname{{{name}}}"))
}

impl Writer {
    fn push(&mut self, s: &str) {
        join(&mut self.out, s);
    }

    /// 单独写一行（参数：分子、上下标、格子……），交回写出的；`&` 只在方程组每行的最外层是对齐点
    fn render(&mut self, row: &Row) -> String {
        self.render_in(row, false)
    }

    fn render_in(&mut self, row: &Row, lines: bool) -> String {
        let saved = std::mem::take(&mut self.out);
        let was = std::mem::replace(&mut self.in_lines, lines);
        let (next, tail) = (self.next, std::mem::take(&mut self.tail));
        self.row(row);
        (self.next, self.tail) = (next, tail);
        self.in_lines = was;
        std::mem::replace(&mut self.out, saved)
    }

    /// 后面接着 `n`：读的时候会怎么样（拿不准的当不截断、会被取走，写的时候多加花括号、写成 `\mathrm`，总读得回来）
    fn follow(&self, n: &Node) -> Follow {
        let unsure = Follow {
            stops: false,
            takes: true,
        };
        match n {
            // 不可见的字（函数应用 U+2061 这类、零宽空格）写出来是空的，读的时候看到的是它后面的字
            Node::Run { text, .. } => match text
                .chars()
                .find(|c| !matches!(c, ' ' | '\u{2061}'..='\u{2064}' | '\u{200B}'))
            {
                None => unsure,
                Some(c) => Follow {
                    stops: REL.contains(c)
                        || matches!(c, ')' | ']' | '\u{2003}')
                        || (c == '&' && self.in_lines),
                    takes: c.is_alphanumeric() || c == '(',
                },
            },
            Node::Text(..) | Node::Break | Node::Arrow { .. } => Follow {
                stops: true,
                takes: false,
            },
            Node::Bundle(b) => b.first().map_or(unsure, |x| self.follow(x)),
            _ => unsure,
        }
    }

    /// `{…}`
    fn braced(&mut self, row: &Row) -> String {
        format!("{{{}}}", self.render(row).trim())
    }

    /// 一样东西照写，几样的加花括号；空的是 `{}`
    fn atom(&mut self, row: &Row) -> String {
        if is_atom(row) {
            self.render(row).trim().to_string()
        } else {
            self.braced(row)
        }
    }

    fn row(&mut self, row: &Row) {
        let tail = self.tail;
        for (i, n) in row.iter().enumerate() {
            let next = row.get(i + 1).map_or(tail, |x| self.follow(x));
            if let Node::Bundle(body) = n {
                let saved = std::mem::replace(&mut self.tail, next);
                self.row(body);
                self.tail = saved;
            } else {
                self.next = next;
                self.node(n);
            }
        }
    }

    fn lines(&mut self, rows: &[Row]) -> String {
        rows.iter()
            .map(|r| self.render_in(r, true).trim().to_string())
            .collect::<Vec<_>>()
            .join(r" \\ ")
    }

    fn cells(&mut self, rows: &[Vec<Row>]) -> String {
        rows.iter()
            .map(|r| {
                r.iter()
                    .map(|c| self.render(c).trim().to_string())
                    .collect::<Vec<_>>()
                    .join(" & ")
            })
            .collect::<Vec<_>>()
            .join(r" \\ ")
    }

    fn env(&mut self, name: &str, body: &str) {
        self.push(&format!(r"\begin{{{name}}} {body} \end{{{name}}}"));
    }

    /// 函数名：`\sin`、`\lim_{x \to 0}`、`\sin^{2}`，别的照写
    fn name(&mut self, row: &Row) -> String {
        if let Some(op) = op_of(row, false) {
            return op;
        }
        if let [n] = row.as_slice() {
            match n {
                Node::Under { body, lim } if op_of(body, false).is_some() => {
                    let op = op_of(body, false).unwrap_or_default();
                    return format!("{op}_{}", self.braced(lim));
                }
                Node::Over { body, lim } if op_of(body, false).is_some() => {
                    let op = op_of(body, false).unwrap_or_default();
                    return format!("{op}^{}", self.braced(lim));
                }
                Node::Scripts { base, sub, sup } if op_of(base, false).is_some() => {
                    let mut s = op_of(base, false).unwrap_or_default();
                    if let Some(x) = sub {
                        s += &format!("_{}", self.braced(x));
                    }
                    if let Some(x) = sup {
                        s += &format!("^{}", self.braced(x));
                    }
                    return s;
                }
                _ => {}
            }
        }
        self.render(row).trim().to_string()
    }

    /// 一个括号字：`\left` / `\right` / `\middle` 后面的写法
    fn delim(&mut self, c: Option<char>) -> String {
        match c {
            None => ".".into(),
            Some(c) => match symbols::delim_latex(c) {
                Some(s) => s.to_string(),
                None => {
                    self.unsure.push(format!("括号 U+{:04X} {c}", c as u32));
                    ".".into()
                }
            },
        }
    }

    fn node(&mut self, n: &Node) {
        match n {
            Node::Run { text, style } => self.run(text, *style),
            Node::Text(t, p) => {
                let t = text_escape(t);
                let s = match (p.bold, p.italic) {
                    (false, false) => format!(r"\text{{{t}}}"),
                    (true, false) => format!(r"\textbf{{{t}}}"),
                    (false, true) => format!(r"\textit{{{t}}}"),
                    (true, true) => format!(r"\textbf{{\textit{{{t}}}}}"),
                };
                self.push(&s);
            }
            Node::Frac { kind, num, den } => {
                let s = match kind {
                    FracKind::Bar => format!(r"\frac{}{}", self.braced(num), self.braced(den)),
                    FracKind::Skewed => format!(r"\sfrac{}{}", self.braced(num), self.braced(den)),
                    FracKind::Linear => format!("{}/{}", self.atom(num), self.atom(den)),
                    FracKind::NoBar => format!(
                        r"\genfrac{{}}{{}}{{0pt}}{{}}{}{}",
                        self.braced(num),
                        self.braced(den)
                    ),
                };
                self.push(&s);
            }
            Node::Scripts { base, sub, sup } => {
                let mut s = if base.is_empty() {
                    "{}".to_string()
                } else {
                    self.atom(base)
                };
                if let Some(x) = sub {
                    s += &format!("_{}", self.braced(x));
                }
                if let Some(x) = sup {
                    s += &format!("^{}", self.braced(x));
                }
                self.push(&s);
            }
            Node::Pre { sub, sup, base } => {
                let mut s = "{}".to_string();
                if !sub.is_empty() {
                    s += &format!("_{}", self.braced(sub));
                }
                if !sup.is_empty() {
                    s += &format!("^{}", self.braced(sup));
                }
                s += &self.atom(base);
                self.push(&s);
            }
            Node::Root { degree, body } => {
                let s = match degree {
                    Some(d) => {
                        let d = self.render(d).trim().to_string();
                        // 次数里有方括号（套了带次数的根号）要包起来，不然 `[` 提前结束
                        let d = if d.contains(['[', ']']) {
                            format!("{{{d}}}")
                        } else {
                            d
                        };
                        format!(r"\sqrt[{d}]{}", self.braced(body))
                    }
                    None => format!(r"\sqrt{}", self.braced(body)),
                };
                self.push(&s);
            }
            Node::Nary {
                op, sub, sup, body, ..
            } => {
                let open_end = self.next.stops;
                let mut s = match symbols::nary_latex(*op).or_else(|| symbols::latex_of(*op)) {
                    Some(c) => c.to_string(),
                    None => {
                        self.unsure
                            .push(format!("运算符 U+{:04X} {op}", *op as u32));
                        format!(r"\text{{{op}}}")
                    }
                };
                if let Some(x) = sub {
                    s += &format!("_{}", self.braced(x));
                }
                if let Some(x) = sup {
                    s += &format!("^{}", self.braced(x));
                }
                if body.is_empty() {
                    // 作用对象空、后面的东西读的时候会被取进去：写 `{}`
                    if !open_end {
                        s += "{}";
                    }
                } else if is_atom(body) && open_end {
                    s += " ";
                    join(&mut s, self.render(body).trim());
                } else {
                    s += &self.braced(body);
                }
                self.push(&s);
            }
            Node::Delim {
                open,
                close,
                sep,
                items,
            } => self.delimited(*open, *close, *sep, items),
            Node::Matrix { rows, cols } => {
                let body = self.cells(rows);
                if cols.is_empty() {
                    self.env("matrix", &body);
                } else {
                    let spec: String = cols
                        .iter()
                        .map(|c| match c {
                            ColJc::Left => 'l',
                            ColJc::Center => 'c',
                            ColJc::Right => 'r',
                        })
                        .collect();
                    self.push(&format!(r"\begin{{array}}{{{spec}}} {body} \end{{array}}"));
                }
            }
            Node::Lines { rows } => {
                // Word 自己的编号写在行末的 `#` 后面（`…#(1.3)`）：写成 `\tag{1.3}`；只有一行的不套 aligned
                let split: Vec<(Row, Option<Row>)> = rows.iter().map(split_tag).collect();
                if split.iter().any(|(_, t)| t.is_some()) {
                    if let [(r, Some(t))] = split.as_slice() {
                        // 一行带编号：`\tag` 放在最外面；行里有对齐点的套 aligned
                        let body = self.lines(std::slice::from_ref(r));
                        let tag = self.tag(t);
                        // 这一行自己有对齐点（不算套在里面的 cases、矩阵的 &）
                        let aligned = r
                            .iter()
                            .any(|n| matches!(n, Node::Run { text, .. } if text.contains('&')));
                        if aligned {
                            self.env("aligned", &body);
                            self.push(&format!(" {tag}"));
                        } else {
                            self.push(&format!("{body} {tag}"));
                        }
                        return;
                    }
                    // 几行各带编号：aligned 里不能用 `\tag`，编号写在行末
                    let parts: Vec<String> = split
                        .iter()
                        .map(|(r, t)| {
                            let body = self.lines(std::slice::from_ref(r));
                            match t {
                                Some(t) => format!(r"{body} \qquad {}", self.row_tag(t)),
                                None => body,
                            }
                        })
                        .collect();
                    self.env("aligned", &parts.join(r" \\ "));
                    return;
                }
                let body = self.lines(rows);
                self.env("aligned", &body);
            }
            Node::Func { name, body } => {
                let s = format!("{}{}", self.name(name), self.braced(body));
                self.push(&s);
            }
            Node::Accent { chr, body } => {
                let s = match symbols::accent_latex(*chr) {
                    Some(cmd) => format!("{cmd}{}", self.braced(body)),
                    None => {
                        let mark = self.render(&vec![Node::Run {
                            text: chr.to_string(),
                            style: Style::default(),
                        }]);
                        format!(r"\overset{{{}}}{}", mark.trim(), self.braced(body))
                    }
                };
                self.push(&s);
            }
            Node::Bar { top, body } => {
                let cmd = if *top { r"\overline" } else { r"\underline" };
                let s = format!("{cmd}{}", self.braced(body));
                self.push(&s);
            }
            Node::Group { chr, top, body } => {
                let s = self.group(*chr, *top, body);
                self.push(&s);
            }
            Node::Under { body, lim } => {
                let s = match body.as_slice() {
                    _ if op_of(body, true).is_some() => {
                        format!(
                            "{}_{}",
                            op_of(body, true).unwrap_or_default(),
                            self.braced(lim)
                        )
                    }
                    [Node::Group { chr, top, body: b }] if !*top => {
                        format!("{}_{}", self.group(*chr, *top, b), self.braced(lim))
                    }
                    _ => format!(r"\underset{}{}", self.braced(lim), self.braced(body)),
                };
                self.push(&s);
            }
            Node::Over { body, lim } => {
                let s = match body.as_slice() {
                    _ if op_of(body, true).is_some() => {
                        format!(
                            "{}^{}",
                            op_of(body, true).unwrap_or_default(),
                            self.braced(lim)
                        )
                    }
                    [Node::Group { chr, top, body: b }] if *top => {
                        format!("{}^{}", self.group(*chr, *top, b), self.braced(lim))
                    }
                    _ => format!(r"\overset{}{}", self.braced(lim), self.braced(body)),
                };
                self.push(&s);
            }
            Node::Boxed(body) => {
                let s = format!(r"\boxed{}", self.braced(body));
                self.push(&s);
            }
            Node::Arrow { chr, body } => {
                let cmd = if *chr == '←' {
                    r"\xleftarrow"
                } else {
                    r"\xrightarrow"
                };
                let s = format!("{cmd}{}", self.braced(body));
                self.push(&s);
            }
            Node::Bundle(body) => self.row(body),
            Node::Phantom(body) => {
                let s = format!(r"\phantom{}", self.braced(body));
                self.push(&s);
            }
            Node::Break => self.push(r" \\ "),
            Node::Unknown(_) => self.push(r"\text{?}"),
        }
    }

    /// 编号：`(1.3)` → `\tag{1.3}`，别的写法 `\tag*{…}`
    fn tag(&mut self, t: &Row) -> String {
        if let Some(text) = plain_text(t)
            && let Some(inner) = text.strip_prefix('(').and_then(|s| s.strip_suffix(')'))
            && inner.chars().all(|c| c.is_ascii_digit() || c == '.')
        {
            return format!(r"\tag{{{inner}}}");
        }
        if let [
            Node::Delim {
                open: Some('('),
                close: Some(')'),
                items,
                ..
            },
        ] = t.as_slice()
            && let [inner] = items.as_slice()
        {
            return format!(r"\tag{{{}}}", self.render(inner).trim());
        }
        if let [
            Node::Text(
                s,
                Prose {
                    bold: false,
                    italic: false,
                },
            ),
        ] = t.as_slice()
        {
            return format!(r"\tag*{{{}}}", text_escape(s.trim()));
        }
        format!(r"\tag*{{{}}}", self.render(t).trim())
    }

    /// 几行各带编号时一行的编号（写在 `\qquad` 后面）：编号的样子（`equations::number_re`）写成读得回编号的写法——
    /// 半角括号的 `\left(X\right)`，别的（全角括号、带「式」）`\text{…}`；不是编号样子的照写（读回来是那一行的内容）
    fn row_tag(&mut self, t: &Row) -> String {
        if let Some(s) = plain_text(t) {
            let s = s.trim();
            if crate::equation_numbers::number_re().is_match(s) {
                if let Some(inner) = s.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
                    let inner = vec![Node::Run {
                        text: inner.replace('−', "-"),
                        style: Style::default(),
                    }];
                    return format!(r"\left({}\right)", self.render(&inner).trim());
                }
                return format!(r"\text{{{}}}", text_escape(s));
            }
        }
        self.render(t).trim().to_string()
    }

    /// 上下括号、箭头
    fn group(&mut self, chr: char, top: bool, body: &Row) -> String {
        let cmd = match (chr, top) {
            ('\u{23DE}', _) => Some(r"\overbrace"),
            ('\u{23DF}', _) => Some(r"\underbrace"),
            ('→', true) => Some(r"\overrightarrow"),
            ('←', true) => Some(r"\overleftarrow"),
            ('↔', true) => Some(r"\overleftrightarrow"),
            ('→', false) => Some(r"\underrightarrow"),
            ('←', false) => Some(r"\underleftarrow"),
            _ => None,
        };
        match cmd {
            Some(c) => format!("{c}{}", self.braced(body)),
            None => {
                let mark = self.render(&vec![Node::Run {
                    text: chr.to_string(),
                    style: Style::default(),
                }]);
                let place = if top { r"\overset" } else { r"\underset" };
                format!("{place}{{{}}}{}", mark.trim(), self.braced(body))
            }
        }
    }

    fn delimited(&mut self, open: Option<char>, close: Option<char>, sep: char, items: &[Row]) {
        if let [item] = items {
            match (open, close, item.as_slice()) {
                (Some(o), c, [Node::Matrix { rows, cols }]) if cols.is_empty() => {
                    // 左花括号加矩阵不写成 cases：cases 读回来是方程组
                    let env = match (o, c) {
                        ('(', Some(')')) => Some("pmatrix"),
                        ('[', Some(']')) => Some("bmatrix"),
                        ('{', Some('}')) => Some("Bmatrix"),
                        ('|', Some('|')) => Some("vmatrix"),
                        ('‖', Some('‖')) => Some("Vmatrix"),
                        _ => None,
                    };
                    if let Some(env) = env {
                        let body = self.cells(rows);
                        self.env(env, &body);
                        return;
                    }
                }
                (Some('{'), None, [Node::Lines { rows }]) => {
                    let body = self.lines(rows);
                    if rows.iter().all(|r| amp_gap(r).is_none()) {
                        self.env("cases", &body);
                    } else {
                        // 值和条件之间没有空白：写成 cases 读回来会多一个 `\quad`
                        self.push(&format!(
                            r"\left\{{\begin{{aligned}} {body} \end{{aligned}}\right."
                        ));
                    }
                    return;
                }
                (
                    Some('('),
                    Some(')'),
                    [
                        Node::Frac {
                            kind: FracKind::NoBar,
                            num,
                            den,
                        },
                    ],
                ) => {
                    let s = format!(r"\binom{}{}", self.braced(num), self.braced(den));
                    self.push(&s);
                    return;
                }
                _ => {}
            }
        }
        let left = self.delim(open);
        let right = self.delim(close);
        let middle = symbols::delim_latex(sep).map(|d| format!(r"\middle{d}"));
        let mut s = format!(r"\left{left}");
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                match &middle {
                    Some(m) => join(&mut s, m),
                    None => s.push(sep),
                }
            }
            let body = self.render(item);
            join(&mut s, body.trim());
        }
        join(&mut s, &format!(r"\right{right}"));
        self.push(&s);
    }

    /// 一串普通字
    fn run(&mut self, text: &str, style: Style) {
        // 正体函数名后面跟着会被当成自变量的：写成 `\mathrm{…}`（`\sin x` 读的时候是函数）
        let takes = self.next.takes;
        let bare = |_name: &str| !takes;
        if style.font == Font::Roman
            && style.weight == Weight::Plain
            && let Some(op) = op_of(
                &vec![Node::Run {
                    text: text.to_string(),
                    style,
                }],
                true,
            )
            && bare(text.trim())
        {
            self.push(&op);
            return;
        }
        // 连着的、套同一个字体命令的字放进一组：`\mathrm{sin}`、`\text{说明}`
        let mut group: Option<(&'static str, String)> = None;
        let mut out = String::new();
        // `then_takes`：组后面接着的会被函数名当自变量
        let flush =
            |out: &mut String, group: &mut Option<(&'static str, String)>, then_takes: bool| {
                if let Some((w, body)) = group.take() {
                    // 正体的一串字母正好是函数名（`max`、`sin`）：写成 `\max`
                    match symbols::operator_name(&body) {
                        Some(op) if w == r"\mathrm" && !then_takes => join(out, op),
                        _ => join(out, &format!("{w}{{{body}}}")),
                    }
                }
            };
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            // 两个 em 空白写成 `\qquad`（读回来是它；几行各带编号时编号前面的就是它）
            let qquad = c == '\u{2003}' && chars.peek() == Some(&'\u{2003}');
            if qquad {
                chars.next();
            }
            let (c, font, weight) = match symbols::math_alnum(c) {
                Some((b, f, bold, italic)) if symbols::latex_of(c).is_none() => {
                    (b, f, weight_of(bold, italic))
                }
                _ => (c, style.font, style.weight),
            };
            let (wrapper, piece): (Option<&'static str>, String) = if qquad {
                (None, r"\qquad".to_string())
            } else if c == ' ' {
                (None, " ".into())
            } else if c == '&' && self.in_lines {
                (None, "&".into())
            } else if let Some(cmd) = symbols::latex_of(c) {
                let greek = ('\u{370}'..='\u{3FF}').contains(&c);
                let bold = matches!(weight, Weight::Bold | Weight::BoldItalic);
                ((greek && bold).then_some(r"\boldsymbol"), cmd.to_string())
            } else if let Some(sp) = symbols::space_latex(c) {
                (None, sp.to_string())
            } else if let Some(l) = latin_twin(c) {
                (letter_wrapper(font, weight), l.to_string())
            } else if c.is_ascii_alphabetic() {
                (letter_wrapper(font, weight), c.to_string())
            } else if c.is_ascii_digit() {
                (digit_wrapper(font, weight), c.to_string())
            } else if c.is_ascii_graphic() {
                (None, c.to_string())
            } else if c.is_alphabetic() || is_cjk_punct(c) {
                (Some(r"\text"), c.to_string())
            } else {
                self.unsure.push(format!("符号 U+{:04X} {c}", c as u32));
                (Some(r"\text"), c.to_string())
            };
            // 写出来是空的字（U+2061 这类）不截断前面的一组：`Pr⁡(B)` 的 `(` 照样会被函数名取走
            if piece.is_empty() && wrapper.is_none() {
                continue;
            }
            let then_takes = c.is_alphanumeric() || c == '(' || c == ' ';
            match (&mut group, wrapper) {
                (Some((w, body)), Some(x)) if *w == x => join(body, &piece),
                (_, Some(x)) => {
                    flush(&mut out, &mut group, then_takes);
                    group = Some((x, piece));
                }
                (_, None) => {
                    flush(&mut out, &mut group, then_takes);
                    join(&mut out, &piece);
                }
            }
        }
        flush(&mut out, &mut group, takes);
        if !out.trim().is_empty() {
            self.push(&out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_and_letters_are_spaced() {
        let mut s = String::from(r"\alpha");
        join(&mut s, "x");
        assert_eq!(s, r"\alpha x");
        let mut s = String::from(r"a\\");
        join(&mut s, "x");
        assert_eq!(s, r"a\\x");
        let mut s = String::from("ab");
        join(&mut s, "c");
        assert_eq!(s, "abc");
    }

    fn run(text: &str) -> Node {
        Node::Run {
            text: text.into(),
            style: Style::default(),
        }
    }

    fn plain(text: &str) -> Node {
        Node::Run {
            text: text.into(),
            style: Style {
                font: Font::Roman,
                weight: Weight::Plain,
            },
        }
    }

    fn l(row: Row) -> (String, Vec<String>) {
        latex(&row)
    }

    #[test]
    fn edge_cases() {
        // 汉字、认不出的符号、数学字母数字区、粗体希腊字母
        assert_eq!(l(vec![run("其中x")]).0, r"\text{其中}x");
        let (s, unsure) = l(vec![run("x\u{E000}")]);
        assert_eq!(s, "x\\text{\u{E000}}");
        assert_eq!(unsure.len(), 1);
        assert_eq!(l(vec![run("𝑥𝐲ℝ")]).0, r"x\mathbf{y}\mathbb{R}");
        let bold = Node::Run {
            text: "αx".into(),
            style: Style {
                font: Font::Roman,
                weight: Weight::Bold,
            },
        };
        assert_eq!(l(vec![bold]).0, r"\boldsymbol{\alpha}\mathbf{x}");
        // 正体的函数名、不认的函数名
        assert_eq!(l(vec![plain("max")]).0, r"\max");
        assert_eq!(l(vec![plain("dx")]).0, r"\mathrm{dx}");
        let f = Node::Func {
            name: vec![plain("arcsec")],
            body: vec![run("x")],
        };
        assert_eq!(l(vec![f]).0, r"\operatorname{arcsec}{x}");
        // 上下标的底是几样的加花括号；底是空的
        let sup = Node::Scripts {
            base: vec![run("x"), Node::Text("a".into(), Prose::default())],
            sub: None,
            sup: Some(vec![run("2")]),
        };
        assert_eq!(l(vec![sup]).0, r"{x\text{a}}^{2}");
        let empty = Node::Scripts {
            base: vec![],
            sub: Some(vec![run("i")]),
            sup: None,
        };
        assert_eq!(l(vec![empty]).0, "{}_{i}");
        // 二项式系数、对齐点、编号
        let binom = Node::Delim {
            open: Some('('),
            close: Some(')'),
            sep: '|',
            items: vec![vec![Node::Frac {
                kind: FracKind::NoBar,
                num: vec![run("n")],
                den: vec![run("k")],
            }]],
        };
        assert_eq!(l(vec![binom]).0, r"\binom{n}{k}");
        let lines = Node::Lines {
            rows: vec![vec![run("x&=1")], vec![run("y&=2")]],
        };
        assert_eq!(
            l(vec![lines]).0,
            r"\begin{aligned} x&=1 \\ y&=2 \end{aligned}"
        );
        let matrix = Node::Matrix {
            rows: vec![vec![vec![run("&")]]],
            cols: Vec::new(),
        };
        assert_eq!(l(vec![matrix]).0, r"\begin{matrix} \& \end{matrix}");
        let tagged = Node::Lines {
            rows: vec![vec![
                run("E=m#"),
                Node::Delim {
                    open: Some('('),
                    close: Some(')'),
                    sep: '|',
                    items: vec![vec![run("1.3")]],
                },
            ]],
        };
        assert_eq!(l(vec![tagged]).0, r"E=m \tag{1.3}");
        // 认不出的元素
        assert_eq!(l(vec![Node::Unknown("m:foo".into())]).0, r"\text{?}");
        // 下限的底不是函数名
        let under = Node::Under {
            body: vec![run("x")],
            lim: vec![run("n")],
        };
        assert_eq!(l(vec![under]).0, r"\underset{n}{x}");
    }

    #[test]
    fn audit_cases() {
        // 线性格式留下的 `^`、上标后面的 `°`
        assert_eq!(l(vec![run("a^b")]).0, r"a\text{\^{}}b");
        let sup = Node::Scripts {
            base: vec![run("x")],
            sub: None,
            sup: Some(vec![run("2")]),
        };
        assert_eq!(l(vec![sup, run("°")]).0, r"x^{2}{}^{\circ}");
        // 一行带对齐点和编号：\tag 在 aligned 外面
        let one = Node::Lines {
            rows: vec![vec![
                run("x&=1#"),
                Node::Delim {
                    open: Some('('),
                    close: Some(')'),
                    sep: '|',
                    items: vec![vec![run("1")]],
                },
            ]],
        };
        assert_eq!(
            l(vec![one]).0,
            r"\begin{aligned} x&=1 \end{aligned} \tag{1}"
        );
        // 几行各带编号：不用 \tag
        let two = Node::Lines {
            rows: vec![vec![run("a&=1#(1)")], vec![run("b&=2#(2)")]],
        };
        let s = l(vec![two]).0;
        assert!(
            !s.contains(r"\tag") && s.contains(r"\qquad \left(1\right)"),
            "{s}"
        );
        // 正文字的编号
        let text = Node::Lines {
            rows: vec![vec![
                run("E=m#"),
                Node::Text("（3.1）".into(), Prose::default()),
            ]],
        };
        assert_eq!(l(vec![text]).0, r"E=m \tag*{（3.1）}");
        // 方程组里分子的 & 不是对齐点
        let frac = Node::Lines {
            rows: vec![vec![Node::Frac {
                kind: FracKind::Bar,
                num: vec![run("a&b")],
                den: vec![run("c")],
            }]],
        };
        assert_eq!(
            l(vec![frac]).0,
            r"\begin{aligned} \frac{a\&b}{c} \end{aligned}"
        );
        // 根号的次数里套了带次数的根号
        let root = Node::Root {
            degree: Some(vec![Node::Root {
                degree: Some(vec![run("3")]),
                body: vec![run("y")],
            }]),
            body: vec![run("x")],
        };
        assert_eq!(l(vec![root]).0, r"\sqrt[{\sqrt[3]{y}}]{x}");
        // 最外层的换行
        assert_eq!(l(vec![Node::Break]).0, "");
        assert_eq!(
            l(vec![run("a"), Node::Break, run("b")]).0,
            r"\begin{gathered} a \\ b \end{gathered}"
        );
    }

    #[test]
    fn text_is_escaped() {
        assert_eq!(text_escape("a_b{c}"), r"a\_b\{c\}");
    }
}
