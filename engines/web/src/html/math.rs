//! 公式（v0.5 Phase 6）：MathML 里写了 TeX 的（`<annotation encoding="application/x-tex">`，LaTeXML 的 `alttext`），
//! 正文里只留 TeX：行内 `$…$`，单独一行的 `$$…$$`。不然 MathML 的字和 TeX 会连着写两遍（arXiv 网页版：`dkd_{k}`）。
//!
//! - 只在 `article` 模式（`full` 模式照 Pith 的 `html_text`，不读 `<math>`）。
//! - 先换成占位的字（私用区字符包着序号），转完 Markdown 再换回 TeX：TeX 里的 `_`、`\` 不被 Markdown 转义。
//! - LaTeXML 把单独一行的公式排在表格里（`table.ltx_equation`，左右是空格子、右边是编号）：整张表换成一段
//!   「`$$公式$$` (1)」，不出空表头的表。
//! - 没写 TeX 的 MathML（MDN 的示例这类）照原样。

use dom_query::{Document, NodeRef, Selection};

/// 占位的开头、结尾（Unicode 私用区，网页里几乎不会有）。
const OPEN: char = '\u{E000}';
const CLOSE: char = '\u{E001}';

/// 换下来的公式：TeX、是不是单独一行的。
pub(super) struct Formulas(Vec<(String, bool)>);

