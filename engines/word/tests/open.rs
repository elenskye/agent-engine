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
    let rels = engine_word::package::relationships(doc.package(), "word/_rels/document.xml.rels");
    assert_eq!(
        rels[0].1,
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header"
    );
    assert_eq!(rels[1].2, r#"https://example.org/?q="a""#);
    let out = common::call_docx("word_read", json!({"file": "strict.docx"}), &bytes).unwrap();
    assert!(out.text.contains("Strict 页眉"));
    let e = common::call_docx("word_edit", args, &bytes).unwrap_err();
    assert_eq!(e.kind, "unsupported");
    assert!(
        e.message.contains("在 Word 里另存为普通 .docx 再改"),
        "{}",
        e.message
    );
    assert!(
        e.hint.contains("在 Word 里另存为普通 .docx 再改"),
        "{}",
        e.hint
    );
}
