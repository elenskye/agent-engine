//! 公式（设计稿 §12.2）：读成 LaTeX，LaTeX 写成公式。
//!
//! 读写共用一棵树（`ast`）和一份符号表（`symbols`）：读 OMML → 树（`omml_read`）→ LaTeX（`latex_write`）；
//! 写 LaTeX → 树（`latex_read`）→ OMML（`omml_write`），`compile` 写完照读的路读回来自查。
//! MathType、老公式编辑器这类嵌入对象（OLE）读不出，列出来（`Kind::Ole`），建议看页图。

pub mod ast;
pub mod edit;
pub mod latex_read;
pub mod latex_write;
pub mod omml_read;
pub mod omml_write;
pub mod symbols;

use roxmltree::Node as X;
use serde::Serialize;

use crate::document::Document;
use crate::dom::is_ns as is;
use crate::equation_numbers as equations;
use crate::error::Error;
use crate::outline;
use crate::read::{Container, Parts, ReadOptions, View};
use crate::{NS_M, NS_W, Result};
use ast::Row;

/// 公式是哪一种
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Word 自己的公式（OMML）
    Omml,
    /// 嵌入对象（MathType、公式编辑器 3.0……）：读不出
    Ole,
}

/// 列出来的一个公式
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Formula {
    /// 全文第几个（从 1 起，按正文的段落顺序，表格、文本框里的也算；兼容副本不算）
    pub index: usize,
    /// 所在的正文段落编号（和「读」一样）
    pub para: usize,
    pub container: Container,
    /// 给人看的位置：「第 52 段」「表格 2 第 3 行第 1 格（第 52 段）」
    pub label: String,
    /// 独立公式（单独成段、`m:oMathPara`）；不然是行内的
    pub display: bool,
    /// LaTeX；嵌入对象是空的
    pub latex: String,
    /// 编号（「（2.1）」），同一段、下一段（段落标记隐藏）、同一行的另一格里的
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
    /// 字编号、SEQ 域；没编号时不交。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number_mode: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number_para: Option<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bookmarks: Vec<String>,
    /// 读不准的几处（认不出的元素、符号）：LaTeX 里写成 `\text{?}` 或 `\text{符号}`
    pub unsure: Vec<String>,
    pub kind: Kind,
    /// 嵌入对象是什么（「MathType」「公式编辑器 3.0」）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
}

/// 一个 `m:oMath` 读成 LaTeX：LaTeX 和读不准的几处
pub fn latex_of(omath: X) -> (String, Vec<String>) {
    latex_with(omath, None)
}

pub(crate) fn latex_with(omath: X, cancel: Option<&engine_core::Cancel>) -> (String, Vec<String>) {
    let (row, mut unsure) = omml_read::read_with(omath, cancel);
    if cancel.is_some_and(|c| c.check().is_err()) {
        return Default::default();
    }
    let (latex, more) = latex_write::latex(&row);
    unsure.extend(more);
    (latex, unsure)
}

/// 嵌入对象的 ProgID 是公式的：交回给人看的名字
pub fn ole_program(prog_id: &str) -> Option<&'static str> {
    let p = prog_id.trim();
    if p.starts_with("Equation.DSMT") || p.starts_with("MathType") {
        Some("MathType")
    } else if p == "Equation.3" || p == "Equation.2" {
        Some("公式编辑器 3.0")
    } else if p.starts_with("Equation.AxMath") {
        Some("AxMath")
    } else if p.starts_with("Equation.") {
        Some("公式对象")
    } else {
        None
    }
}

