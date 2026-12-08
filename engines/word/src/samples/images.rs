//! 1.2.0 第 11 期图片的样本（`v11-images.docx`）和测试用的小图片文件（`samples/images/`）。
//!
//! 正文：标题；只有一张图的段 + 图题；带字的段里一张浮动图；表格格子里的图（和第一张共用部件）；带书签的段里的
//! GIF + 带 SEQ 域的图题；链接的外部图；JPEG + 图题；文本框里的图（`mc:AlternateContent`，兼容副本里有同一张）；
//! 页眉里的图（又和第一张共用部件）；结尾。全部虚构。

use super::{DECL, W_NS_DECL, p, r, sid, styles_xml};
use crate::package::Package;

const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const XMLNS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const EXTRA_NS: &str = r#"xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office""#;

/// 一张条纹 PNG（不压缩的 deflate）；`ppm` 是每米几个像素（写 pHYs），不给不写
pub fn png_image(w: u32, h: u32, ppm: Option<u32>) -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..h {
        raw.push(0u8);
        for x in 0..w {
            let band = (x / 16 + y / 16) % 2 == 0;
            raw.extend_from_slice(if band {
                &[40, 90, 160]
            } else {
                &[230, 236, 245]
            });
        }
    }
    let mut z = vec![0x78, 0x01];
    let chunks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        z.push(u8::from(i + 1 == chunks.len()));
        let len = chunk.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(chunk);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let crc = |data: &[u8]| -> u32 {
        let mut c = !0u32;
        for &x in data {
            c ^= x as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    (c >> 1) ^ 0xedb8_8320
                } else {
                    c >> 1
                };
            }
        }
        !c
    };
    let chunk = |ty: &[u8], data: &[u8]| -> Vec<u8> {
        let mut out = (data.len() as u32).to_be_bytes().to_vec();
        let mut td = ty.to_vec();
        td.extend_from_slice(data);
        out.extend_from_slice(&td);
        out.extend_from_slice(&crc(&td).to_be_bytes());
        out
    };
    let mut ihdr = w.to_be_bytes().to_vec();
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut out = vec![137, 80, 78, 71, 13, 10, 26, 10];
    out.extend(chunk(b"IHDR", &ihdr));
    if let Some(p) = ppm {
        let mut d = p.to_be_bytes().to_vec();
        d.extend_from_slice(&p.to_be_bytes());
        d.push(1);
        out.extend(chunk(b"pHYs", &d));
    }
    out.extend(chunk(b"IDAT", &z));
    out.extend(chunk(b"IEND", &[]));
    out
}

/// 测试和工具清单例子用的小图片：（`samples/images/` 下的文件名，字节）。文件进 Git，`tests/images.rs` 核对它们和这里一样
pub fn sample_images() -> Vec<(&'static str, Vec<u8>)> {
    // 同一张 JPEG：JFIF 写 150 dpi 的、单位 0（只写比例，没有 DPI）的
    let nodpi = include_bytes!("../../samples/media/sample.jpg").to_vec();
    let mut jpg = nodpi.clone();
    jpg[13] = 1;
    jpg[14..18].copy_from_slice(&[0, 150, 0, 150]);
    vec![
        ("wide.png", png_image(320, 120, None)),
        ("tall-300dpi.png", png_image(90, 160, Some(11811))),
        ("photo.jpg", jpg),
        ("photo-nodpi.jpg", nodpi),
        (
            "anim.gif",
            include_bytes!("../../samples/media/sample.gif").to_vec(),
        ),
        (
            "vector.svg",
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#2a5aa0"/></svg>"##.to_vec(),
        ),
    ]
}

