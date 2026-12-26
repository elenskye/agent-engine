//! 树 → OMML（设计稿 §12.2）：`omml_read` 读回同一棵树。样子照 Word 自己写的：
//!
//! - 字是 `m:r`：有样式时先写 `m:rPr`（`m:nor`、`m:scr`、`m:sty`），再写字体是 Cambria Math 的 `w:rPr`，
//!   `m:t` 首尾有空白时带 `xml:space="preserve"`；换行是只带 `w:br` 的 `m:r`。
//! - 每个对象的属性（`m:fPr`、`m:naryPr`……）最后是 `m:ctrlPr`，里面是同样的 `w:rPr`；属性的先后照 ECMA-376，
//!   和 Word 默认值一样的省掉（积分号、圆括号、`|` 分隔符、根号的次数要显示……），求和号这类写 `m:chr`。
//! - 正文字是 `m:nor`，粗、斜写在 `w:rPr` 的 `w:b`、`w:i`（Word 的写法）。
//! - 方程组的行里有 `#`（Word 自己的编号）时写 `m:maxDist`：公式照独立公式的样子居中、编号靠右。
//! - 矩阵的列对齐写进 `m:mcs`，连着一样的并成一个 `m:mc`（`m:count`）。
//! - 箭头上写字是带 `m:opEmu` 的 `m:box` 里一个箭头在下的 `m:groupChr`（Word「运算符」模板的写法）。
//! - 认不出的元素（`Node::Unknown`）写成正文字「?」。
//! - 前缀用 `Ns` 给的；文字和属性值都转义。

use std::fmt::Write as _;

use super::ast::{ColJc, FracKind, Node, Prose, Row, Style, Weight};
use super::symbols::Font;
use crate::NS_M;

/// 目标部件里的命名空间前缀
#[derive(Clone, Copy, Debug)]
pub struct Ns<'a> {
    /// 数学命名空间的前缀，通常 "m"
    pub m: &'a str,
    /// WordprocessingML 的前缀，通常 "w"
    pub w: &'a str,
    /// true：在 `m:oMath` / `m:oMathPara` 上自己写 `xmlns:m`（目标部件的根没声明时用）
    pub declare_m: bool,
}

/// 行内公式 `<m:oMath>…</m:oMath>`
pub fn omath(row: &Row, ns: &Ns) -> String {
    let mut w = Writer {
        ns: *ns,
        out: String::new(),
    };
    let decl = w.decl(ns.declare_m);
    let m = ns.m;
    let _ = write!(w.out, "<{m}:oMath{decl}>");
    w.row(row);
    let _ = write!(w.out, "</{m}:oMath>");
    w.out
}

/// 独立公式（居中）`<m:oMathPara>…<m:oMath>…</m:oMath></m:oMathPara>`
pub fn omath_para(row: &Row, ns: &Ns) -> String {
    let w = Writer {
        ns: *ns,
        out: String::new(),
    };
    let decl = w.decl(ns.declare_m);
    let m = ns.m;
    let inner = omath(
        row,
        &Ns {
            declare_m: false,
            ..*ns
        },
    );
    format!(
        r#"<{m}:oMathPara{decl}><{m}:oMathParaPr><{m}:jc {m}:val="center"/></{m}:oMathParaPr>{inner}</{m}:oMathPara>"#
    )
}

/// 一串元素（不带外面的 `m:oMath`）：改公式里的一截时用
pub fn fragment(row: &Row, ns: &Ns) -> String {
    let mut w = Writer {
        ns: *ns,
        out: String::new(),
    };
    w.row(row);
    w.out
}

/// 方程组的一行里有没有 `#`（Word 自己的编号）
fn numbered(row: &Row) -> bool {
    row.iter()
        .any(|n| matches!(n, Node::Run { text, .. } if text.contains('#')))
}

/// 文字、属性值的 XML 转义
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

struct Writer<'a> {
    ns: Ns<'a>,
    out: String,
}

