//! 清稿用的「脏」样本（1.2.0 第 10 期）：两个作者的修订、带回复的批注（正文、脚注里各有）、隐藏文字（直接设的、
//! 整段的、字符样式的、样式链上的、显式不隐藏的、域结果里的、段落标记上的、`specVanish` 的、格子里整段的、脚注里的）、
//! 作者公司经理模板、自定义属性、`attachedTemplate`。全部为虚构内容，路径也是编的。
//!
//! 正文段落：1 标题、2 修订、3 批注和回复、4 隐藏的几个字、5 整段隐藏、6 字符样式隐藏、7 样式链隐藏和显式不隐藏、
//! 8 域结果里隐藏的「1」（留着）、9 段落标记隐藏、10 `specVanish`（不动）、11–12 表格（11 格子里整段隐藏，留空段）、
//! 13 批注和脚注引用、14 结束。

use super::{DECL, W_NS_DECL, r, sid, styles_xml};
use crate::package::Package;

const A: &str = "林青";
const B: &str = "周岚";
const C: &str = "李禾";
const DATE: &str = "2026-12-01T09:00:00Z";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const XMLNS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const W15: &str = "http://schemas.microsoft.com/office/word/2012/wordml";
const CID: &str = "http://schemas.microsoft.com/office/word/2016/wordml/cid";
const CEX: &str = "http://schemas.microsoft.com/office/word/2018/wordml/cex";
const HIDDEN: &str = "HiddenText";
const HIDDEN2: &str = "HiddenText2";

fn hidden(text: &str) -> String {
    format!(
        r#"<w:r><w:rPr><w:vanish/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r>"#,
        crate::xml::escape_text(text)
    )
}

fn styled(style: &str, extra: &str, text: &str) -> String {
    format!(
        r#"<w:r><w:rPr><w:rStyle w:val="{style}"/>{extra}</w:rPr><w:t xml:space="preserve">{}</w:t></w:r>"#,
        crate::xml::escape_text(text)
    )
}

fn para(ppr: &str, body: &str) -> String {
    if ppr.is_empty() {
        format!("<w:p>{body}</w:p>")
    } else {
        format!("<w:p><w:pPr>{ppr}</w:pPr>{body}</w:p>")
    }
}

