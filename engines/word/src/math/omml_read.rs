//! OMML → 树（设计稿 §12.2）。认 `m:r`、`m:f`、`m:sSup`、`m:sSub`、`m:sSubSup`、`m:sPre`、`m:rad`、`m:nary`、
//! `m:d`、`m:m`、`m:eqArr`、`m:func`、`m:acc`、`m:bar`、`m:groupChr`、`m:limLow`、`m:limUpp`、`m:box`、
//! `m:borderBox`、`m:phant`（带 `m:opEmu` 的 `m:box` 里是箭头的 `m:groupChr` 读成箭头上写字）；矩阵读列对齐，
//! 正文字读 `w:rPr` 的粗、斜；修订照「读」的规矩（删掉的不算、插入的算）。认不出的元素写成 `Node::Unknown`，
//! 记进 `unsure`，不丢掉整个公式。

use roxmltree::Node as X;

use super::ast::{ColJc, FracKind, Node, Prose, Row, Style, Weight};
use super::latex_read::push_run;
use super::symbols::Font;
use crate::dom::is_ns;
use crate::{NS_M, NS_W};

/// 读一个公式（`m:oMath`）：树和读不准的几处（元素名、符号）
pub fn read(omath: X) -> (Row, Vec<String>) {
    read_with(omath, None)
}

pub(super) fn read_with(omath: X, cancel: Option<&engine_core::Cancel>) -> (Row, Vec<String>) {
    let mut r = Reader {
        cancel,
        unsure: Vec::new(),
        depth: 0,
    };
    let row = r.row(omath);
    (row, r.unsure)
}

/// 读的时候最多套几层（每个参数、修订、内容控件各算一层）：文件是别人给的，套得再深也不能爆栈。
/// `latex_read` 读得成的公式（[`MAX_DEPTH`](super::latex_read::MAX_DEPTH) 层以内）写成 OMML 都在这个深度以内
pub const MAX_DEPTH: usize = super::latex_read::MAX_DEPTH + 10;

struct Reader<'a> {
    cancel: Option<&'a engine_core::Cancel>,
    unsure: Vec<String>,
    /// 现在套了几层 `row`
    depth: usize,
}

pub(super) fn is_m(n: &X, name: &str) -> bool {
    is_ns(n, NS_M, name)
}

fn child<'a, 'i>(n: X<'a, 'i>, name: &str) -> Option<X<'a, 'i>> {
    n.children().find(|c| is_m(c, name))
}

/// 属性元素的 `m:val`（`m:begChr m:val="("` → "("）；元素在、没写 val 交 Some("")
fn val<'a>(n: X<'a, '_>, pr: &str, name: &str) -> Option<&'a str> {
    let p = child(n, pr)?;
    let e = child(p, name)?;
    Some(e.attribute((NS_M, "val")).unwrap_or(""))
}

/// 开关属性：元素在、val 不是 0 / off / false 就是开
fn flag(n: X, pr: &str, name: &str) -> bool {
    val(n, pr, name).is_some_and(|v| !matches!(v, "0" | "off" | "false"))
}

/// 一个字的属性：没写交默认，写了空的交 None（不画这一边）
fn chr(n: X, pr: &str, name: &str, default: char) -> Option<char> {
    match val(n, pr, name) {
        None => Some(default),
        Some(v) => v.chars().next(),
    }
}

