//! 逐段对照的每一条对回请求里的哪一项（`src/origin.rs`）：每个有 ops 的写工具一批两三项，核对每条的 `op`、`index`、
//! `shared`；再把某一项（连和它 `shared` 在一起的）从请求里拿掉重放，结果正好少了标给它的那些条，这是确认卡片
//! 逐项去勾依赖的性质。

#![cfg(feature = "samples")]

use std::collections::BTreeSet;
use std::path::PathBuf;

use engine_core::call::Output;
use serde_json::{Value, json};

mod common;
use common::call;

/// 样本写进这个测试自己的临时目录；`refs` 是 `build_refs`，`v05-` 开头的是 v0.5 的样本
fn sample(name: &str) -> String {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _held = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("engine-word-origin-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path: PathBuf = dir.join(format!("{name}.docx"));
    if !path.exists() {
        let pkg = if name == "refs" {
            engine_word::samples::build_refs()
        } else {
            let bare = name.strip_prefix("v05-").unwrap();
            engine_word::samples::v05()
                .into_iter()
                .find(|(n, _)| *n == bare)
                .unwrap_or_else(|| panic!("没有样本 {name}"))
                .1
        };
        std::fs::write(&path, pkg.write().unwrap()).unwrap();
    }
    path.to_string_lossy().into_owned()
}

fn run(tool: &str, file: &str, mut args: Value) -> Output {
    args["file"] = json!(sample(file));
    args["check_only"] = json!(true);
    call(tool, args).unwrap_or_else(|e| panic!("{tool}: {e:?}"))
}

/// 一条的要点
#[derive(Debug, Clone, PartialEq, Eq)]
struct Got {
    op: String,
    index: u64,
    follow: bool,
    /// `shared` 的下标（没有是空）
    shared: Vec<u64>,
    kind: String,
    text: String,
}

fn got(out: &Output) -> Vec<Got> {
    out.data["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| Got {
            op: it["op"].as_str().unwrap().to_string(),
            index: it["index"].as_u64().unwrap(),
            follow: it["follow"].as_bool().unwrap_or(false),
            shared: it["shared"]
                .as_array()
                .map(|l| l.iter().map(|s| s["index"].as_u64().unwrap()).collect())
                .unwrap_or_default(),
            kind: it["kind"].as_str().unwrap().to_string(),
            text: it["after"]
                .as_str()
                .or(it["before"].as_str())
                .unwrap_or("")
                .to_string(),
        })
        .collect()
}

/// 字是 `text` 的那条（只一条）
fn one<'a>(list: &'a [Got], kind: &str, text: &str) -> &'a Got {
    let found: Vec<&Got> = list
        .iter()
        .filter(|g| g.kind == kind && g.text == text)
        .collect();
    assert_eq!(found.len(), 1, "{kind}「{text}」：{list:#?}");
    found[0]
}

/// 标给 (op, index) 一项、没有 shared、不是跟着变的
fn owned(g: &Got, op: &str, index: u64) {
    assert_eq!(
        (g.op.as_str(), g.index, g.follow, g.shared.as_slice()),
        (op, index, false, &[][..]),
        "{g:?}"
    );
}

/// 一条的「是哪一项」：shared 有就是它，没有就是 index
fn owners(g: &Got) -> BTreeSet<u64> {
    if g.shared.is_empty() {
        BTreeSet::from([g.index])
    } else {
        g.shared.iter().copied().collect()
    }
}

/// 一条比对用的样子（段号、行号会挪，不比）
fn look(g: &Got) -> (String, String) {
    (g.kind.clone(), g.text.clone())
}

/// 卡片去勾 `ops[k]`：连和它 shared 在一起的一起去（传递），从请求里拿掉、整批重放；结果的条（跟着变的不比）
/// 正好是原来那些里不属于去掉的项的
fn drop_and_replay(tool: &str, file: &str, key: &str, args: Value, k: u64) {
    let full = got(&run(tool, file, args.clone()));
    let mut gone = BTreeSet::from([k]);
    loop {
        let before = gone.len();
        for g in full.iter().filter(|g| !g.follow) {
            let o = owners(g);
            if !o.is_disjoint(&gone) {
                gone.extend(o);
            }
        }
        if gone.len() == before {
            break;
        }
    }
    let mut want: Vec<(String, String)> = full
        .iter()
        .filter(|g| !g.follow && owners(g).is_disjoint(&gone))
        .map(look)
        .collect();
    // 原来跟着变的（几项各加了批注、脚注的正文段这类），重放后可能只剩一项点着它、不再是跟着变的：不比
    let follows: BTreeSet<(String, String)> = full.iter().filter(|g| g.follow).map(look).collect();
    let list = args[key].as_array().unwrap();
    let kept: Vec<Value> = list
        .iter()
        .enumerate()
        .filter(|(i, _)| !gone.contains(&(*i as u64)))
        .map(|(_, v)| v.clone())
        .collect();
    let mut have: Vec<(String, String)> = if kept.is_empty() {
        Vec::new()
    } else {
        let mut a = args.clone();
        a[key] = json!(kept);
        got(&run(tool, file, a))
            .iter()
            .filter(|g| !g.follow)
            .map(look)
            .filter(|x| !follows.contains(x))
            .collect()
    };
    want.sort();
    have.sort();
    assert_eq!(have, want, "{tool} 去掉第 {k} 项（连带 {gone:?}）");
}

