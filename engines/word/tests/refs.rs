//! 题注、书签、交叉引用、超链接（`docs/decisions.md`「脚注和域」）：`refs::apply` 在合成样本上的每种改动。
//! 样本 `build_refs`（段落编号见它的说明）：图片 1 + 图题「图 1」（SEQ，`_Ref300`，第 5 段 REF 指它）、表题「表 1」（SEQ）+
//! 表格 1、没表题的表格 2、图片 2 + 手写图题「图 2」、没图题的图片 3、书签「重点」（第 15 段）、脚注 1、2（第 18 段
//! NOTEREF 指脚注 2）、超链接 1（网址，第 2 段）、超链接 2（书签「重点」，第 19 段）。
#![cfg(feature = "samples")]

use engine_core::Cancel;
use engine_core::call::LocalHost;
use engine_word::package::Package;
use engine_word::read::{ReadOptions, Reading};
use engine_word::refs::{self, RefApplied, RefOp};
use engine_word::{Document, Error, samples};
use serde_json::json;

mod common;
use common::doc_part as part;

fn open(pkg: &Package) -> Document {
    Document::open(&pkg.write().unwrap()).unwrap()
}

fn ops(v: serde_json::Value) -> Vec<RefOp> {
    serde_json::from_value(v).unwrap()
}

fn run(doc: &Document, v: serde_json::Value) -> RefApplied {
    refs::apply(doc, &ops(v), &Cancel::new()).unwrap()
}

fn run_err(doc: &Document, v: serde_json::Value) -> Error {
    refs::apply(doc, &ops(v), &Cancel::new()).unwrap_err()
}

/// 全做成了，交回新文件
fn ok(out: &RefApplied) -> Document {
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    assert!(!out.bytes.is_empty());
    Document::open(&out.bytes).unwrap()
}

fn read(doc: &Document) -> Reading {
    doc.read(&ReadOptions::ALL).unwrap()
}

fn para(r: &Reading, n: usize) -> String {
    r.paras[n - 1].plain.clone()
}

fn refs_doc() -> Document {
    open(&samples::build_refs())
}

#[test]
fn the_sample_reads_as_described() {
    let r = read(&refs_doc());
    assert_eq!(para(&r, 4), "图 1 系统结构");
    assert_eq!(para(&r, 5), "如图 1所示，结构很简单。");
    assert_eq!(para(&r, 6), "表 1 数据");
    assert_eq!(para(&r, 13), "图 2 手写的图题");
    assert_eq!(para(&r, 15), "这里有关键结论，后面还有字。");
    assert_eq!(para(&r, 18), "见脚注 2。");
    assert_eq!(para(&r, 19), "跳到重点处看看。");
    assert_eq!(para(&r, 25), "结尾的一段。");
}

#[test]
fn captions_a_table_above_and_renumbers() {
    let doc = refs_doc();
    // 表格 2 没表题：加在上方，SEQ 接着「表 1」是 2
    let out = run(
        &doc,
        json!([{"op": "add_caption", "table": 2, "title": "第二张表"}]),
    );
    let new = ok(&out);
    let r = read(&new);
    assert_eq!(para(&r, 10), "表 2 第二张表");
    assert_eq!(para(&r, 11), "丙");
    assert_eq!(out.changed[0].para, Some(10));
    assert_eq!(out.shifts.len(), 1);
    assert!(part(&new, "word/document.xml").contains("SEQ 表"));
}

#[test]
fn captions_an_image_below_and_later_numbers_follow() {
    let doc = refs_doc();
    // 图片 1 已有图题；图片 3 没有。图片 2 的图题是手写的，「图 2」，加的图题在后面是 3
    let out = run(
        &doc,
        json!([{"op": "add_caption", "image": 3, "title": "新的图"}]),
    );
    let new = ok(&out);
    let r = read(&new);
    assert_eq!(para(&r, 15), "图 3 新的图");
    let refused = run(
        &doc,
        json!([{"op": "add_caption", "image": 1, "title": "又一个"}]),
    );
    assert_eq!(
        refused.rejected[0].kind, "bad_range",
        "{:?}",
        refused.rejected
    );
    let refused = run(
        &doc,
        json!([{"op": "add_caption", "table": 1, "title": "又一个"}]),
    );
    assert_eq!(
        refused.rejected[0].kind, "bad_range",
        "{:?}",
        refused.rejected
    );
}

