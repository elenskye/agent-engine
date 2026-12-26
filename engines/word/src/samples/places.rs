//! 正文以外各处的样本（`docs/design.md` §12.1「几个容器一起改」）。全部虚构。

use super::images::{drawing, png_image};
use super::{
    DECL, EXTRA_NS, RELS_NS, REV_DATE, W_NS_DECL, comment_end, comment_start, fld, foot_ref, p, r,
    rel, run, sid, styles_xml, text_box, two_cells,
};
use crate::package::Package;

/// 脚注、尾注、共用的页眉、带两份内容的文本框里都有东西的文档；`odd` 时各部件不叫 Word 惯常的名字。
///
/// 正文段落：1 标题「第一章 各处」；2「甲段有脚注。」+ 脚注 1；3「乙段也有脚注。」+ 脚注 2，「乙段」上有批注；
/// 4「丙段有尾注。」+ 尾注 1；5 表题「表 1 正文的表」（SEQ）；6、7 表格 1「甲」「乙」；8「带文本框的段。」；
/// 9「框里第一段」、10、11 表格 2「丙」「丁」、12「框里最后一段」；13–16 兼容副本（表格 3 也是副本）；17「第二个框在这。」；
/// 18「另一个框」；19 副本；20「有修订的段」+ 插入的字；21「第一节结束。」（带分节符，页眉页脚 rId1、rIdF）；
/// 22「如表 1所示。」（`REF _Ref500`，指第 5 段）；23「结尾的一段。」第二节没有自己的页眉。
///
/// 脚注 1（`w:id` 2）两段：「 第一条脚注。」（「第一条」上有批注）「第一条的第二段。」；脚注 2（`w:id` 3）：「 第二条脚注，见官网。」
/// （超链接 `rId1`）、表格 4「戊」「己」、「第二条收尾。」；尾注 1：「 尾注的字。」。页眉：「页眉文字」、图片（`rId1`）、
/// 表格 5「校名」「论文」、「页眉收尾」；页脚：「页脚文字」。
pub fn build_places(odd: bool) -> Package {
    use sid::*;
    let name = |usual: &str, other: &str| if odd { other } else { usual }.to_string();
    let main = name("word/document.xml", "word/body/story.xml");
    let foot = name("word/footnotes.xml", "word/body/notes/foot.xml");
    let end = name("word/endnotes.xml", "word/body/notes/end.xml");
    let head = name("word/header1.xml", "word/tops/one.xml");
    let tail = name("word/footer1.xml", "word/tops/two.xml");
    let comments = name("word/comments.xml", "word/talk/said.xml");
    let png = "word/media/image1.png";

    let box_in = [
        p(None, "", &r("框里第一段")),
        two_cells("丙", "丁"),
        p(None, "", &r("框里最后一段")),
    ]
    .concat();
    let end_ref = format!(
        r#"<w:r><w:rPr><w:rStyle w:val="{ENDNOTE_REF}"/></w:rPr><w:endnoteReference w:id="2"/></w:r>"#
    );
    let sect = |refs: &str, width: u32| {
        format!(
            r#"<w:sectPr>{refs}<w:pgSz w:w="{width}" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#
        )
    };
    let body = [
        p(Some(H1), "", &r("第一章 各处")),
        p(None, "", &format!("{}{}", r("甲段有脚注。"), foot_ref(2))),
        p(
            None,
            "",
            &format!(
                "{}{}{}{}{}",
                comment_start(0),
                r("乙段"),
                comment_end(0),
                r("也有脚注。"),
                foot_ref(3)
            ),
        ),
        p(None, "", &format!("{}{end_ref}", r("丙段有尾注。"))),
        p(
            Some(CAPTION),
            "",
            &format!(
                r#"<w:bookmarkStart w:id="500" w:name="_Ref500"/>{}{}<w:bookmarkEnd w:id="500"/>{}"#,
                r("表 "),
                fld(" SEQ 表 \\* ARABIC ", "1"),
                r(" 正文的表")
            ),
        ),
        two_cells("甲", "乙"),
        p(
            None,
            "",
            &format!(
                "{}{}",
                r("带文本框的段。"),
                text_box(&box_in, 0, (3_600_000, 1_440_000), "width:283pt;height:113pt")
            ),
        ),
        p(
            None,
            "",
            &format!(
                "{}{}",
                r("第二个框在这。"),
                text_box(
                    &p(None, "", &r("另一个框")),
                    0,
                    (2_160_000, 720_000),
                    "width:170pt;height:57pt"
                )
            ),
        ),
        p(
            None,
            "",
            &format!(
                r#"{}<w:ins w:id="90" w:author="甲" w:date="{REV_DATE}"><w:r><w:t>插入的字</w:t></w:r></w:ins>"#,
                r("有修订的段")
            ),
        ),
        p(
            None,
            &sect(
                r#"<w:headerReference w:type="default" r:id="rId1"/><w:footerReference w:type="default" r:id="rIdF"/>"#,
                11906,
            ),
            &r("第一节结束。"),
        ),
        p(
            None,
            "",
            &format!(
                "{}{}{}",
                r("如"),
                fld(" REF _Ref500 \\h ", "表 1"),
                r("所示。")
            ),
        ),
        p(None, "", &r("结尾的一段。")),
        sect("", 16838),
    ]
    .concat();

    let note = |kind: &str, id: u32, style: (&str, &str), inner: &str, rest: &str| {
        format!(
            r#"<w:{kind} w:id="{id}"><w:p><w:pPr><w:pStyle w:val="{}"/></w:pPr><w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:{kind}Ref/></w:r>{inner}</w:p>{rest}</w:{kind}>"#,
            style.0, style.1
        )
    };
    let notes = |kind: &str, list: &str| {
        format!(
            r#"{DECL}<w:{kind}s {W_NS_DECL}><w:{kind} w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:{kind}><w:{kind} w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:{kind}>{list}</w:{kind}s>"#
        )
    };
    let ft = (FOOTNOTE_TEXT, FOOTNOTE_REF);
    let footnotes = notes(
        "footnote",
        &[
            note(
                "footnote",
                2,
                ft,
                &format!(
                    "{}{}{}{}{}",
                    r(" "),
                    comment_start(1),
                    r("第一条"),
                    comment_end(1),
                    r("脚注。")
                ),
                &p(Some(FOOTNOTE_TEXT), "", &r("第一条的第二段。")),
            ),
            note(
                "footnote",
                3,
                ft,
                &format!(
                    r#"{}<w:hyperlink r:id="rId1">{}</w:hyperlink>{}"#,
                    r(" 第二条脚注，见"),
                    r("官网"),
                    r("。")
                ),
                &format!(
                    "{}{}",
                    two_cells("戊", "己"),
                    p(Some(FOOTNOTE_TEXT), "", &r("第二条收尾。"))
                ),
            ),
        ]
        .concat(),
    );
    let endnotes = notes(
        "endnote",
        &note(
            "endnote",
            2,
            (ENDNOTE_TEXT, ENDNOTE_REF),
            &r(" 尾注的字。"),
            "",
        ),
    );
    let header = format!(
        r#"{DECL}<w:hdr {W_NS_DECL}>{}{}{}{}</w:hdr>"#,
        p(Some(HEADER), "", &r("页眉文字")),
        p(
            Some(HEADER),
            "",
            &run(&drawing(71, "rId1", "embed", (720_000, 405_000), false, ""))
        ),
        two_cells("校名", "论文"),
        p(Some(HEADER), "", &r("页眉收尾"))
    );
    let footer = format!(
        r#"{DECL}<w:ftr {W_NS_DECL}>{}</w:ftr>"#,
        p(Some(FOOTER), "", &r("页脚文字"))
    );
    let said = |id: u32, text: &str| {
        format!(
            r#"<w:comment w:id="{id}" w:author="林青" w:initials="林" w:date="{REV_DATE}"><w:p w14:paraId="0000000{}"><w:pPr><w:pStyle w:val="{COMMENT_TEXT}"/></w:pPr><w:r><w:rPr><w:rStyle w:val="{COMMENT_REF}"/></w:rPr><w:annotationRef/></w:r>{}</w:p></w:comment>"#,
            id + 1,
            r(text)
        )
    };
    let talk = format!(
        r#"{DECL}<w:comments {W_NS_DECL}>{}{}</w:comments>"#,
        said(0, "正文的批注"),
        said(1, "脚注的批注")
    );

    let mut pkg = Package::new();
    let kinds = [
        (&main, "document.main"),
        (&"word/styles.xml".to_string(), "styles"),
        (&"word/settings.xml".to_string(), "settings"),
        (&foot, "footnotes"),
        (&end, "endnotes"),
        (&head, "header"),
        (&tail, "footer"),
        (&comments, "comments"),
    ]
    .map(|(n, k)| {
        format!(
            r#"<Override PartName="/{n}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{k}+xml"/>"#
        )
    })
    .concat();
    let rels = |items: &str| {
        format!(r#"{DECL}<Relationships xmlns="{RELS_NS}">{items}</Relationships>"#).into_bytes()
    };
    let abs = |x: &str| format!("/{x}");
    pkg.set(
        "[Content_Types].xml",
        format!(
            r#"{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/>{kinds}</Types>"#
        )
        .into_bytes(),
    );
    pkg.set(
        "_rels/.rels",
        rels(&rel("rId1", "officeDocument", &main, false)),
    );
    pkg.set(
        &crate::patch::rels_path(&main),
        rels(
            &[
                rel("rId1", "header", &abs(&head), false),
                rel("rIdF", "footer", &abs(&tail), false),
                rel("rId2", "styles", "/word/styles.xml", false),
                rel("rId3", "settings", "/word/settings.xml", false),
                rel("rId4", "footnotes", &abs(&foot), false),
                rel("rId5", "endnotes", &abs(&end), false),
                rel("rId6", "comments", &abs(&comments), false),
            ]
            .concat(),
        ),
    );
    pkg.set(
        &crate::patch::rels_path(&foot),
        rels(&rel("rId1", "hyperlink", "https://example.org/", true)),
    );
    pkg.set(
        &crate::patch::rels_path(&head),
        rels(&rel("rId1", "image", &abs(png), false)),
    );
    pkg.set(
        &main,
        format!(r#"{DECL}<w:document {W_NS_DECL} {EXTRA_NS}><w:body>{body}</w:body></w:document>"#)
            .into_bytes(),
    );
    pkg.set("word/styles.xml", styles_xml().into_bytes());
    pkg.set(
        "word/settings.xml",
        format!(
            r#"{DECL}<w:settings {W_NS_DECL}><w:footnotePr><w:footnote w:id="-1"/><w:footnote w:id="0"/></w:footnotePr><w:endnotePr><w:endnote w:id="-1"/><w:endnote w:id="0"/></w:endnotePr><w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>"#
        )
        .into_bytes(),
    );
    pkg.set(&foot, footnotes.into_bytes());
    pkg.set(&end, endnotes.into_bytes());
    pkg.set(&head, header.into_bytes());
    pkg.set(&tail, footer.into_bytes());
    pkg.set(&comments, talk.into_bytes());
    pkg.set(png, png_image(160, 90, None));
    pkg
}
