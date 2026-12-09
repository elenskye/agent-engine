//! 域重算（1.2.0 第 12 期，`fields::refresh`）：样本 `samples::build_fields` 里故意存着旧结果。
//! 文件名不叫 `fields.rs`：`tests/fields/` 是 `edit_citations.rs` 的帮手模块。

#![cfg(feature = "samples")]

use engine_word::fields::{self, Insert, NumberMode};
use engine_word::{Document, Error, ReadOptions, View, samples};

fn doc() -> Document {
    Document::open(&samples::build_fields().write().unwrap()).unwrap()
}

fn plain(d: &Document, para: usize) -> String {
    let r = d
        .read(&ReadOptions {
            from: para,
            limit: 1,
            view: View::Plain,
            ..ReadOptions::default()
        })
        .unwrap();
    r.paras[0].text.clone()
}

#[test]
fn refresh_fixes_every_stale_result() {
    let r = fields::refresh(&doc()).unwrap();
    let got: Vec<_> = r
        .changes
        .iter()
        .map(|c| {
            (
                c.part.as_str(),
                c.para,
                c.code.as_str(),
                c.before.as_str(),
                c.after.as_str(),
            )
        })
        .collect();
    let want = samples::fields_expected();
    for w in &want {
        assert!(got.contains(w), "少了 {w:?}\n实际 {got:#?}");
    }
    for g in &got {
        assert!(want.contains(g), "多了 {g:?}");
    }
    assert!(!r.bytes.is_empty());
    assert!(r.summary().unwrap().starts_with("后面的编号和引用都已改好"));
}

#[test]
fn layout_fields_are_listed_not_computed() {
    let r = fields::refresh(&doc()).unwrap();
    let layout: Vec<_> = r
        .pending
        .iter()
        .filter(|p| p.kind == "layout")
        .map(|p| {
            (
                p.para,
                p.code.split_whitespace().next().unwrap().to_string(),
            )
        })
        .collect();
    assert!(layout.contains(&(Some(21), "PAGEREF".into())), "{layout:?}");
    assert!(layout.contains(&(Some(14), "TOC".into())), "{layout:?}");
    assert!(r.layout_note().unwrap().contains("F9"));
    // 套在公式域代码里的 SEQ 不算
    assert!(
        r.pending
            .iter()
            .any(|p| p.para == Some(18) && p.kind == "skipped"),
        "{:?}",
        r.pending
    );
}

#[test]
fn undefined_bookmarks_warn() {
    let r = fields::refresh(&doc()).unwrap();
    let w = r.warnings.join("\n");
    assert!(w.contains("_RefMissing"), "{w}");
    assert!(w.contains("_RefGone"), "{w}");
}

#[test]
fn text_after_refresh_reads_right() {
    let r = fields::refresh(&doc()).unwrap();
    let d = Document::open(&r.bytes).unwrap();
    assert_eq!(
        plain(&d, 3),
        "结构见图 1-1，在见下方；注i；另见错误!未定义书签。"
    );
    assert_eq!(plain(&d, 4), "图 1-1 系统结构");
    assert_eq!(plain(&d, 5), "图 1-2 数据流");
    assert_eq!(plain(&d, 6), "表 一 符号");
    assert_eq!(plain(&d, 8), "详见第1.1节。");
    assert_eq!(plain(&d, 10), "图 2-1 流程");
    assert_eq!(plain(&d, 12), "刚才是第5张");
    assert_eq!(plain(&d, 13), "图 7 下一个");
    assert_eq!(plain(&d, 16), "参数列在表 II");
    assert_eq!(plain(&d, 19), "图 8 简单域");
    assert_eq!(plain(&d, 23), "本章：方法");
}

#[test]
fn second_refresh_changes_nothing() {
    let once = fields::refresh(&doc()).unwrap();
    let d = Document::open(&once.bytes).unwrap();
    let twice = fields::refresh(&d).unwrap();
    assert!(twice.changes.is_empty(), "{:?}", twice.changes);
    assert!(twice.bytes.is_empty());
    assert!(twice.same >= samples::fields_expected().len());
}