fn rel(id: &str, kind: &str, target: &str, external: bool) -> String {
    let mode = if external {
        r#" TargetMode="External""#
    } else {
        ""
    };
    format!(r#"<Relationship Id="{id}" Type="{REL}/{kind}" Target="{target}"{mode}/>"#)
}

/// 一张图的 `w:drawing`（嵌入式或浮动），`attr` 是 `embed` 或 `link`
pub(super) fn drawing(
    id: u32,
    rid: &str,
    attr: &str,
    size: (i64, i64),
    floating: bool,
    alt: &str,
) -> String {
    let (cx, cy) = size;
    let descr = if alt.is_empty() {
        String::new()
    } else {
        format!(r#" descr="{alt}""#)
    };
    let graphic = format!(
        r#"<wp:docPr id="{id}" name="图片 {id}"{descr}/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{id}" name="图片 {id}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:{attr}="{rid}"/><a:srcRect l="5000" r="5000"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic>"#
    );
    if floating {
        format!(
            r#"<w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="251659264" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>3600000</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="{cx}" cy="{cy}"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapSquare wrapText="bothSides"/>{graphic}</wp:anchor></w:drawing>"#
        )
    } else {
        format!(
            r#"<w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:effectExtent l="0" t="0" r="0" b="0"/>{graphic}</wp:inline></w:drawing>"#
        )
    }
}

fn run(inner: &str) -> String {
    format!("<w:r>{inner}</w:r>")
}

/// 文本框（`mc:AlternateContent`：wps 和兼容的 VML，里面各一段，段里同一张图）
fn text_box(inner_para: &str) -> String {
    let content = format!("<w:txbxContent>{inner_para}</w:txbxContent>");
    format!(
        r##"<w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="251660288" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="2160000" cy="1440000"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapSquare wrapText="bothSides"/><wp:docPr id="20" name="文本框 20"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="2160000" cy="1440000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx>{content}</wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice><mc:Fallback><w:pict><v:shape id="文本框 20" o:spid="_x0000_s1026" type="#_x0000_t202" style="position:absolute;width:170pt;height:113pt"><v:textbox>{content}</v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r>"##
    )
}

/// 有各种图片的样本（`v11-images.docx`）
///
/// 段落编号：1 标题；2 图片 1（PNG，只有图）；3 图题「图 1 系统结构」；4 带字的段 + 浮动图（图片 2）；
/// 5 表格格子（图片 3，和图片 1 共用部件）；6 格子里的字；7 带书签的段里的 GIF（图片 4）；8 图题（SEQ 域）「图 2 动图」；
/// 9 链接的外部图（图片 5）；10 JPEG（图片 6）；11 图题「图 3 照片」；12 带文本框的段；13 文本框里的段（图片 7）；
/// 14 兼容副本里的同一段；15 结尾。页眉里一张（图片 8，和图片 1 共用部件）。
pub fn build_image_doc() -> Package {
    use sid::*;
    let png = (1_440_000i64, 810_000i64);
    let mut body = String::new();
    body.push_str(&p(Some(H1), "", &r("第一章 图片")));
    body.push_str(&p(
        None,
        r#"<w:jc w:val="center"/>"#,
        &run(&drawing(1, "rIdPng", "embed", png, false, "示意图")),
    ));
    body.push_str(&p(Some(CAPTION), "", &r("图 1 系统结构")));
    body.push_str(&p(
        None,
        "",
        &format!(
            "{}{}",
            r("正文里有一张浮动图，文字绕着它排。"),
            run(&drawing(
                2,
                "rIdPng2",
                "embed",
                (720_000, 405_000),
                true,
                ""
            ))
        ),
    ));
    body.push_str(&format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{}</w:tc><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>"#,
        p(
            None,
            "",
            &run(&drawing(3, "rIdPng", "embed", (720_000, 405_000), false, ""))
        ),
        p(None, "", &r("格子里的说明"))
    ));
    body.push_str(&p(
        None,
        r#"<w:jc w:val="center"/>"#,
        &format!(
            r#"<w:bookmarkStart w:id="30" w:name="_Ref200001"/>{}<w:bookmarkEnd w:id="30"/>"#,
            run(&drawing(
                4,
                "rIdGif",
                "embed",
                (900_000, 506_250),
                false,
                "动图"
            ))
        ),
    ));
    body.push_str(&p(
        Some(CAPTION),
        "",
        &format!(
            r#"{}<w:fldSimple w:instr=" SEQ 图 \* ARABIC ">{}</w:fldSimple>{}"#,
            r("图 "),
            r("2"),
            r(" 动图")
        ),
    ));
    body.push_str(&p(
        None,
        "",
        &run(&drawing(
            5,
            "rIdLink",
            "link",
            (720_000, 405_000),
            false,
            "外部图",
        )),
    ));
    body.push_str(&p(
        None,
        r#"<w:jc w:val="center"/>"#,
        &run(&drawing(
            6,
            "rIdJpeg",
            "embed",
            (1_800_000, 1_350_000),
            false,
            "",
        )),
    ));
    body.push_str(&p(Some(CAPTION), "", &r("图 3 照片")));
    let inner = p(
        None,
        "",
        &run(&drawing(
            7,
            "rIdPng",
            "embed",
            (720_000, 405_000),
            false,
            "",
        )),
    );
    body.push_str(&p(
        None,
        "",
        &format!("{}{}", r("这一段带一个文本框。"), text_box(&inner)),
    ));
    body.push_str(&p(None, "", &r("结尾的一段。")));
    let sect = r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdHeader"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;
    let mut pkg = Package::new();
    pkg.set("[Content_Types].xml", br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="gif" ContentType="image/gif"/><Default Extension="jpeg" ContentType="image/jpeg"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/></Types>"#.to_vec());
    pkg.set(
        "_rels/.rels",
        format!(
            r#"{DECL}<Relationships xmlns="{XMLNS}">{}</Relationships>"#,
            rel("rId1", "officeDocument", "word/document.xml", false)
        )
        .into_bytes(),
    );
    let doc_rels = [
        rel("rIdStyles", "styles", "styles.xml", false),
        rel("rIdHeader", "header", "header1.xml", false),
        rel("rIdPng", "image", "media/image1.png", false),
        rel("rIdPng2", "image", "media/image4.png", false),
        rel("rIdGif", "image", "media/image2.gif", false),
        rel("rIdJpeg", "image", "media/image3.jpeg", false),
        rel(
            "rIdLink",
            "image",
            "https://example.org/fictional-figure.png",
            true,
        ),
    ]
    .join("");
    pkg.set(
        "word/_rels/document.xml.rels",
        format!(r#"{DECL}<Relationships xmlns="{XMLNS}">{doc_rels}</Relationships>"#).into_bytes(),
    );
    pkg.set("word/styles.xml", styles_xml().into_bytes());
    pkg.set(
        "word/document.xml",
        format!(
            r#"{DECL}<w:document {W_NS_DECL} {EXTRA_NS}><w:body>{body}{sect}</w:body></w:document>"#
        )
        .into_bytes(),
    );
    pkg.set(
        "word/header1.xml",
        format!(
            r#"{DECL}<w:hdr {W_NS_DECL}>{}</w:hdr>"#,
            p(
                Some(HEADER),
                "",
                &format!(
                    "{}{}",
                    r("页眉："),
                    run(&drawing(
                        8,
                        "rIdHdrPng",
                        "embed",
                        (360_000, 202_500),
                        false,
                        ""
                    ))
                )
            )
        )
        .into_bytes(),
    );
    pkg.set(
        "word/_rels/header1.xml.rels",
        format!(
            r#"{DECL}<Relationships xmlns="{XMLNS}">{}</Relationships>"#,
            rel("rIdHdrPng", "image", "media/image1.png", false)
        )
        .into_bytes(),
    );
    pkg.set("word/media/image1.png", png_image(160, 90, None));
    pkg.set("word/media/image4.png", png_image(64, 36, Some(3780)));
    pkg.set(
        "word/media/image2.gif",
        include_bytes!("../../samples/media/sample.gif").to_vec(),
    );
    pkg.set(
        "word/media/image3.jpeg",
        include_bytes!("../../samples/media/sample.jpg").to_vec(),
    );
    pkg
}

/// 1.2.0 第 11 期的样本（写出时带 `v11-` 前缀）
pub fn v11_images() -> Vec<(&'static str, Package)> {
    vec![("images", build_image_doc())]
}

#[cfg(test)]
mod tests {
    #[test]
    fn png_images_are_what_they_say() {
        let p = crate::images::probe(&super::png_image(90, 160, Some(11811)));
        assert_eq!((p.format, p.pixels), ("png", Some((90, 160))));
    }
}