/// 段落自己的一个公式（不算文本框里的段落的）
#[derive(Clone, Copy, Debug)]
pub(crate) enum Own<'a, 'i> {
    Omml { node: X<'a, 'i>, display: bool },
    Ole { prog_id: &'a str },
}

/// 段落 `p` 自己的公式，按先后：`m:oMath`（在 `m:oMathPara` 里的是独立公式）和公式的嵌入对象
pub(crate) fn own<'a, 'i>(p: X<'a, 'i>) -> Vec<Own<'a, 'i>> {
    let mut out = Vec::new();
    for d in p.descendants().skip(1).filter(|d| d.is_element()) {
        let mine = d
            .ancestors()
            .skip(1)
            .find(|a| is(a, NS_W, "p"))
            .map(|a| a.id())
            == Some(p.id());
        if !mine {
            continue;
        }
        if is(&d, NS_M, "oMath") {
            if d.ancestors().skip(1).any(|a| is(&a, NS_M, "oMath")) {
                continue;
            }
            // 数学书签的 REF 结果也用 oMath，公式序号不能因此移动。
            if d.prev_siblings()
                .skip(1)
                .flat_map(|n| n.children())
                .find_map(|c| c.attribute((NS_W, "fldCharType")))
                == Some("separate")
                && d.prev_siblings()
                    .skip(1)
                    .take_while(|r| {
                        !r.children()
                            .any(|c| c.attribute((NS_W, "fldCharType")) == Some("begin"))
                    })
                    .flat_map(|r| r.children())
                    .filter(|c| is(c, NS_W, "instrText"))
                    .any(|t| t.text().unwrap_or("").trim_start().starts_with("REF "))
            {
                continue;
            }
            let display = d.parent().is_some_and(|x| is(&x, NS_M, "oMathPara"));
            out.push(Own::Omml { node: d, display });
        } else if d.tag_name().name() == "OLEObject"
            && let Some(prog) = d.attribute("ProgID")
            && ole_program(prog).is_some()
        {
            out.push(Own::Ole { prog_id: prog });
        }
    }
    out
}

/// 编号就在公式这一段的末尾：「公式 编号」、两个公式中间有字的、手打点线的（排版认的几种，
/// `equation_numbers.rs`）。交回编号和「是不是中间有字的」（那种编号给这一段最后一个公式）
pub(crate) fn same_para_number(toks: &[equations::Tok]) -> Option<(String, bool)> {
    if let Some(n) = equations::number_of(toks) {
        return Some((n, false));
    }
    if let Some(n) = equations::number_words(toks) {
        return Some((n, true));
    }
    equations::number_leader(toks).map(|(n, _)| (n, false))
}

/// 公式所在段的编号：同一段（「公式 编号」、中间有字、手打点线）、段落标记隐藏的下一段、表格同一行的另一格
fn number_of(p: X, next: Option<X>) -> Option<String> {
    let toks = equations::tokens(p);
    if let Some((n, _)) = same_para_number(&toks) {
        return Some(n);
    }
    if equations::formula_only(&toks, true) {
        if equations::hidden_mark(p)
            && let Some(n) = next.and_then(|q| equations::number_only(&equations::tokens(q)))
        {
            return Some(n);
        }
        if let Some(tr) = p.ancestors().find(|a| is(a, NS_W, "tr"))
            && let Some((f, _, n)) = equations::table_row(tr)
            && f.id() == p.id()
        {
            return Some(n);
        }
    }
    None
}

/// 正文（含表格、文本框）里的全部公式，按段落顺序。兼容副本里的不算
pub fn list(doc: &Document) -> Result<Vec<Formula>> {
    list_cancellable(doc, &engine_core::Cancel::new())
}

pub(crate) fn list_cancellable(
    doc: &Document,
    cancel: &engine_core::Cancel,
) -> Result<Vec<Formula>> {
    cancel.check()?;
    let reading = crate::read::read_for_math(
        &doc.view(),
        &ReadOptions {
            from: 1,
            limit: usize::MAX,
            max_chars: usize::MAX,
            parts: Parts {
                body: true,
                notes: false,
                headers: false,
                comments: false,
                revisions: false,
            },
            view: View::Plain,
        },
        cancel,
    )?;
    let main = doc.main_part();
    let xml = doc.package().get_str(main)?;
    let tree = outline::parse(&xml).map_err(|e| e.in_part(main))?;
    let ps = crate::patch::body_paras(&tree);
    let mut out = Vec::new();
    for (i, p) in ps.iter().enumerate() {
        cancel.check()?;
        let Some(info) = reading.paras.get(i) else {
            break;
        };
        if info.copy {
            continue;
        }
        let found = own(*p);
        if found.is_empty() {
            continue;
        }
        let toks = equations::tokens(*p);
        let words = same_para_number(&toks).is_some_and(|x| x.1);
        let alone = equations::formula_only(&toks, true) || same_para_number(&toks).is_some();
        let number = number_of(*p, ps.get(i + 1).copied());
        let last = found.len() - 1;
        let mut number_p = *p;
        if number.is_some() && same_para_number(&toks).is_none() {
            if equations::hidden_mark(*p)
                && let Some(q) = ps.get(i + 1)
                && equations::number_only(&equations::tokens(*q)).is_some()
            {
                number_p = *q;
            } else if let Some((first, q, _)) = p
                .ancestors()
                .find(|n| is(n, NS_W, "tr"))
                .and_then(equations::table_row)
                && first == *p
            {
                number_p = q;
            }
        }
        for (k, f) in found.into_iter().enumerate() {
            // 编号给谁：段里只有一个公式的给它；中间有字的给最后一个
            let single = last == 0 || (words && k == last);
            let base = Formula {
                index: out.len() + 1,
                para: info.para,
                container: info.container.clone(),
                label: info.label.clone(),
                display: false,
                latex: String::new(),
                number: None,
                number_mode: None,
                number_para: None,
                bookmarks: Vec::new(),
                unsure: Vec::new(),
                kind: Kind::Omml,
                program: None,
            };
            let mut item = match f {
                Own::Omml { node, display } => {
                    cancel.check()?;
                    let (latex, unsure) = latex_with(node, Some(cancel));
                    cancel.check()?;
                    // Word 自己的编号（`#(1.3)`）读成了 `\tag{1.3}`
                    let tagged = tag_of(&latex);
                    let display = display || alone || tagged.is_some();
                    Formula {
                        display,
                        number: number.clone().filter(|_| display && single).or(tagged),
                        latex,
                        unsure,
                        ..base
                    }
                }
                Own::Ole { prog_id } => Formula {
                    display: alone,
                    number: number.clone().filter(|_| alone && single),
                    kind: Kind::Ole,
                    program: ole_program(prog_id).map(str::to_string),
                    ..base
                },
            };
            if item.number.is_some() {
                let q = if tag_of(&item.latex).is_some() {
                    *p
                } else {
                    number_p
                };
                item.number_para = if q == *p {
                    Some(info.para)
                } else {
                    ps.iter().position(|x| *x == q).map(|n| n + 1)
                };
                item.number_mode = Some(
                    if crate::fields::codes_in(q)
                        .iter()
                        .any(|code| crate::fields::seq_name(code).is_some())
                    {
                        "seq"
                    } else {
                        "text"
                    },
                );
                item.bookmarks = q
                    .descendants()
                    .filter(|x| is(x, NS_W, "bookmarkStart"))
                    .filter_map(|x| x.attribute((NS_W, "name")))
                    .map(str::to_string)
                    .collect();
            }
            out.push(item);
        }
    }
    cancel.check()?;
    Ok(out)
}

/// LaTeX 里第一个 `\tag{X}`：交回「(X)」；`\tag*{X}`（编号是别的写法）交回 X
pub(crate) fn tag_of(latex: &str) -> Option<String> {
    let (at, star) = match (latex.find(r"\tag{"), latex.find(r"\tag*{")) {
        (Some(i), _) => (i + r"\tag{".len(), false),
        (None, Some(i)) => (i + r"\tag*{".len(), true),
        (None, None) => return None,
    };
    let mut depth = 1;
    for (i, c) in latex[at..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    let inner = &latex[at..at + i];
                    return Some(if star {
                        // 全角括号和数字分属正文、数学 run 时，LaTeX 保留字体，编号只取显示文字。
                        inner
                            .replace(r"\text{（}", "（")
                            .replace(r"\text{）}", "）")
                    } else {
                        format!("({inner})")
                    });
                }
            }
            _ => {}
        }
    }
    None
}