impl Reader<'_> {
    /// 一个参数（`m:e`、`m:num`……）；没有是空的
    fn arg(&mut self, n: X, name: &str) -> Row {
        child(n, name).map(|a| self.row(a)).unwrap_or_default()
    }

    /// 几个同名参数（`m:d` 的每一项、`m:eqArr` 的每一行）
    fn args(&mut self, n: X, name: &str) -> Vec<Row> {
        n.children()
            .filter(|c| is_m(c, name))
            .map(|a| self.row(a))
            .collect()
    }

    fn row(&mut self, n: X) -> Row {
        if self.depth >= MAX_DEPTH {
            // 再往里不读：写成认不出的一样东西，记一次
            if !self.unsure.iter().any(|u| u.starts_with("嵌套太深")) {
                self.unsure
                    .push(format!("嵌套太深：超过 {MAX_DEPTH} 层，里面的没读"));
            }
            return vec![Node::Unknown("deep".into())];
        }
        self.depth += 1;
        let out = self.row_inner(n);
        self.depth -= 1;
        out
    }

    fn row_inner(&mut self, n: X) -> Row {
        let mut out: Row = Vec::new();
        let mut field = None;
        for (index, c) in n.children().filter(|c| c.is_element()).enumerate() {
            if index % 256 == 0 && self.cancel.is_some_and(|c| c.check().is_err()) {
                break;
            }
            if let Some(kind) = c
                .children()
                .find_map(|x| x.attribute((NS_W, "fldCharType")))
            {
                field = Some(kind);
            }
            let ns = c.tag_name().namespace().unwrap_or("");
            let name = c.tag_name().name();
            if ns == NS_M {
                if name == "r"
                    && (field == Some("begin") && c.children().any(|x| is_m(&x, "t"))
                        || c.children().any(|x| is_ns(&x, NS_W, "fldChar")))
                {
                    continue;
                }
                if name.ends_with("Pr") {
                    continue; // ctrlPr、argPr、oMathParaPr 这类属性
                }
                if deleted(c) {
                    continue; // 修订里整个删掉的结构（分数、上下标……）
                }
                match self.element(c) {
                    Some(Node::Run { text, style }) => push_run(&mut out, text, style),
                    Some(Node::Text(t, p)) => push_text(&mut out, t, p),
                    Some(x) => out.push(x),
                    None => {}
                }
            } else if ns == NS_W {
                match name {
                    "ins" | "moveTo" | "sdt" | "sdtContent" | "smartTag" | "customXml"
                    | "hyperlink" => {
                        let inner = self.row(c);
                        append(&mut out, inner);
                    }
                    "r" if c.children().any(|t| is_ns(&t, NS_W, "t"))
                        && field == Some("separate") =>
                    {
                        push_run(
                            &mut out,
                            c.children()
                                .filter(|t| is_ns(t, NS_W, "t"))
                                .filter_map(|t| t.text())
                                .collect(),
                            Style::default(),
                        )
                    }
                    "r" => self.w_run(c, &mut out),
                    _ => {} // 删掉的修订、书签、批注起止、拼写标记……
                }
            } else if name == "AlternateContent" {
                if let Some(choice) = c.children().find(|x| x.tag_name().name() == "Choice") {
                    let inner = self.row(choice);
                    append(&mut out, inner);
                }
            } else {
                self.unsure.push(format!("元素 {name}"));
                out.push(Node::Unknown(name.to_string()));
            }
        }
        out
    }

    /// 公式里的正文 run（`w:r`）：写成 `\text`
    fn w_run(&mut self, r: X, out: &mut Row) {
        let prose = prose_of(child_w(r, "rPr"), None);
        let mut text = String::new();
        for k in r.children().filter(|k| k.is_element()) {
            match k.tag_name().name() {
                "t" => text.push_str(k.text().unwrap_or("")),
                "tab" => text.push(' '),
                "br" | "cr" => {
                    if !text.is_empty() {
                        out.push(Node::Text(std::mem::take(&mut text), prose));
                    }
                    out.push(Node::Break);
                }
                _ => {}
            }
        }
        if !text.is_empty() {
            out.push(Node::Text(text, prose));
        }
    }

    /// `m:r`
    fn run(&mut self, r: X) -> Vec<Node> {
        let pr = child(r, "rPr");
        let normal = pr.is_some_and(|p| {
            child(p, "nor")
                .is_some_and(|n| !matches!(n.attribute((NS_M, "val")), Some("0" | "off" | "false")))
        });
        let attr = |name: &str| {
            pr.and_then(|p| child(p, name))
                .map(|e| e.attribute((NS_M, "val")).unwrap_or(""))
        };
        let weight = match attr("sty") {
            Some("p") => Weight::Plain,
            Some("b") => Weight::Bold,
            Some("bi") => Weight::BoldItalic,
            _ => Weight::Italic,
        };
        let font = match attr("scr") {
            Some("script") => Font::Script,
            Some("fraktur") => Font::Fraktur,
            Some("double-struck") => Font::DoubleStruck,
            Some("sans-serif") => Font::SansSerif,
            Some("monospace") => Font::Monospace,
            _ => Font::Roman,
        };
        let style = Style { font, weight };
        let prose = prose_of(child_w(r, "rPr"), attr("sty"));
        let mut out = Vec::new();
        let mut text = String::new();
        let flush = |out: &mut Vec<Node>, text: &mut String| {
            if text.is_empty() {
                return;
            }
            let t = std::mem::take(text);
            out.push(if normal {
                Node::Text(t, prose)
            } else {
                Node::Run { text: t, style }
            });
        };
        for k in r.children().filter(|k| k.is_element()) {
            let ns = k.tag_name().namespace();
            match (ns == Some(NS_M) || ns == Some(NS_W), k.tag_name().name()) {
                (true, "t") => text.push_str(k.text().unwrap_or("")),
                (true, "br" | "cr") => {
                    flush(&mut out, &mut text);
                    out.push(Node::Break);
                }
                (true, "tab") => text.push(' '),
                (true, "noBreakHyphen") => text.push('-'),
                (true, "sym") => {
                    flush(&mut out, &mut text);
                    let code = k.attribute((NS_W, "char")).unwrap_or("");
                    let font = k.attribute((NS_W, "font")).unwrap_or("");
                    self.unsure.push(format!("符号 {font} {code}"));
                    out.push(Node::Unknown("sym".into()));
                }
                _ => {} // m:rPr、w:rPr、w:delText……
            }
        }
        flush(&mut out, &mut text);
        out
    }

    fn element(&mut self, c: X) -> Option<Node> {
        let name = c.tag_name().name();
        Some(match name {
            "r" => {
                let mut nodes = self.run(c);
                if nodes.len() == 1 {
                    return nodes.pop();
                }
                // 带换行、符号的 run：几样东西，放进一个不画框的组（读出来一样）
                Node::Bundle(nodes)
            }
            "f" => Node::Frac {
                kind: match val(c, "fPr", "type") {
                    Some("skw") => FracKind::Skewed,
                    Some("lin") => FracKind::Linear,
                    Some("noBar") => FracKind::NoBar,
                    _ => FracKind::Bar,
                },
                num: self.arg(c, "num"),
                den: self.arg(c, "den"),
            },
            "sSup" => Node::Scripts {
                base: self.arg(c, "e"),
                sub: None,
                sup: Some(self.arg(c, "sup")),
            },
            "sSub" => Node::Scripts {
                base: self.arg(c, "e"),
                sub: Some(self.arg(c, "sub")),
                sup: None,
            },
            "sSubSup" => Node::Scripts {
                base: self.arg(c, "e"),
                sub: Some(self.arg(c, "sub")),
                sup: Some(self.arg(c, "sup")),
            },
            "sPre" => Node::Pre {
                sub: self.arg(c, "sub"),
                sup: self.arg(c, "sup"),
                base: self.arg(c, "e"),
            },
            "rad" => {
                let degree = self.arg(c, "deg");
                Node::Root {
                    degree: (!flag(c, "radPr", "degHide") && !degree.is_empty()).then_some(degree),
                    body: self.arg(c, "e"),
                }
            }
            "nary" => {
                let op = chr(c, "naryPr", "chr", '∫').unwrap_or('∫');
                let under_over = match val(c, "naryPr", "limLoc") {
                    Some("undOvr") => true,
                    Some(_) => false,
                    None => op != '∫' && !('∫'..='∳').contains(&op),
                };
                let sub = self.arg(c, "sub");
                let sup = self.arg(c, "sup");
                Node::Nary {
                    op,
                    sub: (!flag(c, "naryPr", "subHide") && !sub.is_empty()).then_some(sub),
                    sup: (!flag(c, "naryPr", "supHide") && !sup.is_empty()).then_some(sup),
                    under_over,
                    body: self.arg(c, "e"),
                }
            }
            "d" => Node::Delim {
                open: chr(c, "dPr", "begChr", '('),
                close: chr(c, "dPr", "endChr", ')'),
                sep: chr(c, "dPr", "sepChr", '|').unwrap_or('|'),
                items: self.args(c, "e"),
            },
            "m" => {
                let rows: Vec<Vec<Row>> = c
                    .children()
                    .filter(|r| is_m(r, "mr"))
                    .map(|r| self.args(r, "e"))
                    .collect();
                let width = rows.iter().map(Vec::len).max().unwrap_or(0);
                Node::Matrix {
                    cols: col_jcs(c, width),
                    rows,
                }
            }
            "eqArr" => Node::Lines {
                rows: self.args(c, "e"),
            },
            "func" => Node::Func {
                name: self.arg(c, "fName"),
                body: self.arg(c, "e"),
            },
            "acc" => Node::Accent {
                chr: chr(c, "accPr", "chr", '\u{302}').unwrap_or('\u{302}'),
                body: self.arg(c, "e"),
            },
            "bar" => Node::Bar {
                top: val(c, "barPr", "pos") == Some("top"),
                body: self.arg(c, "e"),
            },
            "groupChr" => Node::Group {
                chr: chr(c, "groupChrPr", "chr", '\u{23DF}').unwrap_or('\u{23DF}'),
                top: val(c, "groupChrPr", "pos") == Some("top"),
                body: self.arg(c, "e"),
            },
            "limLow" => Node::Under {
                body: self.arg(c, "e"),
                lim: self.arg(c, "lim"),
            },
            "limUpp" => Node::Over {
                body: self.arg(c, "e"),
                lim: self.arg(c, "lim"),
            },
            "box" => match arrow(c) {
                Some((chr, g)) => Node::Arrow {
                    chr,
                    body: self.arg(g, "e"),
                },
                None => Node::Bundle(self.arg(c, "e")),
            },
            "borderBox" => Node::Boxed(self.arg(c, "e")),
            "phant" => {
                let body = self.arg(c, "e");
                // `m:show` 不写是显示（OMML 的默认；`\smash` 这类只改尺寸的）：照内容读；`show=off` 才是 `\phantom`
                let shown =
                    val(c, "phantPr", "show").is_none_or(|v| !matches!(v, "0" | "off" | "false"));
                if shown {
                    Node::Bundle(body)
                } else {
                    Node::Phantom(body)
                }
            }
            // 嵌在公式里的公式：照里面的读
            "oMath" => Node::Bundle(self.row(c)),
            _ => {
                self.unsure.push(format!("元素 m:{name}"));
                Node::Unknown(format!("m:{name}"))
            }
        })
    }
}

