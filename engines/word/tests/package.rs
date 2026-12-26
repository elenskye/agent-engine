//! 包和 XML 的底子：读进来不改直接写回逐字节一样；改一个部件，别的部件按原压缩字节复制；
//! XML 树没改的标签和文字按原字节写回。用样本文档。

#![cfg(feature = "samples")]

use std::io::{Cursor, Read};

use engine_word::package::{Package, relationships, story_parts};
use engine_word::{samples, xml};
use zip::ZipArchive;

fn is_xml(name: &str) -> bool {
    name.ends_with(".xml") || name.ends_with(".rels")
}

/// 每个部件的原压缩字节和 CRC（不解压）
fn raw_entries(bytes: &[u8]) -> Vec<(String, u32, Vec<u8>)> {
    let mut z = ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index_raw(i).unwrap();
            let mut raw = Vec::new();
            f.read_to_end(&mut raw).unwrap();
            (f.name().unwrap().into_owned(), f.crc32(), raw)
        })
        .collect()
}

#[test]
fn xml_tree_writes_back_unchanged_bytes() {
    for (name, pkg) in samples::all() {
        for e in pkg.entries.iter().filter(|e| is_xml(&e.name)) {
            let s = std::str::from_utf8(&e.data).unwrap();
            let doc = xml::parse(s).unwrap_or_else(|err| panic!("{name} {}：{err:?}", e.name));
            assert_eq!(doc.to_xml(), s, "{name} {}", e.name);
        }
    }
}

#[test]
fn editing_one_tag_rewrites_only_that_tag() {
    let pkg = samples::build();
    let src = pkg.get_str("word/document.xml").unwrap();
    let mut doc = xml::parse(&src).unwrap();
    let body = doc.root.child_mut("w:body").unwrap();
    let first = body.child_mut("w:p").unwrap();
    let style = first
        .child_mut("w:pPr")
        .unwrap()
        .child_mut("w:pStyle")
        .unwrap();
    style.set_attr("w:val", "a&b");
    let out = doc.to_xml();
    assert_eq!(
        out,
        src.replacen(
            r#"<w:pStyle w:val="a4"/>"#,
            r#"<w:pStyle w:val="a&amp;b"/>"#,
            1
        )
    );
    // 设成原来的值不算改，原字节保留
    let mut same = xml::parse(&src).unwrap();
    let p = same
        .root
        .child_mut("w:body")
        .unwrap()
        .child_mut("w:p")
        .unwrap();
    p.child_mut("w:pPr")
        .unwrap()
        .child_mut("w:pStyle")
        .unwrap()
        .set_attr("w:val", "a4");
    assert_eq!(same.to_xml(), src);
}

#[test]
fn unchanged_parts_keep_their_compressed_bytes() {
    let bytes = samples::build().write().unwrap();
    let mut pkg = Package::read(&bytes).unwrap();
    // 内容一样的 set 不算改
    let same = pkg.get("word/styles.xml").unwrap().to_vec();
    pkg.set("word/styles.xml", same);
    assert!(pkg.changed_parts().is_empty());
    assert_eq!(pkg.write().unwrap(), bytes);

    let doc = pkg
        .get_str("word/document.xml")
        .unwrap()
        .replace("合成论文", "改过的论文");
    pkg.set("word/document.xml", doc.clone().into_bytes());
    pkg.set("word/new-part.xml", b"<x/>".to_vec());
    assert_eq!(
        pkg.changed_parts(),
        ["word/document.xml", "word/new-part.xml"]
    );
    let out = pkg.write().unwrap();

    let before = raw_entries(&bytes);
    let after = raw_entries(&out);
    assert_eq!(after.len(), before.len() + 1);
    for (b, a) in before.iter().zip(&after) {
        assert_eq!(a.0, b.0, "部件顺序不变");
        if a.0 == "word/document.xml" {
            assert_ne!(a.1, b.1);
        } else {
            assert_eq!(a, b, "{} 应按原压缩字节复制", a.0);
        }
    }
    let back = Package::read(&out).unwrap();
    assert_eq!(back.get_str("word/document.xml").unwrap(), doc);
    assert_eq!(back.get("word/new-part.xml").unwrap(), b"<x/>");
}

