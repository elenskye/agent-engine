//! 1.2.0 第 12 期题注、书签、交叉引用、超链接的样本（`word_ref`，`decisions/0025`）。全部虚构。
//!
//! `refs`：域的题注（带隐藏书签 `_Ref300`）和手写的题注、没题注的表格和图片、书签「重点」、`REF` 和 `NOTEREF` 交叉引用、
//! 网址和书签两种超链接、两条脚注（第二条的引用包着书签 `_Ref400`），文本框、修订、内容控件各一段。

use super::images::{drawing, png_image};
use super::{DECL, W_NS_DECL, fld, notes_xml, p, r, sid, styles_xml};
use crate::package::Package;

const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const XMLNS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const EXTRA_NS: &str = r#"xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office""#;
const SECT: &str = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;

fn run(inner: &str) -> String {
    format!("<w:r>{inner}</w:r>")
}

fn table(a: &str, b: &str) -> String {
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{}</w:tc><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>"#,
        p(None, "", &r(a)),
        p(None, "", &r(b))
    )
}

fn foot_ref(id: u32) -> String {
    format!(
        r#"<w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:footnoteReference w:id="{id}"/></w:r>"#,
        sid::FOOTNOTE_REF
    )
}

fn link(attr: &str, text: &str) -> String {
    format!(
        r#"<w:hyperlink {attr} w:history="1"><w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r></w:hyperlink>"#,
        sid::HYPERLINK
    )
}

fn text_box(inner: &str) -> String {
    let content = format!("<w:txbxContent>{inner}</w:txbxContent>");
    format!(
        r##"<w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="251660288" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="2160000" cy="720000"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapSquare wrapText="bothSides"/><wp:docPr id="20" name="文本框 20"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="2160000" cy="720000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx>{content}</wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice><mc:Fallback><w:pict><v:shape id="文本框 20" o:spid="_x0000_s1026" type="#_x0000_t202" style="position:absolute;width:170pt;height:57pt"><v:textbox>{content}</v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r>"##
    )
}