/// 字面编号写成公式里的 `\tag`（Word 自己的编号写法：方程组一行，行末 `#` 后面是编号）：半角括号里只有数字、点的
/// （`(3.2)`）写成 `\tag{3.2}`，别的（全角括号、带「式」、带字母、带连字符的）原样当正文字写成 `\tag*{（3.2）}`
/// （`(2-1)` 的 `-` 在公式里是减号，Word 两边加空）。两种读回来的编号（[`tag_of`]）都和 `number` 一样
pub fn tag_latex(number: &str) -> String {
    let n = number.trim();
    if let Some(inner) = n.strip_prefix('(').and_then(|x| x.strip_suffix(')'))
        && !inner.is_empty()
        && inner.chars().all(|c| c.is_ascii_digit() || c == '.')
        && inner.starts_with(|c: char| c.is_ascii_digit())
    {
        return format!(r"\tag{{{inner}}}");
    }
    let mut esc = String::new();
    for c in n.chars() {
        match c {
            '\\' => esc.push_str(r"\textbackslash{}"),
            '{' | '}' | '#' | '$' | '%' | '&' | '_' => {
                esc.push('\\');
                esc.push(c);
            }
            '^' => esc.push_str(r"\^{}"),
            '~' => esc.push_str(r"\~{}"),
            c => esc.push(c),
        }
    }
    format!(r"\tag*{{{esc}}}")
}