/// `w:` 命名空间的子元素
fn child_w<'a, 'i>(n: X<'a, 'i>, name: &str) -> Option<X<'a, 'i>> {
    n.children().find(|c| {
        c.is_element() && c.tag_name().namespace() == Some(NS_W) && c.tag_name().name() == name
    })
}

/// 正文字的粗、斜：`w:rPr` 的 `w:b`、`w:i`，或 `m:sty` 是 `b`、`bi`
fn prose_of(wrpr: Option<X>, sty: Option<&str>) -> Prose {
    let on = |name: &str| {
        wrpr.and_then(|p| child_w(p, name))
            .is_some_and(|e| !matches!(e.attribute((NS_W, "val")), Some("0" | "false" | "off")))
    };
    Prose {
        bold: on("b") || matches!(sty, Some("b" | "bi")),
        italic: on("i") || sty == Some("bi"),
    }
}

/// 矩阵每列的对齐（`m:mcs` 里的 `m:mc`，`m:count` 几列一组；没盖到的列居中，Word 的默认）；全居中交空的
fn col_jcs(m: X, width: usize) -> Vec<ColJc> {
    let mut out = Vec::new();
    if let Some(mcs) = child(m, "mPr").and_then(|p| child(p, "mcs")) {
        for mc in mcs.children().filter(|c| is_m(c, "mc")) {
            let n = val(mc, "mcPr", "count")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(1)
                .min(width.saturating_sub(out.len()));
            let jc = match val(mc, "mcPr", "mcJc") {
                Some("left") => ColJc::Left,
                Some("right") => ColJc::Right,
                _ => ColJc::Center,
            };
            out.extend(std::iter::repeat_n(jc, n));
        }
    }
    out.resize(width, ColJc::Center);
    if out.iter().all(|c| *c == ColJc::Center) {
        out.clear();
    }
    out
}

