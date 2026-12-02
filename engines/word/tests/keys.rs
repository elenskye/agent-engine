//! 段落的稳定编号 `key`（v0.3 Phase 1，设计稿 §4）：engine-core `stable_id` 按这一段自己的纯文字算，
//! 文件别处增、删、改，这一段的编号不变；这一段的字改了，编号就变。分页读、整份读、find 给的一样；
//! 正文在一份文件里不重，脚注、尾注、批注、每个页眉页脚部件各算各的。

use engine_core::find::Query;
use engine_core::stable_id;
use engine_word::package::Package;
use engine_word::read::{Parts, ReadOptions};
use engine_word::{Cancel, Document, Reading, Scope, read};

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

fn p(text: &str) -> String {
    if text.is_empty() {
        "<w:p/>".into()
    } else {
        format!(r#"<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
    }
}

fn docx(body: &str) -> Vec<u8> {
    let mut pkg = Package::new();
    pkg.set("[Content_Types].xml", CONTENT_TYPES.as_bytes().to_vec());
    pkg.set("_rels/.rels", RELS.as_bytes().to_vec());
    pkg.set(
        "word/document.xml",
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}<w:sectPr/></w:body></w:document>"#
        )
        .into_bytes(),
    );
    pkg.write().unwrap()
}

fn all(bytes: &[u8]) -> Reading {
    Document::open(bytes)
        .unwrap()
        .read(&ReadOptions {
            parts: Parts::ALL,
            ..ReadOptions::ALL
        })
        .unwrap()
}

fn key_of<'a>(r: &'a Reading, plain: &str) -> &'a str {
    &r.paras
        .iter()
        .find(|p| p.plain == plain)
        .unwrap_or_else(|| panic!("没有「{plain}」"))
        .key
}

fn table(cells: &[&str]) -> String {
    let tcs: String = cells
        .iter()
        .map(|c| format!("<w:tc>{}</w:tc>", p(c)))
        .collect();
    format!("<w:tbl><w:tr>{tcs}</w:tr></w:tbl>")
}

#[test]
fn keys_stay_when_other_paragraphs_change() {
    let before = [
        p("第一段：背景。"),
        p("第二段：方法。"),
        p(""),
        table(&["甲", "乙"]),
        p("第三段：结果。"),
        p(""),
        p("第二段：方法。"),
    ]
    .concat();
    let r = all(&docx(&before));
    let keys: Vec<&str> = r.paras.iter().map(|p| p.key.as_str()).collect();
    let plains: Vec<&str> = r.paras.iter().map(|p| p.plain.as_str()).collect();
    assert_eq!(keys, stable_id::assign(plains.iter().copied()));
    // 8 个字母数字；重复的字加 -2；空段也有编号
    assert!(keys[0].len() == 8 && keys[0].chars().all(|c| c.is_ascii_alphanumeric()));
    assert_eq!(keys[7], format!("{}-2", keys[1]));
    assert_eq!(keys[6], format!("{}-2", keys[2]));
    let mut sorted = keys.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), keys.len(), "一份文件里不重");

    // 前面插一段、删一段、改一段：别的段编号不变，改了的变
    let after = [
        p("新加的一段。"),
        p("第一段：研究背景。"),
        p("第二段：方法。"),
        p(""),
        table(&["甲", "乙"]),
        p(""),
    ]
    .concat();
    let s = all(&docx(&after));
    for same in ["第二段：方法。", "甲", "乙", ""] {
        assert_eq!(key_of(&s, same), key_of(&r, same), "「{same}」");
    }
    assert_ne!(
        key_of(&s, "第一段：研究背景。"),
        key_of(&r, "第一段：背景。")
    );
    // 空白、全角半角不算
    let t = all(&docx(&p("第二段 ：方法。")));
    assert_eq!(t.paras[0].key, key_of(&r, "第二段：方法。"));
}

#[test]
fn paged_reading_and_find_give_the_same_keys() {
    let body: String = (1..=50)
        .map(|i| p(&format!("第 {i} 段的字，第 {} 个。", i % 7)))
        .collect();
    let bytes = docx(&body);
    let doc = Document::open(&bytes).unwrap();
    let whole = all(&bytes);
    let mut opts = ReadOptions {
        limit: 7,
        ..Default::default()
    };
    let mut paged = Vec::new();
    loop {
        let r = doc.read(&opts).unwrap();
        paged.extend(r.paras.iter().map(|p| (p.para, p.key.clone())));
        match r.next {
            Some(n) => opts.from = n,
            None => break,
        }
    }
    let want: Vec<(usize, String)> = whole
        .paras
        .iter()
        .map(|p| (p.para, p.key.clone()))
        .collect();
    assert_eq!(paged, want);
    let found = doc
        .find(
            &Query::new("第 13 段的字"),
            &Scope::default(),
            &Cancel::new(),
        )
        .unwrap();
    assert_eq!(found.total, 1);
    assert_eq!(found.hits[0].location.key, whole.paras[12].key);
    let data = serde_json::to_value(&found).unwrap();
    assert_eq!(data["hits"][0]["location"]["key"], whole.paras[12].key);
}

#[test]
fn text_from_old_formats_has_keys_too() {
    let r = read::from_text("第一行\n\n第一行\n第三行", &ReadOptions::default()).unwrap();
    let keys: Vec<&str> = r.paras.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(keys, stable_id::assign(["第一行", "", "第一行", "第三行"]));
    // 分页读的编号按整份算
    let rest = read::from_text(
        "第一行\n\n第一行\n第三行",
        &ReadOptions {
            from: 3,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(rest.paras[0].key, keys[2]);
}

#[cfg(feature = "samples")]
#[test]
fn notes_headers_and_comments_count_on_their_own() {
    use engine_word::read::Container;
    let r = all(&engine_word::samples::build().write().unwrap());
    let body: Vec<&str> = r.paras.iter().map(|p| p.plain.as_str()).collect();
    assert_eq!(
        r.paras.iter().map(|p| p.key.as_str()).collect::<Vec<_>>(),
        stable_id::assign(body.iter().copied())
    );
    let group = |ps: Vec<&engine_word::read::Para>| {
        let plains: Vec<&str> = ps.iter().map(|p| p.plain.as_str()).collect();
        assert!(!ps.is_empty());
        assert_eq!(
            ps.iter().map(|p| p.key.as_str()).collect::<Vec<_>>(),
            stable_id::assign(plains.iter().copied())
        );
    };
    group(
        r.notes
            .iter()
            .filter(|p| matches!(p.container, Container::Footnote { .. }))
            .collect(),
    );
    group(
        r.notes
            .iter()
            .filter(|p| matches!(p.container, Container::Endnote { .. }))
            .collect(),
    );
    group(r.comments.iter().collect());
    group(
        r.headers
            .iter()
            .filter(|p| matches!(p.container, Container::Header { .. }))
            .collect(),
    );
    group(
        r.headers
            .iter()
            .filter(|p| matches!(p.container, Container::Footer { .. }))
            .collect(),
    );
}