/// 题注、书签、交叉引用、超链接的样本（`refs`）。段落编号：
/// 1 标题；2「正文第一段，详见官网。」（「官网」是超链接 1，网址）；3 图片 1；4 图题「图 1 系统结构」（`SEQ`，「图 1」包着
/// `_Ref300`）；5「如图 1所示，结构很简单。」（`REF _Ref300`）；6 表题「表 1 数据」（`SEQ`）；7、8 表格 1「甲」「乙」；
/// 9「下面的表没有表题：」；10、11 表格 2「丙」「丁」；12 图片 2；13 手写的图题「图 2 手写的图题」；14 图片 3（没有图题）；
/// 15「这里有关键结论，后面还有字。」（「关键结论」是书签「重点」）；16「第一条脚注在这里。」+ 脚注 1；
/// 17「第二条脚注在这里。」+ 脚注 2（引用包着 `_Ref400`）；18「见脚注 2。」（`NOTEREF _Ref400`）；
/// 19「跳到重点处看看。」（「重点处」是超链接 2，指书签「重点」）；20「带文本框的段。」；21 文本框里的段；22 兼容副本；
/// 23「有修订的段」+ 插入的字；24 内容控件里的段；25「结尾的一段。」
pub fn build_refs() -> Package {
    use sid::*;
    let img = |id: u32| {
        p(
            None,
            r#"<w:jc w:val="center"/>"#,
            &run(&drawing(
                id,
                "rIdPng",
                "embed",
                (1_440_000, 810_000),
                false,
                "",
            )),
        )
    };
    let body = [
        p(Some(H1), "", &r("第一章 引用")),
        p(
            None,
            "",
            &format!(
                "{}{}{}",
                r("正文第一段，详见"),
                link(r#"r:id="rIdLink1""#, "官网"),
                r("。")
            ),
        ),
        img(1),
        p(
            Some(CAPTION),
            "",
            &format!(
                r#"<w:bookmarkStart w:id="300" w:name="_Ref300"/>{}{}<w:bookmarkEnd w:id="300"/>{}"#,
                r("图 "),
                fld(" SEQ 图 \\* ARABIC ", "1"),
                r(" 系统结构")
            ),
        ),
        p(
            None,
            "",
            &format!(
                "{}{}{}",
                r("如"),
                fld(" REF _Ref300 \\h ", "图 1"),
                r("所示，结构很简单。")
            ),
        ),
        p(
            Some(CAPTION),
            "",
            &format!(
                "{}{}{}",
                r("表 "),
                fld(" SEQ 表 \\* ARABIC ", "1"),
                r(" 数据")
            ),
        ),
        table("甲", "乙"),
        p(None, "", &r("下面的表没有表题：")),
        table("丙", "丁"),
        img(2),
        p(Some(CAPTION), "", &r("图 2 手写的图题")),
        img(3),
        p(
            None,
            "",
            &format!(
                r#"{}<w:bookmarkStart w:id="301" w:name="重点"/>{}<w:bookmarkEnd w:id="301"/>{}"#,
                r("这里有"),
                r("关键结论"),
                r("，后面还有字。")
            ),
        ),
        p(
            None,
            "",
            &format!("{}{}", r("第一条脚注在这里。"), foot_ref(1)),
        ),
        p(
            None,
            "",
            &format!(
                r#"{}<w:bookmarkStart w:id="302" w:name="_Ref400"/>{}<w:bookmarkEnd w:id="302"/>"#,
                r("第二条脚注在这里。"),
                foot_ref(2)
            ),
        ),
        p(
            None,
            "",
            &format!(
                "{}{}{}",
                r("见脚注 "),
                fld(" NOTEREF _Ref400 \\h ", "2"),
                r("。")
            ),
        ),
        p(
            None,
            "",
            &format!(
                "{}{}{}",
                r("跳到"),
                link(r#"w:anchor="重点""#, "重点处"),
                r("看看。")
            ),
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
        p(
            None,
            "",
            &format!(
                r#"{}<w:ins w:id="90" w:author="甲" w:date="2026-12-01T00:00:00Z"><w:r><w:t>插入的字</w:t></w:r></w:ins>"#,
                r("有修订的段")
            ),
        ),
        r#"<w:sdt><w:sdtPr><w:tag w:val="fixed"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>内容控件里的段</w:t></w:r></w:p></w:sdtContent></w:sdt>"#.to_string(),
        p(None, "", &r("结尾的一段。")),
    ]
    .concat();

    let mut pkg = Package::new();
    let ct = |name: &str, kind: &str| {
        format!(
            r#"<Override PartName="/{name}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#
        )
    };
    pkg.set(
        "[Content_Types].xml",
        format!(
            r#"{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/>{}{}{}{}</Types>"#,
            ct("word/document.xml", "document.main"),
            ct("word/styles.xml", "styles"),
            ct("word/settings.xml", "settings"),
            ct("word/footnotes.xml", "footnotes"),
        )
        .into_bytes(),
    );
    pkg.set(
        "_rels/.rels",
        format!(
            r#"{DECL}<Relationships xmlns="{XMLNS}"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>"#
        )
        .into_bytes(),
    );
    let rels = [
        ("rIdStyles", "styles", "styles.xml", ""),
        ("rIdSettings", "settings", "settings.xml", ""),
        ("rIdFootnotes", "footnotes", "footnotes.xml", ""),
        ("rIdPng", "image", "media/image1.png", ""),
        (
            "rIdLink1",
            "hyperlink",
            "https://example.org/",
            r#" TargetMode="External""#,
        ),
    ]
    .iter()
    .map(|(id, kind, target, mode)| {
        format!(r#"<Relationship Id="{id}" Type="{REL}/{kind}" Target="{target}"{mode}/>"#)
    })
    .collect::<String>();
    pkg.set(
        "word/_rels/document.xml.rels",
        format!(r#"{DECL}<Relationships xmlns="{XMLNS}">{rels}</Relationships>"#).into_bytes(),
    );
    pkg.set(
        "word/document.xml",
        format!(
            r#"{DECL}<w:document {W_NS_DECL} {EXTRA_NS}><w:body>{body}{SECT}</w:body></w:document>"#
        )
        .into_bytes(),
    );
    pkg.set("word/styles.xml", styles_xml().into_bytes());
    pkg.set(
        "word/settings.xml",
        format!(
            r#"{DECL}<w:settings {W_NS_DECL}><w:defaultTabStop w:val="420"/><w:footnotePr><w:footnote w:id="-1"/><w:footnote w:id="0"/></w:footnotePr><w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>"#
        )
        .into_bytes(),
    );
    pkg.set(
        "word/footnotes.xml",
        notes_xml(
            "footnote",
            FOOTNOTE_TEXT,
            FOOTNOTE_REF,
            &[(1, " 第一条脚注。"), (2, " 第二条脚注。")],
        )
        .into_bytes(),
    );
    pkg.set("word/media/image1.png", png_image(160, 90, None));
    pkg
}

/// 1.2.0 第 12 期题注和引用的样本（写出时带 `v12-` 前缀）
pub fn v12_refs() -> Vec<(&'static str, Package)> {
    vec![("refs", build_refs())]
}
