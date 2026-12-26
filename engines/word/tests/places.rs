//! 正文以外的地方也能改（`docs/design.md` §12.1「几个容器一起改」）：脚注、尾注、页眉页脚、文本框里的表格、引用、图片，题注和批注的位置限制。样本是 `samples::build_places`。
#![cfg(feature = "samples")]

mod common;

use engine_core::Cancel;
use engine_word::Document;
use engine_word::comments::{self, CommentApplied, CommentOp, Stamp};
use engine_word::edit::{self, Edit};
use engine_word::images::{self, ImageApplied, ImageOp};
use engine_word::package::Package;
use engine_word::read::ReadOptions;
use engine_word::refs::{self, RefApplied, RefOp};
use engine_word::samples::{self, build_places};
use engine_word::table_edit::{self, TableApplied, TableOp};
use serde_json::{Value, json};

fn both() -> Vec<(bool, Document)> {
    [false, true]
        .map(|odd| (odd, open(&build_places(odd))))
        .into()
}

fn open(pkg: &Package) -> Document {
    Document::open(&pkg.write().unwrap()).unwrap()
}

fn part(odd: bool, usual: &str) -> String {
    if !odd {
        return usual.to_string();
    }
    match usual {
        "word/document.xml" => "word/body/story.xml",
        "word/footnotes.xml" => "word/body/notes/foot.xml",
        "word/endnotes.xml" => "word/body/notes/end.xml",
        "word/header1.xml" => "word/tops/one.xml",
        "word/footer1.xml" => "word/tops/two.xml",
        "word/comments.xml" => "word/talk/said.xml",
        x => x,
    }
    .to_string()
}

