//! 1.2.0 第 14 期目录的样本（`v14-tocs.docx`，`decisions/0029`）：一份文档里三个正文目录和一个图表目录。全部虚构。
//!
//! - 目录一（`TOC \o "1-3"`）：前面有「目录」标题段，条目是旧的；
//! - 目录二（`TOC \o "1-2"`）：中间一条带分节符（`w:sectPr`，前面一节的页码是罗马数字），那一条链到「结果」；
//! - 目录三：简单域（`w:fldSimple`，`TOC \o "1-1"`），结果是一段旧字；
//! - 图表目录（`TOC \c "图"`）：不该动。
//!
//! 标题带自动编号：一级「第%1章」中文数字、后面跟空格，二级「%1.%2」（`isLgl`，阿拉伯数字）、后面跟制表符，
//! 三级「%1.%2.%3」后面什么都不跟；「参考文献」是一级标题但不编号（`numId` 0）。

use super::{DECL, W_NS_DECL, esc, p, r, sid, styles_xml};
use crate::package::Package;

const XMLNS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const TABS: &str = r#"<w:tabs><w:tab w:val="right" w:leader="dot" w:pos="8296"/></w:tabs>"#;

fn begin(code: &str) -> String {
    format!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">{}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
        esc(code)
    )
}

const END: &str = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;

/// 一条旧的目录条目：链接指到标题上的书签 `_Toc80000000{mark}`
fn stale(style: &str, mark: u32, text: &str, lead: &str, tail: &str, ppr: &str) -> String {
    p(
        Some(style),
        &format!("{TABS}{ppr}"),
        &format!(
            r#"{lead}<w:hyperlink w:anchor="_Toc80000000{mark}" w:history="1">{}<w:r><w:tab/></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGEREF _Toc80000000{mark} \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{}{END}</w:hyperlink>{tail}"#,
            r(text),
            r("9"),
        ),
    )
}

