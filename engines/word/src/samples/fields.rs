//! 1.2.0 第 12 期域重算的样本（`v12-fields.docx`）：存着的结果故意是旧的，`fields::refresh` 该改成什么写在
//! [`fields_expected`]。全部虚构。
//!
//! 标题带多级编号（「第%1章」「%1.%2」）；图题 `图 {STYLEREF 1 \s}-{SEQ 图 \s 1}` 按章重编；表题用中文数字和罗马数字；
//! `\r` 重设、`\c` 重复、`\h` 隐藏、`\n` 下一个；`fldSimple`；`REF` 取字、`\r` 取编号、`\p` 上方下方；`NOTEREF`
//! 照分节的 `footnotePr`（小写罗马；settings 里另写的大写字母 Word 不管）；没定义的书签；跨段的目录域；代码里套着 `SEQ` 的公式域；脚注里的 `REF`；
//! `PAGEREF`（要排版，不算）；英文段里的 `\p` 和没定义的书签。

use super::{DECL, W_NS_DECL, esc, p, r, sid, styles_xml};
use crate::package::Package;

const XMLNS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// 一个复杂域（结果一个 run）
fn f(code: &str, result: &str) -> String {
    format!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">{}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        esc(code),
        r(result)
    )
}

fn bm(id: u32, name: &str, inner: &str) -> String {
    format!(r#"<w:bookmarkStart w:id="{id}" w:name="{name}"/>{inner}<w:bookmarkEnd w:id="{id}"/>"#)
}

fn head(style: &str, ilvl: u32, body: &str) -> String {
    p(
        Some(style),
        &format!(r#"<w:numPr><w:ilvl w:val="{ilvl}"/><w:numId w:val="1"/></w:numPr>"#),
        body,
    )
}

fn note_ref(id: u32) -> String {
    format!(
        r#"<w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:footnoteReference w:id="{id}"/></w:r>"#,
        sid::FOOTNOTE_REF
    )
}

fn fig(seq_code: &str, stale: &str, chap: &str, title: &str) -> String {
    format!(
        "{}{}{}{}{}",
        r("图 "),
        f(" STYLEREF 1 \\s ", chap),
        r("-"),
        f(seq_code, stale),
        r(title)
    )
}

/// 段落：1 第1章 绪论；2 带脚注 1 的段（书签包着脚注号）；3 REF 取字、`\p`、NOTEREF、没定义的书签；
/// 4 图 1-1（书签）；5 图 1-2；6 表 一；7 1.1 背景（书签）；8 REF `\r`；9 第2章 方法；10 图 2-1；
/// 11 `\r 5`；12 `\c`、`\h`；13 `\n`；14–15 跨段的目录域；16 REF 指 17 的表题；17 表 II（书签）；
/// 18 代码里套着 SEQ 的公式域；19 fldSimple 的 SEQ；20 带脚注 2 的段；21 NOTEREF、PAGEREF；22 英文段；
/// 23 STYLEREF 取标题的字。
pub fn build_fields() -> Package {
    use sid::*;
    let fig1 = "_Ref100000001";
    let mut b = String::new();
    // 1
    b.push_str(&head(H1, 0, &r("绪论")));
    // 2
    b.push_str(&p(
        None,
        "",
        &format!(
            "{}{}{}",
            r("本章引言"),
            bm(11, "_Ref200000001", &note_ref(1)),
            r("。")
        ),
    ));
    // 3
    b.push_str(&p(
        None,
        "",
        &format!(
            "{}{}{}{}{}{}{}{}",
            r("结构见"),
            f(&format!(" REF {fig1} \\h "), "图 1-3"),
            r("，在"),
            f(&format!(" REF {fig1} \\p \\h "), "上方"),
            r("；注"),
            f(" NOTEREF _Ref200000001 \\h ", "3"),
            r("；另见"),
            f(" REF _RefMissing \\h ", "图 1"),
        ),
    ));
    // 4
    b.push_str(&p(
        Some(CAPTION),
        "",
        &format!(
            "{}{}",
            bm(12, fig1, &fig(" SEQ 图 \\* ARABIC \\s 1 ", "5", "1", "")),
            r(" 系统结构")
        ),
    ));
    // 5
    b.push_str(&p(
        Some(CAPTION),
        "",
        &fig(" SEQ 图 \\* ARABIC \\s 1 ", "1", "1", " 数据流"),
    ));
    // 6
    b.push_str(&p(
        Some(CAPTION),
        "",
        &format!(
            "{}{}{}",
            r("表 "),
            f(" SEQ 表 \\* CHINESENUM3 ", "1"),
            r(" 符号")
        ),
    ));
    // 7
    b.push_str(&head(H2, 1, &bm(13, "_Ref300000001", &r("背景"))));
    // 8
    b.push_str(&p(
        None,
        "",
        &format!(
            "{}{}{}",
            r("详见第"),
            f(" REF _Ref300000001 \\r \\h ", "2.1"),
            r("节。")
        ),
    ));
    // 9
    b.push_str(&head(H1, 0, &r("方法")));
    // 10
    b.push_str(&p(
        Some(CAPTION),
        "",
        &fig(" SEQ 图 \\* ARABIC \\s 1 ", "3", "1", " 流程"),
    ));
    // 11
    b.push_str(&p(
        Some(CAPTION),
        "",
        &format!("{}{}{}", r("图 "), f(" SEQ 图 \\r 5 ", "2"), r(" 重设")),
    ));
    // 12
    b.push_str(&p(
        None,
        "",
        &format!(
            "{}{}{}{}",
            r("刚才是第"),
            f(" SEQ 图 \\c ", "1"),
            r("张"),
            f(" SEQ 图 \\h ", "x"),
        ),
    ));
    // 13
    b.push_str(&p(
        Some(CAPTION),
        "",
        &format!("{}{}{}", r("图 "), f(" SEQ 图 \\n ", "1"), r(" 下一个")),
    ));
    // 14–15：跨段的目录域
    b.push_str(&p(
        Some(TOC1),
        "",
        &format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-2" \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{}"#,
            r("第1章 绪论\t1")
        ),
    ));
    b.push_str(&p(
        Some(TOC1),
        "",
        &format!(
            r#"{}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
            r("第2章 方法\t2")
        ),
    ));
    // 16
    b.push_str(&p(
        None,
        "",
        &format!("{}{}", r("参数列在"), f(" REF _Ref400000001 \\h ", "表 IV")),
    ));
    // 17
    b.push_str(&p(
        Some(CAPTION),
        "",
        &format!(
            "{}{}",
            bm(
                14,
                "_Ref400000001",
                &format!("{}{}", r("表 "), f(" SEQ 表 \\* ROMAN ", "IV"))
            ),
            r(" 参数")
        ),
    ));
    // 18：代码里套着 SEQ 的公式域（不算、不改）
    b.push_str(&p(
        None,
        "",
        &format!(
            r#"{}<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> = </w:instrText></w:r>{}<w:r><w:instrText xml:space="preserve"> + 1 </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
            r("下一张是"),
            f(" SEQ 图 \\c ", "5"),
            r("6")
        ),
    ));
    // 19
    b.push_str(&p(
        Some(CAPTION),
        "",
        &format!(
            r#"{}<w:fldSimple w:instr=" SEQ 图 \* ARABIC ">{}</w:fldSimple>{}"#,
            r("图 "),
            r("3"),
            r(" 简单域")
        ),
    ));
    // 20
    b.push_str(&p(
        None,
        "",
        &format!("{}{}", r("第二个注"), bm(15, "_Ref200000002", &note_ref(2))),
    ));
    // 21
    b.push_str(&p(
        None,
        "",
        &format!(
            "{}{}{}{}",
            r("同注"),
            f(" NOTEREF _Ref200000002 \\h ", "9"),
            r("，在第"),
            f(&format!(" PAGEREF {fig1} \\h "), "3"),
        ),
    ));
    // 22
    b.push_str(&p(
        None,
        "",
        &format!(
            "{}{}{}{}",
            r("See the figure"),
            f(&format!(" REF {fig1} \\p \\h "), "below"),
            r("; also "),
            f(" REF _RefGone \\h ", "Figure 1"),
        ),
    ));
    // 23
    b.push_str(&p(
        None,
        "",
        &format!("{}{}", r("本章："), f(" STYLEREF 1 ", "绪论")),
    ));
    let sect = r#"<w:sectPr><w:footnotePr><w:numFmt w:val="lowerRoman"/></w:footnotePr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1800" w:bottom="1440" w:left="1800" w:header="851" w:footer="992" w:gutter="0"/></w:sectPr>"#;

    let mut pkg = Package::new();
    let over = |part: &str, ty: &str| {
        format!(
            r#"<Override PartName="/word/{part}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{ty}+xml"/>"#
        )
    };
    pkg.set(
        "[Content_Types].xml",
        format!(
            r#"{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{}{}{}{}{}</Types>"#,
            over("document.xml", "document.main"),
            over("styles.xml", "styles"),
            over("settings.xml", "settings"),
            over("numbering.xml", "numbering"),
            over("footnotes.xml", "footnotes"),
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
            r#"{DECL}<Relationships xmlns="{XMLNS}">{}{}{}{}</Relationships>"#,
            rel("rIdStyles", "styles", "styles.xml"),
            rel("rIdSettings", "settings", "settings.xml"),
            rel("rIdNumbering", "numbering", "numbering.xml"),
            rel("rIdFootnotes", "footnotes", "footnotes.xml"),
        )
        .into_bytes(),
    );
    pkg.set("word/styles.xml", styles_xml().into_bytes());
    pkg.set(
        "word/settings.xml",
        format!(
            r#"{DECL}<w:settings {W_NS_DECL}><w:footnotePr><w:numFmt w:val="upperLetter"/><w:footnote w:id="-1"/><w:footnote w:id="0"/></w:footnotePr></w:settings>"#
        )
        .into_bytes(),
    );
    pkg.set(
        "word/numbering.xml",
        format!(
            r#"{DECL}<w:numbering {W_NS_DECL}><w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="multilevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:pStyle w:val="{H1}"/><w:suff w:val="space"/><w:lvlText w:val="第%1章"/><w:lvlJc w:val="left"/></w:lvl><w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:pStyle w:val="{H2}"/><w:suff w:val="space"/><w:lvlText w:val="%1.%2"/><w:lvlJc w:val="left"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
        )
        .into_bytes(),
    );
    let note = |id: u32, body: &str| {
        format!(
            r#"<w:footnote w:id="{id}"><w:p><w:pPr><w:pStyle w:val="{FOOTNOTE_TEXT}"/></w:pPr><w:r><w:rPr><w:rStyle w:val="{FOOTNOTE_REF}"/></w:rPr><w:footnoteRef/></w:r>{body}</w:p></w:footnote>"#
        )
    };
    pkg.set(
        "word/footnotes.xml",
        format!(
            r#"{DECL}<w:footnotes {W_NS_DECL}><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>{}{}</w:footnotes>"#,
            note(
                1,
                &format!(
                    "{}{}",
                    r(" 虚构的注释，见"),
                    f(&format!(" REF {fig1} \\h "), "图 7")
                )
            ),
            note(2, &r(" 第二个虚构的注释。")),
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

/// [`build_fields`] 重算以后各处的结果：(部件, 段落编号（脚注里的是 None）, 域代码, 旧结果, 新结果)。
/// 结果本来就对的（STYLEREF 1 \s 在第 1 章、第 2 章的第 10 段改成 2 的除外）不列
pub fn fields_expected() -> Vec<(
    &'static str,
    Option<usize>,
    &'static str,
    &'static str,
    &'static str,
)> {
    let d = "word/document.xml";
    vec![
        (d, Some(3), "REF _Ref100000001 \\h", "图 1-3", "图 1-1"),
        (d, Some(3), "REF _Ref100000001 \\p \\h", "上方", "见下方"),
        (d, Some(3), "NOTEREF _Ref200000001 \\h", "3", "i"),
        (
            d,
            Some(3),
            "REF _RefMissing \\h",
            "图 1",
            "错误!未定义书签。",
        ),
        (d, Some(4), "SEQ 图 \\* ARABIC \\s 1", "5", "1"),
        (d, Some(5), "SEQ 图 \\* ARABIC \\s 1", "1", "2"),
        (d, Some(6), "SEQ 表 \\* CHINESENUM3", "1", "一"),
        (d, Some(8), "REF _Ref300000001 \\r \\h", "2.1", "1.1"),
        (d, Some(10), "STYLEREF 1 \\s", "1", "2"),
        (d, Some(10), "SEQ 图 \\* ARABIC \\s 1", "3", "1"),
        (d, Some(11), "SEQ 图 \\r 5", "2", "5"),
        (d, Some(12), "SEQ 图 \\c", "1", "5"),
        (d, Some(12), "SEQ 图 \\h", "x", ""),
        (d, Some(13), "SEQ 图 \\n", "1", "7"),
        (d, Some(16), "REF _Ref400000001 \\h", "表 IV", "表 II"),
        (d, Some(17), "SEQ 表 \\* ROMAN", "IV", "II"),
        (d, Some(19), "SEQ 图 \\* ARABIC", "3", "8"),
        (d, Some(21), "NOTEREF _Ref200000002 \\h", "9", "ii"),
        (d, Some(22), "REF _Ref100000001 \\p \\h", "below", "above"),
        (
            d,
            Some(22),
            "REF _RefGone \\h",
            "Figure 1",
            "Error! Bookmark not defined.",
        ),
        (d, Some(23), "STYLEREF 1", "绪论", "方法"),
        (
            "word/footnotes.xml",
            None,
            "REF _Ref100000001 \\h",
            "图 7",
            "图 1-1",
        ),
    ]
}