/// LaTeX 加上编号（[`tag_latex`]）写成公式
pub fn compile_numbered(latex: &str, number: &str) -> Result<Written> {
    // 公式自己已经带编号（`\tag`，或多行里某一行末尾「\qquad (2)」这种读成编号的）：两个编号会叠在一起
    let has_number = |row: &Row| {
        row.iter().any(|n| {
            matches!(n, ast::Node::Lines { rows } if rows.iter().any(|r| {
                r.iter().any(|x| matches!(x, ast::Node::Run { text, .. } if text.ends_with('#')))
            }))
        })
    };
    let row = latex_read::parse(bare(latex)).map_err(|e| Error::BadLatex {
        at: Some(e.at),
        what: e.what,
    })?;
    if has_number(&row) {
        return Err(Error::BadLatex {
            at: None,
            what: "公式里已经有编号（\\tag 或行末的编号），不要再另给编号".into(),
        });
    }
    compile(&format!("{} {}", bare(latex), tag_latex(number)))
}

/// 两头的 `$`、`$$`、`\[ \]`、`\( \)` 去掉
pub(crate) fn bare(latex: &str) -> &str {
    let s = latex.trim();
    let s = [("$$", "$$"), ("$", "$"), (r"\[", r"\]"), (r"\(", r"\)")]
        .iter()
        .find_map(|(a, b)| s.strip_prefix(a).and_then(|x| x.strip_suffix(b)))
        .unwrap_or(s);
    s.trim()
}

/// 编号在公式里的样子：方程组一行里 `#` 后面的几样（改公式里的编号时只换这一截）
pub(crate) fn number_nodes(number: &str) -> Result<Row> {
    let row =
        latex_read::parse(&format!("x {}", tag_latex(number))).map_err(|e| Error::BadLatex {
            at: None,
            what: e.what,
        })?;
    if let [ast::Node::Lines { rows }] = row.as_slice()
        && let [r] = rows.as_slice()
        && let Some(i) = r
            .iter()
            .position(|n| matches!(n, ast::Node::Run { text, .. } if text.ends_with('#')))
    {
        return Ok(r[i + 1..].to_vec());
    }
    Err(Error::Internal("编号写不成公式里的一截".into()))
}

/// 规范化以后比 LaTeX（测试和写公式时的读回比对用）：拆成记号（命令、单个字），去掉空白
pub fn tokens(latex: &str) -> Vec<String> {
    let cs: Vec<char> = latex.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '\\' {
            let mut j = i + 1;
            while j < cs.len() && cs[j].is_ascii_alphabetic() {
                j += 1;
            }
            if j == i + 1 && j < cs.len() {
                j += 1; // `\{`、`\,`、`\\`
            }
            out.push(cs[i..j].iter().collect());
            i = j;
        } else {
            out.push(c.to_string());
            i += 1;
        }
    }
    out
}