/// 变了的部件（按名字）
fn diff(a: &Document, b: &[u8]) -> Vec<String> {
    let b = Package::read(b).unwrap();
    let a = a.package();
    let mut out: Vec<String> = a
        .names()
        .into_iter()
        .chain(b.names())
        .filter(|n| a.get(n) != b.get(n))
        .map(String::from)
        .collect();
    out.sort();
    out.dedup();
    out
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

fn tables(doc: &Document, ops: Value) -> TableApplied {
    let ops: Vec<TableOp> = serde_json::from_value(ops).unwrap();
    table_edit::apply(doc, &ops, &Cancel::new()).unwrap()
}

fn pictures(doc: &Document, ops: Value) -> ImageApplied {
    let ops: Vec<ImageOp> = serde_json::from_value(ops).unwrap();
    let media = samples::sample_images()
        .into_iter()
        .map(|(n, b)| (n.to_string(), b))
        .collect();
    images::apply(doc, &ops, &media).unwrap()
}

fn talk(doc: &Document, ops: Value) -> CommentApplied {
    let ops: Vec<CommentOp> = serde_json::from_value(ops).unwrap();
    comments::apply(doc, &ops, &Stamp::now("甲")).unwrap()
}

fn link_up(doc: &Document, ops: Value) -> RefApplied {
    let ops: Vec<RefOp> = serde_json::from_value(ops).unwrap();
    refs::apply(doc, &ops, &Cancel::new()).unwrap()
}

/// 各处的字：（位置，字）
fn words(doc: &Document) -> Vec<(String, String)> {
    let r = doc.read(&ReadOptions::ALL).unwrap();
    r.paras
        .iter()
        .chain(&r.notes)
        .chain(&r.headers)
        .map(|p| (p.label.clone(), p.plain.clone()))
        .collect()
}

#[test]
fn header_edit_falls_back_to_the_section_before() {
    for (_, doc) in both() {
        let edits: Vec<Edit> = serde_json::from_value(json!([
            {"in": "header", "section": 2, "para": 1, "starts_with": "页眉", "text": "新页眉"}
        ]))
        .unwrap();
        let out = edit::apply(&doc, &edits).unwrap();
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        let new = Document::open(&out.bytes).unwrap();
        assert_eq!(
            new.read(&ReadOptions::ALL).unwrap().headers[0].plain,
            "新页眉"
        );
    }
}

#[test]
fn cells_in_notes_headers_and_boxes() {
    for (odd, doc) in both() {
        let old = words(&doc);
        let out = tables(
            &doc,
            json!([
                {"op": "set_cells", "table": 4, "cells": [{"row": 1, "col": 1, "text": "戊改"}]},
                {"op": "insert_rows", "table": 5, "after_row": 1, "rows": [["新", "行"]]},
                {"op": "insert_rows", "table": 2, "after_row": 1, "rows": [["子", "丑"]]},
                {"op": "set_cells", "table": 1, "cells": [{"row": 1, "col": 1, "text": "甲改"}]}
            ]),
        );
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        assert_eq!(
            sorted(out.parts.clone()),
            sorted(vec![
                part(odd, "word/document.xml"),
                part(odd, "word/footnotes.xml"),
                part(odd, "word/header1.xml")
            ])
        );
        assert_eq!(diff(&doc, &out.bytes), sorted(out.parts.clone()));
        let new = Document::open(&out.bytes).unwrap();
        let got = words(&new);
        // 正文多了两段（文本框的正本、副本各两格）
        assert_eq!(
            new.read(&ReadOptions::ALL).unwrap().total,
            doc.read(&ReadOptions::ALL).unwrap().total + 4
        );
        for (l, t) in &old {
            if ["甲", "戊"].contains(&t.as_str()) {
                continue;
            }
            assert!(got.iter().any(|(_, x)| x == t), "{l} {t} 不见了");
        }
        assert!(got.iter().any(|(_, t)| t == "戊改"));
        assert_eq!(
            got.iter().filter(|(_, t)| t == "子").count(),
            2,
            "正副本都有"
        );
        assert_eq!(out.shifts.len(), 4);
        assert_eq!(out.container_shifts.len(), 2, "页眉多两段");
        // 编号：原来的表格 5 还是 5
        let mut nums: Vec<(usize, Option<usize>)> =
            out.tables.iter().map(|s| (s.table, s.was)).collect();
        nums.sort();
        assert_eq!(
            nums,
            [(1, Some(1)), (2, Some(2)), (4, Some(4)), (5, Some(5))]
        );
        let label = |op: usize| {
            out.changed
                .iter()
                .find(|c| c.op == op)
                .map(|c| c.label.clone())
                .unwrap()
        };
        assert!(label(0).starts_with("脚注 2：表格 4"), "{}", label(0));
        assert!(label(1).contains("页眉：表格 5"), "{}", label(1));
        assert!(
            out.warnings.iter().any(|w| w.contains("第 1、2 节共用")),
            "{:?}",
            out.warnings
        );
    }
}

#[test]
fn new_tables_go_into_every_place() {
    for (_, doc) in both() {
        let row = json!([["一", "二"]]);
        let out = tables(
            &doc,
            json!([
                {"op": "create", "in": "footnote", "note": 1, "para": 2, "starts_with": "第一条的", "rows": row},
                {"op": "create", "in": "endnote", "note": 1, "para": 1, "starts_with": "", "rows": row},
                {"op": "create", "in": "header", "section": 2, "para": 1, "starts_with": "页眉", "rows": row},
                {"op": "create", "para": 18, "starts_with": "另一个框", "rows": row},
                {"op": "create", "para": 23, "starts_with": "结尾", "rows": row, "caption": "最后的表"}
            ]),
        );
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        let new = Document::open(&out.bytes).unwrap();
        let w = words(&new);
        let has = |label: &str, t: &str| w.iter().any(|(l, x)| l.starts_with(label) && x == t);
        assert!(has("第 5 段", "表 1 正文的表"));
        assert!(w.iter().any(|(_, t)| t == "表 2 最后的表"));
        assert!(w.iter().any(|(_, t)| t == "如表 1所示。"));
        // 新表格的编号在新文件里对得上
        let list = engine_word::table_edit::apply(
            &new,
            &serde_json::from_value::<Vec<TableOp>>(json!(
                out.changed
                    .iter()
                    .map(|c| json!({"op": "delete", "table": c.table, "was": "一"}))
                    .collect::<Vec<_>>()
            ))
            .unwrap(),
            &Cancel::new(),
        )
        .unwrap();
        assert!(list.rejected.is_empty(), "{:?}", list.rejected);
        let back = Document::open(&list.bytes).unwrap();
        let texts = |d: &Document| -> Vec<String> {
            words(d)
                .into_iter()
                .map(|x| x.1)
                .filter(|t| !t.is_empty())
                .collect()
        };
        assert_eq!(texts(&back), texts(&doc));
    }
}

#[test]
fn table_width_follows_the_place() {
    let (_, doc) = both().remove(0);
    let grid = |part: &str, bytes: &[u8], cell: &str| -> i64 {
        let x = common::part(bytes, part);
        let at = x.find(cell).unwrap();
        let g = x[..at].rfind("<w:tblGrid>").unwrap();
        let g = &x[g..x[g..].find("</w:tblGrid>").unwrap() + g];
        g.split("w:w=\"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap().parse::<i64>().unwrap())
            .sum()
    };
    let make = |op: Value| {
        let mut o = op;
        o["op"] = json!("create");
        o["rows"] = json!([["宽一", "宽二"]]);
        let out = tables(&doc, json!([o]));
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        out.bytes
    };
    // 第一节版心 11906 - 2880
    let b = make(json!({"in": "footnote", "note": 1, "para": 1, "starts_with": ""}));
    assert!((grid("word/footnotes.xml", &b, "宽一") - 9026).abs() <= 2);
    // 框宽 2160000 EMU，减两边各 91440
    let b = make(json!({"para": 18, "starts_with": "另一个框"}));
    assert!((grid("word/document.xml", &b, "宽一") - (2_160_000 - 2 * 91_440) / 635).abs() <= 2);
}

#[test]
fn pictures_go_into_every_place() {
    for (odd, doc) in both() {
        let out = pictures(
            &doc,
            json!([
                {"op": "insert", "in": "header", "para": 1, "starts_with": "页眉", "src": "wide.png"},
                {"op": "insert", "in": "footnote", "note": 2, "para": 4, "starts_with": "第二条", "src": "tall-300dpi.png"},
                {"op": "insert", "para": 12, "starts_with": "框里最后", "src": "wide.png", "caption": "框里的图"},
                {"op": "insert", "para": 20, "starts_with": "有修订", "src": "wide.png"},
                {"op": "replace", "image": 1, "src": "wide.png"},
            ]),
        );
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        let new = Document::open(&out.bytes).unwrap();
        let list = images::list(&new).unwrap().images;
        // 正文两张、脚注一张、页眉两张（新插的在前）
        assert_eq!(list.len(), 5);
        for c in &out.changed {
            let i = list.iter().find(|i| i.index == c.index).unwrap();
            assert_eq!(i.caption, c.caption, "{}", c.label);
            if c.what == "insert" {
                assert!(
                    c.label.contains(&format!("插了图片 {}（", c.index)),
                    "{}",
                    c.label
                );
            }
        }
        let index = |op: usize| out.changed.iter().find(|c| c.op == op).unwrap().index;
        assert_eq!([0, 1, 2, 3, 4].map(index), [4, 3, 1, 2, 5]);
        assert!(out.changed[1].caption.is_none());
        assert_eq!(out.changed[2].caption.as_deref(), Some("图 1 框里的图"));
        // 图的关系在自己部件里
        let rels = common::part(
            &out.bytes,
            if odd {
                "word/body/notes/_rels/foot.xml.rels"
            } else {
                "word/_rels/footnotes.xml.rels"
            },
        );
        assert_eq!(rels.matches("/image\"").count(), 1);
        assert!(!rels.contains("engineLent"));
        // 有修订的段原样
        let main = common::part(&out.bytes, &part(odd, "word/document.xml"));
        assert_eq!(main.matches("<w:ins ").count(), 1);
    }
}

#[test]
fn pictures_stay_out_of_paragraphs_about_to_merge() {
    let pkg = build_places(false);
    let x = pkg.get_str("word/document.xml").unwrap();
    for mark in [
        r#"<w:del w:id="91" w:author="甲"/>"#,
        r#"<w:ins w:id="91" w:author="甲"/>"#,
    ] {
        let mut pkg = pkg.clone();
        let bad = x.replace(
            r#"<w:p><w:r><w:t xml:space="preserve">有修订的段"#,
            &format!(
                r#"<w:p><w:pPr><w:rPr>{mark}</w:rPr></w:pPr><w:r><w:t xml:space="preserve">有修订的段"#
            ),
        );
        assert_ne!(bad, x);
        pkg.set("word/document.xml", bad.into_bytes());
        let out = pictures(
            &open(&pkg),
            json!([{"op": "insert", "para": 20, "starts_with": "有修订", "src": "wide.png"}]),
        );
        assert_eq!(out.rejected.len(), 1);
        assert_eq!(out.rejected[0].kind, "not_editable");
    }
}

#[test]
fn comments_only_in_body() {
    for (odd, doc) in both() {
        let out = talk(
            &doc,
            json!([
                {"op":"add","para":9,"starts_with":"框里","text":"批三"},
                {"op":"reply","comment":2,"text":"回一"},
                {"op":"resolve","comment":2},
                {"op":"add","para":6,"starts_with":"甲","text":"格子"},
                {"op":"reply","comment":1,"text":"回复正文"}
            ]),
        );
        assert_eq!(out.rejected.len(), 2, "{:?}", out.rejected);
        for (k, r) in out.rejected.iter().enumerate() {
            assert_eq!((r.op, r.kind), (k, "not_editable"));
            assert!(r.why.contains("会丢"), "{}", r.why);
        }
        assert_eq!(out.changed.len(), 3);
        let new = Document::open(&out.bytes).unwrap();
        assert_eq!(words(&new), words(&doc));
        let r = new.read(&ReadOptions::ALL).unwrap();
        assert_eq!(r.comments.len(), 4);
        assert!(r.comments.iter().any(|c| c.plain == "格子"));
        assert!(
            r.comments
                .iter()
                .any(|c| c.plain == "回复正文" && c.reply_to.is_some())
        );
        assert!(
            r.comments
                .iter()
                .any(|c| c.plain == "脚注的批注" && c.resolved)
        );
        // 新部件挂在正文的关系上，脚注的关系没变
        let main_rels = if odd {
            "word/body/_rels/story.xml.rels"
        } else {
            "word/_rels/document.xml.rels"
        };
        let foot_rels = if odd {
            "word/body/notes/_rels/foot.xml.rels"
        } else {
            "word/_rels/footnotes.xml.rels"
        };
        assert!(common::part(&out.bytes, main_rels).contains("commentsExtended"));
        assert_eq!(
            common::part(&out.bytes, foot_rels),
            common::doc_part(&doc, foot_rels)
        );
    }
}

#[test]
fn one_bad_comment_stops_the_batch() {
    let bytes = build_places(false).write().unwrap();
    for place in ["footnote", "endnote", "header", "footer"] {
        let e = common::call_docx(
            "word_comment",
            json!({"file": "a.docx", "ops": [
                {"op":"add","para":1,"starts_with":"第一章","text":"好的"},
                {"op": "add", "in": place, "note": 1, "para": 1, "starts_with": "", "text": "没有"}
            ]}),
            &bytes,
        )
        .unwrap_err();
        assert_eq!(e.kind, "not_editable");
        assert!(e.message.contains("整批未应用"), "{}", e.message);
    }
}

/// 「位置」→ 字
fn at(doc: &Document, label: &str) -> String {
    let all = words(doc);
    let hit = all.iter().find(|w| w.0 == label);
    hit.unwrap_or_else(|| panic!("没有{label}：{all:?}"))
        .1
        .clone()
}

#[test]
fn references_cross_containers() {
    for (odd, doc) in both() {
        let out = link_up(
            &doc,
            json!([
                // 脚注 → 正文的题注（已有书签）
                {"op": "add_cross_ref", "in": "footnote", "note": 1, "para": 2, "starts_with": "第一条的", "to": {"caption": "表 1"}},
                // 页眉 → 正文的脚注
                {"op": "add_cross_ref", "in": "header", "para": 1, "starts_with": "页眉", "to": {"note": 2}},
                // 正文 → 这一批在脚注里加的书签
                {"op": "add_cross_ref", "para": 23, "starts_with": "结尾", "after": "结尾", "to": {"bookmark": "mine"}},
                {"op": "add_bookmark", "in": "footnote", "note": 2, "para": 1, "starts_with": "", "bookmark": "mine", "quote": "第二条"},
                // 文本框 → 正文的题注；尾注 → 正文题注的页码
                {"op": "add_cross_ref", "para": 9, "starts_with": "框里", "to": {"caption": 5}, "show": "number"},
                {"op": "add_cross_ref", "in": "endnote", "note": 1, "para": 1, "starts_with": "", "to": {"caption": "表 1"}, "show": "page"}
            ]),
        );
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        let shown: Vec<_> = out.changed.iter().map(|c| c.shown.as_deref()).collect();
        assert_eq!(
            shown,
            [
                Some("表 1"),
                Some("2"),
                Some("第二条"),
                None,
                Some("1"),
                Some("?")
            ]
        );
        assert!(
            out.changed[0]
                .label
                .starts_with("脚注 1：在第 2 段末尾插了交叉引用，指向「表 1」（第 5 段）"),
            "{}",
            out.changed[0].label
        );
        assert!(out.warnings.iter().any(|w| w.contains("word_update")));
        let new = Document::open(&out.bytes).unwrap();
        assert_eq!(at(&new, "脚注 1 第 2 段"), "第一条的第二段。表 1");
        assert_eq!(at(&new, "第 23 段"), "结尾第二条的一段。");
        // 已有的书签照用
        assert!(
            common::part(&out.bytes, &part(odd, "word/footnotes.xml")).contains("REF _Ref500 ")
        );
        // 文本框的副本一起改
        assert_eq!(
            common::part(&out.bytes, &part(odd, "word/document.xml"))
                .matches("框里第一段")
                .count(),
            2
        );
        let r = new.read(&ReadOptions::ALL).unwrap();
        assert_eq!(r.paras[8].plain, "框里第一段1");
        assert_eq!(r.paras[12].plain, "框里第一段1");
    }
}

#[test]
fn captions_and_links_in_notes_and_boxes() {
    for (odd, doc) in both() {
        let out = link_up(
            &doc,
            json!([
                {"op": "add_caption", "table": 2, "title": "框里的表"},
                {"op": "add_cross_ref", "para": 23, "starts_with": "结尾", "to": {"caption": "表 2"}},
                {"op": "add_link", "in": "footnote", "note": 1, "para": 1, "starts_with": "", "quote": "脚注", "url": "https://example.org/a"},
                {"op": "add_link", "in": "endnote", "note": 1, "para": 1, "starts_with": "", "quote": "尾注", "bookmark": "_Ref500"},
                {"op": "edit_link", "link": 1, "url": "https://example.org/b"}
            ]),
        );
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        assert_eq!(out.changed[1].shown.as_deref(), Some("表 2"));
        let new = Document::open(&out.bytes).unwrap();
        let all = words(&new);
        let caps: Vec<&str> = all
            .iter()
            .map(|w| w.1.as_str())
            .filter(|w| w.starts_with('表'))
            .collect();
        assert_eq!(caps, ["表 1 正文的表", "表 2 框里的表", "表 2 框里的表"]);
        assert_eq!(at(&new, "第 24 段"), "如表 1所示。");
        assert!(out.container_shifts.is_empty());
        let foot = common::part(
            &out.bytes,
            if odd {
                "word/body/notes/_rels/foot.xml.rels"
            } else {
                "word/_rels/footnotes.xml.rels"
            },
        );
        assert!(
            foot.contains("https://example.org/a") && foot.contains("https://example.org/b"),
            "{foot}"
        );
        let main = common::part(
            &out.bytes,
            if odd {
                "word/body/_rels/story.xml.rels"
            } else {
                "word/_rels/document.xml.rels"
            },
        );
        assert!(!main.contains("example.org"), "{main}");
    }
}

#[test]
fn captions_need_body_or_box() {
    let doc = open(&build_places(false));
    let refs = link_up(
        &doc,
        json!([
            {"op":"add_caption","image":1,"title":"页眉图"},
            {"op":"add_caption","table":4,"title":"脚注表"},
            {"op":"add_caption","table":5,"title":"页眉表"}
        ]),
    );
    let table = tables(
        &doc,
        json!([{"op":"create","in":"endnote","note":1,"para":1,"starts_with":"","rows":[["甲","乙"]],"caption":"尾注表"}]),
    );
    let image = pictures(
        &doc,
        json!([{"op":"insert","in":"footer","para":1,"starts_with":"页脚","src":"wide.png","caption":"页脚图"}]),
    );
    assert_eq!(refs.rejected.len(), 3);
    assert_eq!(table.rejected.len(), 1);
    assert_eq!(image.rejected.len(), 1);
    for r in refs
        .rejected
        .iter()
        .chain(&table.rejected)
        .chain(&image.rejected)
    {
        assert_eq!(r.kind, "not_editable");
        assert!(r.why.contains("word_edit"));
    }
}

#[test]
fn a_failed_reference_leaves_no_bookmark() {
    let doc = open(&build_places(false));
    let out = link_up(
        &doc,
        json!([
            {"op": "add_cross_ref", "in": "footnote", "note": 1, "para": 2, "starts_with": "第一条的", "after": "没有这几个字", "to": {"note": 2}},
            {"op": "add_bookmark", "in": "endnote", "note": 1, "para": 1, "starts_with": "", "bookmark": "kept"}
        ]),
    );
    assert_eq!(out.rejected.len(), 1);
    assert_eq!(out.changed.len(), 1);
    assert_eq!(diff(&doc, &out.bytes), ["word/endnotes.xml"]);
}

#[test]
fn deleting_a_target_names_who_points_at_it() {
    let doc = open(&build_places(false));
    let first = link_up(
        &doc,
        json!([{"op": "add_cross_ref", "in": "footnote", "note": 1, "para": 2, "starts_with": "第一条的", "to": {"caption": "表 1"}}]),
    );
    let doc = Document::open(&first.bytes).unwrap();
    let out = link_up(
        &doc,
        json!([{"op": "delete_bookmark", "bookmark": "_Ref500"}]),
    );
    assert!(
        out.warnings
            .iter()
            .any(|w| w.contains("第 22 段、脚注 1 第 2 段的交叉引用")),
        "{:?}",
        out.warnings
    );
    let ops: Vec<RefOp> = serde_json::from_value(json!([
        {"op": "delete_bookmark", "bookmark": "_Ref500"},
        {"op": "add_cross_ref", "in": "endnote", "note": 1, "para": 1, "starts_with": "", "to": {"bookmark": "_Ref500"}}
    ]))
    .unwrap();
    let e = refs::apply(&doc, &ops, &Cancel::new()).unwrap_err();
    assert_eq!(e.kind(), "bad_range", "{e}");
}

fn tool(name: &str, mut args: Value, doc: &Document) -> engine_core::call::Output {
    args["file"] = json!("a.docx");
    let bytes = doc.package().write().unwrap();
    common::call_docx(name, args, &bytes).unwrap_or_else(|e| panic!("{name}：{}", e.message))
}

#[test]
fn outline_and_read_say_where_things_are() {
    let doc = open(&build_places(false));
    let out = tool("word_outline", json!({}), &doc);
    for line in [
        "表格 4：脚注 2 第 2 段起，1 行 2 列",
        "表格 5：第 1 节页眉 第 3 段起",
        "超链接 1：脚注 2 第 1 段「官网」",
    ] {
        assert!(out.text.contains(line), "没有「{line}」：{}", out.text);
    }
    let t = &out.data["tables"][3];
    assert_eq!(t["index"], 4);
    assert_eq!(t["section"], 1);
    assert_eq!(t["container"], json!({"in": "footnote", "id": 3}));
    assert_eq!(out.data["links"][0]["container"]["in"], "footnote");
    assert_eq!(
        out.data["tables"][0].get("container"),
        None,
        "正文的和以前一样"
    );

    let out = tool("word_read", json!({}), &doc);
    assert!(
        out.text.contains("林青，批在脚注 1 第 1 段「第一条」"),
        "{}",
        out.text
    );
    assert!(out.text.contains("表格 4 第 1 行第 2 格"), "{}", out.text);
    let c = &out.data["comments"][1];
    assert_eq!(
        c["anchor"],
        json!({"in": "footnote", "id": 2, "para": 1}),
        "{c}"
    );
    let cell = out.data["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["plain"] == "己")
        .unwrap();
    assert_eq!(cell["cell"], json!({"table": 4, "row": 1, "col": 2}));
}

/// 每条对照：（op，index，跟着变的，位置）
fn items(out: &engine_core::call::Output) -> Vec<(String, u64, bool, String)> {
    out.data["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            (
                i["op"].as_str().unwrap().to_string(),
                i["index"].as_u64().unwrap(),
                i["follow"].as_bool().unwrap_or(false),
                i["label"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn row(op: &str, index: u64, label: &str) -> (String, u64, bool, String) {
    (op.into(), index, false, label.into())
}

#[test]
fn items_belong_to_the_op_in_that_container() {
    let doc = open(&build_places(false));
    // 几条脚注、页眉里段号一样，各归各的
    let out = tool(
        "word_ref",
        json!({"ops": [
            {"op": "add_link", "in": "footnote", "note": 1, "para": 1, "starts_with": "", "quote": "脚注", "url": "https://example.org/a"},
            {"op": "add_bookmark", "in": "footnote", "note": 2, "para": 1, "starts_with": "", "quote": "第二条", "bookmark": "mine"},
            {"op": "add_cross_ref", "in": "header", "para": 1, "starts_with": "页眉", "to": {"caption": "表 1"}},
            {"op": "add_bookmark", "para": 1, "starts_with": "第一章", "bookmark": "top"}
        ]}),
        &doc,
    );
    let got = items(&out);
    for want in [
        row("add_bookmark", 3, "第 1 段"),
        row("add_link", 0, "脚注 1 第 1 段"),
        row("add_bookmark", 1, "脚注 2 第 1 段"),
        row("add_cross_ref", 2, "第 1 节页眉 第 1 段"),
    ] {
        assert!(got.contains(&want), "没有 {want:?}：{got:?}");
    }
    assert_eq!(got.len(), 4, "{got:?}");

    let out = tool(
        "word_table",
        json!({"ops": [
            {"op": "set_cells", "table": 1, "cells": [{"row": 1, "col": 1, "text": "新甲"}]},
            {"op": "set_cells", "table": 4, "cells": [{"row": 1, "col": 1, "text": "新戊"}]},
            {"op": "insert_rows", "table": 5, "after_row": 1, "rows": [["一", "二"]]},
            {"op": "create", "in": "endnote", "note": 1, "para": 1, "starts_with": "", "head": ["头"]}
        ]}),
        &doc,
    );
    let got = items(&out);
    assert!(got.iter().all(|g| !g.2), "{got:?}");
    let of = |k: u64| -> Vec<&str> {
        got.iter()
            .filter(|g| g.1 == k)
            .map(|g| g.3.as_str())
            .collect()
    };
    assert_eq!(of(0), ["表格 1 第 1 行第 1 格（第 6 段）"]);
    assert_eq!(of(1), ["脚注 2 第 2 段"]);
    assert_eq!(of(2).len(), 2, "{got:?}");
    assert!(of(2).iter().all(|l| l.contains("页眉")), "{got:?}");
    assert!(
        !of(3).is_empty() && of(3).iter().all(|l| l.contains("尾注")),
        "{got:?}"
    );

    let out = tool(
        "word_comment",
        json!({"author": "甲", "ops": [
            {"op": "add", "para": 1, "starts_with": "第一章", "text": "正文"},
            {"op": "delete", "comment": 2}
        ]}),
        &doc,
    );
    let got = items(&out);
    for (label, op, k) in [("第 1 段", "add", 0), ("脚注 1 第 1 段", "delete", 1)] {
        assert!(
            got.iter().any(|g| g.0 == op && g.1 == k && g.3 == label),
            "没有{label}：{got:?}"
        );
    }
    assert!(got.iter().all(|g| !g.2), "{got:?}");
}

#[test]
fn a_reference_lost_in_a_footnote_is_named() {
    let doc = open(&build_places(false));
    let first = link_up(
        &doc,
        json!([{"op": "add_cross_ref", "in": "footnote", "note": 1, "para": 2, "starts_with": "第一条的", "to": {"caption": "表 1"}}]),
    );
    let doc = Document::open(&first.bytes).unwrap();
    // 删整张表连表题：书签跟着没
    let out = tool(
        "word_table",
        json!({"ops": [{"op": "delete", "table": 1, "was": "表 1"}]}),
        &doc,
    );
    assert!(
        out.text.contains("脚注 1 第 2 段"),
        "提醒里没有脚注：{}",
        out.text
    );
}

#[test]
fn header_math_ref() {
    for (odd, doc) in both() {
        let first = doc.read(&ReadOptions::ALL).unwrap().paras[0].plain.clone();
        let op = engine_word::math::edit::MathOp::display(1, &first, "x", Some("(3)"));
        let out = engine_word::math::edit::apply(&doc, &[op]).unwrap();
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        let d = engine_word::Document::open(&out.bytes).unwrap();
        let result = link_up(
            &d,
            json!([{"op":"add_cross_ref","in":"header","para":1,"starts_with":"页眉","to":{"math":1}}]),
        );
        assert!(result.rejected.is_empty(), "{:?}", result.rejected);
        let header = common::part(&result.bytes, &part(odd, "word/header1.xml"));
        assert!(header.contains(" REF ") && header.contains("(3)"));
    }
}

#[test]
fn a3_note_caption() {
    let mut pkg = build_places(false);
    let xml = pkg.get_str("word/footnotes.xml").unwrap().replace("第一条的第二段。",r#"表 </w:t></w:r><w:fldSimple w:instr=" SEQ 表 \r 2 "><w:r><w:t>2</w:t></w:r></w:fldSimple><w:r><w:t> 样本"#);
    pkg.set("word/footnotes.xml", xml.into_bytes());
    let out = link_up(
        &open(&pkg),
        json!([{"op":"add_cross_ref","para":1,"starts_with":"第一章","to":{"caption":"表 2","in":"footnote","note":1}}]),
    );
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    let xml = common::part(&out.bytes, "word/document.xml");
    assert!(xml.contains(" REF ") && xml.contains("表 2") && !xml.contains("NOTEREF"));
}

#[test]
fn a3_header_number() {
    let doc = open(&build_places(false));
    let op = engine_word::math::edit::MathOp::display(1, "第一章", "x", Some("(12)"));
    let out = engine_word::math::edit::apply(&doc, &[op]).unwrap();
    let mut pkg = Document::open(&out.bytes).unwrap().into_package();
    let xml = pkg.get_str("word/document.xml").unwrap().to_string();
    let start = xml.find("<m:d>").unwrap();
    let end = xml[start..].find("</m:d>").unwrap() + start + 6;
    for chunks in [
        &["(1", "2", ")"][..],
        &["（", "1", "2）"],
        &["1", "2"],
        &["(12", ")"],
        &["(", "12)"],
    ] {
        let runs: String = chunks
            .iter()
            .map(|s| format!("<m:r><m:t>{s}</m:t></m:r>"))
            .collect();
        pkg.set(
            "word/document.xml",
            format!("{}{}{}", &xml[..start], runs, &xml[end..]).into_bytes(),
        );
        let result = link_up(
            &open(&pkg),
            json!([{"op":"add_cross_ref","in":"header","para":1,"starts_with":"页眉","to":{"math":1},"show":"number"}]),
        );
        assert!(result.rejected.is_empty(), "{:?}", result.rejected);
        assert!(
            common::part(&result.bytes, "word/header1.xml").contains(">12<"),
            "{chunks:?}"
        );
    }
}
