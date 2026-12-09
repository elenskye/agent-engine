//! 摘要字数两种数法不一样的样本（1.2.0 第 14 期，`docs/decisions/0030`）：摘要里有破折号、带东亚提示的弯引号、
//! 自动编号的段。Pith 的数法（纯文字）19 字，Word「字数统计」的数法 21 字（破折号当空白、弯引号一个算一个、
//! 编号「（1）」算 3 个）。全部为虚构内容。

use super::{DECL, W_NS_DECL, build, sid};
use crate::package::Package;
use crate::xml::escape_text;

/// (Pith 的数法, Word 的数法)
pub const ABSTRACT_COUNTS: (usize, usize) = (19, 21);

fn r(rpr: &str, t: &str) -> String {
    format!(
        r#"<w:r>{rpr}<w:t xml:space="preserve">{}</w:t></w:r>"#,
        escape_text(t)
    )
}

/// 摘要两段（一段带破折号和东亚提示的弯引号，一段带自动编号「（1）」），前后是「摘  要」标题和关键词
pub fn build_abstract() -> Package {
    let mut pkg = build();
    let hint = r#"<w:rPr><w:rFonts w:hint="eastAsia"/></w:rPr>"#;
    let h1 = |t: &str| {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="{}"/></w:pPr>{}</w:p>"#,
            sid::H1,
            r("", t)
        )
    };
    let body = [
        h1("摘  要"),
        format!(
            "<w:p>{}{}{}{}{}</w:p>",
            r("", "本研究——基于"),
            r(hint, "“"),
            r("", "问卷"),
            r(hint, "”"),
            r("", "的分析。")
        ),
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="951"/></w:numPr></w:pPr>{}</w:p>"#,
            r("", "研究对象。")
        ),
        format!("<w:p>{}</w:p>", r("", "关键词：问卷；分析")),
        h1("1 引言"),
        format!("<w:p>{}</w:p>", r("", "正文。")),
    ]
    .concat();
    let sect = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1800" w:bottom="1440" w:left="1800" w:header="851" w:footer="992" w:gutter="0"/></w:sectPr>"#;
    pkg.set(
        "word/document.xml",
        format!(r#"{DECL}<w:document {W_NS_DECL}><w:body>{body}{sect}</w:body></w:document>"#)
            .into_bytes(),
    );
    pkg.set(
        "word/numbering.xml",
        format!(
            r#"{DECL}<w:numbering {W_NS_DECL}><w:abstractNum w:abstractNumId="951"><w:multiLevelType w:val="singleLevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:suff w:val="space"/><w:lvlText w:val="（%1）"/><w:lvlJc w:val="left"/></w:lvl></w:abstractNum><w:num w:numId="951"><w:abstractNumId w:val="951"/></w:num></w:numbering>"#
        )
        .into_bytes(),
    );
    pkg
}

/// 1.2.0 第 14 期的样本（写出时带 `v14-` 前缀；工具清单的例子用）
pub fn v14_checks() -> Vec<(&'static str, Package)> {
    vec![
        ("abstract", build_abstract()),
        ("tocs", super::build_tocs()),
    ]
}
