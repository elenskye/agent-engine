//! 脚注、尾注（`docs/decisions.md`「脚注和域」）：`notes::apply` 在合成样本上的每种改动。
//! 样本 `build_notes`（段落编号见它的说明）：脚注 1（第 2 段）、脚注 2（第 3 段，自定义标记「*」）、
//! 脚注 3（第 4 段，书签包着、第 6 段 NOTEREF 指它）、脚注 4（第 8 段，表格格子）；尾注 1（第 5 段）、尾注 2（第 14 段）。
//! `build_notes_none` 没有脚注部件和脚注样式；`build_notes_circled` 脚注 ①②③、尾注从 III 起。
#![cfg(feature = "samples")]

use engine_core::Cancel;
use engine_core::call::LocalHost;
use engine_word::notes::{self, NoteApplied, NoteOp};
use engine_word::package::Package;
use engine_word::read::{Container, ReadOptions, Reading, View};
use engine_word::{Document, Error, samples};
use serde_json::json;

mod common;
use common::doc_part as part;

fn open(pkg: &Package) -> Document {
    Document::open(&pkg.write().unwrap()).unwrap()
}

fn ops(v: serde_json::Value) -> Vec<NoteOp> {
    serde_json::from_value(v).unwrap()
}

fn run(doc: &Document, v: serde_json::Value) -> NoteApplied {
    notes::apply(doc, &ops(v), &Cancel::new()).unwrap()
}

fn run_err(doc: &Document, v: serde_json::Value) -> Error {
    notes::apply(doc, &ops(v), &Cancel::new()).unwrap_err()
}

/// 全做成了，交回新文件
fn ok(out: &NoteApplied) -> Document {
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    assert!(!out.bytes.is_empty());
    Document::open(&out.bytes).unwrap()
}

fn read(doc: &Document) -> Reading {
    doc.read(&ReadOptions::ALL).unwrap()
}

/// 「读」列的脚注、尾注：（标签，字）
fn notes_of(r: &Reading) -> Vec<(String, String)> {
    r.notes
        .iter()
        .map(|p| (p.label.clone(), p.plain.clone()))
        .collect()
}

fn body_plain(r: &Reading) -> Vec<String> {
    r.paras.iter().map(|p| p.plain.clone()).collect()
}