/// LaTeX 写成的公式：树和读回来的规范写法
#[derive(Clone, Debug, PartialEq)]
pub struct Written {
    pub row: Row,
    /// 写成 OMML 再读回来的 LaTeX（`latex_write` 的写法）
    pub latex: String,
}

/// 解析并自查：树 → OMML → 用 `omml_read` 读回 → `latex_write`，和 `latex_write(树)` 按 [`tokens`] 比；
/// 读回有 unsure、或对不上，报 `Error::BadLatex`（`at` 是 None）。`latex` 是读回来的规范写法。
///
/// 自查查得出：写出的 XML 不合格、`omml_read` 认不出的元素和符号、写和读两边结构对不上（LaTeX 记号看得出的那些）。
/// 查不出：只在 OMML 里不同、LaTeX 记号一样的（上下限在旁边还是上下、不画框的组、字的样式里 `latex_write` 不写的）、
/// 解析本身认错了（两边照同一棵错树写读，照样一样）、Word 显示上的问题（空的作用对象显示虚线框）。
/// `parse` 不出 `Node::Unknown`（`omml_write` 碰到它写成正文字「?」，读回不报 unsure），所以不另查。
pub fn compile(latex: &str) -> Result<Written> {
    let row = latex_read::parse(latex).map_err(|e| Error::BadLatex {
        at: Some(e.at),
        what: e.what,
    })?;
    let bad = |what: String| Error::BadLatex { at: None, what };
    let ns = omml_write::Ns {
        m: "m",
        w: "w",
        declare_m: false,
    };
    let xml = format!(
        r#"<x xmlns:m="{NS_M}" xmlns:w="{NS_W}">{}</x>"#,
        omml_write::omath(&row, &ns)
    );
    let doc = roxmltree::Document::parse(&xml)
        .map_err(|e| Error::Internal(format!("写出的公式 XML 不合格：{e}")))?;
    let Some(omath) = doc.root_element().first_element_child() else {
        return Err(Error::Internal("写出的公式是空的".into()));
    };
    let (back, mut unsure) = omml_read::read(omath);
    let (back_latex, more) = latex_write::latex(&back);
    unsure.extend(more);
    if !unsure.is_empty() {
        return Err(bad(format!(
            "写成 Word 公式后有读不准的地方：{}",
            unsure.join("、")
        )));
    }
    let (want, _) = latex_write::latex(&row);
    if tokens(&want) != tokens(&back_latex) {
        return Err(bad(format!("写成 Word 公式后读回来不一样：{back_latex}")));
    }
    Ok(Written {
        row,
        latex: back_latex,
    })
}

/// Word 另存后数学域的代码用 m:t，域边界仍是 w:fldChar。
pub(crate) fn instruction(n: X) -> bool {
    n.has_tag_name((crate::NS_M, "t"))
        && n.parent().is_some_and(|r| {
            r.prev_siblings()
                .skip(1)
                .filter(|s| s.is_element())
                .filter_map(|s| {
                    s.children()
                        .find_map(|c| c.attribute((crate::NS_W, "fldCharType")))
                })
                .next()
                == Some("begin")
        })
}

#[cfg(test)]
#[test]
fn long_equation_cancel() {
    let xml = format!(
        r#"<w:document xmlns:w="{}" xmlns:m="{}"><w:body><w:p><m:oMath>{}</m:oMath></w:p></w:body></w:document>"#,
        crate::NS_W,
        crate::NS_M,
        "<m:r><m:t>x</m:t></m:r>".repeat(50000)
    );
    let mut pkg = crate::package::Package::new();
    pkg.set("[Content_Types].xml", b"<Types/>".to_vec());
    pkg.set("word/document.xml", xml.into_bytes());
    let doc = Document::open(&pkg.write().unwrap()).unwrap();
    let cancel = engine_core::Cancel::new();
    std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            cancel.cancel()
        });
        let now = std::time::Instant::now();
        assert!(matches!(
            list_cancellable(&doc, &cancel),
            Err(crate::Error::Cancelled)
        ));
        assert!(now.elapsed().as_secs() < 5);
    });
}