/// 带 `m:opEmu` 的 `m:box` 里只有一个箭头（→ ←）在下的 `m:groupChr`：交回箭头和那个 `m:groupChr`
fn arrow<'a, 'i>(b: X<'a, 'i>) -> Option<(char, X<'a, 'i>)> {
    if !flag(b, "boxPr", "opEmu") {
        return None;
    }
    let e = child(b, "e")?;
    let mut kids = e
        .children()
        .filter(|c| c.is_element() && !c.tag_name().name().ends_with("Pr"));
    let g = kids.next().filter(|g| is_m(g, "groupChr"))?;
    if kids.next().is_some() || val(g, "groupChrPr", "pos").is_some_and(|p| p == "top") {
        return None;
    }
    let chr = chr(g, "groupChrPr", "chr", '\u{23DF}')?;
    matches!(chr, '→' | '←').then_some((chr, g))
}

/// 修订里整个删掉的结构：Word 在它的属性 `*Pr/m:ctrlPr` 下面写 `w:del`
fn deleted(c: X) -> bool {
    c.children()
        .filter(|p| p.is_element() && p.tag_name().name().ends_with("Pr"))
        .filter_map(|p| child(p, "ctrlPr"))
        .any(|cp| {
            cp.children().any(|d| {
                d.tag_name().namespace() == Some(NS_W)
                    && matches!(d.tag_name().name(), "del" | "moveFrom")
            })
        })
}