impl Formulas {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// 网页里有写了 TeX 的公式就换成占位的字，交回改过的网页；没有交 `None`。
pub(super) fn hold(html: &str) -> Option<(String, Formulas)> {
    if !html.contains("<math") && !html.contains("<MATH") {
        return None;
    }
    let doc = Document::from(html);
    let mut found = Vec::new();
    // 先处理 LaTeXML 的公式表：一行一段
    for table in doc
        .select("table.ltx_equation, table.ltx_equationgroup, table.ltx_eqn_table")
        .nodes()
    {
        let mut lines = Vec::new();
        for row in Selection::from(*table).select("tr").nodes() {
            let row = Selection::from(*row);
            let maths: Vec<String> = row
                .select("math")
                .nodes()
                .iter()
                .filter_map(|m| tex_of(m).map(|t| place(&mut found, t, true)))
                .collect();
            if maths.is_empty() {
                continue;
            }
            let number = row
                .select(".ltx_eqn_eqno, .ltx_tag_equation")
                .nodes()
                .first()
                .map(|n| n.text().trim().to_string())
                .filter(|n| !n.is_empty());
            let mut line = maths.join(" ");
            if let Some(n) = number {
                line += &format!(" {}", escape(&n));
            }
            lines.push(format!("<p>{line}</p>"));
        }
        if !lines.is_empty() {
            table.replace_with_html(lines.concat());
        }
    }
    for m in doc.select("math").nodes() {
        if let Some(tex) = tex_of(m) {
            let block = m
                .attr("display")
                .is_some_and(|d| d.trim().eq_ignore_ascii_case("block"));
            let held = place(&mut found, tex, block);
            m.replace_with_html(if block {
                format!("<p>{held}</p>")
            } else {
                format!("<span>{held}</span>")
            });
        }
    }
    if found.is_empty() {
        return None;
    }
    Some((doc.html().to_string(), Formulas(found)))
}

/// 转好的 Markdown 里把占位的字换回 TeX。表格里的 `|` 写成 `\|`，不拆格子。
pub(super) fn restore(md: &str, formulas: &Formulas) -> String {
    if formulas.is_empty() || !md.contains(OPEN) {
        return md.to_string();
    }
    let mut out = String::with_capacity(md.len());
    for line in md.split_inclusive('\n') {
        let in_table = line.trim_start().starts_with('|');
        let mut rest = line;
        while let Some(start) = rest.find(OPEN) {
            out.push_str(&rest[..start]);
            let after = &rest[start + OPEN.len_utf8()..];
            let Some(end) = after.find(CLOSE) else {
                out.push_str(&rest[start..]);
                rest = "";
                break;
            };
            let tex = after[..end]
                .parse::<usize>()
                .ok()
                .and_then(|n| formulas.0.get(n));
            match tex {
                Some((tex, block)) => {
                    let tex = if in_table {
                        tex.replace('|', "\\|")
                    } else {
                        tex.clone()
                    };
                    if *block {
                        out.push_str(&format!("$${tex}$$"));
                    } else {
                        out.push_str(&format!("${tex}$"));
                    }
                }
                None => {
                    out.push_str(&rest[start..start + OPEN.len_utf8() + end + CLOSE.len_utf8()])
                }
            }
            rest = &after[end + CLOSE.len_utf8()..];
        }
        out.push_str(rest);
    }
    out
}

/// 一个 `<math>` 的 TeX：`annotation` 写的 TeX，LaTeXML 的 `alttext`；都没有是 `None`。多行收成一行。
fn tex_of(m: &NodeRef) -> Option<String> {
    let annotated = Selection::from(*m)
        .select("annotation")
        .nodes()
        .iter()
        .find(|a| {
            a.attr("encoding")
                .is_some_and(|e| e.to_ascii_lowercase().contains("tex"))
        })
        .map(|a| a.text().to_string());
    let latexml = || {
        m.attr("class")
            .is_some_and(|c| c.contains("ltx_Math"))
            .then(|| m.attr("alttext").map(|a| a.to_string()))
            .flatten()
    };
    let tex = annotated.or_else(latexml)?;
    let tex = tex.split_whitespace().collect::<Vec<_>>().join(" ");
    // 维基百科写成 {\displaystyle …}：去掉外面这一层
    let tex = tex
        .strip_prefix("{\\displaystyle ")
        .and_then(|t| t.strip_suffix('}'))
        .map_or(tex.clone(), |t| t.trim().to_string());
    (!tex.is_empty()).then_some(tex)
}

fn place(found: &mut Vec<(String, bool)>, tex: String, block: bool) -> String {
    found.push((tex, block));
    format!("{OPEN}{}{CLOSE}", found.len() - 1)
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tex_replaces_mathml_once() {
        let html = r#"<p>keys of dimension <math class="ltx_Math" alttext="d_{k}" display="inline"><semantics><msub><mi>d</mi><mi>k</mi></msub><annotation encoding="application/x-tex">d_{k}</annotation></semantics></math>, and <math alttext="x"><mi>x</mi></math>.</p>
<table class="ltx_equation ltx_eqn_table"><tbody><tr><td></td><td><math class="ltx_Math" alttext="a|b" display="block"><mi>a</mi></math></td><td></td><td class="ltx_eqn_eqno"><span class="ltx_tag_equation">(1)</span></td></tr></tbody></table>"#;
        let (held, f) = hold(html).unwrap();
        assert!(!held.contains("<msub>") && !held.contains("ltx_eqn_table"));
        assert!(held.contains("<math alttext=\"x\">"), "没写 TeX 的照原样");
        // 公式表先换（0 号），行内的在后面（1 号）
        let md = format!(
            "keys of dimension {OPEN}1{CLOSE}, and x.\n\n{OPEN}0{CLOSE} (1)\n\n| a | {OPEN}0{CLOSE} |\n"
        );
        assert_eq!(
            restore(&md, &f),
            "keys of dimension $d_{k}$, and x.\n\n$$a|b$$ (1)\n\n| a | $$a\\|b$$ |\n"
        );
        assert!(held.contains("(1)"), "编号留着");
        assert!(hold("<p>no formulas</p>").is_none());
        let wiki = r#"<math><semantics><mi>x</mi><annotation encoding="application/x-tex">{\displaystyle x^{2}}</annotation></semantics></math>"#;
        let (_, f) = hold(wiki).unwrap();
        assert_eq!(restore(&format!("{OPEN}0{CLOSE}"), &f), "$x^{2}$");
    }
}