fn start(id: usize) -> String {
    format!(r#"<w:commentRangeStart w:id="{id}"/>"#)
}

fn end(id: usize) -> String {
    format!(
        r#"<w:commentRangeEnd w:id="{id}"/><w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:commentReference w:id="{id}"/></w:r>"#,
        sid::COMMENT_REF
    )
}

fn who(id: u32, author: &str) -> String {
    format!(r#"w:id="{id}" w:author="{author}" w:date="{DATE}""#)
}

fn cell(body: &str) -> String {
    format!(r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{body}</w:tc>"#)
}

fn body() -> String {
    let field = format!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        hidden("1")
    );
    [
        para(&format!(r#"<w:pStyle w:val="{}"/>"#, sid::H1), &r("清稿样本")),
        para(
            "",
            &format!(
                r#"{}<w:ins {}>{}</w:ins><w:del {}><w:r><w:delText>多余的</w:delText></w:r></w:del>{}"#,
                r("正文第一句"),
                who(101, A),
                r("新加的"),
                who(102, B),
                r("。")
            ),
        ),
        para(
            "",
            &format!(
                "{}{}{}{}{}{}{}",
                r("请看"),
                start(0),
                start(1),
                r("这几个字"),
                end(0),
                end(1),
                r("。")
            ),
        ),
        para(
            "",
            &format!("{}{}{}", r("可见的字"), hidden("藏起来的字"), r("后面。")),
        ),
        para("", &hidden("整段都是隐藏的。")),
        para(
            "",
            &format!(
                "{}{}{}",
                r("字符样式"),
                styled(HIDDEN, "", "样式隐藏"),
                r("结束。")
            ),
        ),
        para(
            "",
            &format!(
                "{}{}{}",
                styled(HIDDEN2, "", "基于隐藏样式"),
                styled(HIDDEN, r#"<w:vanish w:val="0"/>"#, "显示出来的"),
                r("末尾。")
            ),
        ),
        para("", &format!("{}{field}{}", r("页码"), r("。"))),
        para("<w:rPr><w:vanish/></w:rPr>", &r("段落标记隐藏的段")),
        para(
            "<w:rPr><w:vanish/><w:specVanish/></w:rPr>",
            &r("样式分隔符前"),
        ),
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid><w:tr>{}{}</w:tr></w:tbl>"#,
            cell(&para("", &hidden("格子里隐藏"))),
            cell(&para("", &r("格子")))
        ),
        para(
            "",
            &format!(
                r#"{}{}{}{}<w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:footnoteReference w:id="1"/></w:r>"#,
                r("带脚注和批注"),
                start(2),
                r("的结尾"),
                end(2),
                sid::FOOTNOTE_REF
            ),
        ),
        para("", &r("结束。")),
    ]
    .concat()
}

/// 清稿用的脏样本（`samples/out/v10-dirty.docx`）
pub fn build_dirty() -> Package {
    let mut pkg = Package::new();
    let ov = |name: &str, ty: &str| {
        format!(
            r#"<Override PartName="/{name}" ContentType="application/vnd.openxmlformats-{ty}+xml"/>"#
        )
    };
    let ct = format!(
        r#"{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{}</Types>"#,
        [
            ov(
                "word/document.xml",
                "officedocument.wordprocessingml.document.main"
            ),
            ov("word/styles.xml", "officedocument.wordprocessingml.styles"),
            ov(
                "word/settings.xml",
                "officedocument.wordprocessingml.settings"
            ),
            ov(
                "word/footnotes.xml",
                "officedocument.wordprocessingml.footnotes"
            ),
            ov(
                "word/comments.xml",
                "officedocument.wordprocessingml.comments"
            ),
            ov(
                "word/commentsExtended.xml",
                "officedocument.wordprocessingml.commentsExtended"
            ),
            ov(
                "word/commentsIds.xml",
                "officedocument.wordprocessingml.commentsIds"
            ),
            ov(
                "word/commentsExtensible.xml",
                "officedocument.wordprocessingml.commentsExtensible"
            ),
            ov("word/people.xml", "officedocument.wordprocessingml.people"),
            ov("docProps/core.xml", "package.core-properties"),
            ov("docProps/app.xml", "officedocument.extended-properties"),
            ov("docProps/custom.xml", "officedocument.custom-properties"),
        ]
        .concat()
    );
    pkg.set("[Content_Types].xml", ct.into_bytes());
    pkg.set(
        "_rels/.rels",
        format!(
            r#"{DECL}<Relationships xmlns="{XMLNS}"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/><Relationship Id="rId3" Type="{REL}/extended-properties" Target="docProps/app.xml"/><Relationship Id="rId4" Type="{REL}/custom-properties" Target="docProps/custom.xml"/></Relationships>"#
        )
        .into_bytes(),
    );
    pkg.set(
        "word/_rels/document.xml.rels",
        format!(
            r#"{DECL}<Relationships xmlns="{XMLNS}"><Relationship Id="rIdStyles" Type="{REL}/styles" Target="styles.xml"/><Relationship Id="rIdSettings" Type="{REL}/settings" Target="settings.xml"/><Relationship Id="rIdFootnotes" Type="{REL}/footnotes" Target="footnotes.xml"/><Relationship Id="rIdComments" Type="{REL}/comments" Target="comments.xml"/><Relationship Id="rIdCx" Type="http://schemas.microsoft.com/office/2011/relationships/commentsExtended" Target="commentsExtended.xml"/><Relationship Id="rIdCid" Type="http://schemas.microsoft.com/office/2016/09/relationships/commentsIds" Target="commentsIds.xml"/><Relationship Id="rIdCex" Type="http://schemas.microsoft.com/office/2018/08/relationships/commentsExtensible" Target="commentsExtensible.xml"/><Relationship Id="rIdPeople" Type="http://schemas.microsoft.com/office/2011/relationships/people" Target="people.xml"/></Relationships>"#
        )
        .into_bytes(),
    );
    let extra = format!(
        r#"<w:style w:type="character" w:styleId="{HIDDEN}"><w:name w:val="Hidden Text"/><w:basedOn w:val="a0"/><w:rPr><w:vanish/></w:rPr></w:style><w:style w:type="character" w:styleId="{HIDDEN2}"><w:name w:val="Hidden Text 2"/><w:basedOn w:val="{HIDDEN}"/><w:rPr><w:i/></w:rPr></w:style></w:styles>"#
    );
    pkg.set(
        "word/styles.xml",
        styles_xml().replace("</w:styles>", &extra).into_bytes(),
    );
    pkg.set(
        "word/settings.xml",
        format!(
            r#"{DECL}<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="{REL}"><w:zoom w:percent="100"/><w:attachedTemplate r:id="rId1"/><w:defaultTabStop w:val="420"/><w:characterSpacingControl w:val="compressPunctuation"/></w:settings>"#
        )
        .into_bytes(),
    );
    pkg.set(
        "word/_rels/settings.xml.rels",
        format!(
            r#"{DECL}<Relationships xmlns="{XMLNS}"><Relationship Id="rId1" Type="{REL}/attachedTemplate" Target="file:///C:/Users/linqing/Templates/%E8%AE%BA%E6%96%87%E6%A8%A1%E6%9D%BF.dotm" TargetMode="External"/></Relationships>"#
        )
        .into_bytes(),
    );
    let sect = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;
    pkg.set(
        "word/document.xml",
        format!(
            r#"{DECL}<w:document {W_NS_DECL}><w:body>{}{sect}</w:body></w:document>"#,
            body()
        )
        .into_bytes(),
    );
    let note = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="{}"/></w:pPr><w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:footnoteRef/></w:r>{}{}{}{}{}{}</w:p>"#,
        sid::FOOTNOTE_TEXT,
        sid::FOOTNOTE_REF,
        r(" 脚注"),
        hidden("脚注里藏的"),
        r("，"),
        start(3),
        r("脚注批注"),
        end(3)
    );
    pkg.set(
        "word/footnotes.xml",
        format!(
            r#"{DECL}<w:footnotes {W_NS_DECL}><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote><w:footnote w:id="1">{note}</w:footnote></w:footnotes>"#
        )
        .into_bytes(),
    );
    let notes = [
        (A, "请改一下。"),
        (B, "已经改了。"),
        (C, "结尾要再看看。"),
        (A, "脚注也要改。"),
    ];
    let comments: String = notes
        .iter()
        .enumerate()
        .map(|(i, (who, text))| {
            format!(
                r#"<w:comment w:id="{i}" w:author="{who}" w:initials="{}" w:date="{DATE}"><w:p w14:paraId="{:08X}"><w:pPr><w:pStyle w:val="{}"/></w:pPr><w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:annotationRef/></w:r>{}</w:p></w:comment>"#,
                who.chars().next().unwrap_or('?'),
                i + 1,
                sid::COMMENT_TEXT,
                sid::COMMENT_REF,
                r(text)
            )
        })
        .collect();
    pkg.set(
        "word/comments.xml",
        format!(r#"{DECL}<w:comments {W_NS_DECL}>{comments}</w:comments>"#).into_bytes(),
    );
    let ex: String = (0..4)
        .map(|i| {
            format!(
                r#"<w15:commentEx w15:paraId="{:08X}"{} w15:done="0"/>"#,
                i + 1,
                if i == 1 {
                    r#" w15:paraIdParent="00000001""#
                } else {
                    ""
                }
            )
        })
        .collect();
    let ids: String = (0..4)
        .map(|i| {
            format!(
                r#"<w16cid:commentId w16cid:paraId="{:08X}" w16cid:durableId="{:08X}"/>"#,
                i + 1,
                0x200 + i
            )
        })
        .collect();
    let cex: String = (0..4)
        .map(|i| {
            format!(
                r#"<w16cex:commentExtensible w16cex:durableId="{:08X}" w16cex:dateUtc="{DATE}"/>"#,
                0x200 + i
            )
        })
        .collect();
    let people: String = [A, B, C]
        .iter()
        .map(|a| {
            format!(
                r#"<w15:person w15:author="{a}"><w15:presenceInfo w15:providerId="None" w15:userId="{a}"/></w15:person>"#
            )
        })
        .collect();
    for (name, root, prefix, ns, inner) in [
        ("commentsExtended", "commentsEx", "w15", W15, ex),
        ("commentsIds", "commentsIds", "w16cid", CID, ids),
        (
            "commentsExtensible",
            "commentsExtensible",
            "w16cex",
            CEX,
            cex,
        ),
        ("people", "people", "w15", W15, people),
    ] {
        pkg.set(
            &format!("word/{name}.xml"),
            format!(r#"{DECL}<{prefix}:{root} xmlns:{prefix}="{ns}">{inner}</{prefix}:{root}>"#)
                .into_bytes(),
        );
    }
    pkg.set(
        "docProps/core.xml",
        format!(
            r#"{DECL}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:dcmitype="http://purl.org/dc/dcmitype/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:title>清稿样本（合成）</dc:title><dc:subject>测试</dc:subject><dc:creator>{A}</dc:creator><cp:keywords>清稿</cp:keywords><dc:description>合成样本</dc:description><cp:lastModifiedBy>{B}</cp:lastModifiedBy><cp:revision>7</cp:revision><cp:lastPrinted>2026-11-30T08:00:00Z</cp:lastPrinted><dcterms:created xsi:type="dcterms:W3CDTF">2026-11-01T08:00:00Z</dcterms:created><dcterms:modified xsi:type="dcterms:W3CDTF">2026-12-01T09:00:00Z</dcterms:modified></cp:coreProperties>"#
        )
        .into_bytes(),
    );
    pkg.set(
        "docProps/app.xml",
        format!(
            r#"{DECL}<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><Template>C:\Users\linqing\AppData\Roaming\Microsoft\Templates\论文模板.dotm</Template><TotalTime>12</TotalTime><Pages>1</Pages><Application>Microsoft Office Word</Application><Manager>王老师</Manager><Company>虚构大学</Company><HyperlinkBase>https://example.com/base/</HyperlinkBase><AppVersion>16.0000</AppVersion></Properties>"#
        )
        .into_bytes(),
    );
    pkg.set(
        "docProps/custom.xml",
        format!(
            r#"{DECL}<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/custom-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><property fmtid="{{D5CDD505-2E9C-101B-9397-08002B2CF9AE}}" pid="2" name="项目编号"><vt:lpwstr>X-001</vt:lpwstr></property><property fmtid="{{D5CDD505-2E9C-101B-9397-08002B2CF9AE}}" pid="3" name="审稿人"><vt:lpwstr>{B}</vt:lpwstr></property></Properties>"#
        )
        .into_bytes(),
    );
    pkg
}