// ---------- word_table ----------

fn table_mixed() -> Value {
    json!({ "ops": [
        { "op": "delete_rows", "table": 3, "which": [1] },
        { "op": "insert_rows", "table": 2, "after_row": 2, "rows": [["a", "b"]] },
        { "op": "set_cells", "table": 2, "cells": [{ "row": 1, "col": 1, "text": "Z" }] },
    ] })
}

/// 同一张表上先加行再改格子（Pomelo 接卡片时发现的）：各认各的
fn table_same() -> Value {
    json!({ "ops": [
        { "op": "insert_rows", "table": 2, "after_row": 1, "rows": [["a", "b"]] },
        { "op": "set_cells", "table": 2, "cells": [{ "row": 2, "col": 2, "text": "X" }] },
    ] })
}

#[test]
fn table_items_name_each_op_on_the_same_table() {
    let g = got(&run("word_table", "v05-tables", table_same()));
    assert_eq!(g.len(), 3, "{g:#?}");
    owned(one(&g, "added", "a"), "insert_rows", 0);
    owned(one(&g, "added", "b"), "insert_rows", 0);
    owned(one(&g, "changed", "X"), "set_cells", 1);

    let g = got(&run("word_table", "v05-tables", table_mixed()));
    assert_eq!(g.len(), 5, "{g:#?}");
    owned(one(&g, "changed", "**Z**"), "set_cells", 2);
    owned(one(&g, "added", "a"), "insert_rows", 1);
    owned(one(&g, "added", "b"), "insert_rows", 1);
    for x in g.iter().filter(|x| x.kind == "deleted") {
        owned(x, "delete_rows", 0);
    }
}

/// 加的行紧挨着改了字数的格子：新段分不清是谁加的，标几项共有
#[test]
fn table_items_next_to_each_other_are_shared() {
    let args = json!({ "ops": [
        { "op": "insert_rows", "table": 2, "after_row": 2, "rows": [["a", "b"]] },
        { "op": "set_cells", "table": 2, "cells": [{ "row": 2, "col": 2, "text": "Y\nZ" }] },
    ] });
    let g = got(&run("word_table", "v05-tables", args.clone()));
    for x in g.iter().filter(|x| x.kind == "added") {
        assert_eq!((x.op.as_str(), x.index), ("insert_rows", 0), "{x:?}");
        assert_eq!(x.shared, [0, 1], "{x:?}");
    }
    owned(one(&g, "deleted", "一"), "set_cells", 1);
    drop_and_replay("word_table", "v05-tables", "ops", args, 1);
}

#[test]
fn table_dropping_an_op_drops_exactly_its_items() {
    for k in 0..2 {
        drop_and_replay("word_table", "v05-tables", "ops", table_same(), k);
    }
    for k in 0..3 {
        drop_and_replay("word_table", "v05-tables", "ops", table_mixed(), k);
    }
}

// ---------- word_edit ----------

fn edit_three() -> Value {
    json!({ "edits": [
        { "para": 15, "starts_with": "这里", "text": "这里有新结论，后面还有字。" },
        { "in": "footnote", "note": 1, "para": 1, "starts_with": "第一条", "text": "第一条改了。" },
        { "para": 25, "starts_with": "结尾", "text": "结尾。" },
    ] })
}

#[test]
fn edit_items_name_each_edit() {
    let g = got(&run("word_edit", "refs", edit_three()));
    assert_eq!(g.len(), 3, "{g:#?}");
    // 改脚注的字不算改了引用它的正文段（第 16 段）
    owned(one(&g, "changed", "这里有新结论，后面还有字。"), "edit", 0);
    owned(one(&g, "changed", "第一条改了。"), "edit", 1);
    owned(one(&g, "changed", "结尾。"), "edit", 2);
    // 同一段给两处：第二处没做（rejected），条目只属于第一处
    let out = run(
        "word_edit",
        "refs",
        json!({ "edits": [
            { "para": 2, "starts_with": "正文", "text": "本文" },
            { "para": 2, "starts_with": "正文", "text": "网站" },
        ] }),
    );
    assert_eq!(out.data["rejected"][0]["edit"], 1);
    owned(one(&got(&out), "changed", "本文"), "edit", 0);
}

#[test]
fn edit_dropping_an_edit_drops_exactly_its_items() {
    for k in 0..3 {
        drop_and_replay("word_edit", "refs", "edits", edit_three(), k);
    }
}

// ---------- word_comment ----------

fn comment_five() -> Value {
    json!({ "ops": [
        { "op": "add", "para": 2, "starts_with": "这项", "text": "新1" },
        { "op": "add", "para": 2, "starts_with": "这项", "text": "新2" },
        { "op": "reply", "comment": 1, "text": "好" },
        { "op": "reply", "comment": 2, "text": "好2" },
        { "op": "delete", "comment": 3 },
    ] })
}

