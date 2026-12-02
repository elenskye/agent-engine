//! 打开：不是 docx、损坏、加了密码分开报；认格式。文件都是代码拼的。

use engine_word::package::Package;
use engine_word::{Document, Error, Format, sniff};

const CT: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
const DOC: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>你好</w:t></w:r></w:p></w:body></w:document>"#;

fn zip_of(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut p = Package::new();
    for (name, data) in parts {
        p.set(name, data.to_vec());
    }
    p.write().unwrap()
}

fn docx(doc: &str) -> Vec<u8> {
    zip_of(&[
        ("[Content_Types].xml", CT.as_bytes()),
        ("_rels/.rels", RELS.as_bytes()),
        ("word/document.xml", doc.as_bytes()),
    ])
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
    let rels = RELS.replace("word/document.xml", "/word/main.xml");
    let bytes = zip_of(&[
        ("[Content_Types].xml", CT.as_bytes()),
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
        ("[Content_Types].xml", CT.as_bytes()),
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
        ("[Content_Types].xml", CT.as_bytes()),
        ("_rels/.rels", RELS.as_bytes()),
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
        ("[Content_Types].xml", CT.as_bytes()),
        ("_rels/.rels", RELS.as_bytes()),
        ("word/styles.xml", b"<x/>"),
    ]);
    let e = err(&no_main);
    assert_eq!(e, Error::Missing("word/document.xml".into()));
    assert_eq!(e.kind(), "damaged");

    let no_types = zip_of(&[
        ("_rels/.rels", RELS.as_bytes()),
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
fn strict_open_xml_is_unsupported() {
    let strict_doc = DOC.replace(
        "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
        "http://purl.oclc.org/ooxml/wordprocessingml/main",
    );
    let e = err(&docx(&strict_doc));
    assert_eq!(e.kind(), "unsupported");
    assert!(e.to_string().contains("Strict Open XML"));

    let strict_rels = RELS.replace(
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument",
        "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument",
    );
    let bytes = zip_of(&[
        ("[Content_Types].xml", CT.as_bytes()),
        ("_rels/.rels", strict_rels.as_bytes()),
        ("word/document.xml", strict_doc.as_bytes()),
    ]);
    assert_eq!(err(&bytes).kind(), "unsupported");
}