#[test]
fn adds_the_first_footnote_and_builds_the_parts() {
    let doc = open(&samples::build_notes_none());
    let before = read(&doc);
    let out = run(
        &doc,
        json!([{"op": "add", "para": 2, "starts_with": "这是第一段", "after": "加粗", "text": "第一条脚注\n第二段"}]),
    );
    let new = ok(&out);
    assert_eq!(out.changed[0].note, 1);
    assert_eq!(out.changed[0].shown.as_deref(), Some("1"));
    assert!(
        out.changed[0].label.contains("「加粗」后面加了脚注 1"),
        "{}",
        out.changed[0].label
    );
    // 部件、关系、内容类型、设置、样式
    let foot = part(&new, "word/footnotes.xml");
    assert!(foot.contains(r#"w:type="separator" w:id="-1""#));
    assert!(foot.contains(r#"w:type="continuationSeparator" w:id="0""#));
    assert!(foot.contains(r#"<w:pStyle w:val="FootnoteText"/>"#));
    assert!(foot.contains("<w:footnoteRef/>"));
    assert!(part(&new, "word/_rels/document.xml.rels").contains("relationships/footnotes"));
    assert!(part(&new, "[Content_Types].xml").contains("/word/footnotes.xml"));
    let settings = part(&new, "word/settings.xml");
    assert!(
        settings.contains(r#"<w:footnotePr><w:footnote w:id="-1"/><w:footnote w:id="0"/></w:footnotePr><w:compat>"#),
        "{settings}"
    );
    let styles = part(&new, "word/styles.xml");
    assert!(styles.contains(r#"w:styleId="FootnoteText""#));
    assert!(styles.contains(r#"w:styleId="FootnoteReference""#));
    assert!(!styles.contains("Endnote"), "没用到的不补");
    let main = part(&new, "word/document.xml");
    assert!(main.contains(
        r#"<w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteReference w:id="1"/></w:r>"#
    ));
    // 读回来：正文一字不差，脚注 1 两段
    let r = read(&new);
    assert_eq!(body_plain(&r), body_plain(&before));
    assert_eq!(
        notes_of(&r),
        vec![
            ("脚注 1 第 1 段".into(), " 第一条脚注".into()),
            ("脚注 1 第 2 段".into(), "第二段".into())
        ]
    );
    assert!(
        r.paras[1].has.iter().any(|h| h == "脚注 1"),
        "{:?}",
        r.paras[1].has
    );
    assert!(out.parts.contains(&"word/footnotes.xml".to_string()));
}

#[test]
fn adds_an_endnote_into_a_new_part() {
    let doc = open(&samples::build_notes_none());
    let out = run(
        &doc,
        json!([
            {"op": "add", "in": "endnote", "para": 3, "starts_with": "第二段", "text": "尾注的字"},
            {"op": "add", "para": 3, "starts_with": "第二段", "before": "段", "text": "同一段的脚注"}
        ]),
    );
    let new = ok(&out);
    assert_eq!(out.changed[0].kind, "endnote");
    assert_eq!(
        out.changed[0].shown.as_deref(),
        Some("i"),
        "尾注默认小写罗马数字"
    );
    let settings = part(&new, "word/settings.xml");
    assert!(settings.contains(
        r#"<w:footnotePr><w:footnote w:id="-1"/><w:footnote w:id="0"/></w:footnotePr><w:endnotePr><w:endnote w:id="-1"/><w:endnote w:id="0"/></w:endnotePr><w:compat>"#
    ), "{settings}");
    let r = read(&new);
    assert_eq!(
        notes_of(&r),
        vec![
            ("脚注 1".into(), " 同一段的脚注".into()),
            ("尾注 1".into(), " 尾注的字".into())
        ]
    );
    assert_eq!(out.totals.footnotes, 1);
    assert_eq!(out.totals.endnotes, 1);
}

/// 部件换成自闭合的空根（根上的命名空间声明留着）
fn empty_root(pkg: &mut Package, name: &str, tag: &str) {
    let xml = format!(r#"<w:{tag} xmlns:w="{}" />"#, engine_word::NS_W);
    pkg.set(name, xml.into_bytes());
}

#[test]
fn adds_into_self_closed_settings_and_styles() {
    let mut pkg = samples::build_notes_none();
    empty_root(&mut pkg, "word/settings.xml", "settings");
    empty_root(&mut pkg, "word/styles.xml", "styles");
    let out = run(
        &open(&pkg),
        json!([
            {"op": "add", "in": "endnote", "para": 3, "starts_with": "第二段", "text": "尾注的字"},
            {"op": "add", "para": 3, "starts_with": "第二段", "before": "段", "text": "脚注的字"}
        ]),
    );
    let new = ok(&out);
    let settings = part(&new, "word/settings.xml");
    assert!(settings.ends_with(
        r#"><w:footnotePr><w:footnote w:id="-1"/><w:footnote w:id="0"/></w:footnotePr><w:endnotePr><w:endnote w:id="-1"/><w:endnote w:id="0"/></w:endnotePr></w:settings>"#
    ), "{settings}");
    let styles = part(&new, "word/styles.xml");
    assert!(styles.ends_with("</w:style></w:styles>"), "{styles}");
    assert!(styles.contains(r#"w:styleId="FootnoteText""#));
    assert!(styles.contains(r#"w:styleId="EndnoteText""#));
}

#[test]
fn adds_several_into_self_closed_notes_parts() {
    let both = json!([
        {"op": "add", "para": 2, "starts_with": "这是", "after": "加粗", "text": "脚注甲"},
        {"op": "add", "para": 3, "starts_with": "第二段", "text": "脚注乙"},
        {"op": "add", "in": "endnote", "para": 2, "starts_with": "这是", "text": "尾注甲"},
        {"op": "add", "in": "endnote", "para": 3, "starts_with": "第二段", "before": "段", "text": "尾注乙"}
    ]);
    let first = run(&open(&samples::build_notes_none()), both.clone());
    let made = ok(&first);
    // 正文照旧，两个部件清成空根
    let mut pkg = made.package().clone();
    let main = samples::build_notes_none()
        .get("word/document.xml")
        .unwrap()
        .to_vec();
    pkg.set("word/document.xml", main);
    empty_root(&mut pkg, "word/footnotes.xml", "footnotes");
    empty_root(&mut pkg, "word/endnotes.xml", "endnotes");
    let new = ok(&run(&open(&pkg), both));
    assert_eq!(notes_of(&read(&new)), notes_of(&read(&made)));
    assert!(part(&new, "word/footnotes.xml").ends_with("</w:footnote></w:footnotes>"));
    assert!(part(&new, "word/endnotes.xml").ends_with("</w:endnote></w:endnotes>"));
}

#[test]
fn splits_a_run_and_keeps_its_format() {
    let doc = open(&samples::build_notes_none());
    let out = run(
        &doc,
        json!([{"op": "add", "para": 2, "starts_with": "这是", "after": "这是第", "text": "切开的"}]),
    );
    let new = ok(&out);
    let main = part(&new, "word/document.xml");
    assert!(
        main.contains(r#"这是第</w:t></w:r><w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteReference w:id="1"/></w:r><w:r><w:t xml:space="preserve">一段，</w:t>"#),
        "{main}"
    );
    // 加粗那几个字也能切（两半都带粗体）
    let out = run(
        &doc,
        json!([{"op": "add", "para": 2, "starts_with": "这是", "after": "加", "text": "粗体中间"}]),
    );
    let new = ok(&out);
    let marked = ReadOptions {
        view: View::Marked,
        ..ReadOptions::ALL
    };
    assert_eq!(
        new.read(&marked).unwrap().paras[1].text,
        "这是第一段，**加粗**，还有字。"
    );
    let main = part(&new, "word/document.xml");
    assert!(
        main.contains(r#"<w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">加</w:t></w:r><w:r>"#),
        "{main}"
    );
}

#[test]
fn adds_into_an_existing_part_with_the_first_notes_look() {
    let doc = open(&samples::build_notes());
    let before = read(&doc);
    let out = run(
        &doc,
        json!([{"op": "add", "para": 5, "starts_with": "第四段", "text": "新加的脚注"}]),
    );
    let new = ok(&out);
    // 新 id 5，按正文先后是脚注 4，显示 3（自定义标记的不占号），后面一条往后顺延
    assert_eq!(out.changed[0].note, 4);
    assert_eq!(out.changed[0].shown.as_deref(), Some("3"));
    assert!(
        out.warnings
            .iter()
            .any(|w| w.contains("后面 1 条脚注的显示号 Word 会自动往后顺延")),
        "{:?}",
        out.warnings
    );
    // NOTEREF 指的脚注 3 在前面，号没变：重算了也不改
    assert!(out.fields.is_empty(), "{:?}", out.fields);
    assert!(
        !out.warnings.iter().any(|w| w.contains("F9")),
        "{:?}",
        out.warnings
    );
    let foot = part(&new, "word/footnotes.xml");
    assert!(foot.contains(
        r#"<w:footnote w:id="5"><w:p><w:pPr><w:pStyle w:val="a6"/></w:pPr><w:r><w:rPr><w:rStyle w:val="a7"/></w:rPr><w:footnoteRef/></w:r><w:r><w:rPr><w:sz w:val="18"/></w:rPr><w:t xml:space="preserve"> 新加的脚注</w:t></w:r></w:p></w:footnote>"#
    ), "{foot}");
    // 引用 run 用文档自己的「脚注引用」样式（中文版的 ID a7）；样式、设置都不用补
    assert!(
        part(&new, "word/document.xml")
            .contains(r#"<w:rStyle w:val="a7"/></w:rPr><w:footnoteReference w:id="5"/>"#)
    );
    assert_eq!(part(&new, "word/styles.xml"), part(&doc, "word/styles.xml"));
    assert_eq!(
        part(&new, "word/settings.xml"),
        part(&doc, "word/settings.xml")
    );
    let r = read(&new);
    assert_eq!(body_plain(&r), body_plain(&before));
    let labels: Vec<String> = notes_of(&r).into_iter().map(|x| x.0).collect();
    assert!(labels.contains(&"脚注 4".to_string()) && labels.contains(&"脚注 5".to_string()));
    assert_eq!(out.totals.footnotes, 5);
    assert_eq!(out.parts, vec!["word/document.xml", "word/footnotes.xml"]);
}

#[test]
fn adds_in_a_table_cell() {
    let doc = open(&samples::build_notes());
    let r = read(&doc);
    assert!(matches!(r.paras[6].container, Container::Table { .. }));
    let out = run(
        &doc,
        json!([{"op": "add", "para": 7, "starts_with": "格子一", "after": "格子", "text": "格子里的新脚注"}]),
    );
    let new = ok(&out);
    assert_eq!(out.changed[0].note, 4);
    assert_eq!(out.changed[0].shown.as_deref(), Some("3"));
    assert!(
        out.changed[0].label.contains("表格 1"),
        "{}",
        out.changed[0].label
    );
    let r = read(&new);
    assert!(
        r.paras[6].has.iter().any(|h| h == "脚注 4"),
        "{:?}",
        r.paras[6].has
    );
    assert!(
        r.paras[7].has.iter().any(|h| h == "脚注 5"),
        "{:?}",
        r.paras[7].has
    );
}

#[test]
fn edits_a_note_with_its_first_paragraph_look() {
    let doc = open(&samples::build_notes());
    let out = run(
        &doc,
        json!([{"op": "edit", "note": 3, "was": "第三条脚注", "text": "改过的脚注\n改过的第二段\n第三段"}]),
    );
    let new = ok(&out);
    assert_eq!(out.changed[0].note, 3);
    assert_eq!(out.changed[0].shown.as_deref(), Some("2"));
    let foot = part(&new, "word/footnotes.xml");
    assert!(foot.contains(
        r#"<w:footnote w:id="3"><w:p><w:pPr><w:pStyle w:val="a6"/></w:pPr><w:r><w:rPr><w:rStyle w:val="a7"/></w:rPr><w:footnoteRef/></w:r><w:r><w:rPr><w:sz w:val="18"/></w:rPr><w:t xml:space="preserve"> 改过的脚注</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="a6"/></w:pPr>"#
    ), "{foot}");
    let r = read(&new);
    let three: Vec<String> = notes_of(&r)
        .into_iter()
        .filter(|x| x.0.starts_with("脚注 3"))
        .map(|x| x.1)
        .collect();
    assert_eq!(three, vec![" 改过的脚注", "改过的第二段", "第三段"]);
    assert_eq!(out.parts, vec!["word/footnotes.xml"]);
}

#[test]
fn deletes_a_note_and_its_reference() {
    let doc = open(&samples::build_notes());
    let before = read(&doc);
    let out = run(
        &doc,
        json!([{"op": "delete", "note": 1, "was": "第一条脚注"}]),
    );
    let new = ok(&out);
    assert_eq!(out.changed[0].note, 1);
    assert_eq!(out.changed[0].shown.as_deref(), Some("1"));
    assert!(
        out.warnings
            .iter()
            .any(|w| w.contains("后面 2 条脚注的显示号 Word 会自动往前补")),
        "{:?}",
        out.warnings
    );
    let main = part(&new, "word/document.xml");
    assert!(!main.contains(r#"<w:footnoteReference w:id="1"/>"#));
    assert!(!part(&new, "word/footnotes.xml").contains(r#"w:id="1""#));
    let r = read(&new);
    // 第 6 段的 NOTEREF 重算成新的号
    let mut want = body_plain(&before);
    want[5] = "见脚注 1。".into();
    assert_eq!(body_plain(&r), want);
    assert_eq!(out.fields.len(), 1);
    assert_eq!(r.counts.footnotes, 3);
    assert!(r.paras[1].has.iter().all(|h| !h.starts_with("脚注")));
    assert_eq!(out.totals.footnotes, 3);
}

#[test]
fn shown_numbers_after_deleting_the_middle_one() {
    let doc = open(&samples::build_notes());
    let out = run(&doc, json!([{"op": "delete", "note": 3}]));
    let new = ok(&out);
    assert_eq!(out.changed[0].shown.as_deref(), Some("2"));
    // 被 NOTEREF 指着：提醒
    assert!(
        out.warnings
            .iter()
            .any(|w| w.contains("_ref100") && w.contains("错误！未找到引用源")),
        "{:?}",
        out.warnings
    );
    // 书签留着（空了），后面那条显示 2
    assert!(
        part(&new, "word/document.xml")
            .contains(r#"<w:bookmarkStart w:id="50" w:name="_Ref100"/><w:bookmarkEnd w:id="50"/>"#)
    );
    let parts = [
        (notes::NoteKind::Footnote, "word/footnotes.xml".to_string()),
        (notes::NoteKind::Endnote, "word/endnotes.xml".to_string()),
    ]
    .into_iter()
    .collect();
    let n = notes::numbers(new.package(), new.main_part(), &parts).unwrap();
    assert_eq!(n.foot.order, vec!["1", "2", "4"]);
    assert_eq!(n.foot.shown("1"), Some("1"));
    assert_eq!(n.foot.shown("2"), Some("*"));
    assert_eq!(n.foot.shown("4"), Some("2"));
}

#[test]
fn number_formats_follow_the_settings() {
    let doc = open(&samples::build_notes_circled());
    let out = run(
        &doc,
        json!([
            {"op": "add", "para": 15, "starts_with": "结尾", "text": "最后一条脚注"},
            {"op": "add", "in": "endnote", "para": 15, "starts_with": "结尾", "text": "最后一条尾注"}
        ]),
    );
    ok(&out);
    assert_eq!(out.changed[0].shown.as_deref(), Some("④"));
    assert!(
        out.changed[0].label.contains("（显示「④」）"),
        "{}",
        out.changed[0].label
    );
    assert_eq!(out.changed[1].shown.as_deref(), Some("V"));
    // 加在最后：不提醒顺延
    assert!(
        !out.warnings.iter().any(|w| w.contains("顺延")),
        "{:?}",
        out.warnings
    );
}

#[test]
fn custom_marks_do_not_take_a_number() {
    let doc = open(&samples::build_notes());
    // 改自定义标记的：标记留着
    let out = run(
        &doc,
        json!([{"op": "edit", "note": 2, "was": "自定义标记", "text": "换了字的自定义脚注"}]),
    );
    let new = ok(&out);
    assert_eq!(out.changed[0].shown.as_deref(), Some("*"));
    let r = read(&new);
    let two: Vec<String> = notes_of(&r)
        .into_iter()
        .filter(|x| x.0 == "脚注 2")
        .map(|x| x.1)
        .collect();
    assert_eq!(two, vec!["* 换了字的自定义脚注"]);
    // 删自定义标记的：正文里的「*」跟着去掉，别的显示号不变
    let before = read(&doc);
    let out = run(&doc, json!([{"op": "delete", "note": 2, "was": "*"}]));
    let new = ok(&out);
    assert!(
        !out.warnings.iter().any(|w| w.contains("往前补")),
        "{:?}",
        out.warnings
    );
    let r = read(&new);
    assert_eq!(r.paras[2].plain, "这里用自定义标记");
    assert_eq!(before.paras[2].plain, "这里用自定义标记*");
    for (k, (a, b)) in before.paras.iter().zip(&r.paras).enumerate() {
        if k != 2 {
            assert_eq!(a.plain, b.plain);
        }
    }
}

#[test]
fn conflicting_ops_on_one_note_are_refused_whole() {
    let doc = open(&samples::build_notes());
    let e = run_err(
        &doc,
        json!([
            {"op": "delete", "note": 1},
            {"op": "edit", "note": 1, "text": "又改"}
        ]),
    );
    assert!(matches!(e, Error::BadRange(_)), "{e:?}");
    // 脚注和尾注的编号各算各的：不打架
    let out = run(
        &doc,
        json!([
            {"op": "delete", "note": 1},
            {"op": "edit", "in": "endnote", "note": 1, "text": "尾注改了"}
        ]),
    );
    ok(&out);
    assert_eq!(out.changed.len(), 2);
}

#[test]
fn refuses_what_it_cannot_do_and_does_the_rest() {
    let doc = open(&samples::build_notes());
    let out = run(
        &doc,
        json!([
            {"op": "add", "para": 10, "starts_with": "文本框里", "text": "x"},
            {"op": "add", "para": 12, "starts_with": "内容控件", "text": "x"},
            {"op": "add", "para": 13, "starts_with": "有修订", "text": "x"},
            {"op": "add", "para": 2, "starts_with": "不对的开头", "text": "x"},
            {"op": "add", "para": 2, "starts_with": "第一段", "after": "没有的字", "text": "x"},
            {"op": "edit", "note": 9, "text": "x"},
            {"op": "delete", "note": 4, "was": "不对"},
            {"op": "add", "para": 15, "starts_with": "结尾", "text": "这一处照做"}
        ]),
    );
    let kinds: Vec<&str> = out.rejected.iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        vec![
            "not_editable",
            "not_editable",
            "not_editable",
            "para_mismatch",
            "bad_range",
            "bad_range",
            "para_mismatch"
        ],
        "{:#?}",
        out.rejected
    );
    assert_eq!(out.changed.len(), 1);
    assert!(Document::open(&out.bytes).is_ok());
}

#[test]
fn noterefs_follow_added_and_deleted_notes() {
    // 第 6 段「见脚注 2。」的 NOTEREF 指着脚注 3（自定义标记的不占号，显示「2」）
    let doc = open(&samples::build_notes());
    let out = run(
        &doc,
        json!([{"op": "add", "para": 2, "starts_with": "第一段", "after": "第一段正文", "text": "插在最前面"}]),
    );
    let new = ok(&out);
    assert_eq!(read(&new).paras[5].plain, "见脚注 3。");
    assert_eq!(out.fields.len(), 1, "{:?}", out.fields);
    assert!(
        !out.warnings.iter().any(|w| w.contains("F9")),
        "{:?}",
        out.warnings
    );
    // 删了前面的一条，号往前补
    let out = run(&doc, json!([{"op": "delete", "note": 1}]));
    let new = ok(&out);
    assert_eq!(read(&new).paras[5].plain, "见脚注 1。");
    // 删了它指着的那条：提醒
    let out = run(&doc, json!([{"op": "delete", "note": 3}]));
    let new = ok(&out);
    assert!(
        out.warnings.iter().any(|w| w.contains("NOTEREF")),
        "{:?}",
        out.warnings
    );
    // 指着的脚注没了，重算算不出，留着原来的字（提醒里说了 Word 更新后会显示错误）
    assert_eq!(read(&new).paras[5].plain, "见脚注 2。");
    // 只改字：号没变，不重算
    let out = run(&doc, json!([{"op": "edit", "note": 1, "text": "改了字"}]));
    ok(&out);
    assert!(out.fields.is_empty());
}

#[test]
fn nothing_done_reports_the_first_kind() {
    let doc = open(&samples::build_notes());
    let out = run(&doc, json!([{"op": "edit", "note": 9, "text": "x"}]));
    assert!(out.bytes.is_empty());
    assert_eq!(out.rejected[0].kind, "bad_range");
}

#[test]
fn bad_args_are_caught_before_opening() {
    for v in [
        json!([]),
        json!([{"op": "add", "para": 2, "text": "x"}]),
        json!([{"op": "add", "para": 2, "starts_with": "", "text": "  "}]),
        json!([{"op": "add", "para": 2, "starts_with": "", "text": "x", "after": "a", "before": "b"}]),
        json!([{"op": "edit", "text": "x"}]),
        json!([{"op": "delete", "note": 1, "para": 2}]),
        json!([{"op": "edit", "note": 1, "text": "坏\u{1}字"}]),
    ] {
        assert!(notes::check(&ops(v.clone())).is_err(), "{v}");
    }
}

#[test]
fn the_tool_previews_with_check_only() {
    let dir = std::env::temp_dir().join(format!("engine-word-notes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("notes.docx");
    std::fs::write(&file, samples::build_notes().write().unwrap()).unwrap();
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    let out = engine_word::tools::call(
        "word_note",
        &json!({
            "file": file.to_str().unwrap(),
            "ops": [{"op": "add", "para": 2, "starts_with": "第一段", "after": "正文", "text": "预览的脚注"}],
            "check_only": true
        }),
        &host.ctx(&cancel),
    )
    .unwrap();
    assert!(
        out.text.starts_with("只预览「notes.docx」，没交文件："),
        "{}",
        out.text
    );
    assert!(out.attachments.is_empty());
    assert_eq!(out.data["check_only"], true);
    assert_eq!(out.data["changed"][0]["note"], 1);
    // 逐段对照里有新脚注
    let items = out.data["items"].as_array().unwrap();
    assert!(
        items
            .iter()
            .any(|i| i["kind"] == "added"
                && i["after"].as_str().unwrap_or("").contains("预览的脚注")),
        "{items:?}"
    );
    std::fs::remove_dir_all(&dir).ok();
}
