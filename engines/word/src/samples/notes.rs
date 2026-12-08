//! 1.2.0 第 12 期脚注、尾注的样本（`word_note`，`decisions/0023`）。全部虚构。
//!
//! - `notes-none`：没有脚注、尾注部件，`settings.xml` 里没有 `footnotePr`，样式里没有「脚注文本」「脚注引用」。
//! - `notes`：几条脚注（一条带自定义标记、一条被 `NOTEREF` 指着）、两条尾注；表格、文本框、内容控件、修订各一段。
//! - `notes-circled`：同 `notes`，脚注编号格式改成 ①②③（`decimalEnclosedCircle`），尾注从 3 起、大写罗马数字。

use super::{DECL, W_NS_DECL, p, r, r_pr, sid, styles_xml};
use crate::package::Package;

const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const XMLNS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const CT_MAIN: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const CT_STYLES: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml";
const CT_SETTINGS: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml";
const CT_FOOT: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml";
const CT_END: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.endnotes+xml";
const EXTRA_NS: &str = r#"xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office""#;
const SECT: &str = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;

fn rel(id: &str, kind: &str, target: &str) -> String {
    format!(r#"<Relationship Id="{id}" Type="{REL}/{kind}" Target="{target}"/>"#)
}

fn package(parts: &[(&str, &str, String)], rels: &[(&str, &str, &str)]) -> Package {
    let mut pkg = Package::new();
    let overrides: String = parts
        .iter()
        .map(|(name, ct, _)| format!(r#"<Override PartName="/{name}" ContentType="{ct}"/>"#))
        .collect();
    pkg.set(
        "[Content_Types].xml",
        format!(r#"{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{overrides}</Types>"#).into_bytes(),
    );
    pkg.set(
        "_rels/.rels",
        format!(
            r#"{DECL}<Relationships xmlns="{XMLNS}">{}</Relationships>"#,
            rel("rId1", "officeDocument", "word/document.xml")
        )
        .into_bytes(),
    );
    let doc_rels: String = rels.iter().map(|(id, k, t)| rel(id, k, t)).collect();
    pkg.set(
        "word/_rels/document.xml.rels",
        format!(r#"{DECL}<Relationships xmlns="{XMLNS}">{doc_rels}</Relationships>"#).into_bytes(),
    );
    for (name, _, xml) in parts {
        pkg.set(name, xml.clone().into_bytes());
    }
    pkg
}

fn document(body: &str) -> String {
    format!(
        r#"{DECL}<w:document {W_NS_DECL} {EXTRA_NS}><w:body>{body}{SECT}</w:body></w:document>"#
    )
}

/// 没有脚注的文档（`notes-none`）。段落：1 标题；2「这是第一段，**加粗**，还有字。」；3「第二段。」；
/// 4、5 表格两格「甲」「乙」；6「结尾。」
pub fn build_notes_none() -> Package {
    let body = [
        p(Some("Heading1"), "", &r("第一章 没有脚注")),
        p(
            None,
            "",
            &format!(
                "{}{}{}",
                r("这是第一段，"),
                r_pr("<w:b/>", "加粗"),
                r("，还有字。")
            ),
        ),
        p(None, "", &r("第二段。")),
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{}</w:tc><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>"#,
            p(None, "", &r("甲")),
            p(None, "", &r("乙"))
        ),
        p(None, "", &r("结尾。")),
    ]
    .concat();
    let styles = format!(
        r#"{DECL}<w:styles {W_NS_DECL}><w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="21"/></w:rPr></w:rPrDefault><w:pPrDefault/></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style><w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/><w:uiPriority w:val="1"/><w:semiHidden/><w:unhideWhenUsed/></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style></w:styles>"#
    );
    let settings = format!(
        r#"{DECL}<w:settings {W_NS_DECL}><w:zoom w:percent="100"/><w:defaultTabStop w:val="420"/><w:characterSpacingControl w:val="compressPunctuation"/><w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat><w:decimalSymbol w:val="."/><w:listSeparator w:val=","/></w:settings>"#
    );
    package(
        &[
            ("word/document.xml", CT_MAIN, document(&body)),
            ("word/styles.xml", CT_STYLES, styles),
            ("word/settings.xml", CT_SETTINGS, settings),
        ],
        &[
            ("rIdStyles", "styles", "styles.xml"),
            ("rIdSettings", "settings", "settings.xml"),
        ],
    )
}

fn foot_ref(id: u32) -> String {
    format!(
        r#"<w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:footnoteReference w:id="{id}"/></w:r>"#,
        sid::FOOTNOTE_REF
    )
}

fn end_ref(id: u32) -> String {
    format!(
        r#"<w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:endnoteReference w:id="{id}"/></w:r>"#,
        sid::ENDNOTE_REF
    )
}

/// 文本框（wps 和兼容的 VML，里面各一段）
fn text_box(inner: &str) -> String {
    let content = format!("<w:txbxContent>{inner}</w:txbxContent>");
    format!(
        r##"<w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="251660288" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="2160000" cy="720000"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapSquare wrapText="bothSides"/><wp:docPr id="20" name="文本框 20"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="2160000" cy="720000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx>{content}</wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice><mc:Fallback><w:pict><v:shape id="文本框 20" o:spid="_x0000_s1026" type="#_x0000_t202" style="position:absolute;width:170pt;height:57pt"><v:textbox>{content}</v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r>"##
    )
}

/// 一条脚注或尾注：第一段开头是 `footnoteRef` / `endnoteRef`（自定义标记的写那个标记），每段一个 run
fn note(kind: &str, id: u32, mark: Option<&str>, paras: &[&str]) -> String {
    let (style_text, style_ref, reff) = if kind == "footnote" {
        (sid::FOOTNOTE_TEXT, sid::FOOTNOTE_REF, "footnoteRef")
    } else {
        (sid::ENDNOTE_TEXT, sid::ENDNOTE_REF, "endnoteRef")
    };
    let mut out = format!(r#"<w:{kind} w:id="{id}">"#);
    for (k, text) in paras.iter().enumerate() {
        let head = match (k, mark) {
            (0, Some(m)) => r_pr(&format!(r#"<w:rStyle w:val="{style_ref}"/>"#), m),
            (0, None) => {
                format!(r#"<w:r><w:rPr><w:rStyle w:val="{style_ref}"/></w:rPr><w:{reff}/></w:r>"#)
            }
            _ => String::new(),
        };
        out.push_str(&format!(
            r#"<w:p><w:pPr><w:pStyle w:val="{style_text}"/></w:pPr>{head}{}</w:p>"#,
            r_pr(r#"<w:sz w:val="18"/>"#, text)
        ));
    }
    out.push_str(&format!("</w:{kind}>"));
    out
}

fn notes_part(kind: &str, notes: &[String]) -> String {
    let tag = format!("{kind}s");
    format!(
        r#"{DECL}<w:{tag} {W_NS_DECL}><w:{kind} w:type="separator" w:id="-1"><w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:separator/></w:r></w:p></w:{kind}><w:{kind} w:type="continuationSeparator" w:id="0"><w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:continuationSeparator/></w:r></w:p></w:{kind}>{}</w:{tag}>"#,
        notes.concat()
    )
}

/// 有脚注、尾注的文档（`notes`）。段落编号：
/// 1 标题；2「第一段正文，**加粗的字**后面还有字。」+ 脚注 1（id 1）；3「这里用自定义标记」+ 脚注 2（id 2，标记「*」）；
/// 4「第三段」+ 书签 `_Ref100` 包着的脚注 3（id 3）；5「第四段有一条尾注。」+ 尾注 1（id 1）；
/// 6「见脚注 2。」（`NOTEREF _Ref100`，显示「2」）；7、8 表格两格「格子一」「格子二」+ 脚注 4（id 4）；
/// 9「带文本框的段。」；10 文本框里的段；11 兼容副本里的同一段；12 内容控件里的段；13「有修订的段」+ 插入的字；
/// 14「第五段还有一条尾注。」+ 尾注 2（id 2）；15「结尾的一段。」
pub fn build_notes() -> Package {
    notes_doc(None)
}

/// 同 `build_notes`，脚注编号格式 ①②③、尾注从 3 起的大写罗马数字（`notes-circled`；写在分节里，Word 不管
/// `settings.xml` 里的编号格式）
pub fn build_notes_circled() -> Package {
    notes_doc(Some((
        r#"<w:footnotePr><w:footnote w:id="-1"/><w:footnote w:id="0"/></w:footnotePr>"#,
        r#"<w:endnotePr><w:endnote w:id="-1"/><w:endnote w:id="0"/></w:endnotePr>"#,
    )))
}

fn notes_doc(pr: Option<(&str, &str)>) -> Package {
    use sid::*;
    let noteref = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> NOTEREF _Ref100 \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>2</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    let body = [
        p(Some(H1), "", &r("第一章 脚注")),
        p(
            None,
            "",
            &format!(
                "{}{}{}{}",
                r("第一段正文，"),
                r_pr("<w:b/>", "加粗的字"),
                r("后面还有字。"),
                foot_ref(1)
            ),
        ),
        p(
            None,
            "",
            &format!(
                r#"{}<w:r><w:rPr><w:rStyle w:val="{FOOTNOTE_REF}"/></w:rPr><w:footnoteReference w:customMarkFollows="1" w:id="2"/><w:t>*</w:t></w:r>"#,
                r("这里用自定义标记")
            ),
        ),
        p(
            None,
            "",
            &format!(
                r#"{}<w:bookmarkStart w:id="50" w:name="_Ref100"/>{}<w:bookmarkEnd w:id="50"/>"#,
                r("第三段"),
                foot_ref(3)
            ),
        ),
        p(
            None,
            "",
            &format!("{}{}", r("第四段有一条尾注。"), end_ref(1)),
        ),
        p(None, "", &format!("{}{noteref}{}", r("见脚注 "), r("。"))),
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{}</w:tc><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>"#,
            p(None, "", &r("格子一")),
            p(None, "", &format!("{}{}", r("格子二"), foot_ref(4)))
        ),
        p(
            None,
            "",
            &format!(
                "{}{}",
                r("带文本框的段。"),
                text_box(&p(None, "", &r("文本框里的字")))
            ),
        ),
        r#"<w:sdt><w:sdtPr><w:tag w:val="fixed"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>内容控件里的段</w:t></w:r></w:p></w:sdtContent></w:sdt>"#.to_string(),
        p(
            None,
            "",
            &format!(
                r#"{}<w:ins w:id="90" w:author="甲" w:date="2026-12-01T00:00:00Z"><w:r><w:t>插入的字</w:t></w:r></w:ins>"#,
                r("有修订的段")
            ),
        ),
        p(
            None,
            "",
            &format!("{}{}", r("第五段还有一条尾注。"), end_ref(2)),
        ),
        p(None, "", &r("结尾的一段。")),
    ]
    .concat();
    let (foot_pr, end_pr) = pr.unwrap_or((
        r#"<w:footnotePr><w:footnote w:id="-1"/><w:footnote w:id="0"/></w:footnotePr>"#,
        r#"<w:endnotePr><w:endnote w:id="-1"/><w:endnote w:id="0"/></w:endnotePr>"#,
    ));
    let settings = format!(
        r#"{DECL}<w:settings {W_NS_DECL}><w:defaultTabStop w:val="420"/>{foot_pr}{end_pr}<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>"#
    );
    let footnotes = notes_part(
        "footnote",
        &[
            note("footnote", 1, None, &[" 第一条脚注：数据是虚构的。"]),
            note("footnote", 2, Some("*"), &[" 自定义标记的脚注。"]),
            note(
                "footnote",
                3,
                None,
                &[" 第三条脚注，两段。", "脚注的第二段。"],
            ),
            note("footnote", 4, None, &[" 表格里的脚注。"]),
        ],
    );
    let endnotes = notes_part(
        "endnote",
        &[
            note("endnote", 1, None, &[" 第一条尾注。"]),
            note("endnote", 2, None, &[" 第二条尾注。"]),
        ],
    );
    package(
        &[
            (
                "word/document.xml",
                CT_MAIN,
                if pr.is_some() {
                    document(&body).replacen(
                    "<w:sectPr>",
                    r#"<w:sectPr><w:footnotePr><w:numFmt w:val="decimalEnclosedCircle"/></w:footnotePr><w:endnotePr><w:numFmt w:val="upperRoman"/><w:numStart w:val="3"/></w:endnotePr>"#,
                    1,
                )
                } else {
                    document(&body)
                },
            ),
            ("word/styles.xml", CT_STYLES, styles_xml()),
            ("word/settings.xml", CT_SETTINGS, settings),
            ("word/footnotes.xml", CT_FOOT, footnotes),
            ("word/endnotes.xml", CT_END, endnotes),
        ],
        &[
            ("rIdStyles", "styles", "styles.xml"),
            ("rIdSettings", "settings", "settings.xml"),
            ("rIdFootnotes", "footnotes", "footnotes.xml"),
            ("rIdEndnotes", "endnotes", "endnotes.xml"),
        ],
    )
}

/// 1.2.0 第 12 期脚注的样本（写出时带 `v12-` 前缀）
pub fn v12_notes() -> Vec<(&'static str, Package)> {
    vec![
        ("notes-none", build_notes_none()),
        ("notes", build_notes()),
        ("notes-circled", build_notes_circled()),
    ]
}
