//! 打开：不是 docx、损坏、加了密码分开报；认格式。文件都是代码拼的。

mod common;

use common::{MIN_CT, MIN_RELS};
use engine_word::package::Package;
use engine_word::{Document, Error, Format, sniff};

const DOC: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>你好</w:t></w:r></w:p></w:body></w:document>"#;

fn zip_of(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut p = Package::new();
    for (name, data) in parts {
        p.set(name, data.to_vec());
    }
    p.write().unwrap()
}

fn docx(doc: &str) -> Vec<u8> {
    common::docx_of(doc)
}

fn err(bytes: &[u8]) -> Error {
    match Document::open(bytes) {
        Ok(_) => panic!("应该打不开"),
        Err(e) => e,
    }
}

fn cfb(streams: &[&str]) -> Vec<u8> {
    let mut b = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    b.resize(512, 0);
    for s in ["Root Entry"].iter().chain(streams) {
        let mut name: Vec<u8> = s.encode_utf16().flat_map(u16::to_le_bytes).collect();
        name.resize(128, 0);
        b.extend(name);
    }
    b
}

#[test]
fn minimal_docx_opens() {
    let bytes = docx(DOC);
    assert_eq!(sniff(&bytes), Format::Docx);
    let doc = Document::open(&bytes).unwrap();
    assert_eq!(doc.main_part(), "word/document.xml");
    assert_eq!(doc.package().get_str("word/document.xml").unwrap(), DOC);
}

#[test]
fn main_part_follows_the_package_relationship() {
    let rels = MIN_RELS.replace("word/document.xml", "/word/main.xml");
    let bytes = zip_of(&[
        ("[Content_Types].xml", MIN_CT.as_bytes()),
        ("_rels/.rels", rels.as_bytes()),
        ("word/main.xml", DOC.as_bytes()),
    ]);
    assert_eq!(Document::open(&bytes).unwrap().main_part(), "word/main.xml");
}

#[test]
fn not_a_file_at_all() {
    for bytes in [&b""[..], &b"hello"[..], &b"%PDF-1.7\n"[..]] {
        assert_eq!(sniff(bytes), Format::Unknown);
        let e = err(bytes);
        assert_eq!(
            e,
            Error::NotDocx {
                found: Format::Unknown
            }
        );
        assert_eq!(e.kind(), "not_docx");
        assert_eq!(e.to_string(), "不是 Word 文件（.docx）");
    }
}

#[test]
fn old_and_other_formats_are_named() {
    let rtf = "{\\rtf1\\ansi 你好}".as_bytes().to_vec();
    let doc = cfb(&["WordDocument", "1Table"]);
    let odt = zip_of(&[
        ("mimetype", b"application/vnd.oasis.opendocument.text"),
        ("content.xml", b"<x/>"),
    ]);
    let pages = zip_of(&[
        ("Index/Document.iwa", b"\0"),
        ("Metadata/Properties.plist", b"<x/>"),
    ]);
    let xlsx = zip_of(&[
        ("[Content_Types].xml", MIN_CT.as_bytes()),
        ("xl/workbook.xml", b"<workbook/>"),
    ]);
    let xls = cfb(&["Workbook"]);
    for (bytes, found, msg) in [
        (rtf, Format::Rtf, "只能读文字"),
        (doc, Format::Doc, "旧版 Word 文件（.doc）"),
        (odt, Format::Odt, ".odt"),
        (pages, Format::Pages, "Pages"),
        (xlsx, Format::OtherZip, "压缩包里没有 Word 正文"),
        (xls, Format::Unknown, "不是 Word 文件"),
    ] {
        assert_eq!(sniff(&bytes), found);
        let e = err(&bytes);
        assert_eq!(e, Error::NotDocx { found });
        assert!(e.to_string().contains(msg), "{e}");
    }
}

#[test]
fn password_protected_word_is_locked() {
    let bytes = cfb(&["EncryptionInfo", "EncryptedPackage", "\u{6}DataSpaces"]);
    assert_eq!(sniff(&bytes), Format::Encrypted);
    let e = err(&bytes);
    assert_eq!(e, Error::Locked);
    assert_eq!(e.kind(), "locked");
    assert_eq!(e.to_string(), "这份 Word 文件加了打开密码，打不开");
}

