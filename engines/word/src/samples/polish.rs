//! 润色用的合成样本（v0.3 Phase 1，设计稿 §5、§8）：一章正文和参考文献，全部是虚构内容。
//!
//! 正文段里夹着 Zotero 引文域（一个的域代码拆在两个 run 里）、Pith 的引文内容控件、超链接（`w:hyperlink`
//! 和 HYPERLINK 域两种）、交叉引用（REF 域）、脚注和尾注的引用、书签和批注；有表格、编号列表、段内的制表符
//! 和换行；参考文献表是 Zotero 的 ADDIN ZOTERO_BIBL 域，结果跨三段。脚注有两条，第一条两段、里面也有引文；
//! 页眉分首页、奇数页、偶数页三种，页脚分首页、其余两种（都带 PAGE 域）。样式 ID 仿中文版 Word，和 `build()` 共用。

use super::sid::*;
use super::{DECL, W_NS_DECL, esc, fld, p, r, r_pr, styles_xml};
use crate::package::Package;

/// Zotero 引文域：域代码照 Zotero 7 写的样子（CSL_CITATION + JSON），`split` 时域代码拆在两个 run 里
fn zotero(id: &str, key: &str, title: &str, shown: &str, split: bool) -> String {
    let json = format!(
        r#"{{"citationID":"{id}","properties":{{"formattedCitation":"{shown}","plainCitation":"{shown}","noteIndex":0}},"citationItems":[{{"id":{n},"uris":["http://zotero.org/users/local/sample/items/{key}"],"itemData":{{"id":{n},"type":"book","title":"{title}"}}}}],"schema":"https://github.com/citation-style-language/schema/raw/master/csl-citation.json"}}"#,
        n = key.len() * 7
    );
    let code = format!(" ADDIN ZOTERO_ITEM CSL_CITATION {json} ");
    let instr = if split {
        let cut = code.char_indices().nth(code.chars().count() / 2).unwrap().0;
        format!(
            r#"<w:r><w:instrText xml:space="preserve">{}</w:instrText></w:r><w:r><w:instrText xml:space="preserve">{}</w:instrText></w:r>"#,
            esc(&code[..cut]),
            esc(&code[cut..])
        )
    } else {
        format!(
            r#"<w:r><w:instrText xml:space="preserve">{}</w:instrText></w:r>"#,
            esc(&code)
        )
    };
    format!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>{instr}<w:r><w:fldChar w:fldCharType="separate"/></w:r>{}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        r(shown)
    )
}

/// Pith 的引文内容控件（和 `build()` 里的一样：`rl:cite:<编号>`，锁住内容），显示的字给出来
fn pith_cite(id: &str, shown: &str) -> String {
    format!(
        r#"<w:sdt><w:sdtPr><w:alias w:val="Research Lab 引文"/><w:tag w:val="rl:cite:{id}"/><w:id w:val="7123{n}"/><w:lock w:val="contentLocked"/></w:sdtPr><w:sdtContent>{}</w:sdtContent></w:sdt>"#,
        r(shown),
        n = id.len()
    )
}

