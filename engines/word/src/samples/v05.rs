//! v0.5 合成样本。LaTeX 约定：上下标都加花括号，分数用 `\frac`（斜分数用
//! `\sfrac`，线性分数用 `/`，无线分数用 `\genfrac{}{}{0pt}{}{a}{b}`）；括号用 `\left`/`\right`，
//! 矩阵用 pmatrix，方程组用 cases，对齐用 aligned；函数用 `\sin{x}`。
//! 运算符限位不区分上下或右侧排版，前置上下标用 `{}_{a}^{b}x`；box 无边框
//! 直接交回内容，borderBox 用 `\boxed`，groupChr 用 overbrace/underbrace。
//! 命令后接字母留空格；普通数学字母默认斜体，文字用 `\text`。

use super::{DECL, W_NS_DECL, cell, p, r, sid, styles_xml};
use crate::package::Package;

const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const XMLNS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const W15: &str = "http://schemas.microsoft.com/office/word/2012/wordml";
const CID: &str = "http://schemas.microsoft.com/office/word/2016/wordml/cid";
const CEX: &str = "http://schemas.microsoft.com/office/word/2018/wordml/cex";

fn relationship(id: &str, kind: &str, target: &str, external: bool) -> String {
    let mode = if external {
        r#" TargetMode="External""#
    } else {
        ""
    };
    format!(r#"<Relationship Id="{id}" Type="{kind}" Target="{target}"{mode}/>"#)
}
fn rels(items: &str) -> String {
    format!(r#"{DECL}<Relationships xmlns="{XMLNS}">{items}</Relationships>"#)
}
fn add(pkg: &mut Package, name: &str, data: String, content_type: &str) {
    pkg.set(name, data.into_bytes());
    let ct = pkg.get_str("[Content_Types].xml").unwrap().replace(
        "</Types>",
        &format!(r#"<Override PartName="/{name}" ContentType="{content_type}"/></Types>"#),
    );
    pkg.set("[Content_Types].xml", ct.into_bytes());
}
fn add_rel(pkg: &mut Package, id: &str, kind: &str, target: &str, external: bool) {
    let path = "word/_rels/document.xml.rels";
    let x = pkg.get_str(path).unwrap().replace(
        "</Relationships>",
        &format!(
            "{}</Relationships>",
            relationship(id, kind, target, external)
        ),
    );
    pkg.set(path, x.into_bytes());
}
fn base(body: &str, sect: &str) -> Package {
    let mut pkg = Package::new();
    pkg.set("[Content_Types].xml", br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="gif" ContentType="image/gif"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#.to_vec());
    pkg.set(
        "_rels/.rels",
        rels(&relationship(
            "rId1",
            &format!("{REL}/officeDocument"),
            "word/document.xml",
            false,
        ))
        .into_bytes(),
    );
    pkg.set(
        "word/_rels/document.xml.rels",
        rels(&relationship(
            "rIdStyles",
            &format!("{REL}/styles"),
            "styles.xml",
            false,
        ))
        .into_bytes(),
    );
    pkg.set("word/styles.xml", styles_xml().into_bytes());
    let document_ns = W_NS_DECL.replace(
        r#"mc:Ignorable="w14""#,
        &format!(r#"xmlns:w15="{W15}" xmlns:w16cid="{CID}" xmlns:w16cex="{CEX}" mc:Ignorable="w14 w15 w16cid w16cex""#),
    );
    pkg.set("word/document.xml", format!(r#"{DECL}<w:document {document_ns} xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office"><w:body>{body}{sect}</w:body></w:document>"#).into_bytes());
    pkg
}
fn standard_section() -> &'static str {
    r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#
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
fn comment_body(ids: &[usize], text: &str) -> String {
    format!(
        "{}{}{}",
        ids.iter().map(|i| start(*i)).collect::<String>(),
        r(text),
        ids.iter().rev().map(|i| end(*i)).collect::<String>()
    )
}
fn comment_package(modern: bool) -> Package {
    let thread = if modern { vec![0, 1, 2] } else { vec![0] };
    let mut body = p(
        None,
        "",
        &format!(
            "{}{}{}",
            r("请检查"),
            comment_body(&thread, "这几个字"),
            r("是否清楚。")
        ),
    );
    if modern {
        body.push_str(&p(None, "", &comment_body(&[3], "这项已解决。")));
        body.push_str(&format!(r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>"#, p(None, "", &comment_body(&[4], "表格里的字"))));
        body.push_str(&p(
            None,
            "",
            &format!("{}{}{}", r("跨段："), start(5), r("第一段")),
        ));
        body.push_str(&p(
            None,
            "",
            &format!("{}{}{}", r("第二段"), end(5), r("结束。")),
        ));
    }
    let mut pkg = base(&body, standard_section());
    let count = if modern { 6 } else { 1 };
    let authors = ["林青", "周岚", "李禾", "林青", "周岚", "李禾"];
    let texts = [
        "请核对表述。",
        "已经查阅。",
        "我也同意。",
        "已经完成。",
        "请核对单元格。",
        "跨段说明。",
    ];
    let comments: String = (0..count).map(|i| format!(r#"<w:comment w:id="{i}" w:author="{}" w:initials="合" w:date="2026-11-07T00:00:00Z"><w:p w14:paraId="{:08X}"><w:pPr><w:pStyle w:val="{}"/></w:pPr><w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:annotationRef/></w:r>{}</w:p></w:comment>"#, authors[i], i+1, sid::COMMENT_TEXT, sid::COMMENT_REF, r(texts[i]))).collect();
    add(
        &mut pkg,
        "word/comments.xml",
        format!(r#"{DECL}<w:comments {W_NS_DECL}>{comments}</w:comments>"#),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml",
    );
    add_rel(
        &mut pkg,
        "rIdComments",
        &format!("{REL}/comments"),
        "comments.xml",
        false,
    );
    if modern {
        let extended: String = (0..count)
            .map(|i| {
                format!(
                    r#"<w15:commentEx w15:paraId="{:08X}"{}{} />"#,
                    i + 1,
                    if i == 1 || i == 2 {
                        r#" w15:paraIdParent="00000001""#
                    } else {
                        ""
                    },
                    if i == 3 {
                        r#" w15:done="1""#
                    } else {
                        r#" w15:done="0""#
                    }
                )
            })
            .collect();
        let ids: String = (0..count)
            .map(|i| {
                format!(
                    r#"<w16cid:commentId w16cid:paraId="{:08X}" w16cid:durableId="{:08X}"/>"#,
                    i + 1,
                    101 + i
                )
            })
            .collect();
        let ext: String = (0..count).map(|i| format!(r#"<w16cex:commentExtensible w16cex:durableId="{:08X}" w16cex:dateUtc="2026-11-07T00:00:00Z"/>"#, 101+i)).collect();
        let people: String = ["林青", "周岚", "李禾"].iter().map(|a| format!(r#"<w15:person w15:author="{a}"><w15:presenceInfo w15:providerId="None" w15:userId="{a}"/></w15:person>"#)).collect();
        for (name, root, ns, inner, suffix, rel) in [
            (
                "commentsExtended.xml",
                "w15:commentsEx",
                W15,
                extended,
                "commentsExtended",
                "http://schemas.microsoft.com/office/2011/relationships/commentsExtended",
            ),
            (
                "commentsIds.xml",
                "w16cid:commentsIds",
                CID,
                ids,
                "commentsIds",
                "http://schemas.microsoft.com/office/2016/09/relationships/commentsIds",
            ),
            (
                "commentsExtensible.xml",
                "w16cex:commentsExtensible",
                CEX,
                ext,
                "commentsExtensible",
                "http://schemas.microsoft.com/office/2018/08/relationships/commentsExtensible",
            ),
            (
                "people.xml",
                "w15:people",
                W15,
                people,
                "people",
                "http://schemas.microsoft.com/office/2011/relationships/people",
            ),
        ] {
            let prefix = root.split(':').next().unwrap();
            add(
                &mut pkg,
                &format!("word/{name}"),
                format!(r#"{DECL}<{root} xmlns:{prefix}="{ns}">{inner}</{root}>"#),
                &format!(
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.{suffix}+xml"
                ),
            );
            add_rel(&mut pkg, &format!("rId{suffix}"), rel, name, false);
        }
    }
    pkg
}
/// 只带传统批注部件。
pub fn build_comments_legacy() -> Package {
    comment_package(false)
}
/// 线程、解决状态、表格和跨段批注。
pub fn build_comments() -> Package {
    comment_package(true)
}

fn table(rows: &str, properties: &str) -> String {
    format!(
        r#"<w:tbl><w:tblPr>{properties}<w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid>{rows}</w:tbl>"#
    )
}
fn row(a: String, b: String, header: bool) -> String {
    format!(
        "<w:tr>{}{a}{b}</w:tr>",
        if header {
            "<w:trPr><w:tblHeader/></w:trPr>"
        } else {
            ""
        }
    )
}
/// 横竖合并、两种三线表、套表和全框线表。
pub fn build_tables() -> Package {
    let border = |side: &str| {
        format!(r#"<w:tcBorders><w:{side} w:val="single" w:sz="12" w:color="auto"/></w:tcBorders>"#)
    };
    let merge = table(
        &format!(
            "<w:tr><w:trPr><w:tblHeader/></w:trPr>{}</w:tr>{}{}",
            cell("横向合并", r#"<w:gridSpan w:val="2"/>"#, true),
            row(
                cell("纵向合并", r#"<w:vMerge w:val="restart"/>"#, false),
                cell("一", "", false),
                false
            ),
            row(
                cell("", r#"<w:vMerge/>"#, false),
                cell("二", "", false),
                false
            )
        ),
        "",
    );
    let lines = table(
        &format!(
            "{}{}",
            row(
                cell("项目", &border("top"), true),
                cell("数值", &border("top"), true),
                true
            ),
            row(
                cell("甲", &border("bottom"), false),
                cell("一", &border("bottom"), false),
                false
            )
        )
        .replace(
            "</w:tcBorders>",
            "<w:bottom w:val=\"single\" w:sz=\"6\" w:color=\"auto\"/></w:tcBorders>",
        ),
        "",
    );
    // 末行单独画底线，表头画顶线和中线。
    let lines = lines.replace(r#"<w:bottom w:val="single" w:sz="12" w:color="auto"/><w:bottom w:val="single" w:sz="6" w:color="auto"/>"#, r#"<w:bottom w:val="single" w:sz="12" w:color="auto"/>"#);
    let styled = table(
        &format!(
            "{}{}",
            row(cell("项目", "", true), cell("数值", "", true), true),
            row(cell("乙", "", false), cell("二", "", false), false)
        ),
        r#"<w:tblStyle w:val="ThreeLine"/>"#,
    );
    let inner = table(
        &format!(
            "<w:tr>{}</w:tr>",
            cell("内部", r#"<w:gridSpan w:val="2"/>"#, false)
        ),
        "",
    );
    let nested_cell = format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{}{inner}<w:p/></w:tc>"#,
        p(None, "", &r("外层"))
    );
    let nested = table(&row(nested_cell, cell("外格", "", false), false), "");
    let grid = table(
        &row(cell("全框甲", "", false), cell("全框乙", "", false), true),
        &format!(r#"<w:tblStyle w:val="{}"/>"#, sid::TABLE_GRID),
    );
    let mut body = String::new();
    for (i, t) in [merge, lines, styled, nested, grid].iter().enumerate() {
        body.push_str(&p(None, "", &r("以下是虚构表格。")));
        body.push_str(&p(
            Some(sid::CAPTION),
            "",
            &r(&format!("表 {} 示例", i + 1)),
        ));
        body.push_str(t);
        body.push_str(&p(None, "", &r("表格说明。")));
    }
    let mut pkg = base(&body, standard_section());
    let style = r#"<w:style w:type="table" w:styleId="ThreeLine"><w:name w:val="Three Line"/><w:tblPr><w:tblBorders><w:top w:val="single" w:sz="12" w:color="auto"/><w:bottom w:val="single" w:sz="12" w:color="auto"/></w:tblBorders></w:tblPr><w:tblStylePr w:type="firstRow"><w:tcPr><w:tcBorders><w:bottom w:val="single" w:sz="6" w:color="auto"/></w:tcBorders></w:tcPr></w:tblStylePr></w:style>"#;
    let styles = pkg
        .get_str("word/styles.xml")
        .unwrap()
        .replace("</w:styles>", &format!("{style}</w:styles>"));
    pkg.set("word/styles.xml", styles.into_bytes());
    pkg
}

fn drawing(id: u32, rid: &str, link: bool, floating: bool) -> String {
    let attr = if link { "link" } else { "embed" };
    let graphic = format!(
        r#"<wp:extent cx="914400" cy="514350"/><wp:docPr id="{id}" name="图片 {id}" descr="合成图片 {id}"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{id}" name="图片 {id}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:{attr}="{rid}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="514350"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic>"#
    );
    if floating {
        let (extent, rest) = graphic.split_once("<wp:docPr").unwrap();
        format!(
            r#"<w:r><w:drawing><wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="0" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV>{extent}<wp:wrapSquare wrapText="bothSides"/><wp:docPr{rest}</wp:anchor></w:drawing></w:r>"#
        )
    } else {
        format!(
            r#"<w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0">{graphic}</wp:inline></w:drawing></w:r>"#
        )
    }
}
/// 嵌入、浮动、共用、格子、页眉和外链图片。
pub fn build_images() -> Package {
    let mut body = String::new();
    for (id, rid, link, floating) in [
        (1, "rIdImg", false, false),
        (2, "rIdImg", false, true),
        (3, "rIdImgAlias", false, false),
        (4, "rIdGif", false, false),
        (5, "rIdExternal", true, false),
        (8, "rIdJpeg", false, false),
    ] {
        body.push_str(&p(
            None,
            "",
            &format!(
                "{}{}",
                r(&format!("图{id}：")),
                drawing(id, rid, link, floating)
            ),
        ));
    }
    body.push_str(&format!(r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>"#, p(None, "", &format!("{}{}",r("格子图片："),drawing(6,"rIdImg",false,false)))));
    let sect = r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdHeader"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;
    let mut pkg = base(&body, sect);
    pkg.set("word/media/image1.png", super::png());
    // 1×1 GIF，与 PNG 的 160×90 不同，字节为完整图像。
    pkg.set(
        "word/media/image2.gif",
        vec![
            71, 73, 70, 56, 57, 97, 1, 0, 1, 0, 128, 0, 0, 0, 0, 0, 255, 255, 255, 33, 249, 4, 1,
            0, 0, 0, 0, 44, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 68, 1, 0, 59,
        ],
    );
    pkg.set(
        "word/media/image3.jpeg",
        include_bytes!("../../samples/media/sample.jpg").to_vec(),
    );
    let ct = pkg.get_str("[Content_Types].xml").unwrap().replace(
        "</Types>",
        r#"<Default Extension="jpeg" ContentType="image/jpeg"/></Types>"#,
    );
    pkg.set("[Content_Types].xml", ct.into_bytes());
    for (id, target, external) in [
        ("rIdJpeg", "media/image3.jpeg", false),
        ("rIdImg", "media/image1.png", false),
        ("rIdImgAlias", "media/image1.png", false),
        ("rIdGif", "media/image2.gif", false),
        (
            "rIdExternal",
            "https://example.org/fictional-image.png",
            true,
        ),
    ] {
        add_rel(&mut pkg, id, &format!("{REL}/image"), target, external);
    }
    add(
        &mut pkg,
        "word/header1.xml",
        format!(
            r#"{DECL}<w:hdr {W_NS_DECL}>{}</w:hdr>"#,
            p(
                Some(sid::HEADER),
                "",
                &format!(
                    "{}{}",
                    r("页眉图片："),
                    drawing(7, "rIdHeaderImg", false, false)
                )
            )
        ),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml",
    );
    pkg.set(
        "word/_rels/header1.xml.rels",
        rels(&relationship(
            "rIdHeaderImg",
            &format!("{REL}/image"),
            "media/image1.png",
            false,
        ))
        .into_bytes(),
    );
    add_rel(
        &mut pkg,
        "rIdHeader",
        &format!("{REL}/header"),
        "header1.xml",
        false,
    );
    pkg
}

fn mr(text: &str) -> String {
    format!(
        r#"<m:r><w:rPr><w:rFonts w:ascii="Cambria Math" w:hAnsi="Cambria Math"/></w:rPr><m:t>{}</m:t></m:r>"#,
        super::esc(text)
    )
}
fn arg(tag: &str, text: &str) -> String {
    format!("<m:{tag}>{}</m:{tag}>", mr(text))
}
fn ctrl() -> &'static str {
    r#"<m:ctrlPr><w:rPr><w:rFonts w:ascii="Cambria Math" w:hAnsi="Cambria Math"/></w:rPr></m:ctrlPr>"#
}
fn object(tag: &str, properties: &str, children: &str) -> String {
    format!(
        "<m:{tag}><m:{tag}Pr>{properties}{}</m:{tag}Pr>{children}</m:{tag}>",
        ctrl()
    )
}
fn formula(content: &str) -> String {
    format!("<m:oMath>{content}</m:oMath>")
}

/// 每条给出名称、完整 `m:oMath` 片段和期望的 LaTeX。
pub fn math_cases() -> Vec<(&'static str, String, &'static str)> {
    let mut cases = Vec::new();
    macro_rules! add {
        ($name:expr, $xml:expr, $latex:expr) => {
            cases.push(($name, formula(&$xml), $latex));
        };
    }
    add!("italic", mr("x"), "x");
    for (name, props, text, latex) in [
        ("roman", r#"<m:sty m:val="p"/>"#, "A", r"\mathrm{A}"),
        ("bold", r#"<m:sty m:val="b"/>"#, "x", r"\mathbf{x}"),
        (
            "blackboard",
            r#"<m:scr m:val="double-struck"/><m:sty m:val="p"/>"#,
            "R",
            r"\mathbb{R}",
        ),
        (
            "script",
            r#"<m:scr m:val="script"/><m:sty m:val="p"/>"#,
            "F",
            r"\mathcal{F}",
        ),
        (
            "sans",
            r#"<m:scr m:val="sans-serif"/><m:sty m:val="p"/>"#,
            "A",
            r"\mathsf{A}",
        ),
        (
            "monospace",
            r#"<m:scr m:val="monospace"/><m:sty m:val="p"/>"#,
            "x",
            r"\mathtt{x}",
        ),
    ] {
        add!(
            name,
            format!(
                r#"<m:r><m:rPr>{props}</m:rPr><w:rPr><w:rFonts w:ascii="Cambria Math" w:hAnsi="Cambria Math"/></w:rPr><m:t>{text}</m:t></m:r>"#
            ),
            latex
        );
    }
    for (name, typ, latex) in [
        ("fraction", "bar", r"\frac{a}{b}"),
        ("skew_fraction", "skw", r"\sfrac{a}{b}"),
        ("linear_fraction", "lin", "a/b"),
        ("no_bar_fraction", "noBar", r"\genfrac{}{}{0pt}{}{a}{b}"),
    ] {
        add!(
            name,
            object(
                "f",
                &format!(r#"<m:type m:val="{typ}"/>"#),
                &format!("{}{}", arg("num", "a"), arg("den", "b"))
            ),
            latex
        );
    }
    for (name, tag, args, latex) in [
        ("sup", "sSup", vec![("e", "x"), ("sup", "2")], r"x^{2}"),
        ("sub", "sSub", vec![("e", "x"), ("sub", "i")], r"x_{i}"),
        (
            "subsup",
            "sSubSup",
            vec![("e", "x"), ("sub", "i"), ("sup", "2")],
            r"x_{i}^{2}",
        ),
        (
            "prescripts",
            "sPre",
            vec![("sub", "a"), ("sup", "b"), ("e", "x")],
            r"{}_{a}^{b}x",
        ),
    ] {
        let args = args
            .iter()
            .map(|(tag, text)| arg(tag, text))
            .collect::<String>();
        add!(name, object(tag, "", &args), latex);
    }
    add!(
        "root",
        object(
            "rad",
            r#"<m:degHide m:val="1"/>"#,
            &format!("<m:deg/>{}", arg("e", "x"))
        ),
        r"\sqrt{x}"
    );
    add!(
        "nth_root",
        object("rad", "", &format!("{}{}", arg("deg", "n"), arg("e", "x"))),
        r"\sqrt[n]{x}"
    );
    for (name, chr, loc, hide, sub, sup, latex) in [
        (
            "sum_above",
            "∑",
            "undOvr",
            "",
            "i=1",
            "n",
            r"\sum_{i=1}^{n} x",
        ),
        (
            "sum_side",
            "∑",
            "subSup",
            "",
            "i=1",
            "n",
            r"\sum_{i=1}^{n} x",
        ),
        ("integral", "∫", "subSup", "", "0", "1", r"\int_{0}^{1} x"),
        (
            "sum_no_limits",
            "∑",
            "undOvr",
            r#"<m:subHide m:val="1"/><m:supHide m:val="1"/>"#,
            "",
            "",
            r"\sum x",
        ),
    ] {
        let props = format!(r#"<m:chr m:val="{chr}"/><m:limLoc m:val="{loc}"/>{hide}"#);
        add!(
            name,
            object(
                "nary",
                &props,
                &format!("{}{}{}", arg("sub", sub), arg("sup", sup), arg("e", "x"))
            ),
            latex
        );
    }
    for (name, beg, end, sep, latex) in [
        ("paren", "(", ")", ",", r"\left(x\right)"),
        ("square", "[", "]", ",", r"\left[x\right]"),
        ("brace", "{", "}", ",", r"\left\{x\right\}"),
        ("bar", "|", "|", ",", r"\left|x\right|"),
        ("separator", "(", ")", "|", r"\left(x\middle|y\right)"),
        ("one_sided", "", ")", ",", r"\left. x\right)"),
    ] {
        let props = format!(
            r#"<m:begChr m:val="{beg}"/><m:endChr m:val="{end}"/><m:sepChr m:val="{sep}"/>"#
        );
        let contents = if name == "separator" {
            format!("{}{}", arg("e", "x"), arg("e", "y"))
        } else {
            arg("e", "x")
        };
        add!(name, object("d", &props, &contents), latex);
    }
    let matrix = format!(
        "<m:mr>{}{}</m:mr><m:mr>{}{}</m:mr>",
        arg("e", "a"),
        arg("e", "b"),
        arg("e", "c"),
        arg("e", "d")
    );
    let matrix = object("m", "", &matrix);
    add!(
        "matrix",
        object(
            "d",
            r#"<m:begChr m:val="("/><m:endChr m:val=")"/>"#,
            &format!("<m:e>{matrix}</m:e>")
        ),
        r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}"
    );
    let aligned = object(
        "eqArr",
        "",
        &format!("{}{}", arg("e", "x=1"), arg("e", "y=2")),
    );
    add!(
        "aligned",
        aligned.clone(),
        r"\begin{aligned} x=1 \\ y=2 \end{aligned}"
    );
    add!(
        "cases",
        object(
            "d",
            r#"<m:begChr m:val="{"/><m:endChr m:val=""/>"#,
            &format!("<m:e>{aligned}</m:e>")
        ),
        r"\begin{cases} x=1 \\ y=2 \end{cases}"
    );
    for (name, function, latex) in [
        ("sin", "sin", r"\sin{x}"),
        ("log", "log", r"\log{x}"),
        ("lim_func", "lim", r"\lim{x}"),
    ] {
        add!(
            name,
            object(
                "func",
                "",
                &format!("{}{}", arg("fName", function), arg("e", "x"))
            ),
            latex
        );
    }
    for (name, chr, latex) in [
        ("hat", "̂", r"\hat{a}"),
        ("tilde", "̃", r"\tilde{a}"),
        ("dot", "̇", r"\dot{a}"),
        ("vector", "⃗", r"\vec{a}"),
    ] {
        add!(
            name,
            object("acc", &format!(r#"<m:chr m:val="{chr}"/>"#), &arg("e", "a")),
            latex
        );
    }
    for (name, pos, latex) in [
        ("overline", "top", r"\overline{x}"),
        ("underline", "bot", r"\underline{x}"),
    ] {
        add!(
            name,
            object("bar", &format!(r#"<m:pos m:val="{pos}"/>"#), &arg("e", "x")),
            latex
        );
    }
    for (name, chr, pos, vert, latex) in [
        ("overbrace", "⏞", "top", "bot", r"\overbrace{x+y}^{n}"),
        ("underbrace", "⏟", "bot", "top", r"\underbrace{x+y}_{n}"),
    ] {
        let brace = object(
            "groupChr",
            &format!(r#"<m:chr m:val="{chr}"/><m:pos m:val="{pos}"/><m:vertJc m:val="{vert}"/>"#),
            &arg("e", "x+y"),
        );
        let tag = if pos == "top" { "limUpp" } else { "limLow" };
        add!(
            name,
            object(tag, "", &format!("<m:e>{brace}</m:e>{}", arg("lim", "n"))),
            latex
        );
    }
    add!(
        "limit_low",
        object(
            "limLow",
            "",
            &format!("{}{}", arg("e", "lim"), arg("lim", "x→0"))
        ),
        r"\lim_{x \to 0}"
    );
    add!(
        "limit_up",
        object(
            "limUpp",
            "",
            &format!("{}{}", arg("e", "max"), arg("lim", "n"))
        ),
        r"\max^{n}"
    );
    add!("box", object("box", "", &arg("e", "x")), "x");
    add!(
        "border_box",
        object("borderBox", "", &arg("e", "x")),
        r"\boxed{x}"
    );
    add!(
        "phantom",
        object("phant", r#"<m:show m:val="0"/>"#, &arg("e", "x")),
        r"\phantom{x}"
    );
    add!("greek", mr("α+β=γ"), r"\alpha+\beta=\gamma");
    add!(
        "symbols",
        mr("≤≠∈→⇒∀∃∞∂∇⋯"),
        r"\leq\neq\in\to\Rightarrow\forall\exists\infty\partial\nabla\cdots"
    );
    add!(
        "text",
        r#"<m:r><m:rPr><m:nor/></m:rPr><w:rPr><w:rFonts w:ascii="Cambria Math" w:hAnsi="Cambria Math"/></w:rPr><m:t>说明</m:t></m:r>"#,
        r"\text{说明}"
    );
    cases
}

/// 公式集与一个只供识别的虚构 MathType OLE 对象。
pub fn build_math() -> Package {
    let mut body = String::new();
    for (i, (name, math, _)) in math_cases().into_iter().enumerate() {
        if i == 0 {
            body.push_str(&p(None, "", &r(name)));
            body.push_str(&p(None, "", &format!("<m:oMathPara>{math}</m:oMathPara>")));
        } else {
            body.push_str(&p(
                None,
                "",
                &format!("{}{math}{}", r(&format!("{name}：")), r("。")),
            ));
        }
    }
    body.push_str(&p(None, "", &format!(r##"{}<w:r><w:object><v:shapetype id="_x0000_t75" coordsize="21600,21600" o:spt="75" o:preferrelative="t" path="m@4@5l@4@11@9@11@9@5xe" filled="f" stroked="f"><v:stroke joinstyle="miter"/><v:path o:extrusionok="f" gradientshapeok="t" o:connecttype="rect"/></v:shapetype><v:shape id="_x0000_i1025" type="#_x0000_t75" style="width:72pt;height:24pt" o:ole="t"><v:imagedata r:id="rIdPreview" o:title=""/></v:shape><o:OLEObject Type="Embed" ProgID="Equation.DSMT4" ShapeID="_x0000_i1025" DrawAspect="Content" ObjectID="_123456789" r:id="rIdOle"/></w:object></w:r>"##, r("MathType："))));
    let mut pkg = base(&body, standard_section());
    pkg.set("word/media/preview.png", super::png());
    pkg.set(
        "word/embeddings/oleObject1.bin",
        b"fictional MathType object, not a real OLE compound file".to_vec(),
    );
    let ct = pkg.get_str("[Content_Types].xml").unwrap().replace("</Types>", r#"<Override PartName="/word/embeddings/oleObject1.bin" ContentType="application/vnd.openxmlformats-officedocument.oleObject"/></Types>"#);
    pkg.set("[Content_Types].xml", ct.into_bytes());
    add_rel(
        &mut pkg,
        "rIdPreview",
        &format!("{REL}/image"),
        "media/preview.png",
        false,
    );
    add_rel(
        &mut pkg,
        "rIdOle",
        &format!("{REL}/oleObject"),
        "embeddings/oleObject1.bin",
        false,
    );
    pkg
}