/// 同一段两条新批注、同一串里两条回复和删一条回复：批注各认各的；正文段只多了、少了批注标记，跟着第一项
#[test]
fn comment_items_name_each_op_in_the_same_paragraph() {
    let g = got(&run("word_comment", "v05-comments", comment_five()));
    owned(one(&g, "added", "新1"), "add", 0);
    owned(one(&g, "added", "新2"), "add", 1);
    owned(one(&g, "added", "好"), "reply", 2);
    owned(one(&g, "added", "好2"), "reply", 3);
    owned(one(&g, "deleted", "我也同意。"), "delete", 4);
    let body = one(&g, "changed", "这项已解决。");
    assert!(body.follow && body.shared.is_empty(), "{body:?}");
    assert_eq!((body.op.as_str(), body.index), ("add", 0), "{body:?}");
    let body = one(&g, "changed", "请检查这几个字是否清楚。");
    assert!(body.follow && body.shared.is_empty(), "{body:?}");
}

#[test]
fn comment_dropping_an_op_drops_exactly_its_items() {
    for k in 0..5 {
        drop_and_replay("word_comment", "v05-comments", "ops", comment_five(), k);
    }
}

// ---------- 别的写工具 ----------

#[test]
fn note_items_name_each_op() {
    let args = json!({ "ops": [
        { "op": "add", "para": 15, "starts_with": "这里", "after": "关键结论", "text": "甲注" },
        { "op": "add", "para": 15, "starts_with": "这里", "after": "后面", "text": "乙注" },
        { "op": "edit", "note": 1, "text": "第一条改了" },
    ] });
    let g = got(&run("word_note", "refs", args.clone()));
    owned(one(&g, "added", " 甲注"), "add", 0);
    owned(one(&g, "added", " 乙注"), "add", 1);
    owned(one(&g, "changed", " 第一条改了"), "edit", 2);
    assert!(one(&g, "changed", "这里有关键结论，后面还有字。").follow);
    for k in 0..3 {
        drop_and_replay("word_note", "refs", "ops", args.clone(), k);
    }
}

#[test]
fn image_items_name_each_op() {
    let args = json!({ "ops": [
        { "op": "delete", "image": 1 },
        { "op": "delete", "image": 2 },
        { "op": "insert", "para": 3, "starts_with": "图3", "src": "samples/images/wide.png" },
    ] });
    let g = got(&run("word_image", "v05-images", args));
    // 下一段「图2：」带图片，不是图 1 的图题：两处删图各是各的
    owned(one(&g, "changed", "图1："), "delete", 0);
    owned(one(&g, "changed", "图2："), "delete", 1);
    owned(one(&g, "added", ""), "insert", 2);
}

#[test]
fn math_items_name_each_op() {
    let args = json!({ "ops": [
        { "op": "replace", "math": 2, "was": "\\mathrm", "latex": "\\mathrm{B}" },
        { "op": "delete", "math": 4, "was": "\\mathbb" },
        { "op": "insert", "para": 6, "starts_with": "script", "latex": "y", "display": false, "after": "script" },
    ] });
    let g = got(&run("word_math_edit", "v05-math", args));
    owned(one(&g, "changed", "roman：$\\mathrm{B}$。"), "replace", 0);
    owned(one(&g, "changed", "blackboard：。"), "delete", 1);
    owned(
        one(&g, "changed", "script$y$：$\\mathcal{F}$。"),
        "insert",
        2,
    );
}

#[test]
fn ref_items_name_each_op() {
    let args = json!({ "ops": [
        { "op": "add_caption", "table": 2, "title": "另一张", "position": "below" },
        { "op": "add_caption", "image": 3, "title": "第三张" },
        { "op": "edit_link", "link": 1, "url": "https://example.com/", "text": "官方网站" },
    ] });
    let g = got(&run("word_ref", "refs", args));
    owned(one(&g, "added", "表 2 另一张"), "add_caption", 0);
    owned(one(&g, "added", "图 3 第三张"), "add_caption", 1);
    owned(
        one(&g, "changed", "正文第一段，详见官方网站。"),
        "edit_link",
        2,
    );
}

/// 同一段里的两条修订一个接受、一个拒绝：对照里只有一条，分不开，标几项共有（`shared` 的下标各是各数组里的）
#[test]
fn revise_items_in_one_paragraph_are_shared() {
    let out = run(
        "word_revise",
        "v05-revisions",
        json!({ "accept": [1, 3], "reject": [4] }),
    );
    let g = got(&out);
    owned(one(&g, "changed", "这一段新加的字。"), "accept", 0);
    let both = one(&g, "changed", "价格了。");
    assert_eq!((both.op.as_str(), both.index), ("accept", 1), "{both:?}");
    let it = out.data["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|it| it["after"] == "价格了。")
        .unwrap();
    assert_eq!(
        it["shared"],
        json!([{ "op": "accept", "index": 1 }, { "op": "reject", "index": 0 }])
    );
}