/// 真加了密码的 .docx：Pages 把合成文稿导出成 Word 时设了打开密码（测试用的密码，内容是合成的）
#[test]
fn a_real_encrypted_docx_is_locked() {
    let bytes = include_bytes!("fixtures/locked-by-pages.docx");
    assert_eq!(sniff(bytes), Format::Encrypted);
    assert_eq!(err(bytes), Error::Locked);
    let cancel = engine_word::Cancel::new();
    assert!(matches!(
        engine_word::legacy::open(bytes, &cancel),
        Err(Error::Locked)
    ));
    assert_eq!(
        engine_word::legacy::text(bytes, &cancel).unwrap_err(),
        Error::Locked
    );
}

#[test]
fn truncated_zip_is_damaged() {
    let bytes = docx(DOC);
    let cut = &bytes[..bytes.len() / 2];
    assert_eq!(sniff(cut), Format::Unknown);
    let e = err(cut);
    assert!(matches!(e, Error::Damaged { part: None, .. }), "{e:?}");
    assert_eq!(e.kind(), "damaged");
    assert_eq!(e.to_string(), "文件损坏：压缩包读不出来");
    assert!(e.detail().is_some_and(|d| !d.is_empty()));
}

#[test]
fn broken_main_part_is_damaged_and_named() {
    let e = err(&docx(&DOC.replace("</w:body>", "")));
    assert!(
        matches!(&e, Error::Damaged { part: Some(p), .. } if p == "word/document.xml"),
        "{e:?}"
    );
    assert_eq!(e.to_string(), "文件损坏：word/document.xml 读不出来");

    let not_utf8 = DOC
        .replace("你好", "\u{1}")
        .into_bytes()
        .into_iter()
        .map(|b| if b == 1 { 0xFF } else { b })
        .collect::<Vec<u8>>();
    let bytes = zip_of(&[
        ("[Content_Types].xml", MIN_CT.as_bytes()),
        ("_rels/.rels", MIN_RELS.as_bytes()),
        ("word/document.xml", &not_utf8),
    ]);
    let e = err(&bytes);
    assert!(
        matches!(&e, Error::Damaged { part: Some(p), .. } if p == "word/document.xml"),
        "{e:?}"
    );
}

#[test]
fn missing_parts_are_damaged() {
    let no_main = zip_of(&[
        ("[Content_Types].xml", MIN_CT.as_bytes()),
        ("_rels/.rels", MIN_RELS.as_bytes()),
        ("word/styles.xml", b"<x/>"),
    ]);
    let e = err(&no_main);
    assert_eq!(e, Error::Missing("word/document.xml".into()));
    assert_eq!(e.kind(), "damaged");

    let no_types = zip_of(&[
        ("_rels/.rels", MIN_RELS.as_bytes()),
        ("word/document.xml", DOC.as_bytes()),
    ]);
    assert_eq!(err(&no_types), Error::Missing("[Content_Types].xml".into()));
}

#[test]
fn main_part_that_is_not_word() {
    let not_word = r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"/>"#;
    assert_eq!(
        err(&docx(not_word)),
        Error::NotDocx {
            found: Format::OtherZip
        }
    );
}