fn note_ref(kind: &str, id: u32) -> String {
    let (style, tag) = if kind == "footnote" {
        (FOOTNOTE_REF, "footnoteReference")
    } else {
        (ENDNOTE_REF, "endnoteReference")
    };
    format!(r#"<w:r><w:rPr><w:rStyle w:val="{style}"/></w:rPr><w:{tag} w:id="{id}"/></w:r>"#)
}

const BIBL: &str =
    r#" ADDIN ZOTERO_BIBL {"uncited":[],"omitted":[],"custom":[]} CSL_BIBLIOGRAPHY "#;
const ENTRIES: [&str; 3] = [
    "[1] Campbell A, Gurin G, Miller W E. The Voter Decides[M]. Evanston: Row, Peterson, 1954.",
    "[2] Niemi R G, Craig S C, Mattei F. Measuring Internal Political Efficacy[J]. American Political Science Review, 1991, 85(4): 1407-1413.",
    "[3] 张三. 青年政治效能感研究[M]. 示例: 示例出版社, 2020.",
];

fn document_xml() -> String {
    let sect = r#"<w:sectPr><w:headerReference w:type="even" r:id="rIdHeaderEven"/><w:headerReference w:type="default" r:id="rIdHeaderDefault"/><w:footerReference w:type="default" r:id="rIdFooterDefault"/><w:headerReference w:type="first" r:id="rIdHeaderFirst"/><w:footerReference w:type="first" r:id="rIdFooterFirst"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1800" w:bottom="1440" w:left="1800" w:header="851" w:footer="992" w:gutter="0"/><w:cols w:space="425"/><w:titlePg/><w:docGrid w:type="lines" w:linePitch="312"/></w:sectPr>"#;
    let bold = "<w:b/>";
    let cell = |text: &str, b: bool| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="4148" w:type="dxa"/></w:tcPr>{}</w:tc>"#,
            p(None, "", &if b { r_pr(bold, text) } else { r(text) })
        )
    };
    let numbered = |text: &str| {
        p(
            Some(LIST_PARA),
            r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>"#,
            &r(text),
        )
    };
    let bibl_first = format!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">{}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{}"#,
        esc(BIBL),
        r(ENTRIES[0])
    );
    let body = [
        p(
            Some(H1),
            "",
            r#"<w:bookmarkStart w:id="0" w:name="_Toc_ch1"/><w:r><w:t>第一章 绪论</w:t></w:r><w:bookmarkEnd w:id="0"/>"#,
        ),
        // 1 正文：两处 Zotero 引文（第二处的域代码拆成两段），中间一个脚注
        p(
            None,
            "",
            &format!(
                "{}{}{}{}{}{}{}",
                r("政治效能感是公民参与的重要前提"),
                zotero(
                    "a1",
                    "CAMP54",
                    "The Voter Decides",
                    "（Campbell 等，1954）",
                    false
                ),
                r("。后续研究"),
                note_ref("footnote", 1),
                r("进一步区分了内在效能感与外在效能感"),
                zotero(
                    "b2",
                    "NIEMI91",
                    "Measuring Internal Political Efficacy",
                    "（Niemi 等，1991）",
                    true
                ),
                r("。"),
            ),
        ),
        // 2 Pith 的引文控件在段中间，后面是粗体
        p(
            None,
            "",
            &format!(
                "{}{}{}{}{}",
                r("国内研究"),
                pith_cite("fx-z", "（张三，2020）"),
                r("多以问卷为主，"),
                r_pr(bold, "缺少追踪数据"),
                r("。"),
            ),
        ),
        // 3 超链接（w:hyperlink）
        p(
            None,
            "",
            &format!(
                r#"{}<w:hyperlink r:id="rIdLink1" w:history="1">{}</w:hyperlink>{}"#,
                r("详见"),
                r_pr(&format!(r#"<w:rStyle w:val="{HYPERLINK}"/>"#), "国家统计局网站"),
                r("的数据。")
            ),
        ),
        // 4 HYPERLINK 域
        p(
            None,
            "",
            &format!(
                "{}{}{}",
                r("数据来源："),
                fld(
                    r#" HYPERLINK "https://stats.example.invalid/2024" "#,
                    "2024 年统计公报"
                ),
                r("。")
            ),
        ),
        // 5 交叉引用（REF 域）和尾注
        p(
            None,
            "",
            &format!(
                "{}{}{}{}{}",
                r("如表"),
                fld(" REF _Ref_t1 \\h ", "1"),
                r("所示，"),
                note_ref("endnote", 1),
                r("样本覆盖三个城市。")
            ),
        ),
        // 6 书签和批注
        p(
            None,
            "",
            &format!(
                r#"<w:bookmarkStart w:id="1" w:name="_Ref_q"/><w:commentRangeStart w:id="0"/>{}<w:commentRangeEnd w:id="0"/><w:r><w:rPr><w:rStyle w:val="{COMMENT_REF}"/></w:rPr><w:commentReference w:id="0"/></w:r><w:bookmarkEnd w:id="1"/>"#,
                r("本文的研究问题有三个。")
            ),
        ),
        numbered("效能感在不同城市之间有没有差别；"),
        numbered("家庭背景怎样影响效能感；"),
        numbered("效能感和投票意愿的关系。"),
        p(
            Some(CAPTION),
            r#"<w:keepNext/><w:jc w:val="center"/>"#,
            &format!(
                r#"<w:bookmarkStart w:id="2" w:name="_Ref_t1"/>{}{}<w:bookmarkEnd w:id="2"/>{}"#,
                r("表 "),
                fld(" SEQ 表 \\* ARABIC ", "1"),
                r(" 样本分布")
            ),
        ),
        format!(
            r#"<w:tbl><w:tblPr><w:tblStyle w:val="{TABLE_GRID}"/><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4148"/><w:gridCol w:w="4148"/></w:tblGrid><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>"#,
            cell("城市", true),
            cell("样本量", true),
            cell("甲市", false),
            cell("1,200", false),
            cell("乙市", false),
            cell("980", false)
        ),
        // 段内的制表符和换行
        p(
            None,
            "",
            &format!(
                r#"{}<w:r><w:tab/></w:r>{}<w:r><w:br/></w:r>{}"#,
                r("问卷编号"),
                r("Q-2024-07"),
                r("回收率 92%。")
            ),
        ),
        p(Some(H1), "", &r("参考文献")),
        // 参考文献表：ZOTERO_BIBL 域的结果跨三段
        p(None, "", &bibl_first),
        p(None, "", &r(ENTRIES[1])),
        p(
            None,
            "",
            &format!(
                r#"{}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
                r(ENTRIES[2])
            ),
        ),
        p(None, "", &r("（本章完）")),
    ]
    .concat();
    format!(r#"{DECL}<w:document {W_NS_DECL}><w:body>{body}{sect}</w:body></w:document>"#)
}

fn notes(kind: &str, style: &str, reff_style: &str, notes: &[(u32, Vec<String>)]) -> String {
    let (tag, reff) = if kind == "footnote" {
        ("footnotes", "footnoteRef")
    } else {
        ("endnotes", "endnoteRef")
    };
    let mut s = format!(
        r#"{DECL}<w:{tag} {W_NS_DECL}><w:{kind} w:type="separator" w:id="-1"><w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:separator/></w:r></w:p></w:{kind}><w:{kind} w:type="continuationSeparator" w:id="0"><w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:continuationSeparator/></w:r></w:p></w:{kind}>"#
    );
    for (id, paras) in notes {
        s.push_str(&format!(r#"<w:{kind} w:id="{id}">"#));
        for (i, body) in paras.iter().enumerate() {
            let mark = if i == 0 {
                format!(r#"<w:r><w:rPr><w:rStyle w:val="{reff_style}"/></w:rPr><w:{reff}/></w:r>"#)
            } else {
                String::new()
            };
            s.push_str(&p(Some(style), "", &format!("{mark}{body}")));
        }
        s.push_str(&format!("</w:{kind}>"));
    }
    s.push_str(&format!("</w:{tag}>"));
    s
}

fn header(tag: &str, style: &str, body: &str) -> String {
    format!(
        r#"{DECL}<w:{tag} {W_NS_DECL}>{}</w:{tag}>"#,
        p(Some(style), "", body)
    )
}

/// 润色样本
pub fn build_polish() -> Package {
    let mut pkg = Package::new();
    let over = |part: &str, kind: &str| {
        format!(
            r#"<Override PartName="/word/{part}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#
        )
    };
    let ct = format!(
        r#"{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>{}{}{}{}{}{}{}{}{}{}{}<Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/></Types>"#,
        over("styles.xml", "styles"),
        over("settings.xml", "settings"),
        over("numbering.xml", "numbering"),
        over("footnotes.xml", "footnotes"),
        over("endnotes.xml", "endnotes"),
        over("comments.xml", "comments"),
        over("header1.xml", "header"),
        over("header2.xml", "header"),
        over("header3.xml", "header"),
        over("footer1.xml", "footer"),
        over("footer2.xml", "footer"),
    );
    pkg.set("[Content_Types].xml", ct.into_bytes());
    pkg.set("_rels/.rels", format!(r#"{DECL}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#).into_bytes());
    pkg.set("docProps/core.xml", format!(r#"{DECL}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>润色样本（合成）</dc:title><dc:creator>engine-word samples</dc:creator></cp:coreProperties>"#).into_bytes());
    pkg.set("word/document.xml", document_xml().into_bytes());
    let rel = |id: &str, kind: &str, target: &str| {
        format!(
            r#"<Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{target}"/>"#
        )
    };
    pkg.set(
        "word/_rels/document.xml.rels",
        format!(
            r#"{DECL}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{}{}{}{}{}{}{}{}{}{}{}<Relationship Id="rIdLink1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://www.stats.example.invalid/" TargetMode="External"/></Relationships>"#,
            rel("rIdStyles", "styles", "styles.xml"),
            rel("rIdSettings", "settings", "settings.xml"),
            rel("rIdNumbering", "numbering", "numbering.xml"),
            rel("rIdFootnotes", "footnotes", "footnotes.xml"),
            rel("rIdEndnotes", "endnotes", "endnotes.xml"),
            rel("rIdComments", "comments", "comments.xml"),
            rel("rIdHeaderDefault", "header", "header1.xml"),
            rel("rIdHeaderFirst", "header", "header2.xml"),
            rel("rIdHeaderEven", "header", "header3.xml"),
            rel("rIdFooterDefault", "footer", "footer1.xml"),
            rel("rIdFooterFirst", "footer", "footer2.xml"),
        )
        .into_bytes(),
    );
    pkg.set("word/styles.xml", styles_xml().into_bytes());
    pkg.set("word/settings.xml", format!(r#"{DECL}<w:settings {W_NS_DECL}><w:defaultTabStop w:val="420"/><w:evenAndOddHeaders/><w:footnotePr><w:footnote w:id="-1"/><w:footnote w:id="0"/></w:footnotePr><w:endnotePr><w:endnote w:id="-1"/><w:endnote w:id="0"/></w:endnotePr><w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>"#).into_bytes());
    pkg.set("word/numbering.xml", format!(r#"{DECL}<w:numbering {W_NS_DECL}><w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="hybridMultilevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="（%1）"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="840" w:hanging="420"/></w:pPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#).into_bytes());
    pkg.set(
        "word/footnotes.xml",
        notes(
            "footnote",
            FOOTNOTE_TEXT,
            FOOTNOTE_REF,
            &[(
                1,
                vec![
                    format!(
                        "{}{}{}",
                        r(" 效能感的定义参见"),
                        zotero(
                            "c3",
                            "CAMP54",
                            "The Voter Decides",
                            "Campbell 等（1954）",
                            false
                        ),
                        r("第 187 页。")
                    ),
                    r("这一脚注的第二段，含 English text。"),
                ],
            )],
        )
        .into_bytes(),
    );
    pkg.set(
        "word/endnotes.xml",
        notes(
            "endnote",
            ENDNOTE_TEXT,
            ENDNOTE_REF,
            &[(1, vec![r(" 三个城市都是虚构的。")])],
        )
        .into_bytes(),
    );
    pkg.set("word/comments.xml", format!(r#"{DECL}<w:comments {W_NS_DECL}><w:comment w:id="0" w:author="合成导师" w:date="2026-11-30T00:00:00Z" w:initials="DS"><w:p><w:pPr><w:pStyle w:val="{COMMENT_TEXT}"/></w:pPr><w:r><w:rPr><w:rStyle w:val="{COMMENT_REF}"/></w:rPr><w:annotationRef/></w:r>{}</w:p></w:comment></w:comments>"#, r("研究问题写得再具体一点。")).into_bytes());
    pkg.set(
        "word/header1.xml",
        header("hdr", HEADER, &r("政治效能感研究（合成）")).into_bytes(),
    );
    pkg.set(
        "word/header2.xml",
        header("hdr", HEADER, &r("（首页页眉）")).into_bytes(),
    );
    pkg.set(
        "word/header3.xml",
        header("hdr", HEADER, &r("示例大学硕士学位论文")).into_bytes(),
    );
    pkg.set(
        "word/footer1.xml",
        header(
            "ftr",
            FOOTER,
            &format!("{}{}{}", r("第 "), fld(" PAGE ", "2"), r(" 页")),
        )
        .into_bytes(),
    );
    pkg.set(
        "word/footer2.xml",
        header("ftr", FOOTER, &fld(" PAGE ", "1")).into_bytes(),
    );
    pkg
}