/// 标题；`mark` 不是 0 时带书签 `_Toc80000000{mark}`
fn head(style: &str, ilvl: u32, num: u32, mark: u32, text: &str) -> String {
    let body = if mark == 0 {
        r(text)
    } else {
        format!(
            r#"<w:bookmarkStart w:id="{mark}" w:name="_Toc80000000{mark}"/>{}<w:bookmarkEnd w:id="{mark}"/>"#,
            r(text)
        )
    };
    p(
        Some(style),
        &format!(r#"<w:numPr><w:ilvl w:val="{ilvl}"/><w:numId w:val="{num}"/></w:numPr>"#),
        &body,
    )
}

/// 段落：1 题目；2 目录标题；3–4 目录一；5 「Contents」；6–8 目录二（第 7 段带分节符）；9 目录三（简单域）；
/// 10 图表目录；11 第一章 绪论；12 正文；13 1.1 背景；14 1.1.1 数据；15 图题；16 1.2 方法；17 第二章 结果；
/// 18 2.1 讨论；19 参考文献；20 正文
pub fn build_tocs() -> Package {
    use sid::*;
    let front = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1800" w:bottom="1440" w:left="1800" w:header="851" w:footer="992" w:gutter="0"/><w:pgNumType w:fmt="upperRoman" w:start="1"/><w:cols w:space="425"/></w:sectPr>"#;
    let sect = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1800" w:bottom="1440" w:left="1800" w:header="851" w:footer="992" w:gutter="0"/><w:pgNumType w:start="1"/><w:cols w:space="425"/></w:sectPr>"#;
    let main = r#" TOC \o "1-3" \h \z \u "#;
    let second = r#" TOC \o "1-2" \h \z \u "#;
    let mut b = String::new();
    b.push_str(&p(Some(TITLE), "", &r("合成论文：目录测试")));
    b.push_str(&p(Some(TOC_HEADING), "", &r("目录")));
    b.push_str(&stale(TOC1, 1, "旧的第一条", &begin(main), "", ""));
    b.push_str(&stale(TOC2, 1, "旧的第二条", "", END, ""));
    b.push_str(&p(None, r#"<w:jc w:val="center"/>"#, &r("Contents")));
    b.push_str(&stale(TOC1, 1, "Old one", &begin(second), "", ""));
    b.push_str(&stale(TOC1, 2, "Old two", "", "", front));
    b.push_str(&stale(TOC2, 3, "Old three", "", END, ""));
    b.push_str(&p(
        Some(TOC1),
        TABS,
        &format!(
            r#"<w:fldSimple w:instr=" TOC \o &quot;1-1&quot; \h \z \u ">{}</w:fldSimple>"#,
            r("（旧的简单域目录）")
        ),
    ));
    b.push_str(&p(
        None,
        TABS,
        &format!(
            "{}{}{END}",
            begin(r#" TOC \h \z \c "图" "#),
            r("图 1 旧的图题")
        ),
    ));
    b.push_str(&head(H1, 0, 1, 1, "绪论"));
    b.push_str(&p(None, "", &r("正文第一段，没有真实内容。")));
    b.push_str(&head(H2, 1, 1, 0, "背景"));
    b.push_str(&head(H3, 2, 1, 0, "数据"));
    b.push_str(&p(
        Some(CAPTION),
        "",
        &format!(
            "{}{}{}",
            r("图 "),
            format_args!("{}{}{END}", begin(r#" SEQ 图 \* ARABIC "#), r("1")),
            r(" 合成示意图")
        ),
    ));
    b.push_str(&head(H2, 1, 1, 0, "方法"));
    b.push_str(&head(H1, 0, 1, 2, "结果"));
    b.push_str(&head(H2, 1, 1, 3, "讨论"));
    b.push_str(&head(H1, 0, 0, 0, "参考文献"));
    b.push_str(&p(None, "", &r("［1］虚构作者. 虚构的书［M］. 2026.")));

    let mut pkg = Package::new();
    let over = |part: &str, ty: &str| {
        format!(
            r#"<Override PartName="/word/{part}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{ty}+xml"/>"#
        )
    };
    pkg.set(
        "[Content_Types].xml",
        format!(
            r#"{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{}{}{}{}</Types>"#,
            over("document.xml", "document.main"),
            over("styles.xml", "styles"),
            over("settings.xml", "settings"),
            over("numbering.xml", "numbering"),
        )
        .into_bytes(),
    );
    let rel = |id: &str, ty: &str, target: &str| {
        format!(r#"<Relationship Id="{id}" Type="{REL}/{ty}" Target="{target}"/>"#)
    };
    pkg.set(
        "_rels/.rels",
        format!(
            r#"{DECL}<Relationships xmlns="{XMLNS}">{}</Relationships>"#,
            rel("rId1", "officeDocument", "word/document.xml")
        )
        .into_bytes(),
    );
    pkg.set(
        "word/_rels/document.xml.rels",
        format!(
            r#"{DECL}<Relationships xmlns="{XMLNS}">{}{}{}</Relationships>"#,
            rel("rIdStyles", "styles", "styles.xml"),
            rel("rIdSettings", "settings", "settings.xml"),
            rel("rIdNumbering", "numbering", "numbering.xml"),
        )
        .into_bytes(),
    );
    pkg.set("word/styles.xml", styles_xml().into_bytes());
    pkg.set(
        "word/settings.xml",
        format!(r#"{DECL}<w:settings {W_NS_DECL}><w:defaultTabStop w:val="420"/></w:settings>"#)
            .into_bytes(),
    );
    pkg.set(
        "word/numbering.xml",
        format!(
            r#"{DECL}<w:numbering {W_NS_DECL}><w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="multilevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="chineseCounting"/><w:pStyle w:val="{H1}"/><w:suff w:val="space"/><w:lvlText w:val="第%1章"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="0" w:firstLine="0"/></w:pPr></w:lvl><w:lvl w:ilvl="1"><w:start w:val="1"/><w:isLgl/><w:numFmt w:val="decimal"/><w:pStyle w:val="{H2}"/><w:lvlText w:val="%1.%2"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="567" w:hanging="567"/></w:pPr></w:lvl><w:lvl w:ilvl="2"><w:start w:val="1"/><w:isLgl/><w:numFmt w:val="decimal"/><w:pStyle w:val="{H3}"/><w:suff w:val="nothing"/><w:lvlText w:val="%1.%2.%3"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="0" w:firstLine="0"/></w:pPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
        )
        .into_bytes(),
    );
    pkg.set(
        "word/document.xml",
        format!(r#"{DECL}<w:document {W_NS_DECL}><w:body>{b}{sect}</w:body></w:document>"#)
            .into_bytes(),
    );
    pkg
}
