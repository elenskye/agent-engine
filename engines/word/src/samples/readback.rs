//! 读回样本：原样副本、模拟 Word 另存、直接改和带修订四份。

use super::{
    DECL, REV_DATE, W_NS_DECL, compare_doc, compare_para, compare_table, esc, foot_ref, r, rel,
};
use crate::dom::{child, is, qname};
use crate::package::Package;
use crate::patch::{Patch, splice};
use crate::{NS_W, Result, document, outline};

const BODY: [&str; 6] = [
    "这份报告汇总了调查中收集的全部公开资料。",
    "报告从三个角度讨论信息来源与结果。",
    "样本使用同一套口径，便于各组对照。另有补充说明。",
    "第三部分记录每项结论所对应的证据。",
    "最后一轮复查确认计算过程可以复现。",
    "附表列出分组和相关记录，便于回查。",
];
const CORE: &str = "docProps/core.xml";
const CORE_XML: &str = r#"<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:creator>样本</dc:creator><dcterms:modified xsi:type="dcterms:W3CDTF">2026-12-01T09:00:00Z</dcterms:modified></cp:coreProperties>"#;

pub fn fixtures() -> Vec<(&'static str, Package)> {
    let title = compare_para(r#"<w:pStyle w:val="Title"/>"#, &r("资料核对报告"));
    let heading = compare_para(r#"<w:pStyle w:val="Heading2"/>"#, &r("分析结果"));
    let mut versions = Vec::new();
    for (name, edited, tracked) in [
        ("readback-original", false, false),
        ("readback-edited", true, false),
        ("readback-tracked", false, true),
    ] {
        let mut body = format!("{title}{heading}");
        for (i, text) in BODY.iter().enumerate() {
            let content = match (i, edited, tracked) {
                (0, true, _) => r(&text.replace("公开", "参考")),
                (1, true, _) => {
                    format!(r#"<w:r><w:rPr><w:sz w:val="28"/></w:rPr><w:t>{text}</w:t></w:r>"#)
                }
                (2, true, _) => format!(
                    r#"<w:commentRangeStart w:id="0"/>{}<w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r>"#,
                    r(text)
                ),
                (0, _, true) => format!(
                    r#"{}<w:ins w:id="1" w:author="导师" w:date="{REV_DATE}">{}</w:ins>{}"#,
                    r("这份报告"),
                    r("初步"),
                    r("汇总了调查中收集的全部公开资料。")
                ),
                (2, _, true) => format!(
                    r#"{}<w:del w:id="2" w:author="导师" w:date="{REV_DATE}"><w:r><w:delText>另有补充说明。</w:delText></w:r></w:del>"#,
                    r("样本使用同一套口径，便于各组对照。")
                ),
                (3, _, true) => format!(
                    r#"<w:r><w:rPr><w:b/><w:rPrChange w:id="3" w:author="导师" w:date="{REV_DATE}"><w:rPr/></w:rPrChange></w:rPr><w:t>第三部分</w:t></w:r>{}"#,
                    r("记录每项结论所对应的证据。")
                ),
                _ => r(text),
            };
            let ppr = if edited {
                r#"<w:pStyle w:val="ReportBody"/><w:spacing w:line="300" w:lineRule="auto"/>"#
            } else {
                r#"<w:pStyle w:val="ReportBody"/>"#
            };
            let note = if i == 5 { foot_ref(1) } else { String::new() };
            body.push_str(&compare_para(ppr, &format!("{content}{note}")));
        }
        body.push_str(&compare_table(&[&["区域", "资料"], &["甲组", "公开记录"]]));
        // 表格后面有正文段（Word 不让正文以表格结尾，另存时会补一个空段）
        body.push_str(&compare_para("", &r("以上资料截至本轮核对。")));
        if edited {
            body.push_str(&compare_para(
                r#"<w:pStyle w:val="ReportBody"/>"#,
                &r("补记：下一轮将补充公开访谈记录。"),
            ));
        }
        let mut pkg = compare_doc(&body, &["脚注：样本仅用于核对格式。"]);
        let left = if edited { 1417 } else { 1797 };
        let doc = pkg
            .get_str("word/document.xml")
            .unwrap()
            .replace(r#"w:left="1440""#, &format!(r#"w:left="{left}""#));
        pkg.set("word/document.xml", doc.into_bytes());
        let heading_size = if edited { 30 } else { 28 };
        let (foot_text, foot_ref) = (super::sid::FOOTNOTE_TEXT, super::sid::FOOTNOTE_REF);
        pkg.set("word/styles.xml", format!(r#"{DECL}<w:styles {W_NS_DECL}>
<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="宋体" w:cs="Times New Roman"/><w:sz w:val="24"/><w:szCs w:val="24"/><w:lang w:val="en-US" w:eastAsia="zh-CN" w:bidi="ar-SA"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="普通"/></w:style>
<w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/><w:uiPriority w:val="1"/><w:semiHidden/><w:unhideWhenUsed/></w:style>
<w:style w:type="paragraph" w:styleId="{foot_text}"><w:name w:val="footnote text"/><w:basedOn w:val="Normal"/><w:rPr><w:sz w:val="18"/><w:szCs w:val="18"/></w:rPr></w:style>
<w:style w:type="character" w:styleId="{foot_ref}"><w:name w:val="footnote reference"/><w:basedOn w:val="DefaultParagraphFont"/><w:rPr><w:vertAlign w:val="superscript"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="ReportBody"><w:name w:val="正文"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:line="360" w:lineRule="auto"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="Title"><w:name w:val="标题"/><w:rPr><w:sz w:val="36"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="标题 2"/><w:pPr><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:sz w:val="{heading_size}"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Unused"><w:name w:val="备用"/><w:rPr><w:sz w:val="22"/></w:rPr></w:style>
</w:styles>"#).into_bytes());
        pkg.set(CORE, CORE_XML.as_bytes().to_vec());
        let root_rels = pkg.get_str("_rels/.rels").unwrap().replace("</Relationships>",
            r#"<Relationship Id="rIdCore" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#);
        pkg.set("_rels/.rels", root_rels.into_bytes());
        let mut types = pkg.get_str("[Content_Types].xml").unwrap().replace("</Types>",
            r#"<Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/></Types>"#);
        if edited {
            let rels = pkg
                .get_str("word/_rels/document.xml.rels")
                .unwrap()
                .replace(
                    "</Relationships>",
                    &format!(
                        "{}</Relationships>",
                        rel("rIdComments", "comments", "comments.xml", false)
                    ),
                );
            pkg.set("word/_rels/document.xml.rels", rels.into_bytes());
            types = types.replace("</Types>", r#"<Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/></Types>"#);
            pkg.set("word/comments.xml", format!(r#"{DECL}<w:comments {W_NS_DECL}><w:comment w:id="0" w:author="Elen" w:date="{REV_DATE}"><w:p>{}</w:p></w:comment></w:comments>"#, r("这里可以补上资料来源。")).into_bytes());
        }
        pkg.set("[Content_Types].xml", types.into_bytes());
        versions.push((name, pkg));
    }
    let mut saved = versions[0].1.clone();
    simulate_resave(&mut saved).expect("合成的另存样本");
    versions.insert(1, ("readback-resaved", saved));
    versions
}

/// 模拟另存改动。共用给生成样本和真实副本核对；不启动 Word。
pub fn simulate_resave(pkg: &mut Package) -> Result<()> {
    let main = document::main_part(pkg)?;
    let src = pkg.get_str(&main)?;
    let tree = outline::parse(&src)?;
    let mut patches = Vec::new();
    let mut seq = 0;
    let mut replace = |range: (usize, usize), text: String| {
        seq += 1;
        patches.push(Patch { range, text, seq });
    };
    let prefix = |node| {
        qname(&src, node)
            .rsplit_once(':')
            .map_or(String::new(), |(p, _)| format!("{p}:"))
    };
    let root = tree.root_element();
    let wp = prefix(root);
    let attr_prefix = if wp.is_empty() { "rbw:" } else { &wp };
    let w14 = "http://schemas.microsoft.com/office/word/2010/wordml";
    if let Some(p) = tree.descendants().find(|p| is(p, "p")) {
        let at = p.range().start + 1 + qname(&src, p).len();
        let mut attrs = String::new();
        if let Some(rsid) = p
            .attributes()
            .find(|a| a.namespace() == Some(NS_W) && a.name() == "rsidR")
        {
            let range = rsid.range_value();
            replace((range.start, range.end), "48AB7E12".into());
        } else {
            if wp.is_empty() {
                attrs.push_str(&format!(r#" xmlns:rbw="{NS_W}""#));
            }
            attrs.push_str(&format!(r#" {attr_prefix}rsidR="48AB7E12""#));
        }
        if p.attribute((w14, "paraId")).is_none() {
            attrs.push_str(&format!(r#" xmlns:rb14="{w14}" rb14:paraId="52AB7E34""#));
        }
        replace((at, at), attrs);
    }
    if let Some(run) = tree.descendants().find(|run| {
        is(run, "r")
            && run
                .children()
                .filter(|c| c.is_element())
                .all(|c| is(&c, "rPr") || is(&c, "t"))
            && run.children().filter(|c| is(c, "t")).count() == 1
            && child(*run, "t")
                .and_then(|t| t.text())
                .is_some_and(|t| t.chars().count() > 1)
    }) {
        let t = child(run, "t").unwrap();
        let text = t.text().unwrap();
        let split = text.char_indices().nth(1).unwrap().0;
        let (a, b) = text.split_at(split);
        let raw = &src[run.range()];
        let relative = (t.range().start - run.range().start)..(t.range().end - run.range().start);
        let tg = qname(&src, t);
        let copy = |s: &str| {
            format!(
                r#"{}<{tg} xml:space="preserve">{}</{tg}>{}"#,
                &raw[..relative.start],
                esc(s),
                &raw[relative.end..]
            )
        };
        let np = prefix(run);
        let ns = if np.is_empty() {
            format!(r#" xmlns:rbw="{NS_W}""#)
        } else {
            String::new()
        };
        let attr_prefix = if np.is_empty() { "rbw:" } else { &np };
        replace(
            (run.range().start, run.range().end),
            format!(
                r#"<{np}proofErr{ns} {attr_prefix}type="spellStart"/>{}{}<{np}proofErr{ns} {attr_prefix}type="spellEnd"/>"#,
                copy(a),
                copy(b)
            ),
        );
    }
    let src = splice(&src, patches);
    let tree = outline::parse(&src)?;
    let mut patches = Vec::new();
    // Word 会重写表格条件的缓存、tblLook 的等价写法及底纹的自动前景色。
    if let Some(pr) = tree.descendants().find(|n| {
        is(n, "tcPr") && n.first_element_child().is_some() && child(*n, "cnfStyle").is_none()
    }) {
        let at = pr.first_element_child().unwrap().range().start;
        patches.push(Patch {
            range: (at, at),
            text: format!(r#"<rbw:cnfStyle xmlns:rbw="{NS_W}" rbw:val="000000000000"/>"#),
            seq: 1,
        });
    }
    let flags = [
        ("firstRow", 0x20),
        ("lastRow", 0x40),
        ("firstColumn", 0x80),
        ("lastColumn", 0x100),
        ("noHBand", 0x200),
        ("noVBand", 0x400),
    ];
    for look in tree.descendants().filter(|n| is(n, "tblLook")) {
        let bits = crate::dom::wval(look).and_then(|v| u16::from_str_radix(v, 16).ok());
        // 只改完整的表级声明，部分属性可能承接表格样式的值。
        if bits.is_none()
            && flags
                .iter()
                .any(|(name, _)| look.attribute((NS_W, *name)).is_none())
        {
            continue;
        }
        let mut bits = bits.unwrap_or(0);
        for (name, bit) in flags {
            if let Some(v) = look.attribute((NS_W, name)) {
                if matches!(v, "1" | "true" | "on") {
                    bits |= bit;
                } else {
                    bits &= !bit;
                }
            }
        }
        let text = if look.attribute((NS_W, "firstRow")).is_some() {
            format!(r#"<rbw:tblLook xmlns:rbw="{NS_W}" rbw:val="{bits:04X}"/>"#)
        } else {
            let attrs = flags
                .iter()
                .map(|(name, bit)| format!(r#" rbw:{name}="{}""#, u8::from(bits & bit != 0)))
                .collect::<String>();
            format!(r#"<rbw:tblLook xmlns:rbw="{NS_W}"{attrs}/>"#)
        };
        let range = look.range();
        patches.push(Patch {
            range: (range.start, range.end),
            text,
            seq: 2,
        });
    }
    for shd in tree
        .descendants()
        .filter(|n| is(n, "shd") && n.attribute((NS_W, "color")).is_none())
    {
        let at = shd.range().start + 1 + qname(&src, shd).len();
        patches.push(Patch {
            range: (at, at),
            text: format!(r#" xmlns:rbw="{NS_W}" rbw:color="auto""#),
            seq: 3,
        });
    }
    pkg.set(&main, splice(&src, patches).into_bytes());
    const TERMS: &str = "http://purl.org/dc/terms/";
    const WHEN: &str = "2026-12-14T11:00:00Z";
    let core = pkg.get_str(CORE).unwrap_or_else(|_| CORE_XML.to_string());
    let tree = outline::parse(&core)?;
    let modified = tree
        .descendants()
        .find(|n| n.has_tag_name((TERMS, "modified")))
        .and_then(|n| n.first_child());
    if let Some(n) = modified {
        let range = n.range();
        let mut core = core;
        core.replace_range(range, WHEN);
        pkg.set(CORE, core.into_bytes());
    } else {
        let root = tree.root_element();
        let close = core[..root.range().end].rfind("</");
        if let Some(close) = close {
            let mut core = core;
            core.insert_str(close, &format!(r#"<dcterms:modified xmlns:dcterms="{TERMS}" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:type="dcterms:W3CDTF">{WHEN}</dcterms:modified>"#));
            pkg.set(CORE, core.into_bytes());
        }
    }
    pkg.entries.reverse();
    Ok(())
}

/// 开关层叠写法，每份另做一份显式不加粗的对照。期望值是 Word 实测的（`word_toggle_matches_engine`）。
pub fn toggle_cases() -> Vec<(&'static str, Package, Package, bool)> {
    let defaults =
        r#"<w:docDefaults><w:rPrDefault><w:rPr><w:b/></w:rPr></w:rPrDefault></w:docDefaults>"#;
    let styles = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Probe"><w:name w:val="Probe"/><w:rPr><w:b/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="ProbeOff"><w:name w:val="Probe Off"/><w:rPr><w:b w:val="0"/></w:rPr></w:style><w:style w:type="character" w:styleId="Strong"><w:name w:val="Strong"/><w:rPr><w:b/></w:rPr></w:style><w:style w:type="table" w:styleId="ProbeTable"><w:name w:val="Probe Table"/><w:rPr><w:b/></w:rPr></w:style>"#;
    let strong = r#"<w:rStyle w:val="Strong"/>"#;
    [
        ("文档默认和段落样式", defaults, "Probe", "", false, true),
        ("段落样式和直接格式", "", "Probe", r#"<w:b w:val="0"/>"#, false, false),
        ("段落样式和字符样式", "", "Probe", strong, false, false),
        ("表格样式", "", "", "", true, true),
        ("文档默认和字符样式", defaults, "", strong, false, true),
        ("文档默认、段落样式关闭和字符样式", defaults, "ProbeOff", strong, false, false),
        ("表格样式和段落样式", "", "Probe", "", true, false),
    ]
    .into_iter()
    .map(|(name, defaults, style, direct, table, expected)| {
        let doc = |rpr: &str| {
            let run = format!("<w:r><w:rPr>{rpr}</w:rPr><w:t>甲乙丙</w:t></w:r>");
            let ppr = if style.is_empty() {
                String::new()
            } else {
                format!(r#"<w:pStyle w:val="{style}"/>"#)
            };
            let para = compare_para(&ppr, &run);
            let body = if table {
                format!(r#"<w:tbl><w:tblPr><w:tblStyle w:val="ProbeTable"/><w:tblW w:w="1440" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="1440"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="1440" w:type="dxa"/></w:tcPr>{para}</w:tc></w:tr></w:tbl><w:p/>"#)
            } else {
                para
            };
            let mut pkg = compare_doc(&body, &[]);
            pkg.set("word/styles.xml", format!("<w:styles {W_NS_DECL}>{defaults}{styles}</w:styles>").into_bytes());
            pkg
        };
        let control = if direct.contains("Strong") {
            format!(r#"{direct}<w:b w:val="0"/>"#)
        } else {
            r#"<w:b w:val="0"/>"#.into()
        };
        (name, doc(direct), doc(&control), expected)
    })
    .collect()
}

pub fn section_headers() -> Package {
    let section = |id: &str| {
        format!(r#"<w:sectPr><w:headerReference w:type="default" r:id="{id}"/></w:sectPr>"#)
    };
    let mut pkg = compare_doc(
        &[
            compare_para(&section("rIdA"), &r("第一节")),
            compare_para(&section("rIdB"), &r("第二节")),
            compare_para("", &r("第三节")),
        ]
        .concat(),
        &[],
    );
    let doc = pkg.get_str("word/document.xml").unwrap().replace(
        "<w:sectPr><w:pgSz",
        r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdA"/><w:pgSz"#,
    );
    pkg.set("word/document.xml", doc.into_bytes());
    let rels = pkg
        .get_str("word/_rels/document.xml.rels")
        .unwrap()
        .replace(
            "</Relationships>",
            &format!(
                "{}{}</Relationships>",
                rel("rIdA", "header", "header1.xml", false),
                rel("rIdB", "header", "header2.xml", false)
            ),
        );
    pkg.set("word/_rels/document.xml.rels", rels.into_bytes());
    for (part, title) in [
        ("word/header1.xml", "页眉甲"),
        ("word/header2.xml", "页眉乙"),
    ] {
        pkg.set(
            part,
            format!("<w:hdr {W_NS_DECL}><w:p>{}</w:p></w:hdr>", r(title)).into_bytes(),
        );
    }
    pkg
}

/// 同一条批注可以挂在两处相同的文字上。
pub fn comment_anchor(second: bool) -> Package {
    let comment = r#"<w:commentRangeStart w:id="0"/><w:r><w:t>待核对</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r>"#;
    let plain = r("待核对");
    let contents = if second {
        [&*plain, comment]
    } else {
        [comment, &*plain]
    };
    let mut doc = compare_doc(&contents.map(|s| compare_para("", s)).concat(), &[]);
    doc.set("word/comments.xml", format!(r#"<w:comments {W_NS_DECL}><w:comment w:id="0" w:author="Reviewer"><w:p><w:r><w:t>Check</w:t></w:r></w:p></w:comment></w:comments>"#).into_bytes());
    doc
}

/// 大块改段和续取共用的报告样本。锚点及单条插入按用例添加。
pub fn budget_changes(word: &str, count: usize, insert: bool, anchors: bool) -> Package {
    let para = |text: &str| compare_para("", &r(text));
    let mut body = String::new();
    if anchors {
        body.push_str(&para("开头完全相同"));
    }
    for i in 1..=count {
        if insert && i == 101 {
            body.push_str(&para("第临时项预算为新值"));
        }
        body.push_str(&para(&format!("第{i}项预算为{word}值。")));
    }
    if anchors {
        body.push_str(&para("末尾完全相同"));
    }
    compare_doc(&body, &[])
}

/// 正常的插入与末段段落标记的删除。末段无下一段可并。
pub fn partly_accepted() -> Package {
    compare_doc(
        &[
            compare_para(
                "",
                &format!(
                    r#"{}<w:ins w:id="1" w:author="审核">{}</w:ins>"#,
                    r("开头"),
                    r("新字")
                ),
            ),
            compare_para(
                r#"<w:rPr><w:del w:id="2" w:author="审核"/></w:rPr>"#,
                &r("末段"),
            ),
        ]
        .concat(),
        &[],
    )
}

/// 给 Word 原样另存核对用：几种悬挂、首行缩进写法（有悬挂字符数时 Word 重写 left），加一段「重新开始于 1」的编号。
pub fn indents_and_restart() -> Package {
    let indents = [
        r#"<w:ind w:left="643" w:hangingChars="200" w:hanging="643"/>"#,
        r#"<w:ind w:left="1283" w:hangingChars="200" w:hanging="643"/>"#,
        r#"<w:ind w:left="1283" w:hangingChars="200" w:hanging="0"/>"#,
        r#"<w:ind w:left="900" w:hangingChars="100" w:hanging="240"/>"#,
        r#"<w:ind w:leftChars="200" w:left="400" w:hangingChars="200" w:hanging="400"/>"#,
        r#"<w:ind w:left="1440" w:hangingChars="100" w:hanging="200"/>"#,
        r#"<w:ind w:firstLineChars="200" w:firstLine="400"/>"#,
        r#"<w:ind w:left="720" w:firstLineChars="200" w:firstLine="400"/>"#,
    ];
    let mut body: String = indents
        .iter()
        .enumerate()
        .map(|(i, ind)| {
            compare_para(
                ind,
                &r(&format!(
                    "第{}条参考文献，文字比较长，要换行才看得出悬挂缩进和首行缩进的样子。",
                    i + 1
                )),
            )
        })
        .collect();
    for (i, num) in [1, 1, 1, 2, 2].into_iter().enumerate() {
        body.push_str(&compare_para(
            &format!(r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="{num}"/></w:numPr>"#),
            &r(&format!("编号的第{}项", i + 1)),
        ));
    }
    let mut pkg = compare_doc(&body, &[]);
    pkg.set("word/styles.xml", format!(r#"{DECL}<w:styles {W_NS_DECL}><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="宋体"/><w:sz w:val="24"/><w:szCs w:val="24"/><w:lang w:val="en-US" w:eastAsia="zh-CN"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style></w:styles>"#).into_bytes());
    pkg.set("word/numbering.xml", format!(r#"{DECL}<w:numbering {W_NS_DECL}><w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="singleLevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="420" w:hanging="420"/></w:pPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="1"/></w:lvlOverride></w:num></w:numbering>"#).into_bytes());
    let rels = pkg
        .get_str("word/_rels/document.xml.rels")
        .unwrap()
        .replace(
            "</Relationships>",
            &format!(
                "{}</Relationships>",
                rel("rIdNumbering", "numbering", "numbering.xml", false)
            ),
        );
    pkg.set("word/_rels/document.xml.rels", rels.into_bytes());
    let types = pkg.get_str("[Content_Types].xml").unwrap().replace("</Types>", r#"<Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/></Types>"#);
    pkg.set("[Content_Types].xml", types.into_bytes());
    pkg
}