#[test]
fn a_captioned_image_is_refused_on_either_side() {
    let doc = refs_doc();
    let out = run(
        &doc,
        json!([{"op": "add_caption", "image": 1, "title": "x", "position": "above"}]),
    );
    // 图片 1 下面已有图题：上方再加也拒
    assert_eq!(out.rejected.len(), 1, "{:?}", out.rejected);
}

#[test]
fn deletes_a_caption_and_warns_about_refs() {
    let doc = refs_doc();
    let out = run(
        &doc,
        json!([{"op": "delete_caption", "para": 4, "starts_with": "图 1"}]),
    );
    let new = ok(&out);
    let r = read(&new);
    assert_eq!(para(&r, 4), "如错误!未定义书签。所示，结构很简单。");
    assert!(
        out.warnings.iter().any(|w| w.contains("第 5 段")),
        "{:?}",
        out.warnings
    );
    // 不是题注的段
    let out = run(
        &doc,
        json!([{"op": "delete_caption", "para": 5, "starts_with": "如"}]),
    );
    assert_eq!(out.rejected[0].kind, "bad_range");
}

#[test]
fn adds_and_deletes_bookmarks() {
    let doc = refs_doc();
    let out = run(
        &doc,
        json!([
            {"op": "add_bookmark", "para": 25, "starts_with": "结尾", "quote": "一段", "bookmark": "末段"},
            {"op": "add_bookmark", "para": 9, "starts_with": "下面", "bookmark": "整段"},
            {"op": "delete_bookmark", "bookmark": "重点"}
        ]),
    );
    let new = ok(&out);
    let doc_xml = part(&new, "word/document.xml");
    assert!(doc_xml.contains(r#"w:name="末段""#));
    assert!(doc_xml.contains(r#"w:name="整段""#));
    assert!(!doc_xml.contains(r#"w:name="重点""#));
    // 超链接 2 指着「重点」：提醒
    assert!(
        out.warnings.iter().any(|w| w.contains("超链接 2")),
        "{:?}",
        out.warnings
    );
    // 同名的拒
    let out = run(
        &doc,
        json!([{"op": "add_bookmark", "para": 25, "starts_with": "结尾", "bookmark": "重点"}]),
    );
    assert_eq!(out.rejected[0].kind, "bad_range");
}

#[test]
fn cross_refs_to_captions_in_every_show() {
    let doc = refs_doc();
    let out = run(
        &doc,
        json!([
            {"op": "add_cross_ref", "para": 25, "starts_with": "结尾", "after": "结尾", "to": {"caption": "表 1"}},
            {"op": "add_cross_ref", "para": 15, "starts_with": "这里", "before": "关键", "to": {"caption": "图 1"}, "show": "number"},
            {"op": "add_cross_ref", "para": 16, "starts_with": "第一条", "to": {"caption": 4}, "show": "text"},
            {"op": "add_cross_ref", "para": 9, "starts_with": "下面", "to": {"caption": "表 1"}, "show": "above_below"},
            {"op": "add_cross_ref", "para": 2, "starts_with": "正文", "to": {"caption": "图 1"}, "show": "above_below"},
            {"op": "add_cross_ref", "para": 19, "starts_with": "跳到", "to": {"caption": "图 2"}, "show": "page"}
        ]),
    );
    let new = ok(&out);
    let shown: Vec<_> = out
        .changed
        .iter()
        .map(|c| c.shown.clone().unwrap_or_default())
        .collect();
    assert_eq!(
        shown,
        ["表 1", "1", "图 1 系统结构", "见上方", "见下方", "?"]
    );
    let r = read(&new);
    assert_eq!(para(&r, 25), "结尾表 1的一段。");
    assert_eq!(para(&r, 15), "这里有1关键结论，后面还有字。");
    // 「图 1」复用了已有的 `_Ref300`
    let xml = part(&new, "word/document.xml");
    assert_eq!(xml.matches("REF _Ref300").count(), 2);
    assert!(out.warnings.iter().any(|w| w.contains("F9")));
}

/// 同一批里先加题注再引用它：一次做完。新题注的「标签+编号」外包隐藏书签，引用的 `REF` 指它，重算以后的字对；
/// 两处引用同一个新题注的同一段字共用一个书签；引用写在 add_caption 前面的不做，说清要写在后面
#[test]
fn cross_ref_to_a_caption_added_in_the_same_batch() {
    let doc = refs_doc();
    let out = run(
        &doc,
        json!([
            {"op": "add_caption", "table": 2, "title": "第二张表"},
            {"op": "add_cross_ref", "para": 25, "starts_with": "结尾", "after": "结尾", "to": {"caption": "表 2"}},
            {"op": "add_cross_ref", "para": 5, "starts_with": "如图", "to": {"caption": "表 2"}, "show": "number"},
            {"op": "add_cross_ref", "para": 18, "starts_with": "见脚注", "to": {"caption": "表 2"}}
        ]),
    );
    let new = ok(&out);
    let r = read(&new);
    assert_eq!(para(&r, 10), "表 2 第二张表");
    assert_eq!(para(&r, 26), "结尾表 2的一段。");
    assert_eq!(para(&r, 5), "如图 1所示，结构很简单。2");
    assert_eq!(para(&r, 19), "见脚注 2。表 2");
    // 新题注那一段：书签包着「表 2」和「2」，两处「表 2」的引用共用一个
    let xml = part(&new, "word/document.xml");
    let caption = xml
        .split("</w:p>")
        .find(|p| p.contains("第二张表"))
        .unwrap()
        .to_string();
    let names: Vec<&str> = caption
        .split(r#"w:bookmarkStart "#)
        .skip(1)
        .filter_map(|s| s.split(r#"w:name=""#).nth(1)?.split('"').next())
        .collect();
    assert_eq!(names.len(), 2, "{caption}");
    assert!(names.iter().all(|n| n.starts_with("_Ref")), "{names:?}");
    for (n, times) in [(names[0], 2), (names[1], 1)] {
        assert_eq!(xml.matches(&format!("REF {n} ")).count(), times, "{n}");
    }
    // 引用写在加题注前面：这一项不做，题注照加
    let out = run(
        &doc,
        json!([
            {"op": "add_cross_ref", "para": 25, "starts_with": "结尾", "to": {"caption": "表 2"}},
            {"op": "add_caption", "table": 2, "title": "第二张表"}
        ]),
    );
    assert!(!out.bytes.is_empty());
    assert_eq!(out.rejected.len(), 1, "{:#?}", out.rejected);
    assert_eq!(out.rejected[0].op, 0);
    assert!(
        out.rejected[0]
            .why
            .contains("写在引用它的 add_cross_ref 前面"),
        "{}",
        out.rejected[0].why
    );
    // 没加题注时照旧列出有的
    let out = run(
        &doc,
        json!([{"op": "add_cross_ref", "para": 25, "starts_with": "结尾", "to": {"caption": "表 2"}}]),
    );
    assert!(
        out.rejected[0].why.contains("有的是"),
        "{}",
        out.rejected[0].why
    );
}

#[test]
fn cross_refs_to_bookmarks_and_notes() {
    let doc = refs_doc();
    let out = run(
        &doc,
        json!([
            {"op": "add_cross_ref", "para": 25, "starts_with": "结尾", "to": {"bookmark": "重点"}},
            {"op": "add_cross_ref", "para": 16, "starts_with": "第一条", "after": "第一条", "to": {"note": 1}},
            {"op": "add_cross_ref", "para": 9, "starts_with": "下面", "to": {"note": "脚注 2"}, "show": "above_below"}
        ]),
    );
    ok(&out);
    let shown: Vec<_> = out
        .changed
        .iter()
        .map(|c| c.shown.clone().unwrap_or_default())
        .collect();
    assert_eq!(shown, ["关键结论", "1", "下方"]);
}

#[test]
fn links_to_urls_and_bookmarks() {
    let doc = refs_doc();
    let out = run(
        &doc,
        json!([
            {"op": "add_link", "para": 25, "starts_with": "结尾", "quote": "结尾", "url": "https://example.com/a?b=1&c=2", "tooltip": "去看看"},
            {"op": "add_link", "para": 9, "starts_with": "下面", "quote": "表", "bookmark": "重点"}
        ]),
    );
    let new = ok(&out);
    let rels = part(&new, "word/_rels/document.xml.rels");
    assert!(rels.contains("https://example.com/a?b=1&amp;c=2"), "{rels}");
    let r = read(&new);
    assert_eq!(para(&r, 25), "结尾的一段。");
    assert!(part(&new, "word/document.xml").contains(r#"w:rStyle w:val="aa""#));
}

#[test]
fn links_add_the_hyperlink_style_when_missing() {
    let doc = open(&samples::build_notes_none());
    let out = run(
        &doc,
        json!([{"op": "add_link", "para": 2, "starts_with": "这是", "quote": "第一段，加粗", "url": "mailto:someone@example.org"}]),
    );
    let new = ok(&out);
    let styles = part(&new, "word/styles.xml");
    assert!(styles.contains(r#"w:styleId="Hyperlink""#), "{styles}");
    assert_eq!(para(&read(&new), 2), "这是第一段，加粗，还有字。");
    assert!(out.parts.contains(&"word/styles.xml".to_string()));
}

#[test]
fn links_add_the_hyperlink_style_to_self_closed_styles() {
    let mut pkg = samples::build_notes_none();
    let xml = format!(r#"<w:styles xmlns:w="{}"/>"#, engine_word::NS_W);
    pkg.set("word/styles.xml", xml.into_bytes());
    let out = run(
        &open(&pkg),
        json!([{"op": "add_link", "para": 2, "starts_with": "这是", "quote": "第一段", "url": "https://example.org"}]),
    );
    let styles = part(&ok(&out), "word/styles.xml");
    assert!(styles.contains(r#"w:styleId="Hyperlink""#), "{styles}");
    assert!(styles.ends_with("</w:style></w:styles>"), "{styles}");
}

#[test]
fn edits_and_deletes_links() {
    let doc = refs_doc();
    let out = run(
        &doc,
        json!([
            {"op": "edit_link", "link": 1, "url": "https://example.net/", "text": "新官网"},
            {"op": "delete_link", "link": 2}
        ]),
    );
    let new = ok(&out);
    let r = read(&new);
    assert_eq!(para(&r, 2), "正文第一段，详见新官网。");
    assert_eq!(para(&r, 19), "跳到重点处看看。");
    let rels = part(&new, "word/_rels/document.xml.rels");
    assert!(rels.contains("https://example.net/"));
    assert!(
        !rels.contains("https://example.org/"),
        "旧关系没人用了要去掉"
    );
    let out = run(
        &doc,
        json!([{"op": "delete_link", "link": 1, "keep_text": false}]),
    );
    let new = ok(&out);
    assert_eq!(para(&read(&new), 2), "正文第一段，详见。");
}

#[test]
fn retargets_a_link_and_mixes_ops_in_one_paragraph() {
    let doc = refs_doc();
    let out = run(
        &doc,
        json!([
            {"op": "edit_link", "link": 1, "bookmark": "重点", "tooltip": "跳过去"},
            {"op": "add_bookmark", "para": 7, "starts_with": "甲", "bookmark": "格子"},
            {"op": "add_link", "para": 25, "starts_with": "结尾", "quote": "一段", "bookmark": "格子"},
            {"op": "add_cross_ref", "para": 25, "starts_with": "结尾", "after": "结尾", "to": {"bookmark": "格子"}}
        ]),
    );
    let new = ok(&out);
    let xml = part(&new, "word/document.xml");
    assert!(xml.contains(r#"w:anchor="重点""#) && xml.contains(r#"w:tooltip="跳过去""#));
    assert!(xml.contains(r#"w:anchor="格子""#));
    let rels = part(&new, "word/_rels/document.xml.rels");
    assert!(!rels.contains("rIdLink1"), "没人用的关系去掉");
    assert_eq!(para(&read(&new), 25), "结尾甲的一段。");
    assert_eq!(out.changed[3].shown.as_deref(), Some("甲"));
}

#[test]
fn refuses_revision_and_control_paragraphs() {
    let doc = refs_doc();
    let out = run(
        &doc,
        json!([
            {"op": "add_bookmark", "para": 23, "starts_with": "有修订", "bookmark": "b"},
            {"op": "add_bookmark", "para": 24, "starts_with": "内容控件", "bookmark": "c"},
            {"op": "add_bookmark", "para": 25, "starts_with": "结尾", "bookmark": "d"}
        ]),
    );
    let kinds: Vec<_> = out.rejected.iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        ["not_editable", "not_editable"],
        "{:?}",
        out.rejected
    );
    assert_eq!(out.changed.len(), 1);
}

#[test]
fn conflicts_are_refused_whole() {
    let doc = refs_doc();
    let e = run_err(
        &doc,
        json!([
            {"op": "delete_bookmark", "bookmark": "重点"},
            {"op": "add_cross_ref", "para": 25, "starts_with": "结尾", "to": {"bookmark": "重点"}}
        ]),
    );
    assert!(matches!(e, Error::BadRange(_)), "{e:?}");
}

#[test]
fn the_check_catches_tampering() {
    let doc = refs_doc();
    let e = refs::apply_tampered(
        &doc,
        &ops(
            json!([{"op": "add_bookmark", "para": 25, "starts_with": "结尾", "bookmark": "末段"}]),
        ),
        &Cancel::new(),
        |pkg| {
            let x = pkg.get_str("word/document.xml").unwrap();
            pkg.set(
                "word/document.xml",
                x.replace(r#"w:name="末段""#, r#"w:name="重点""#)
                    .into_bytes(),
            );
        },
    )
    .unwrap_err();
    assert!(matches!(e, Error::VerifyFailed(_)), "{e:?}");
}

#[test]
fn the_check_catches_a_link_that_is_not_external() {
    let doc = refs_doc();
    let e = refs::apply_tampered(
        &doc,
        &ops(json!([{"op": "add_link", "para": 25, "starts_with": "结尾", "quote": "结尾", "url": "https://example.com/"}])),
        &Cancel::new(),
        |pkg| {
            let x = pkg.get_str("word/_rels/document.xml.rels").unwrap();
            pkg.set(
                "word/_rels/document.xml.rels",
                x.replace(
                    r#"Target="https://example.com/" TargetMode="External""#,
                    r#"Target="https://example.com/""#,
                )
                .into_bytes(),
            );
        },
    )
    .unwrap_err();
    assert!(matches!(e, Error::VerifyFailed(_)), "{e:?}");
}

#[test]
fn refs_follow_a_figure_inserted_by_word_image() {
    // word_image 在图 1 前面插一张带图题的图：原来的「图 1」变「图 2」，第 5 段的 REF 跟着变；
    // 再用 word_ref 引用「图 2」，用的是原来的 `_Ref300`
    let doc = refs_doc();
    let media: std::collections::BTreeMap<String, Vec<u8>> = samples::sample_images()
        .into_iter()
        .map(|(n, b)| (n.to_string(), b))
        .collect();
    let op: engine_word::images::ImageOp = serde_json::from_value(json!({
        "op": "insert", "para": 2, "starts_with": "正文", "src": "tall-300dpi.png", "caption": "新图"
    }))
    .unwrap();
    let a = engine_word::images::apply(&doc, &[op], &media).unwrap();
    assert_eq!(a.changed.len(), 1, "{:?}", a.rejected);
    let d = Document::open(&a.bytes).unwrap();
    let r = read(&d);
    assert_eq!(para(&r, 4), "图 1 新图");
    assert_eq!(para(&r, 6), "图 2 系统结构");
    assert_eq!(para(&r, 7), "如图 2所示，结构很简单。");
    let out = run(
        &d,
        json!([{"op": "add_cross_ref", "para": 27, "starts_with": "结尾", "to": {"caption": 6}}]),
    );
    let new = ok(&out);
    assert_eq!(out.changed[0].shown.as_deref(), Some("图 2"));
    assert_eq!(out.changed[0].name.as_deref(), Some("_Ref300"));
    assert_eq!(para(&read(&new), 27), "结尾的一段。图 2");
}

#[test]
fn check_only_previews_through_the_tool() {
    let dir = std::env::temp_dir().join(format!("engine-word-refs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("refs.docx");
    std::fs::write(&file, samples::build_refs().write().unwrap()).unwrap();
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    let out = engine_word::tools::call(
        "word_ref",
        &json!({
            "file": file.to_str().unwrap(),
            "ops": [{"op": "add_cross_ref", "para": 25, "starts_with": "结尾", "to": {"caption": "表 1"}}],
            "check_only": true
        }),
        &host.ctx(&cancel),
    )
    .unwrap();
    assert!(
        out.text.starts_with("只预览「refs.docx」，没交文件："),
        "{}",
        out.text
    );
    assert!(out.attachments.is_empty());
    assert_eq!(out.data["check_only"], true);
    assert_eq!(out.data["changed"][0]["shown"], "表 1");
    // 没给 ops
    let e = engine_word::tools::call(
        "word_ref",
        &json!({"file": file.to_str().unwrap()}),
        &host.ctx(&cancel),
    )
    .unwrap_err();
    assert_eq!(e.kind, "bad_args");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn bad_args_are_caught_before_opening() {
    for v in [
        json!([]),
        json!([{"op": "add_caption", "title": "x"}]),
        json!([{"op": "add_bookmark", "para": 2, "starts_with": "", "bookmark": "有 空格"}]),
        json!([{"op": "add_cross_ref", "para": 2, "starts_with": ""}]),
        json!([{"op": "add_cross_ref", "para": 2, "starts_with": "", "to": {"note": 1}, "show": "text"}]),
        json!([{"op": "add_link", "para": 2, "starts_with": "", "quote": "x", "url": "javascript:alert(1)"}]),
        json!([{"op": "add_link", "para": 2, "starts_with": "", "quote": "x"}]),
        json!([{"op": "delete_link"}]),
    ] {
        assert!(refs::check(&ops(v.clone())).is_err(), "{v}");
    }
}

#[test]
fn references_native_literal_and_external_numbers() {
    let d = open(&samples::build_math());
    let made = engine_word::math::edit::apply(
        &d,
        &[engine_word::math::edit::MathOp::display(
            1,
            "italic",
            "x",
            Some("(3)"),
        )],
    )
    .unwrap();
    let d = Document::open(&made.bytes).unwrap();
    for show in ["label_number", "number"] {
        let out = run(
            &d,
            json!([{"op":"add_cross_ref","para":1,"starts_with":"italic","to":{"math":1},"show":show}]),
        );
        assert!(out.rejected.is_empty(), "{out:#?}");
    }
    let d = open(&samples::build_extras());
    let all = engine_word::math::list(&d).unwrap();
    let anchor = para(&read(&d), 1);
    for f in all.iter().filter(|f| f.number.is_some()) {
        let out = run(
            &d,
            json!([{"op":"add_cross_ref","para":1,"starts_with":anchor,"to":{"math":f.index}}]),
        );
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    }
}