#[test]
fn story_parts_and_relationships() {
    let pkg = samples::build();
    assert_eq!(
        story_parts(&pkg),
        [
            "word/comments.xml",
            "word/document.xml",
            "word/endnotes.xml",
            "word/footer1.xml",
            "word/footnotes.xml",
            "word/header1.xml"
        ]
    );
    let rels = relationships(&pkg, "word/_rels/document.xml.rels");
    let link = rels.iter().find(|r| r.0 == "rIdLink1").unwrap();
    assert_eq!(
        (link.2.as_str(), link.3.as_str()),
        ("https://example.org/synthetic-data", "External")
    );
    assert!(relationships(&pkg, "word/_rels/missing.rels").is_empty());
}

#[test]
fn missing_and_non_utf8_parts() {
    let mut pkg = samples::build();
    assert_eq!(
        pkg.get_str("word/nope.xml").unwrap_err().to_string(),
        "文档缺少部件：word/nope.xml"
    );
    pkg.set("word/bad.xml", vec![0xFF, 0xFE, 0x00]);
    assert_eq!(
        pkg.get_str("word/bad.xml").unwrap_err().to_string(),
        "文件损坏：word/bad.xml 读不出来"
    );
}

fn digest(bytes: &[u8]) -> (usize, u64) {
    let hash = |h: u64, b: &u8| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3);
    (bytes.len(), bytes.iter().fold(0xcbf2_9ce4_8422_2325, hash))
}

/// 写出的整份字节（迁到 `engine_core::opc` 之前记的摘要，不许重新生成来消差异；升 `zip` 或压缩后端时除外）。
/// 原包不规矩但读得了：目录条目、数据描述符、额外字段、Stored 和 Deflated 混着、类型清单不在最前。
#[test]
fn written_bytes_stay_the_same() {
    use std::io::Write;
    use zip::write::{FullFileOptions, SimpleFileOptions};
    let time = zip::DateTime::from_date_and_time(2024, 5, 6, 7, 8, 10).unwrap();
    let parts = [
        ("word/document.xml", "<d/>"),
        ("[Content_Types].xml", "<Types/>"),
        ("word/a.xml", "<a>aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa</a>"),
        ("word/b.xml", "<b>bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb</b>"),
        ("word/gone.xml", "<gone/>"),
    ];
    let mut w = zip::ZipWriter::new_stream(Cursor::new(Vec::new()));
    let plain = SimpleFileOptions::default().last_modified_time(time);
    w.add_directory("word/", plain).unwrap();
    for (i, (name, data)) in parts.iter().enumerate() {
        let method = [
            zip::CompressionMethod::Stored,
            zip::CompressionMethod::Deflated,
        ][i % 2];
        let mut opts = FullFileOptions::default()
            .last_modified_time(time)
            .compression_method(method);
        if i % 3 == 0 {
            opts.add_extra_field(0xbeef, *b"odd", false).unwrap();
        }
        w.start_file(*name, opts).unwrap();
        w.write_all(data.as_bytes()).unwrap();
    }
    let mut pkg = Package::read(&w.finish().unwrap().into_inner().into_inner()).unwrap();
    let same = pkg.write().unwrap();
    pkg.set("word/document.xml", "<d>\u{4e00}</d>".into());
    pkg.set("word/new.xml", b"<n/>".to_vec());
    pkg.remove("word/gone.xml");
    let first = pkg.entries.remove(1);
    pkg.entries.insert(0, first);
    let edited = pkg.write().unwrap();
    assert_eq!(
        [digest(&same), digest(&edited)],
        [
            (639, 12_107_279_611_185_102_249),
            (630, 15_437_516_417_259_858_418)
        ]
    );
}