impl Writer<'_> {
    fn decl(&self, on: bool) -> String {
        if on {
            format!(r#" xmlns:{}="{NS_M}""#, self.ns.m)
        } else {
            String::new()
        }
    }

    /// 字体是 Cambria Math 的 `w:rPr`
    fn rpr(&self) -> String {
        self.rpr_with(Prose::default())
    }

    /// 同 [`Self::rpr`]，正文字的粗、斜写在字体后面
    fn rpr_with(&self, p: Prose) -> String {
        let w = self.ns.w;
        let b = if p.bold {
            format!("<{w}:b/>")
        } else {
            String::new()
        };
        let i = if p.italic {
            format!("<{w}:i/>")
        } else {
            String::new()
        };
        format!(
            r#"<{w}:rPr><{w}:rFonts {w}:ascii="Cambria Math" {w}:hAnsi="Cambria Math"/>{b}{i}</{w}:rPr>"#
        )
    }

    /// 属性元素 `<m:name m:val="v"/>`
    fn val(&self, name: &str, v: &str) -> String {
        let m = self.ns.m;
        format!(r#"<{m}:{name} {m}:val="{}"/>"#, esc(v))
    }

    /// 一个对象：属性（最后补 `m:ctrlPr`）和参数
    fn object(&mut self, tag: &str, props: &str, args: impl FnOnce(&mut Self)) {
        let m = self.ns.m;
        let rpr = self.rpr();
        let _ = write!(
            self.out,
            "<{m}:{tag}><{m}:{tag}Pr>{props}<{m}:ctrlPr>{rpr}</{m}:ctrlPr></{m}:{tag}Pr>"
        );
        args(self);
        let _ = write!(self.out, "</{m}:{tag}>");
    }

    /// 一个参数 `<m:e>…</m:e>`；空的写 `<m:e/>`
    fn arg(&mut self, tag: &str, row: &Row) {
        let m = self.ns.m;
        if row.is_empty() {
            let _ = write!(self.out, "<{m}:{tag}/>");
            return;
        }
        let _ = write!(self.out, "<{m}:{tag}>");
        self.row(row);
        let _ = write!(self.out, "</{m}:{tag}>");
    }

    fn row(&mut self, row: &Row) {
        for n in row {
            self.node(n);
        }
    }

    /// 一串字：`m_rpr` 是 `m:rPr` 里面的
    fn run(&mut self, text: &str, m_rpr: &str) {
        self.run_with(text, m_rpr, Prose::default());
    }

    fn run_with(&mut self, text: &str, m_rpr: &str, prose: Prose) {
        if text.is_empty() {
            return;
        }
        let m = self.ns.m;
        let rpr = self.rpr_with(prose);
        let pr = if m_rpr.is_empty() {
            String::new()
        } else {
            format!("<{m}:rPr>{m_rpr}</{m}:rPr>")
        };
        let keep = text.starts_with(char::is_whitespace) || text.ends_with(char::is_whitespace);
        let space = if keep { r#" xml:space="preserve""# } else { "" };
        let _ = write!(
            self.out,
            "<{m}:r>{pr}{rpr}<{m}:t{space}>{}</{m}:t></{m}:r>",
            esc(text)
        );
    }

    fn style_pr(&self, style: Style) -> String {
        let scr = match style.font {
            Font::Roman => None,
            Font::Script => Some("script"),
            Font::Fraktur => Some("fraktur"),
            Font::DoubleStruck => Some("double-struck"),
            Font::SansSerif => Some("sans-serif"),
            Font::Monospace => Some("monospace"),
        };
        let sty = match style.weight {
            Weight::Italic => None,
            Weight::Plain => Some("p"),
            Weight::Bold => Some("b"),
            Weight::BoldItalic => Some("bi"),
        };
        let mut s = String::new();
        if let Some(v) = scr {
            s += &self.val("scr", v);
        }
        if let Some(v) = sty {
            s += &self.val("sty", v);
        }
        s
    }

    fn node(&mut self, n: &Node) {
        let m = self.ns.m;
        match n {
            Node::Run { text, style } => {
                let pr = self.style_pr(*style);
                self.run(text, &pr);
            }
            Node::Text(t, p) => self.run_with(t, &format!("<{m}:nor/>"), *p),
            Node::Unknown(_) => self.run("?", &format!("<{m}:nor/>")),
            Node::Break => {
                let w = self.ns.w;
                let rpr = self.rpr();
                let _ = write!(self.out, "<{m}:r>{rpr}<{w}:br/></{m}:r>");
            }
            Node::Frac { kind, num, den } => {
                let props = match kind {
                    FracKind::Bar => String::new(),
                    FracKind::Skewed => self.val("type", "skw"),
                    FracKind::Linear => self.val("type", "lin"),
                    FracKind::NoBar => self.val("type", "noBar"),
                };
                self.object("f", &props, |w| {
                    w.arg("num", num);
                    w.arg("den", den);
                });
            }
            Node::Scripts { base, sub, sup } => match (sub, sup) {
                (None, None) => self.row(base),
                (Some(sub), None) => self.object("sSub", "", |w| {
                    w.arg("e", base);
                    w.arg("sub", sub);
                }),
                (None, Some(sup)) => self.object("sSup", "", |w| {
                    w.arg("e", base);
                    w.arg("sup", sup);
                }),
                (Some(sub), Some(sup)) => self.object("sSubSup", "", |w| {
                    w.arg("e", base);
                    w.arg("sub", sub);
                    w.arg("sup", sup);
                }),
            },
            Node::Pre { sub, sup, base } => self.object("sPre", "", |w| {
                w.arg("sub", sub);
                w.arg("sup", sup);
                w.arg("e", base);
            }),
            Node::Root { degree, body } => {
                let props = if degree.is_none() {
                    self.val("degHide", "1")
                } else {
                    String::new()
                };
                self.object("rad", &props, |w| {
                    w.arg("deg", degree.as_ref().unwrap_or(&Vec::new()));
                    w.arg("e", body);
                });
            }
            Node::Nary {
                op,
                sub,
                sup,
                under_over,
                body,
            } => {
                let mut props = String::new();
                if *op != '∫' {
                    props += &self.val("chr", &op.to_string());
                }
                props += &self.val("limLoc", if *under_over { "undOvr" } else { "subSup" });
                if sub.is_none() {
                    props += &self.val("subHide", "1");
                }
                if sup.is_none() {
                    props += &self.val("supHide", "1");
                }
                let empty = Vec::new();
                self.object("nary", &props, |w| {
                    w.arg("sub", sub.as_ref().unwrap_or(&empty));
                    w.arg("sup", sup.as_ref().unwrap_or(&empty));
                    w.arg("e", body);
                });
            }
            Node::Delim {
                open,
                close,
                sep,
                items,
            } => {
                let chr = |c: &Option<char>| c.map(|c| c.to_string()).unwrap_or_default();
                let mut props = String::new();
                if *open != Some('(') {
                    props += &self.val("begChr", &chr(open));
                }
                if *sep != '|' {
                    props += &self.val("sepChr", &sep.to_string());
                }
                if *close != Some(')') {
                    props += &self.val("endChr", &chr(close));
                }
                self.object("d", &props, |w| {
                    if items.is_empty() {
                        w.arg("e", &Vec::new());
                    }
                    for item in items {
                        w.arg("e", item);
                    }
                });
            }
            Node::Matrix { rows, cols } => {
                let width = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                // 每列的对齐，连着一样的并成一组
                let mut groups: Vec<(ColJc, usize)> = Vec::new();
                for i in 0..width {
                    let jc = cols.get(i).copied().unwrap_or_default();
                    match groups.last_mut() {
                        Some((j, n)) if *j == jc => *n += 1,
                        _ => groups.push((jc, 1)),
                    }
                }
                let mcs: String = groups
                    .iter()
                    .map(|(jc, n)| {
                        let jc = match jc {
                            ColJc::Left => "left",
                            ColJc::Center => "center",
                            ColJc::Right => "right",
                        };
                        format!(
                            "<{m}:mc><{m}:mcPr>{}{}</{m}:mcPr></{m}:mc>",
                            self.val("count", &n.to_string()),
                            self.val("mcJc", jc)
                        )
                    })
                    .collect();
                let props = format!("<{m}:mcs>{mcs}</{m}:mcs>");
                self.object("m", &props, |w| {
                    for r in rows {
                        let _ = write!(w.out, "<{m}:mr>");
                        for c in r {
                            w.arg("e", c);
                        }
                        let _ = write!(w.out, "</{m}:mr>");
                    }
                });
            }
            Node::Lines { rows } => {
                // 带编号的行：公式照独立公式的样子居中，编号靠右（不写的话 Word 把编号挤在公式后面）
                let props = if rows.iter().any(numbered) {
                    self.val("maxDist", "1")
                } else {
                    String::new()
                };
                self.object("eqArr", &props, |w| {
                    for r in rows {
                        w.arg("e", r);
                    }
                })
            }
            Node::Func { name, body } => self.object("func", "", |w| {
                w.arg("fName", name);
                w.arg("e", body);
            }),
            Node::Accent { chr, body } => {
                let props = self.val("chr", &chr.to_string());
                self.object("acc", &props, |w| w.arg("e", body));
            }
            Node::Bar { top, body } => {
                let props = if *top {
                    self.val("pos", "top")
                } else {
                    String::new()
                };
                self.object("bar", &props, |w| w.arg("e", body));
            }
            Node::Group { chr, top, body } => {
                let props = format!(
                    "{}{}{}",
                    self.val("chr", &chr.to_string()),
                    self.val("pos", if *top { "top" } else { "bot" }),
                    self.val("vertJc", if *top { "bot" } else { "top" })
                );
                self.object("groupChr", &props, |w| w.arg("e", body));
            }
            Node::Under { body, lim } => self.object("limLow", "", |w| {
                w.arg("e", body);
                w.arg("lim", lim);
            }),
            Node::Over { body, lim } => self.object("limUpp", "", |w| {
                w.arg("e", body);
                w.arg("lim", lim);
            }),
            Node::Boxed(body) => self.object("borderBox", "", |w| w.arg("e", body)),
            Node::Arrow { chr, body } => {
                let props = self.val("opEmu", "1");
                self.object("box", &props, |w| {
                    let props = format!(
                        "{}{}",
                        w.val("chr", &chr.to_string()),
                        w.val("vertJc", "bot")
                    );
                    let m = w.ns.m;
                    let _ = write!(w.out, "<{m}:e>");
                    w.object("groupChr", &props, |w| w.arg("e", body));
                    let _ = write!(w.out, "</{m}:e>");
                })
            }
            Node::Bundle(body) => self.object("box", "", |w| w.arg("e", body)),
            Node::Phantom(body) => {
                let props = self.val("show", "0");
                self.object("phant", &props, |w| w.arg("e", body));
            }
        }
    }
}

/// 给刚写出的原生编号换尾部。已有文档用 edit::tag_spot 解析定位。
pub(crate) fn tag_range(xml: &str, m: &str) -> Option<std::ops::Range<usize>> {
    let end = xml.rfind(&format!("</{m}:e>"))?;
    let hash = xml[..end].rfind('#')?;
    let close = format!("</{m}:r>");
    let start = xml[hash..end].find(&close)? + hash + close.len();
    Some(start..end)
}
pub(crate) fn seq_xml(m: &str, w: &str, n: &str, reset: bool, name: &str) -> String {
    let value = super::edit::seq_value(n).expect("已核对").to_string();
    let (before, after) = n.rsplit_once(&value).expect("有编号");
    let mut writer = Writer {
        ns: Ns {
            m,
            w,
            declare_m: false,
        },
        out: String::new(),
    };
    let pr = writer.rpr();
    let style = format!(r#"<{m}:sty {m}:val="p"/>"#);
    let field = |writer: &mut Writer, code: String, cache: &str| {
        for part in ["begin", "code", "separate", "result", "end"] {
            let body = match part {
                "code" => format!(r#"<{m}:t xml:space="preserve"> {code} </{m}:t>"#),
                "result" => format!("<{m}:t>{cache}</{m}:t>"),
                _ => format!(r#"<{w}:fldChar {w}:fldCharType="{part}"/>"#),
            };
            writer.out.push_str(&format!(
                "<{m}:r><{m}:rPr>{style}</{m}:rPr>{pr}{body}</{m}:r>"
            ));
        }
    };
    let mut switches = String::new();
    if let Some(start) = before.find(|x: char| x.is_ascii_digit()) {
        let end = before.trim_end_matches(|x: char| !x.is_ascii_digit()).len();
        writer.run(&before[..start], "");
        field(&mut writer, r"STYLEREF 1 \s".into(), &before[start..end]);
        writer.run(&before[end..], "");
        switches.push_str(r" \s 1");
    } else {
        writer.run(before, "");
    }
    if reset {
        let _ = write!(switches, " \\r {value}");
    }
    field(
        &mut writer,
        format!(r"SEQ {}{switches} \* ARABIC", esc(name)),
        &value,
    );
    writer.run(after, "");
    writer.out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NS: Ns = Ns {
        m: "m",
        w: "w",
        declare_m: false,
    };

    fn run(t: &str) -> Node {
        Node::Run {
            text: t.into(),
            style: Style::default(),
        }
    }

    #[test]
    fn runs_look_like_word() {
        assert_eq!(
            omath(&vec![run("x<1")], &NS),
            r#"<m:oMath><m:r><w:rPr><w:rFonts w:ascii="Cambria Math" w:hAnsi="Cambria Math"/></w:rPr><m:t>x&lt;1</m:t></m:r></m:oMath>"#
        );
        let bold = Node::Run {
            text: " R".into(),
            style: Style {
                font: Font::DoubleStruck,
                weight: Weight::Plain,
            },
        };
        let s = omath(&vec![bold], &NS);
        assert!(
            s.contains(r#"<m:rPr><m:scr m:val="double-struck"/><m:sty m:val="p"/></m:rPr>"#)
                && s.contains(r#"<m:t xml:space="preserve"> R</m:t>"#),
            "{s}"
        );
    }

    #[test]
    fn prefixes_and_declarations() {
        let ns = Ns {
            m: "mm",
            w: "ww",
            declare_m: true,
        };
        let s = omath_para(&vec![run("x")], &ns);
        assert!(
            s.starts_with(&format!(
                r#"<mm:oMathPara xmlns:mm="{NS_M}"><mm:oMathParaPr><mm:jc mm:val="center"/>"#
            )),
            "{s}"
        );
        assert!(s.contains("<mm:oMath><mm:r><ww:rPr>"), "{s}");
    }
}