/// 图形里的百分数、嵌套几层各自声明前缀的长度、文字方向，都换成常规写法。
#[test]
fn strict_drawings_and_text_direction_are_converted() {
    let strict = r##"<w:document xmlns:w="http://purl.oclc.org/ooxml/wordprocessingml/main"><w:body><w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="75pt"/><w:gridCol w:w="1500"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:textDirection w:val="rl"/></w:tcPr><w:p><w:r><w:t>竖排</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:textDirection w:val="lr"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl><w:p><w:r><w:drawing><wp:inline xmlns:wp="http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing"><wp:extent cx="1in" cy="914400"/><wp:docPr id="1" name="图" descr="涨了 50%"/><a:graphic xmlns:a="http://purl.oclc.org/ooxml/drawingml/main"><a:graphicData uri="http://purl.oclc.org/ooxml/drawingml/picture"><pic:pic xmlns:pic="http://purl.oclc.org/ooxml/drawingml/picture"><pic:nvPicPr><pic:cNvPr id="2" name="100%"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:srcRect b="12.5%"/></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="2.54cm" cy="914400"/></a:xfrm></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p><w:p><w:r><w:t>你好</w:t></w:r></w:p></w:body></w:document>"##;
    let bytes = zip_of(&[
        ("[Content_Types].xml", MIN_CT.as_bytes()),
        ("_rels/.rels", MIN_RELS.as_bytes()),
        ("word/document.xml", strict.as_bytes()),
    ]);
    let args = serde_json::json!({"file": "strict.docx", "edits": [{"para": 4, "starts_with": "你好", "text": "你好啊"}]});
    let out = common::call_docx("word_edit", args, &bytes).unwrap();
    let engine_core::call::AttachmentContent::Bytes(edited) = &out.attachments[0].content else {
        panic!("要字节")
    };
    let doc = Document::open(edited).unwrap();
    let xml = doc.package().get_str("word/document.xml").unwrap();
    for want in [
        r#"<w:gridCol w:w="1500"/><w:gridCol w:w="1500"/>"#,
        r#"<w:textDirection w:val="tbRl"/>"#,
        r#"<w:textDirection w:val="btLr"/>"#,
        r#"<wp:extent cx="914400" cy="914400"/>"#,
        r#"descr="涨了 50%""#,
        r#"name="100%""#,
        r#"<a:srcRect b="12500"/>"#,
        r#"<a:ext cx="914400" cy="914400"/>"#,
    ] {
        assert!(xml.contains(want), "缺 {want}：{xml}");
    }
}

