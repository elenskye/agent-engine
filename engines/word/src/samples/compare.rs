//! 对比样本（1.2.0 第 10 期，`word_compare`）：一份旧稿、一份新稿。新稿改了中文的几个字、英文的几个词，删了一段、
//! 加了一段，引文域换了（整段换写），表格一格改了字、多了一行，一段字一样改成加粗（只记「格式不同」），脚注的字
//! 改了（只列出）。全部为虚构内容。另给 [`compare_doc`]：拿一段正文 XML 和几条脚注拼成一份文档（测试造样本用）。

use super::{DECL, W_NS_DECL, r, r_pr, sid, styles_xml};
use crate::package::Package;

const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// 正文 XML（`w:body` 里面、分节以前的部分）和脚注（第 1、2…… 条的字）拼成一份 .docx
pub fn compare_doc(body: &str, footnotes: &[&str]) -> Package {
    let mut pkg = Package::new();
    let notes_ct = if footnotes.is_empty() {
        ""
    } else {
        r#"<Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/>"#
    };
    pkg.set(
        "[Content_Types].xml",
        format!(
            r#"{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>{notes_ct}</Types>"#
        )
        .into_bytes(),
    );
    pkg.set(
        "_rels/.rels",
        format!(
            r#"{DECL}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>"#
        )
        .into_bytes(),
    );
    let notes_rel = if footnotes.is_empty() {
        String::new()
    } else {
        format!(
            r#"<Relationship Id="rIdFootnotes" Type="{REL}/footnotes" Target="footnotes.xml"/>"#
        )
    };
    pkg.set(
        "word/_rels/document.xml.rels",
        format!(
            r#"{DECL}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdStyles" Type="{REL}/styles" Target="styles.xml"/>{notes_rel}</Relationships>"#
        )
        .into_bytes(),
    );
    pkg.set("word/styles.xml", styles_xml().into_bytes());
    let sect = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;
    pkg.set(
        "word/document.xml",
        format!(r#"{DECL}<w:document {W_NS_DECL}><w:body>{body}{sect}</w:body></w:document>"#)
            .into_bytes(),
    );
    if !footnotes.is_empty() {
        let notes: String = footnotes
            .iter()
            .enumerate()
            .map(|(i, text)| {
                format!(
                    r#"<w:footnote w:id="{}"><w:p><w:pPr><w:pStyle w:val="{}"/></w:pPr><w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:footnoteRef/></w:r>{}</w:p></w:footnote>"#,
                    i + 1,
                    sid::FOOTNOTE_TEXT,
                    sid::FOOTNOTE_REF,
                    r(&format!(" {text}"))
                )
            })
            .collect();
        pkg.set(
            "word/footnotes.xml",
            format!(
                r#"{DECL}<w:footnotes {W_NS_DECL}><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>{notes}</w:footnotes>"#
            )
            .into_bytes(),
        );
    }
    pkg
}

/// 一段：段落属性（没有写空串）和里面的 run
pub fn compare_para(ppr: &str, body: &str) -> String {
    if ppr.is_empty() {
        format!("<w:p>{body}</w:p>")
    } else {
        format!("<w:p><w:pPr>{ppr}</w:pPr>{body}</w:p>")
    }
}

/// 一个只有字的 run
pub fn compare_run(text: &str) -> String {
    r(text)
}

/// 一个复杂域：域代码和显示的字
pub fn compare_field(instr: &str, shown: &str) -> String {
    format!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        crate::xml::escape_text(instr),
        r(shown)
    )
}

/// 一张表格：每行每格的字
pub fn compare_table(rows: &[&[&str]]) -> String {
    let cols = rows.first().map_or(1, |r| r.len());
    let grid: String = (0..cols).map(|_| r#"<w:gridCol w:w="3000"/>"#).collect();
    let body: String = rows
        .iter()
        .map(|row| {
            let cells: String = row
                .iter()
                .map(|c| {
                    format!(
                        r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{}</w:tc>"#,
                        compare_para("", &r(c))
                    )
                })
                .collect();
            format!("<w:tr>{cells}</w:tr>")
        })
        .collect();
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid>{grid}</w:tblGrid>{body}</w:tbl>"#
    )
}

fn note_ref(id: u32) -> String {
    format!(
        r#"<w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:footnoteReference w:id="{id}"/></w:r>"#,
        sid::FOOTNOTE_REF
    )
}

fn h1(text: &str) -> String {
    compare_para(&format!(r#"<w:pStyle w:val="{}"/>"#, sid::H1), &r(text))
}

/// 旧稿
pub fn build_compare_old() -> Package {
    let body = [
        h1("对比样本"),
        compare_para("", &r("今天天气很好，我们去公园散步。")),
        compare_para("", &r("The quick brown fox jumps over the lazy dog.")),
        compare_para("", &r("这一段会被删掉。")),
        compare_para("", &r("保持不变的一段。")),
        compare_para(
            "",
            &format!(
                "{}{}{}",
                r("引文"),
                compare_field(
                    r#"ADDIN ZOTERO_ITEM CSL_CITATION {"a":1}"#,
                    "（张三，2020）"
                ),
                r("说得对。")
            ),
        ),
        compare_table(&[&["项目", "数值"], &["甲", "1"]]),
        compare_para("", &r("格式会变的一段。")),
        compare_para("", &format!("{}{}", r("带脚注的段。"), note_ref(1))),
        compare_para("", &r("结束。")),
    ]
    .concat();
    compare_doc(&body, &["脚注旧的字。"])
}

/// 新稿
pub fn build_compare_new() -> Package {
    let body = [
        h1("对比样本"),
        compare_para("", &r("今天天气不错，我们去公园跑步。")),
        compare_para("", &r("The quick red fox leaps over the lazy dog.")),
        compare_para("", &r("保持不变的一段。")),
        compare_para("", &r("新加的一段。")),
        compare_para(
            "",
            &format!(
                "{}{}{}",
                r("引文"),
                compare_field(
                    r#"ADDIN ZOTERO_ITEM CSL_CITATION {"a":2}"#,
                    "（李四，2021）"
                ),
                r("说得对。")
            ),
        ),
        compare_table(&[&["项目", "数值"], &["甲", "2"], &["乙", "3"]]),
        compare_para("", &r_pr("<w:b/>", "格式会变的一段。")),
        compare_para("", &format!("{}{}", r("带脚注的段。"), note_ref(1))),
        compare_para("", &r("结束。")),
    ]
    .concat();
    compare_doc(&body, &["脚注新的字。"])
}
