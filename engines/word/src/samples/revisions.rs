//! 修订样本（1.2.0 第 9 期）：两个作者的插入、删除、替换（删接插）、拆成几块的插入、一对移动、段落标记的删除
//! （两段要并）和插入、字的格式（加粗）、段落样式、表格里插入一行和删除一行、脚注里一处、夹着批注起止的删除、
//! 和域相邻的插入、整个域被删掉。照 Word 自己写的样子（`w:id` 不重、带作者和日期）。全部为虚构内容。
//!
//! 修订的编号（`tests/revisions.rs` 钉住）：1 插入「新加的」、2 删除「多余的」、3 删除「上涨」、4 插入「下跌」、
//! 5 插入「分成几块的插入」、6 移走、7 移到、8 段落标记（并段）、9 段落标记（分段）、10 加粗、11 样式、
//! 12 插入的行、13 删除的行、14 删除「夹着批注」、15 插入「：」、16 删除（日期域）、17 脚注里插入「补充」。

use super::{DECL, W_NS_DECL, r, sid, styles_xml};
use crate::package::Package;

const A: &str = "林青";
const B: &str = "周岚";
const DATE: &str = "2026-12-01T09:00:00Z";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn who(id: u32, author: &str) -> String {
    format!(r#"w:id="{id}" w:author="{author}" w:date="{DATE}""#)
}

fn ins(id: u32, author: &str, runs: &str) -> String {
    format!(r#"<w:ins {}>{runs}</w:ins>"#, who(id, author))
}

fn del_runs(text: &str) -> String {
    format!(
        r#"<w:r><w:delText xml:space="preserve">{}</w:delText></w:r>"#,
        crate::xml::escape_text(text)
    )
}

fn del(id: u32, author: &str, inner: &str) -> String {
    format!(r#"<w:del {}>{inner}</w:del>"#, who(id, author))
}

fn para(ppr: &str, body: &str) -> String {
    if ppr.is_empty() {
        format!("<w:p>{body}</w:p>")
    } else {
        format!("<w:p><w:pPr>{ppr}</w:pPr>{body}</w:p>")
    }
}

fn cell(body: &str) -> String {
    format!(r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{body}</w:tc>"#)
}

fn body() -> String {
    let field_date = format!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:delInstrText xml:space="preserve"> DATE </w:delInstrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        del_runs("2026")
    );
    let rows = [
        format!(
            "<w:tr>{}{}</w:tr>",
            cell(&para("", &r("甲"))),
            cell(&para("", &r("乙")))
        ),
        format!(
            r#"<w:tr><w:trPr><w:ins {}/></w:trPr>{}{}</w:tr>"#,
            who(120, B),
            cell(&para("", &ins(121, B, &r("新行")))),
            cell(&para("", &ins(122, B, &r("新"))))
        ),
        format!(
            r#"<w:tr><w:trPr><w:del {}/></w:trPr>{}{}</w:tr>"#,
            who(130, A),
            cell(&para("", &del(131, A, &del_runs("旧行")))),
            cell(&para("", &del(132, A, &del_runs("旧"))))
        ),
    ];
    [
        para(&format!(r#"<w:pStyle w:val="{}"/>"#, sid::H1), &r("修订样本")),
        para("", &format!("{}{}{}", r("这一段"), ins(1, A, &r("新加的")), r("字。"))),
        para(
            "",
            &format!("{}{}{}", r("删掉"), del(2, B, &del_runs("多余的")), r("几个字。")),
        ),
        para(
            "",
            &format!(
                "{}{}{}{}",
                r("价格"),
                del(3, A, &del_runs("上涨")),
                ins(4, A, &r("下跌")),
                r("了。")
            ),
        ),
        para(
            "",
            &format!(
                "{}{}{}{}{}",
                r("开头"),
                ins(5, B, &r("分成")),
                ins(
                    6,
                    B,
                    r#"<w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">几块</w:t></w:r>"#
                ),
                ins(7, B, &r("的插入")),
                r("结尾。")
            ),
        ),
        para(
            "",
            &format!(
                r#"<w:moveFromRangeStart {} w:name="move1"/><w:moveFrom {}>{}</w:moveFrom><w:moveFromRangeEnd w:id="10"/>{}"#,
                who(10, A),
                who(11, A),
                r("要挪走的句子。"),
                r("留下的字。")
            ),
        ),
        para(
            "",
            &format!(
                r#"{}<w:moveToRangeStart {} w:name="move1"/><w:moveTo {}>{}</w:moveTo><w:moveToRangeEnd w:id="12"/>"#,
                r("中间段。"),
                who(12, A),
                who(13, A),
                r("要挪走的句子。")
            ),
        ),
        para(
            &format!(
                r#"<w:ind w:firstLine="420"/><w:rPr><w:del {}/></w:rPr>"#,
                who(20, B)
            ),
            &r("上一段的末尾"),
        ),
        para(r#"<w:jc w:val="center"/>"#, &r("下一段的开头。")),
        para(
            &format!(r#"<w:rPr><w:ins {}/></w:rPr>"#, who(21, A)),
            &r("被分开的前半"),
        ),
        para("", &r("后半。")),
        para(
            "",
            &format!(
                r#"<w:r><w:rPr><w:b/><w:rPrChange {}><w:rPr/></w:rPrChange></w:rPr><w:t>加粗的字</w:t></w:r>{}"#,
                who(30, B),
                r("和没变的字。")
            ),
        ),
        para(
            &format!(
                r#"<w:pStyle w:val="{}"/><w:pPrChange {}><w:pPr/></w:pPrChange>"#,
                sid::H2,
                who(31, A)
            ),
            &r("改了样式的段"),
        ),
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid>{}</w:tbl>"#,
            rows.concat()
        ),
        para(
            "",
            &format!(
                r#"{}<w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:footnoteReference w:id="1"/></w:r>"#,
                r("带脚注的段"),
                sid::FOOTNOTE_REF
            ),
        ),
        para(
            "",
            &format!(
                r#"{}{}<w:commentRangeEnd w:id="0"/><w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:commentReference w:id="0"/></w:r>{}"#,
                r("批注"),
                del(
                    40,
                    A,
                    &format!(
                        r#"{}<w:commentRangeStart w:id="0"/>{}"#,
                        del_runs("夹着"),
                        del_runs("批注")
                    )
                ),
                sid::COMMENT_REF,
                r("的删除。")
            ),
        ),
        para(
            "",
            &format!(
                r#"{}{}<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{}<w:r><w:fldChar w:fldCharType="end"/></w:r>{}{}{}"#,
                r("页码"),
                ins(50, B, &r("：")),
                r("1"),
                r("，日期"),
                del(51, A, &field_date),
                r("。")
            ),
        ),
        para("", &r("结束。")),
    ]
    .concat()
}

pub fn build_revisions() -> Package {
    let mut pkg = Package::new();
    let ct = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/><Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/></Types>"#;
    pkg.set("[Content_Types].xml", ct.as_bytes().to_vec());
    pkg.set(
        "_rels/.rels",
        format!(
            r#"{DECL}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>"#
        )
        .into_bytes(),
    );
    pkg.set(
        "word/_rels/document.xml.rels",
        format!(
            r#"{DECL}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdStyles" Type="{REL}/styles" Target="styles.xml"/><Relationship Id="rIdFootnotes" Type="{REL}/footnotes" Target="footnotes.xml"/><Relationship Id="rIdComments" Type="{REL}/comments" Target="comments.xml"/></Relationships>"#
        )
        .into_bytes(),
    );
    pkg.set("word/styles.xml", styles_xml().into_bytes());
    let sect = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;
    pkg.set(
        "word/document.xml",
        format!(
            r#"{DECL}<w:document {W_NS_DECL}><w:body>{}{sect}</w:body></w:document>"#,
            body()
        )
        .into_bytes(),
    );
    let note_p = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="{}"/></w:pPr><w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:footnoteRef/></w:r>{}{}{}</w:p>"#,
        sid::FOOTNOTE_TEXT,
        sid::FOOTNOTE_REF,
        r(" 脚注"),
        ins(60, B, &r("补充")),
        r("的字。")
    );
    pkg.set(
        "word/footnotes.xml",
        format!(
            r#"{DECL}<w:footnotes {W_NS_DECL}><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote><w:footnote w:id="1">{note_p}</w:footnote></w:footnotes>"#
        )
        .into_bytes(),
    );
    pkg.set(
        "word/comments.xml",
        format!(
            r#"{DECL}<w:comments {W_NS_DECL}><w:comment w:id="0" w:author="{B}" w:initials="周" w:date="{DATE}"><w:p><w:pPr><w:pStyle w:val="{}"/></w:pPr><w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:annotationRef/></w:r>{}</w:p></w:comment></w:comments>"#,
            sid::COMMENT_TEXT,
            sid::COMMENT_REF,
            r("这几个字要删吗？")
        )
        .into_bytes(),
    );
    pkg
}