#[test]
fn unchanged_parts_and_runs_keep_their_bytes() {
    let src = samples::build_fields().write().unwrap();
    let old = Document::open(&src).unwrap();
    let r = fields::refresh(&old).unwrap();
    let new = Document::open(&r.bytes).unwrap();
    for part in ["word/styles.xml", "word/settings.xml", "word/numbering.xml"] {
        assert_eq!(old.package().get(part), new.package().get(part), "{part}");
    }
    // 域代码一个不少、原样
    let a = old.package().get_str("word/document.xml").unwrap();
    let b = new.package().get_str("word/document.xml").unwrap();
    assert_eq!(
        a.matches("<w:instrText").count(),
        b.matches("<w:instrText").count()
    );
    assert_eq!(
        a.matches("fldSimple").count(),
        b.matches("fldSimple").count()
    );
    assert!(
        b.contains(r#"<w:instrText xml:space="preserve"> SEQ 图 \* ARABIC \s 1 </w:instrText>"#)
    );
    // 结果本来就对的 STYLEREF（第 4 段）一字节不动：第 4 段到第 5 段之前的 STYLEREF 段照旧
    let stylesref = r#"<w:instrText xml:space="preserve"> STYLEREF 1 \s </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t xml:space="preserve">1</w:t></w:r>"#;
    assert_eq!(a.matches(stylesref).count(), 3);
    assert_eq!(b.matches(stylesref).count(), 2);
}

#[test]
fn inserting_a_caption_in_the_middle_renumbers_the_rest() {
    let once = fields::refresh(&doc()).unwrap();
    let mut pkg = Document::open(&once.bytes).unwrap().package().clone();
    let xml = pkg.get_str("word/document.xml").unwrap();
    // 在第 5 段（图 1-2）前面插一段新的图题，存着的结果是 1
    let at = xml.find("<w:p><w:pPr><w:pStyle w:val=\"a5\"/></w:pPr><w:r><w:t xml:space=\"preserve\">图 </w:t></w:r><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> STYLEREF 1 \\s </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t xml:space=\"preserve\">1</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r><w:r><w:t xml:space=\"preserve\">-</w:t></w:r><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> SEQ 图 \\* ARABIC \\s 1 </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t xml:space=\"preserve\">2</w:t></w:r>").expect("第 5 段");
    let new_para = "<w:p><w:pPr><w:pStyle w:val=\"a5\"/></w:pPr><w:r><w:t xml:space=\"preserve\">图 1-</w:t></w:r><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> SEQ 图 \\* ARABIC \\s 1 </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t xml:space=\"preserve\">1</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r><w:r><w:t xml:space=\"preserve\"> 新图</w:t></w:r></w:p>";
    let xml = format!("{}{}{}", &xml[..at], new_para, &xml[at..]);
    pkg.set("word/document.xml", xml.into_bytes());
    let d = Document::open(&pkg.write().unwrap()).unwrap();
    let r = fields::refresh(&d).unwrap();
    let after = Document::open(&r.bytes).unwrap();
    assert_eq!(plain(&after, 5), "图 1-2 新图");
    assert_eq!(plain(&after, 6), "图 1-3 数据流");
    // 第 2 章重新数，不受影响
    assert_eq!(plain(&after, 11), "图 2-1 流程");
    // 引用第一张图的还是 1-1
    assert_eq!(
        plain(&after, 3),
        "结构见图 1-1，在见下方；注i；另见错误!未定义书签。"
    );
    assert_eq!(r.changes.len(), 2, "{:?}", r.changes);
}

#[test]
fn a_tampered_write_is_caught() {
    let d = doc();
    // 写出前把一个算好的 SEQ 结果改坏
    let e = fields::refresh_tampered(&d, |pkg| {
        let xml = pkg.get_str("word/document.xml").unwrap();
        let xml = xml.replacen(
            r#"<w:t xml:space="preserve">7</w:t>"#,
            r#"<w:t xml:space="preserve">6</w:t>"#,
            1,
        );
        pkg.set("word/document.xml", xml.into_bytes());
    })
    .unwrap_err();
    assert!(matches!(e, Error::VerifyFailed(_)), "{e:?}");
    // 改了正文的字也拦得住
    let e = fields::refresh_tampered(&d, |pkg| {
        let xml = pkg.get_str("word/document.xml").unwrap();
        let xml = xml.replacen("系统结构", "系统框架", 1);
        pkg.set("word/document.xml", xml.into_bytes());
    })
    .unwrap_err();
    assert!(matches!(e, Error::VerifyFailed(_)), "{e:?}");
    // 丢了一个域代码也拦得住
    let e = fields::refresh_tampered(&d, |pkg| {
        let xml = pkg.get_str("word/document.xml").unwrap();
        let xml = xml.replacen(" SEQ 表 \\* ROMAN ", " SEQ 表 ", 1);
        pkg.set("word/document.xml", xml.into_bytes());
    })
    .unwrap_err();
    assert!(matches!(e, Error::VerifyFailed(_)), "{e:?}");
}

#[test]
fn insert_bookmark_and_reference_fills_the_result() {
    let d = doc();
    let before = fields::bookmarks(&d).unwrap();
    // 第 5 段「图 1-2 数据流」整段包书签，第 2 段末尾插一个 REF 指它，再插一个带编号的指 1.1 节
    let ins = fields::insert(
        &d,
        &[
            Insert::Bookmark {
                para: 5,
                from: 0,
                to: 5,
                name: None,
            },
            Insert::Field {
                para: 2,
                at: 5,
                instr: fields::ref_code("_Ref300000001", Some(NumberMode::Relative), false, true),
            },
        ],
    )
    .unwrap();
    assert_eq!(ins.names.len(), 1);
    let name = &ins.names[0];
    assert!(name.starts_with("_Ref") && name.len() == 13, "{name}");
    let after = Document::open(&ins.bytes).unwrap();
    let list = fields::bookmarks(&after).unwrap();
    assert_eq!(list.len(), before.len() + 1);
    let b = list.iter().find(|b| &b.name == name).unwrap();
    assert_eq!(b.para, Some(5));
    assert!(b.hidden && !b.spans);
    assert_eq!(b.text, "图 1-2");
    // 插的 REF 有结果了（其余旧结果也一起改好）
    assert!(plain(&after, 2).ends_with("。1.1"), "{}", plain(&after, 2));
    // 再插一个 REF 指新书签
    let ins2 = fields::insert(
        &after,
        &[Insert::Field {
            para: 8,
            at: 0,
            instr: fields::ref_code(name, None, true, true),
        }],
    )
    .unwrap();
    let d2 = Document::open(&ins2.bytes).unwrap();
    assert_eq!(plain(&d2, 8), "见上方详见第1.1节。");
}

#[test]
fn bad_inserts_are_rejected() {
    let d = doc();
    for bad in [
        Insert::Bookmark {
            para: 5,
            from: 0,
            to: 3,
            name: Some("1abc".into()),
        },
        Insert::Bookmark {
            para: 5,
            from: 0,
            to: 3,
            name: Some("has space".into()),
        },
        Insert::Bookmark {
            para: 5,
            from: 0,
            to: 3,
            name: Some("_Ref100000001".into()),
        },
        Insert::Bookmark {
            para: 999,
            from: 0,
            to: 1,
            name: None,
        },
    ] {
        let e = fields::insert(&d, std::slice::from_ref(&bad)).unwrap_err();
        assert!(matches!(e, Error::BadRange(_)), "{bad:?} → {e:?}");
    }
    // 同一批里重名（不分大小写）
    let dup = |name: &str, para: usize| Insert::Bookmark {
        para,
        from: 0,
        to: 1,
        name: Some(name.into()),
    };
    let e = fields::insert(&d, &[dup("Fig_A", 4), dup("fig_a", 5)]).unwrap_err();
    assert!(matches!(e, Error::BadRange(_)), "{e:?}");
}

#[test]
fn names_and_codes() {
    assert!(fields::check_name("Fig_1", false).is_ok());
    assert!(fields::check_name("_Ref1", false).is_err());
    assert!(fields::check_name("_Ref123456789", true).is_ok());
    assert!(fields::check_name(&"a".repeat(41), false).is_err());
    let n = fields::ref_name(&["_Ref000000001".to_string()], 7);
    assert!(n.starts_with("_Ref") && n[4..].chars().all(|c| c.is_ascii_digit()) && n.len() == 13);
    assert_eq!(
        fields::ref_code("x", Some(NumberMode::Full), true, true),
        " REF x \\w \\p \\h "
    );
    assert_eq!(
        fields::noteref_code("x", false, true, true),
        " NOTEREF x \\f \\h "
    );
}
