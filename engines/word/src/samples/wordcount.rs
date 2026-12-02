//! 全文字数的规矩样本（v0.4 Phase 7）：一段一条在 Word 里实测过的规矩，`WORDCOUNT_CASES` 是每段 Word 自己数的字数
//! （2026-12-01 借本机 Word 的「字数统计」逐段数的，`tests/wordcount.rs` 核对）。全部为虚构内容。

use super::{DECL, W_NS_DECL, build};
use crate::package::Package;
use crate::xml::escape_text;

fn r(t: &str) -> String {
    format!(
        r#"<w:r><w:t xml:space="preserve">{}</w:t></w:r>"#,
        escape_text(t)
    )
}

fn rp(rpr: &str, t: &str) -> String {
    format!(
        r#"<w:r><w:rPr>{rpr}</w:rPr><w:t xml:space="preserve">{}</w:t></w:r>"#,
        escape_text(t)
    )
}

const HINT: &str = r#"<w:rFonts w:hint="eastAsia"/>"#;
const TNR: &str = r#"<w:rFonts w:eastAsia="Times New Roman"/>"#;

fn math(t: &str) -> String {
    format!(
        r#"<m:oMath><m:r><m:t xml:space="preserve">{}</m:t></m:r></m:oMath>"#,
        escape_text(t)
    )
}

fn macrobutton(t: &str) -> String {
    format!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> MACROBUTTON NoMacro {} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        escape_text(t)
    )
}

fn numbered(num: u32, body: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{num}"/></w:numPr></w:pPr>{body}</w:p>"#
    )
}

/// (这一段说的是什么, 段落 XML, Word 数出的字数)
pub fn wordcount_cases() -> Vec<(&'static str, String, usize)> {
    let p = |body: String| format!("<w:p>{body}</w:p>");
    vec![
        ("东亚字一个一个算，西文连着算", p(r("中文abc def")), 4),
        ("长破折号当空白", p(r("中—文 ab—cd")), 4),
        ("短破折号当空白", p(r("1996–2016")), 2),
        (
            "不间断空格当空白，em 空格不当",
            p(r("ab\u{a0}cd ef\u{2003}gh")),
            3,
        ),
        ("弯引号不带东亚提示：跟着西文", p(r("ab“cd”")), 1),
        (
            "弯引号带东亚提示：一个算一个",
            p(format!("{}{}{}", r("ab"), rp(HINT, "“"), r("cd"))),
            3,
        ),
        (
            "省略号带东亚提示",
            p(format!("{}{}{}", r("ab"), rp(HINT, "……"), r("cd"))),
            4,
        ),
        (
            "ñ 不在提示的范围里",
            p(format!("{}{}{}", r("ab"), rp(HINT, "ñ"), r("cd"))),
            1,
        ),
        ("两个以上的 - 后面另起一个词", p(r("--config a-b ab--")), 4),
        (
            "东亚字体是 Times New Roman：中文也连着算",
            p(rp(TNR, "中文测试，好的。")),
            1,
        ),
        (
            "东亚字体是别的西文字体：照常",
            p(rp(r#"<w:rFonts w:eastAsia="Arial"/>"#, "中文测试")),
            4,
        ),
        ("编号「第一章」3 个 + 正文", numbered(901, &r("中文")), 5),
        ("编号接着数到「第二章」", numbered(901, &r("绪论")), 5),
        (
            "「（1）」后面什么都不跟：和正文连着",
            numbered(902, &r("abc")),
            4,
        ),
        ("项目符号 • 不算", numbered(903, &r("abc")), 1),
        ("项目符号 ■ 算一个", numbered(904, &r("abc")), 2),
        (
            "只有分页符的编号段：编号不算",
            numbered(901, r#"<w:r><w:br w:type="page"/></w:r>"#),
            0,
        ),
        (
            "公式和前后的字连着",
            p(format!("{}{}{}", r("ab"), math("x+y"), r("cd"))),
            1,
        ),
        ("公式里逗号后的空格不隔开", p(math("w, d")), 1),
        ("公式里字母中间的空格隔开", p(math("a b")), 2),
        (
            "公式开头的空格隔开",
            p(format!("{}{}", r("60"), math(" β"))),
            2,
        ),
        (
            "MACROBUTTON：显示的字和前面连着，后面另起",
            p(format!("{}{}{}", r("ab"), macrobutton("[cd]"), r("ef"))),
            2,
        ),
        (
            "符号（w:sym）算一个字",
            p(format!(
                r#"{}<w:r><w:sym w:font="Symbol" w:char="F061"/></w:r>{}"#,
                r("a"),
                r("b")
            )),
            1,
        ),
    ]
}

/// 规矩样本：`build()` 的部件，正文换成 `wordcount_cases` 的各段，编号加四种
pub fn build_wordcount() -> Package {
    let mut pkg = build();
    let body: String = wordcount_cases().into_iter().map(|(_, x, _)| x).collect();
    let sect = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1800" w:bottom="1440" w:left="1800" w:header="851" w:footer="992" w:gutter="0"/></w:sectPr>"#;
    pkg.set(
        "word/document.xml",
        format!(r#"{DECL}<w:document {W_NS_DECL}><w:body>{body}{sect}</w:body></w:document>"#)
            .into_bytes(),
    );
    let lvl = |id: u32, fmt: &str, text: &str, suff: &str, rpr: &str| {
        format!(
            r#"<w:abstractNum w:abstractNumId="{id}"><w:multiLevelType w:val="multilevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="{fmt}"/><w:suff w:val="{suff}"/><w:lvlText w:val="{text}"/><w:lvlJc w:val="left"/>{rpr}</w:lvl></w:abstractNum>"#
        )
    };
    let symbol = r#"<w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol" w:hint="default"/></w:rPr>"#;
    let abs = [
        lvl(901, "chineseCounting", "第%1章", "space", ""),
        lvl(902, "decimal", "（%1）", "nothing", ""),
        lvl(903, "bullet", "\u{F0B7}", "tab", symbol),
        lvl(904, "bullet", "■", "tab", ""),
    ]
    .concat();
    let nums: String = (901..=904)
        .map(|i| format!(r#"<w:num w:numId="{i}"><w:abstractNumId w:val="{i}"/></w:num>"#))
        .collect();
    pkg.set(
        "word/numbering.xml",
        format!(r#"{DECL}<w:numbering {W_NS_DECL}>{abs}{nums}</w:numbering>"#).into_bytes(),
    );
    pkg
}