/// 真 Word 存 Strict 的写法：形状、组合并在 `wp:` 里，框里的字是 `wne:txbxContent`。
#[test]
fn strict_text_boxes_are_read_and_converted() {
    let shape = |id: u32, text: &str| {
        format!(
            r#"<wp:wsp><wp:cNvPr id="{id}" name="框"/><wp:cNvSpPr txBox="1"/><wp:spPr><a:prstGeom prst="rect"/></wp:spPr><wp:txbx><wne:txbxContent><w:p><w:pPr><w:spacing w:before="6pt"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p></wne:txbxContent></wp:txbx><wp:bodyPr/></wp:wsp>"#
        )
    };
    let drawing = |id: u32, kind: &str, inner: &str| {
        format!(
            r#"<w:drawing><wp:inline><wp:extent cx="1in" cy="1in"/><wp:docPr id="{id}" name="图"/><a:graphic xmlns:a="http://purl.oclc.org/ooxml/drawingml/main"><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessing{kind}">{inner}</a:graphicData></a:graphic></wp:inline></w:drawing>"#
        )
    };
    let group = format!(
        r#"<wp:wgp><wp:cNvGrpSpPr/><wp:grpSpPr/><wp:grpSp><wp:cNvPr id="8" name="组"/><wp:cNvGrpSpPr/><wp:grpSpPr/>{}</wp:grpSp></wp:wgp>"#,
        shape(9, "组合里的字")
    );
    let strict = format!(
        r#"<w:document xmlns:w="http://purl.oclc.org/ooxml/wordprocessingml/main" xmlns:wp="http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing" xmlns:wne="http://schemas.microsoft.com/office/word/2006/wordml"><w:body><w:p><w:r>{}{}</w:r></w:p><w:p><w:r><w:t>正文</w:t></w:r></w:p></w:body></w:document>"#,
        drawing(1, "Shape", &shape(5, "框里的字")),
        drawing(2, "Group", &group)
    );
    let bytes = zip_of(&[
        ("[Content_Types].xml", MIN_CT.as_bytes()),
        ("_rels/.rels", MIN_RELS.as_bytes()),
        ("word/document.xml", strict.as_bytes()),
    ]);
    let args = serde_json::json!({"file": "strict.docx", "query": "里的字"});
    let found = common::call_docx("word_find", args, &bytes).unwrap();
    assert_eq!(found.data["total"], 2, "{}", found.text);
    let args = serde_json::json!({"file": "strict.docx", "edits": [
        {"para": 4, "starts_with": "正文", "text": "新正文"},
        {"para": 2, "starts_with": "框里", "text": "框里改了的字"},
    ]});
    let out = common::call_docx("word_edit", args, &bytes).unwrap();
    let engine_core::call::AttachmentContent::Bytes(edited) = &out.attachments[0].content else {
        panic!("要字节")
    };
    let doc = Document::open(edited).unwrap();
    let xml = doc.package().get_str("word/document.xml").unwrap();
    let tree = roxmltree::Document::parse(&xml).unwrap();
    const M: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessing";
    let count = |ns: &str, name: &str| {
        tree.descendants()
            .filter(|n| n.has_tag_name((ns, name)))
            .count()
    };
    let (shape, group) = (format!("{M}Shape"), format!("{M}Group"));
    assert_eq!(count(&shape, "wsp"), 2);
    assert_eq!(count(&shape, "cNvPr"), 2);
    assert_eq!(count(&shape, "bodyPr"), 2);
    assert_eq!(count(&group, "wgp"), 1);
    assert_eq!(count(&group, "grpSp"), 1);
    assert_eq!(count(&group, "cNvPr"), 1);
    assert_eq!(count(engine_word::NS_W, "txbxContent"), 2);
    assert_eq!(xml.matches(r#"w:before="120""#).count(), 2);
    let text = doc.text().unwrap();
    assert!(
        text.contains("新正文") && text.contains("框里改了的字") && text.contains("组合里的字"),
        "{} {text}",
        out.text
    );
}

#[test]
fn strict_open_xml_reads_and_returns_transitional_edits() {
    use engine_core::call::AttachmentContent;
    use serde_json::json;

    let strict = DOC
        .replace(
            engine_word::NS_W,
            "http://purl.oclc.org/ooxml/wordprocessingml/main",
        )
        .replace(
            "你好",
            "你好 http://purl.oclc.org/ooxml/wordprocessingml/main",
        );
    let rels = MIN_RELS.replace(
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/",
        "http://purl.oclc.org/ooxml/officeDocument/relationships/",
    );
    let bytes = zip_of(&[
        ("[Content_Types].xml", MIN_CT.as_bytes()),
        ("_rels/.rels", rels.as_bytes()),
        ("word/document.xml", strict.as_bytes()),
    ]);
    for (tool, args) in [
        ("word_read", json!({"file": "strict.docx"})),
        ("word_find", json!({"file": "strict.docx", "query": "你好"})),
        ("word_outline", json!({"file": "strict.docx"})),
    ] {
        let out = common::call_docx(tool, args, &bytes).unwrap();
        match tool {
            "word_read" => assert!(
                out.text
                    .contains("你好 http://purl.oclc.org/ooxml/wordprocessingml/main")
            ),
            "word_find" => assert_eq!(out.data["total"], 1),
            _ => {}
        }
    }
    let args = json!({"file": "strict.docx", "edits": [
        {"para": 1, "starts_with": "你好", "text": "新文字"}
    ]});
    let out = common::call_docx("word_edit", args.clone(), &bytes).unwrap();
    assert!(
        out.text
            .contains("原文件是 Strict Open XML，交回的是常规写法")
    );
    let AttachmentContent::Bytes(output) = &out.attachments[0].content else {
        panic!("缺少 Word 附件");
    };
    let doc = Document::open(output).unwrap();
    assert!(doc.text().unwrap().contains("新文字"));
    assert!(common::main_xml(&doc).contains(engine_word::NS_W));
    assert!(!common::doc_part(&doc, "_rels/.rels").contains("purl.oclc.org"));

    let strict = strict.replace(
        "</w:body>",
        r#"<w:sectPr><w:headerReference xmlns:r="http://purl.oclc.org/ooxml/officeDocument/relationships" w:type="default" r:id="rId2"/><w:pgSz w:w="21cm" w:h="29.7cm"/></w:sectPr></w:body>"#,
    );
    let header = r#"<w:hdr xmlns:w='http://purl.oclc.org/ooxml/wordprocessingml/main'><w:p><w:r><w:t>Strict 页眉</w:t></w:r></w:p></w:hdr>"#;
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId2" Type="http://purl.oclc.org/ooxml/officeDocument/relationships/header" Target="header1.xml"/><Relationship Id="rId3" Type="http://purl.oclc.org/ooxml/officeDocument/relationships/hyperlink" TargetMode="External" Target='https://example.org/?q="a"'/></Relationships>"#;
    let bytes = zip_of(&[
        ("[Content_Types].xml", MIN_CT.as_bytes()),
        ("_rels/.rels", MIN_RELS.as_bytes()),
        ("word/document.xml", strict.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/header1.xml", header.as_bytes()),
    ]);
    let doc = Document::open(&bytes).unwrap();
    let links = engine_word::package::relationships(doc.package(), "word/_rels/document.xml.rels");
    assert_eq!(
        links[0].1,
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header"
    );
    assert_eq!(links[1].2, r#"https://example.org/?q="a""#);
    let out = common::call_docx("word_read", json!({"file": "strict.docx"}), &bytes).unwrap();
    assert!(out.text.contains("Strict 页眉"));
    let out = common::call_docx("word_edit", args.clone(), &bytes).unwrap();
    let AttachmentContent::Bytes(output) = &out.attachments[0].content else {
        panic!()
    };
    let xml = common::main_xml(&Document::open(output).unwrap());
    assert!(xml.contains("11906") && xml.contains("16838"), "{xml}");
    let styled=strict.replace("<w:p>",r#"<w:p><w:pPr><w:ind w:start="-0.5in" w:end="6pt"/><w:jc w:val="end"/></w:pPr>"#)
        .replace("</w:r>",r#"<w:drawing xmlns:wp="http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing"><wp:inline><wp:extent cx="2cm" cy="10mm"/></wp:inline></w:drawing></w:r>"#);
    let styles = r#"<w:styles xmlns:w="http://purl.oclc.org/ooxml/wordprocessingml/main"><w:style w:styleId="A"><w:basedOn w:val="B"/><w:rPr><w:sz w:val="10.5pt"/></w:rPr></w:style></w:styles>"#;
    let bytes2 = zip_of(&[
        ("[Content_Types].xml", MIN_CT.as_bytes()),
        ("_rels/.rels", MIN_RELS.as_bytes()),
        ("word/document.xml", styled.as_bytes()),
        ("word/styles.xml", styles.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/header1.xml", header.as_bytes()),
    ]);
    let out2 = common::call_docx("word_edit", args.clone(), &bytes2).unwrap();
    let AttachmentContent::Bytes(content) = &out2.attachments[0].content else {
        panic!()
    };
    let new = Document::open(content).unwrap();
    let body = common::main_xml(&new);
    assert!(body.contains(r#"w:left="-720""#) && body.contains(r#"w:right="120""#));
    assert!(body.contains(r#"cx="720000""#) && body.contains(r#"cy="360000""#));
    let sty = common::doc_part(&new, "word/styles.xml");
    assert!(sty.contains(r#"w:val="21""#) && sty.contains("basedOn"));
    let bad = strict.replace("21cm", "21qu");
    let bytes = zip_of(&[
        ("[Content_Types].xml", MIN_CT.as_bytes()),
        ("_rels/.rels", MIN_RELS.as_bytes()),
        ("word/document.xml", bad.as_bytes()),
    ]);
    let e = common::call_docx(
        "word_edit",
        json!({"check_only":true,"file":"strict.docx","edits":args["edits"]}),
        &bytes,
    )
    .unwrap_err();
    assert_eq!(e.kind, "unsupported");
    assert!(e.message.contains("pgSz"));
}

#[cfg(feature = "samples")]
#[test]
#[ignore]
fn strict_local_roundtrip() {
    let root = std::env::var("ENGINE_WORD_REAL").unwrap();
    let mut count = 0;
    let mut moved = 0;
    let mut floats = 0;
    for file in std::fs::read_dir(format!("{root}/strict")).unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_none_or(|e| e != "docx") {
            continue;
        }
        let bytes = std::fs::read(path).unwrap();
        let doc = Document::open(&bytes).unwrap();
        let reading = doc.read(&engine_word::ReadOptions::ALL).unwrap();
        let p = reading
            .paras
            .iter()
            .find(|p| !p.plain.trim().is_empty() && p.plain.len() < 120 && !p.plain.contains('\n'))
            .unwrap();
        let out = common::call_docx(
            "word_edit",
            serde_json::json!({"file":"sample.docx","check_only":true,"edits":[{"para":p.para,"starts_with":p.plain.chars().take(4).collect::<String>(),"text":format!("{}A",p.plain)}]}),
            &bytes,
        );
        let output = match out {
            Ok(o) => o,
            Err(e) => panic!("{} {}", count, e.kind),
        };
        assert_eq!(output.data["changed"].as_array().unwrap().len(), 1);
        let paras = reading
            .paras
            .iter()
            .filter(|p| {
                matches!(p.container, engine_word::read::Container::Body)
                    && p.plain.trim().chars().count() >= 4
                    && p.plain.len() < 450
            })
            .collect::<Vec<_>>();
        if paras.len() >= 3 {
            let x = paras[0];
            let mid = paras.len() / 2;
            for (from, to) in [
                (0, 2),
                (mid, mid + 1),
                (mid - 1, mid),
                (paras.len() - 2, paras.len() - 1),
                (0, 1),
            ] {
                if to >= paras.len() {
                    continue;
                }
                let x = paras[from];
                let y = paras[to];
                let op = serde_json::json!({"file":"sample.docx","edits":[],"check_only":true,"moves":[{"para":x.para,"starts_with":x.plain.chars().take(4).collect::<String>(),"after":y.para,"target_starts_with":y.plain.chars().take(4).collect::<String>()}]});
                match common::call_docx("word_edit", op, &bytes) {
                    Ok(r) if r.data["moves"][0]["new_para"] != x.para => {
                        moved += 1;
                        break;
                    }
                    Ok(_) => continue,
                    Err(err) => {
                        if !err.message.contains("域") && !err.message.contains("分节符") {
                            eprintln!("move: {}", err.kind);
                        }
                        if err.kind != "bad_range" {
                            break;
                        }
                    }
                }
            }
            #[cfg(feature = "samples")]
            {
                use engine_word::{images, samples};
                let image = serde_json::json!({"op":"insert","para":x.para,"starts_with":x.plain.chars().take(4).collect::<String>(),"src":"tall-300dpi.png","float":{"wrap":"top_bottom","x_from":"page","x_cm":-0.1,"y_from":"paragraph","y_cm":1.0}});
                let media = samples::sample_images()
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), v))
                    .collect();
                if let Ok(r) =
                    images::apply(&doc, &[serde_json::from_value(image).unwrap()], &media)
                    && !r.changed.is_empty()
                {
                    floats += 1;
                }
            }
        }
        count += 1;
    }
    eprintln!("Strict: {count}, moves: {moved}, float: {floats}");
    assert!(count > 0);
}

#[test]
fn move_body_blocks() {
    use engine_core::call::AttachmentContent;
    use serde_json::json;
    let body = r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>甲</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>表</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>乙</w:t></w:r></w:p><w:p><w:r><w:t>丙</w:t></w:r></w:p>"#;
    let bytes = docx(&DOC.replace("<w:p><w:r><w:t>你好</w:t></w:r></w:p>", body));
    let args = json!({"file":"m.docx","edits":[],"moves":[{"para":1,"starts_with":"甲","subtree":true,"after":4,"target_starts_with":"丙"}]});
    let out = common::call_docx("word_edit", args.clone(), &bytes).unwrap();
    assert_eq!(out.data["moves"][0]["new_para"], 3);
    let AttachmentContent::Bytes(b) = &out.attachments[0].content else {
        panic!()
    };
    let doc = Document::open(b).unwrap();
    assert_eq!(
        doc.read(&engine_word::ReadOptions::ALL)
            .unwrap()
            .paras
            .iter()
            .map(|p| p.plain.as_str())
            .collect::<Vec<_>>(),
        ["乙", "丙", "甲", "表"]
    );
    for marker in [
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
        "<w:pPr><w:sectPr/></w:pPr>",
    ] {
        let bad = docx(&DOC.replace(
            "<w:p><w:r><w:t>你好</w:t></w:r></w:p>",
            &body.replace("<w:r><w:t>甲", &format!("{marker}<w:r><w:t>甲")),
        ));
        assert!(common::call_docx("word_edit", args.clone(), &bad).is_err());
    }
}

/// 书签盖着好几段：里面的段能搬，只搬走一头不行；Word 自己留的 `OLE_LINK` 书签不碍事，只要两头不倒过来。
#[test]
fn move_inside_a_long_bookmark() {
    use serde_json::json;
    let file = |name: &str| {
        let body =
            ["甲", "乙", "丙", "丁"].map(|s| format!("<w:p><w:r><w:t>{s}</w:t></w:r></w:p>"));
        let body = format!(
            r#"<w:p><w:bookmarkStart w:id="1" w:name="{name}"/><w:r><w:t>头</w:t></w:r></w:p>{}<w:p><w:r><w:t>尾</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p><w:p><w:r><w:t>外</w:t></w:r></w:p>"#,
            body.concat()
        );
        docx(&DOC.replace("<w:p><w:r><w:t>你好</w:t></w:r></w:p>", &body))
    };
    let go = |name: &str, para: usize, text: &str, after: usize, target: &str| {
        let args = json!({"file":"m.docx","edits":[],"moves":[{"para":para,"starts_with":text,"after":after,"target_starts_with":target}]});
        common::call_docx("word_edit", args, &file(name)).map_err(|e| e.message)
    };
    for name in ["研究问题", "OLE_LINK12"] {
        go(name, 2, "甲", 4, "丙").unwrap();
        let outside = go(name, 3, "乙", 7, "外");
        if name.starts_with("OLE_LINK") {
            outside.unwrap();
        } else {
            assert!(outside.is_err());
        }
    }
    let why = go("研究问题", 6, "尾", 7, "外").unwrap_err();
    assert!(why.contains("书签「研究问题」"), "{why}");
    go("OLE_LINK12", 6, "尾", 7, "外").unwrap();
    assert!(go("OLE_LINK12", 1, "头", 7, "外").is_err());
}

#[test]
fn move_multiple_original_positions() {
    use serde_json::json;
    let body = ["甲", "乙", "丙", "丁", "甲"]
        .map(|s| format!("<w:p><w:r><w:t>{s}</w:t></w:r></w:p>"))
        .join("");
    let bytes = docx(&DOC.replace("<w:p><w:r><w:t>你好</w:t></w:r></w:p>", &body));
    let args = json!({"file":"m.docx","edits":[{"para":3,"starts_with":"丙","text":"丙改"}],"moves":[{"para":1,"end_para":2,"starts_with":"甲","after":4,"target_starts_with":"丁"},{"para":5,"starts_with":"甲","before":3,"target_starts_with":"丙"}]});
    let out = common::call_docx("word_edit", args.clone(), &bytes).unwrap();
    assert_eq!(out.data["moves"][0]["new_para"], 4);
    assert_eq!(out.data["moves"][1]["new_para"], 1);
    let mut bad = args;
    bad["edits"][0]["para"] = json!(1);
    assert!(common::call_docx("word_edit", bad, &bytes).is_err());
}

#[test]
fn move_closed_ranges_but_not_the_middle() {
    use serde_json::json;
    let body = r#"<w:p><w:bookmarkStart w:id="7" w:name="a"/><w:r><w:fldChar w:fldCharType="begin"/><w:instrText> PAGE </w:instrText><w:fldChar w:fldCharType="separate"/><w:t>甲</w:t></w:r></w:p><w:p><w:r><w:t>乙</w:t><w:fldChar w:fldCharType="end"/></w:r><w:bookmarkEnd w:id="7"/></w:p><w:p><w:r><w:t>丙</w:t></w:r></w:p><w:p><w:r><w:t>丁</w:t></w:r></w:p>"#;
    let file = docx(&DOC.replace("<w:p><w:r><w:t>你好</w:t></w:r></w:p>", body));
    let args = json!({"file":"m.docx","edits":[],"moves":[{"para":1,"end_para":2,"starts_with":"甲","after":4,"target_starts_with":"丁"}]});
    let result = common::call_docx("word_edit", args.clone(), &file).unwrap();
    assert_eq!(result.data["items"][0]["op"], "move");
    assert_eq!(result.data["items"][0]["old_para"], 1);
    let mut cut = args.clone();
    cut["moves"][0]["end_para"] = json!(1);
    assert!(common::call_docx("word_edit", cut, &file).is_err());
    let mut split = args;
    split["moves"][0] = json!({"para":3,"starts_with":"丙","after":1,"target_starts_with":"甲"});
    assert!(common::call_docx("word_edit", split, &file).is_err());
}

#[test]
fn move_revision_pair() {
    use serde_json::json;
    let body = r#"<w:p><w:moveFromRangeStart w:id="1" w:name="pair"/><w:moveFrom w:id="2" w:author="A"><w:r><w:delText>旧</w:delText></w:r></w:moveFrom><w:moveFromRangeEnd w:id="1"/><w:r><w:t>甲</w:t></w:r></w:p><w:p><w:moveToRangeStart w:id="3" w:name="pair"/><w:moveTo w:id="4" w:author="A"><w:r><w:t>新</w:t></w:r></w:moveTo><w:moveToRangeEnd w:id="3"/><w:r><w:t>乙</w:t></w:r></w:p><w:p><w:r><w:t>丁</w:t></w:r></w:p>"#;
    let file = docx(&DOC.replace("<w:p><w:r><w:t>你好</w:t></w:r></w:p>", body));
    let mut args = json!({"file":"m.docx","edits":[],"moves":[{"para":1,"starts_with":"甲","after":3,"target_starts_with":"丁"}]});
    assert!(common::call_docx("word_edit", args.clone(), &file).is_err());
    args["moves"][0]["end_para"] = json!(2);
    assert!(common::call_docx("word_edit", args, &file).is_ok());
}

#[test]
fn ranges_keep_members() {
    use serde_json::json;
    let body = r#"<w:p><w:bookmarkStart w:id="7" w:name="a"/><w:r><w:t>甲</w:t></w:r></w:p><w:p><w:r><w:t>乙</w:t></w:r></w:p><w:p><w:r><w:t>丙</w:t></w:r><w:bookmarkEnd w:id="7"/></w:p><w:p><w:r><w:t>丁</w:t></w:r></w:p>"#;
    let file = docx(&DOC.replace("<w:p><w:r><w:t>你好</w:t></w:r></w:p>", body));
    for m in [
        json!({"para":2,"starts_with":"乙","after":4,"target_starts_with":"丁"}),
        json!({"para":4,"starts_with":"丁","after":1,"target_starts_with":"甲"}),
    ] {
        assert!(
            common::call_docx(
                "word_edit",
                json!({"file":"m.docx","moves":[m],"edits":[]}),
                &file
            )
            .is_err()
        );
    }
}

#[test]
fn moved_notes_keep_identity() {
    use serde_json::json;
    let body = r#"<w:p><w:r><w:t>甲</w:t><w:footnoteReference w:id="9"/></w:r></w:p><w:p><w:r><w:t>乙</w:t><w:footnoteReference w:id="8"/></w:r></w:p>"#;
    let mut p = Package::read(&docx(
        &DOC.replace("<w:p><w:r><w:t>你好</w:t></w:r></w:p>", body),
    ))
    .unwrap();
    p.set("word/footnotes.xml",br#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:footnote w:id="9"><w:p><w:r><w:t>sourceA</w:t></w:r></w:p></w:footnote><w:footnote w:id="8"><w:p><w:r><w:t>sourceB</w:t></w:r></w:p></w:footnote></w:footnotes>"#.to_vec());
    let out=common::call_docx("word_edit",json!({"file":"m.docx","moves":[{"para":2,"starts_with":"乙","before":1,"target_starts_with":"甲"}],"edits":[{"in":"footnote","note":1,"para":1,"starts_with":"source","text":"updated"}]}),&p.write().unwrap()).unwrap();
    let engine_core::call::AttachmentContent::Bytes(b) = &out.attachments[0].content else {
        panic!()
    };
    assert!(common::part(b, "word/footnotes.xml").contains("sourceB"));
}

#[test]
fn moved_deletion_label() {
    use serde_json::json;
    let body = "<w:p><w:r><w:t>甲</w:t></w:r></w:p><w:p><w:r><w:t>乙</w:t></w:r></w:p><w:p><w:r><w:t>丙</w:t></w:r></w:p>";
    let file = docx(&DOC.replace("<w:p><w:r><w:t>你好</w:t></w:r></w:p>", body));
    let out=common::call_docx("word_edit",json!({"file":"m.docx","moves":[{"para":3,"starts_with":"丙","before":1,"target_starts_with":"甲"}],"edits":[{"para":2,"starts_with":"乙","text":""}]}),&file).unwrap();
    let item = out.data["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["kind"] == "deleted")
        .unwrap_or_else(|| panic!("{}", out.data));
    assert_eq!(item["para"], 2, "{item}");
    assert_eq!(item["label"], "第 2 段");
}
