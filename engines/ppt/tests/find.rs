#![cfg(feature = "samples")]

use engine_core::find::{Match, Query};
use engine_ppt::{Document, Error, Open, find::Scope, read::Part, samples};
use std::io::{Cursor, Read, Write};

#[test]
fn ranges_parts_and_cells() {
    let doc = Document::open(samples::report(), &Open::default()).unwrap();
    let found = doc
        .find(&Query::new("沉积物缺氧"), &Scope::default())
        .unwrap();
    assert_eq!(found.total, 1);
    assert_eq!(found.hits[0].location.page, 4);
    let found = doc
        .find(
            &Query::new("低潮位"),
            &Scope {
                pages: Some("8".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(
        found
            .hits
            .iter()
            .any(|h| h.location.cell.as_deref() == Some("A4"))
    );
    let found = doc
        .find(
            &Query::new("现场说明"),
            &Scope {
                parts: vec![Part::Notes],
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(found.hits[0].location.part, Part::Notes);
    assert!(matches!(
        doc.find(&Query::new(" "), &Scope::default()),
        Err(Error::BadArgs)
    ));
}

#[test]
fn normalization_and_word_fallback() {
    let mut original = zip::ZipArchive::new(Cursor::new(samples::report())).unwrap();
    let mut changed = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..original.len() {
        let mut f = original.by_index(i).unwrap();
        let name = f.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes).unwrap();
        if name == "ppt/slides/slide4.xml" {
            let xml = String::from_utf8(bytes).unwrap();
            bytes=xml.replace("沉积物缺氧","有機碳 ＡＢＣ ﬁ micro-</a:t></a:r><a:br/><a:r><a:t>scope “Hello”—World 甲 其他 乙").into_bytes();
        }
        changed
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        changed.write_all(&bytes).unwrap();
    }
    let doc = Document::open(changed.finish().unwrap().into_inner(), &Open::default()).unwrap();
    let scope = Scope {
        pages: Some("4".into()),
        ..Default::default()
    };
    for query in ["有机碳", "abc", "fi", "microscope", "\"hello\"-world"] {
        let found = doc.find(&Query::new(query), &scope).unwrap();
        assert!(found.total > 0, "{query}");
        assert_eq!(found.hits[0].how, Match::Phrase);
    }
    let found = doc.find(&Query::new("乙 甲"), &scope).unwrap();
    assert_eq!(found.total, 2);
    assert!(found.hits.iter().all(|h| h.how == Match::Words));
}

#[test]
fn fields_cells_and_extra_sources() {
    let mut original = zip::ZipArchive::new(Cursor::new(samples::report())).unwrap();
    let mut changed = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..original.len() {
        let mut f = original.by_index(i).unwrap();
        let name = f.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes).unwrap();
        if name == "ppt/slides/slide1.xml" {
            bytes = String::from_utf8(bytes).unwrap().replace("潮间带沉积物调查", r#"甲</a:t></a:r><a:fld id="{11111111-1111-1111-1111-111111111111}" type="slidenum"><a:t>1</a:t></a:fld><a:r><a:t>乙"#).into_bytes();
        } else if name == "ppt/slides/slide8.xml" {
            bytes = String::from_utf8(bytes)
                .unwrap()
                .replace("4.2", "4.2</a:t></a:r></a:p><a:p><a:r><a:t>独特乙")
                .into_bytes();
        }
        changed
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        changed.write_all(&bytes).unwrap();
    }
    let doc = Document::open(changed.finish().unwrap().into_inner(), &Open::default()).unwrap();
    let scope = Scope {
        pages: Some("1".into()),
        ..Default::default()
    };
    assert_eq!(doc.find(&Query::new("甲乙"), &scope).unwrap().total, 0);
    assert_eq!(
        doc.find(&Query::new("甲‹页码›乙"), &scope).unwrap().hits[0].how,
        Match::Phrase
    );
    let scope = Scope {
        pages: Some("8".into()),
        ..Default::default()
    };
    let found = doc.find(&Query::new("低潮位 4.2"), &scope).unwrap();
    assert_eq!(found.hits[0].location.cell.as_deref(), Some("A4:B4"));
    let found = doc.find(&Query::new("独特乙"), &scope).unwrap();
    assert_eq!(found.hits[0].location.cell.as_deref(), Some("B4"));
    assert_eq!(found.hits[0].location.para, Some(2));
    for (query, kind, page) in [
        ("蓝色潮水覆盖棕色沉积层", "alt", 7),
        ("24", "chart_value", 5),
        ("https://example.org/tides", "link", 10),
        ("调查", "section", 1),
        ("简要汇报", "show", 1),
    ] {
        let hits = doc.find(&Query::new(query), &Scope::default()).unwrap();
        assert!(
            hits.hits
                .iter()
                .any(|h| h.location.source_kind == Some(kind) && h.location.page == page),
            "{query}: {hits:?}"
        );
        if kind == "section" || kind == "show" {
            let hits = doc
                .find(
                    &Query::new(query),
                    &Scope {
                        pages: Some("1-".into()),
                        ..Default::default()
                    },
                )
                .unwrap();
            assert!(
                hits.hits
                    .iter()
                    .all(|h| h.location.source_kind != Some(kind))
            );
        }
    }
    let comment = &doc.deck().pages[2].comments[0];
    let hits = doc
        .find(
            &Query::new(&comment.text),
            &Scope {
                parts: vec![Part::Comments],
                ..Default::default()
            },
        )
        .unwrap();
    assert!(
        hits.hits
            .iter()
            .any(|h| h.location.comment.as_ref() == Some(&comment.id) && h.location.id.is_some())
    );
}

#[test]
fn f2_find_reports_unreadable_comments() {
    use engine_core::{Cancel, call::LocalHost};
    use serde_json::json;
    let mut original = zip::ZipArchive::new(Cursor::new(samples::report())).unwrap();
    let mut changed = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..original.len() {
        let mut f = original.by_index(i).unwrap();
        let name = f.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes).unwrap();
        if name == "ppt/comments/modernComment_3_0.xml" {
            bytes = b"<broken".to_vec();
        }
        changed
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        changed.write_all(&bytes).unwrap();
    }
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join("f2-unreadable-comments.pptx");
    std::fs::write(&path, changed.finish().unwrap().into_inner()).unwrap();
    let out = engine_ppt::tools::call(
        "ppt_find",
        &json!({"file":path,"query":"一个不存在的词","parts":["comments"]}),
        &LocalHost { yes: false }.ctx(&Cancel::new()),
    )
    .unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(out.data["total"], 0);
    assert!(out.text.contains("查找结果可能不完整"));
    assert!(
        out.data["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("批注部件读不了"))
    );
}