/// 接上一串元素（修订、内容控件里的）：字照样和前面的接上
fn append(out: &mut Row, nodes: Row) {
    for n in nodes {
        match n {
            Node::Run { text, style } => push_run(out, text, style),
            Node::Text(t, p) => push_text(out, t, p),
            n => out.push(n),
        }
    }
}

/// 加一段正文字：前一样也是同样粗斜的正文字就接上（`\text{x=(}\text{1}` 写成一个）
fn push_text(out: &mut Row, text: String, prose: Prose) {
    if let Some(Node::Text(t, p)) = out.last_mut()
        && *p == prose
    {
        t.push_str(&text);
        return;
    }
    out.push(Node::Text(text, prose));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(xml: &str) -> (Row, Vec<String>) {
        let full = format!(r#"<m:oMath xmlns:m="{NS_M}" xmlns:w="{NS_W}">{xml}</m:oMath>"#);
        let doc = roxmltree::Document::parse(&full).unwrap();
        read(doc.root_element())
    }

    #[test]
    fn runs_merge_and_revisions_follow_read() {
        let (row, unsure) = parse(
            r#"<m:r><m:t>l</m:t></m:r><m:r><m:t>im</m:t></m:r><w:del><m:r><w:delText>x</w:delText></m:r></w:del><w:ins><m:r><m:t>y</m:t></m:r></w:ins>"#,
        );
        assert!(unsure.is_empty());
        assert_eq!(
            row,
            vec![Node::Run {
                text: "limy".into(),
                style: Style::default()
            }]
        );
    }

    #[test]
    fn deleted_structures_and_phantoms() {
        let (row, _) = parse(
            r#"<m:f><m:fPr><m:ctrlPr><w:del w:id="1" w:author="a"><w:rPr/></w:del></m:ctrlPr></m:fPr><m:num/><m:den/></m:f><m:r><m:t>x</m:t></m:r>"#,
        );
        assert_eq!(row.len(), 1);
        let (row, _) = parse(r#"<m:phant><m:e><m:r><m:t>x</m:t></m:r></m:e></m:phant>"#);
        assert!(matches!(row[0], Node::Bundle(_)));
        let (row, _) = parse(
            r#"<m:phant><m:phantPr><m:show m:val="off"/></m:phantPr><m:e><m:r><m:t>x</m:t></m:r></m:e></m:phant>"#,
        );
        assert!(matches!(row[0], Node::Phantom(_)));
    }

    #[test]
    fn defaults_and_unknowns() {
        let (row, unsure) = parse(r#"<m:d><m:e><m:r><m:t>x</m:t></m:r></m:e></m:d><m:foo/>"#);
        assert!(matches!(
            row[0],
            Node::Delim {
                open: Some('('),
                close: Some(')'),
                sep: '|',
                ..
            }
        ));
        assert_eq!(row[1], Node::Unknown("m:foo".into()));
        assert_eq!(unsure, ["元素 m:foo"]);
    }
}
