//! 1.2.0 第 14 期补的编号公式写法（`docs/decisions/0028`）：在 `build_extras()` 的论文末尾加一章「3 公式的几种写法」——
//! 两个公式中间有字的（「，」、分开几个 run 的「和」）、中间的字太长 / 带句号的（不算）、手打点线的（「…」「．」、
//! 半角点和间隔号夹空格、点线和编号在同一个 run 里）、Word 自己的编号写法（引擎写的、Word 打的括号 `m:d`、
//! 没写 `m:maxDist` 的）。全部为虚构内容。

use super::{p, r, sid::H1};
use crate::math::omml_write::{self, Ns};
use crate::package::Package;

fn omath(text: &str) -> String {
    format!(
        "<m:oMath><m:r><m:t>{}</m:t></m:r></m:oMath>",
        crate::xml::escape_text(text)
    )
}

/// Word 自己的编号写法（`word_math_edit` 写的那种）
fn native(latex: &str, number: &str) -> String {
    let written = crate::math::compile_numbered(latex, number).expect("样本公式");
    let ns = Ns {
        m: "m",
        w: "w",
        declare_m: false,
    };
    omml_write::omath_para(&written.row, &ns)
}

/// 新加的几段（`build_equations` 插在最后的分节前面）
pub fn equation_paragraphs() -> Vec<String> {
    let spread = r#"<m:eqArrPr><m:maxDist m:val="1"/></m:eqArrPr>"#;
    vec![
        p(Some(H1), "", &r("3 公式的几种写法")),
        // 两个公式中间有字
        p(
            None,
            "",
            &format!(
                "{}{}{}{}{}",
                r("  "),
                omath("a=b"),
                r("，"),
                omath("c=d"),
                r("    （3.1）")
            ),
        ),
        p(
            None,
            "",
            &format!(
                "{}{}{}{}{}{}",
                omath("u=v"),
                r("  "),
                r("和"),
                r(" "),
                omath("w=z"),
                r(" （3.2）")
            ),
        ),
        // 中间的字太长、带句号：不算
        p(
            None,
            "",
            &format!(
                "{}{}{}{}",
                omath("p=q"),
                r("，这里夹的字太长已经成句"),
                omath("r=s"),
                r("（3.3）")
            ),
        ),
        p(
            None,
            "",
            &format!(
                "{}{}{}{}",
                omath("g=h"),
                r("。"),
                omath("k=l"),
                r("（3.4）")
            ),
        ),
        // 手打点线
        p(
            None,
            "",
            &format!(
                "{}{}{}{}",
                r("    "),
                omath("x=1"),
                r("……………………"),
                r("（3.5）")
            ),
        ),
        p(
            None,
            "",
            &format!("{}{}", omath("y=2"), r("．．．．．．(3.6)")),
        ),
        p(
            None,
            "",
            &format!("{}{}{}", omath("z=3"), r(" . . . · · · "), r("(3.7)  ")),
        ),
        // Word 自己的编号写法：引擎写的、Word 打的括号、没写 maxDist 的
        p(None, "", &native("x+y=z", "（3.8）")),
        p(
            None,
            "",
            &format!(
                "<m:oMathPara><m:oMath><m:eqArr>{spread}<m:e><m:r><m:t>E=m#</m:t></m:r><m:d><m:e><m:r><m:t>3.9</m:t></m:r></m:e></m:d></m:e></m:eqArr></m:oMath></m:oMathPara>"
            ),
        ),
        p(
            None,
            "",
            "<m:oMathPara><m:oMath><m:eqArr><m:e><m:r><m:t>F=ma#（3.10）</m:t></m:r></m:e></m:eqArr></m:oMath></m:oMathPara>",
        ),
    ]
}

pub fn build_equations() -> Package {
    let mut pkg = super::build_extras();
    let doc = pkg.get_str("word/document.xml").unwrap();
    let at = doc.rfind("<w:sectPr").unwrap();
    let mut out = doc[..at].to_string();
    out.push_str(&equation_paragraphs().concat());
    out.push_str(&doc[at..]);
    pkg.set("word/document.xml", out.into_bytes());
    pkg
}
