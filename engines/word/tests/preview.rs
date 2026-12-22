//! 逐段前后对照和 `check_only`（`src/preview.rs`）：每个写工具各一组（改字、加段、删段、改样式、
//! 加批注、接受修订并段、插公式、新建）；`check_only` 不带附件、对照和不带时一样；200 条的上限；表格格子、脚注的容器。
//! 真实副本上的耗时是 `real_preview_timing`（`#[ignore]`，`ENGINE_WORD_REAL`）。

#![cfg(feature = "samples")]

use std::path::PathBuf;

use engine_core::call::Output;
use serde_json::{Value, json};

mod common;
use common::call;

/// 样本写进这个测试自己的临时目录（不和别的测试抢 `samples/out/`）；名字照 `samples/out/` 的（v0.5 的带 `v05-`）
fn sample(name: &str) -> String {
    // 几个测试同时跑：一次只写一份，免得读到写了一半的
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _held = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("engine-word-preview-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path: PathBuf = dir.join(format!("{name}.docx"));
    if !path.exists() {
        let bare = name.strip_prefix("v05-").unwrap_or(name);
        let list = if name.starts_with("v05-") {
            engine_word::samples::v05()
        } else {
            engine_word::samples::all()
                .into_iter()
                .chain(engine_word::samples::more())
                .collect()
        };
        let pkg = list
            .into_iter()
            .find(|(n, _)| *n == bare)
            .unwrap_or_else(|| panic!("没有样本 {name}"))
            .1;
        std::fs::write(&path, pkg.write().unwrap()).unwrap();
    }
    path.to_string_lossy().into_owned()
}

fn items(out: &Output) -> Vec<Value> {
    out.data["items"].as_array().unwrap().clone()
}

/// 一条的要点：(kind, para, old_para, before, after)
fn brief(it: &Value) -> (String, u64, Option<u64>, Option<String>, Option<String>) {
    (
        it["kind"].as_str().unwrap().to_string(),
        it["para"].as_u64().unwrap(),
        it["old_para"].as_u64(),
        it["before"].as_str().map(String::from),
        it["after"].as_str().map(String::from),
    )
}

fn s(x: &str) -> Option<String> {
    Some(x.to_string())
}

/// 同一组参数带和不带 `check_only` 各调一次：带的不交文件、没有 `bytes`、开头写「只预览」，对照一样
fn both(tool: &str, mut args: Value, name: &str) -> Output {
    let out = call(tool, args.clone()).unwrap();
    assert_eq!(out.attachments.len(), 1, "{}", out.text);
    assert!(out.text.contains("逐段对照"), "{}", out.text);
    args["check_only"] = json!(true);
    let only = call(tool, args).unwrap();
    assert!(only.attachments.is_empty());
    assert!(
        only.text
            .starts_with(&format!("只预览「{name}」，没交文件：")),
        "{}",
        only.text
    );
    assert!(!only.text.contains("改好了「"), "{}", only.text);
    assert!(!only.text.contains("在附件里"), "{}", only.text);
    assert!(only.data.get("bytes").is_none());
    assert_eq!(only.data["check_only"], json!(true));
    assert_eq!(only.data["items"], out.data["items"]);
    assert_eq!(only.data.get("items_more"), out.data.get("items_more"));
    out
}

#[test]
fn edit_changes_adds_and_deletes_paragraphs() {
    let out = both(
        "word_edit",
        json!({ "file": sample("polish"), "edits": [
            { "para": 2, "starts_with": "政治效能感", "text": "政治效能感是公民参与政治的关键前提（Campbell 等，1954）。后来的研究进一步区分了内在效能感与外在效能感（Niemi 等，1991）。" },
            { "para": 4, "starts_with": "详见", "text": "详见国家统计局门户的数据。\n\n新加的一段。" },
            { "para": 9, "starts_with": "家庭背景", "text": "" },
        ]}),
        "polish.docx",
    );
    let list: Vec<_> = items(&out).iter().map(brief).collect();
    assert_eq!(
        list,
        vec![
            (
                "changed".into(),
                2,
                Some(2),
                s(
                    "政治效能感是公民参与的重要前提（Campbell 等，1954）。后续研究进一步区分了内在效能感与外在效能感（Niemi 等，1991）。"
                ),
                s(
                    "政治效能感是公民参与政治的关键前提（Campbell 等，1954）。后来的研究进一步区分了内在效能感与外在效能感（Niemi 等，1991）。"
                )
            ),
            (
                "changed".into(),
                4,
                Some(4),
                s("详见国家统计局网站的数据。"),
                s("详见国家统计局门户的数据。")
            ),
            ("added".into(), 5, None, None, s("新加的一段。")),
            (
                "deleted".into(),
                9,
                Some(9),
                s("1. 家庭背景怎样影响效能感；"),
                None
            ),
        ]
    );
    // 正文的不写 container；加删段以后后面的段没算成变了
    assert!(items(&out).iter().all(|i| i.get("container").is_none()));
    assert!(
        out.text.contains(
            "\n- 第 4 段：「详见国家统计局网站的数据。」 → 「详见国家统计局门户的数据。」"
        ),
        "{}",
        out.text
    );
    assert!(out.text.contains("\n- 第 5 段（新加）：「新加的一段。」"));
    assert!(
        out.text
            .contains("\n- 原第 9 段（删了）：「1. 家庭背景怎样影响效能感；」")
    );
    // 原来的说法还在，对照接在末尾
    assert!(out.text.starts_with("改好了「polish.docx」：改了 3 段"));
    assert!(out.text.contains("新文件在附件里"));
}

#[test]
fn edit_style_and_format_notes() {
    let out = both(
        "word_edit",
        json!({ "file": sample("polish"), "edits": [
            { "para": 7, "starts_with": "本文的研究问题", "text": "# 本文的研究问题有三个。" },
            { "para": 4, "starts_with": "详见", "text": "详见**国家统计局**网站的数据。" },
        ]}),
        "polish.docx",
    );
    let list = items(&out);
    assert_eq!(list.len(), 2, "{list:#?}");
    assert_eq!(list[0]["para"], 4);
    assert_eq!(list[0]["note"], "格式变了，字一样");
    assert_eq!(list[0]["after"], "详见**国家统计局**网站的数据。");
    assert_eq!(list[1]["para"], 7);
    let note = list[1]["note"].as_str().unwrap();
    assert!(note.starts_with("样式 ") && note.contains(" → "), "{note}");
    // 批注 1 原来就在这一段，看法里还有它：只是样式变了
    assert!(!note.contains("批注"), "{note}");
    assert_eq!(list[1]["after"], "# 本文的研究问题有三个。");
}

#[test]
fn tracked_edit_is_noted_as_revision() {
    let out = both(
        "word_edit",
        json!({ "file": sample("polish"), "track": true, "edits": [
            { "para": 4, "starts_with": "详见", "text": "详见国家统计局门户的数据。" },
        ]}),
        "polish.docx",
    );
    let list = items(&out);
    assert_eq!(list.len(), 1, "{list:#?}");
    assert_eq!(list[0]["after"], "详见国家统计局门户的数据。");
    assert_eq!(list[0]["note"], "写成了修订 1、2");
}

#[test]
fn table_cells_and_footnotes_carry_their_container() {
    let out = both(
        "word_edit",
        json!({ "file": sample("polish"), "edits": [
            { "para": 14, "starts_with": "甲市", "text": "甲市（省会）" },
            { "in": "footnote", "note": 1, "para": 2, "starts_with": "这一脚注", "text": "这一脚注的第二段，含 English words。" },
        ]}),
        "polish.docx",
    );
    let list = items(&out);
    assert_eq!(list.len(), 2, "{list:#?}");
    assert_eq!(list[0]["para"], 14);
    assert_eq!(
        list[0]["container"],
        json!({ "in": "table", "table": 1, "row": 2, "col": 1 })
    );
    assert_eq!(list[0]["label"], "表格 1 第 2 行第 1 格（第 14 段）");
    assert_eq!(
        (&list[0]["before"], &list[0]["after"]),
        (&json!("甲市"), &json!("甲市（省会）"))
    );
    assert_eq!(list[1]["para"], 2);
    assert_eq!(list[1]["container"]["in"], "footnote");
    assert!(list[1]["container"]["id"].is_i64());
    assert_eq!(list[1]["label"], "脚注 1 第 2 段");
    assert_eq!(list[1]["after"], "这一脚注的第二段，含 English words。");
    assert!(out.text.contains("\n- 脚注 1 第 2 段："), "{}", out.text);
}

/// 加行又改格：照行对，不因为别的行有一样的字就对到别的行去
#[test]
fn table_rows_are_matched_before_cells() {
    use engine_word::samples::{
        compare_doc, compare_para as para, compare_run as r, compare_table,
    };
    let body = format!(
        "{}{}{}",
        para("", &r("表前。")),
        compare_table(&[
            &["姓名", "成绩", "结果"],
            &["甲", "90", "通过"],
            &["乙", "85", "通过"],
            &["丙", "60", "通过"],
        ]),
        para("", &r("表后。"))
    );
    let bytes = compare_doc(&body, &[]).write().unwrap();
    let run = |ops: Value| -> Vec<(String, Option<String>, Option<String>, u64)> {
        let out = common::call_docx(
            "word_table",
            json!({ "file": "a.docx", "ops": ops }),
            &bytes,
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
        items(&out)
            .iter()
            .map(|i| {
                let b = brief(i);
                (
                    format!("{} {}", b.0, i["container"]["row"]),
                    b.3,
                    b.4,
                    i["index"].as_u64().unwrap(),
                )
            })
            .collect()
    };
    let changed = |row: u64, a: &str, b: &str, k| (format!("changed {row}"), s(a), s(b), k);
    let added = |row: u64, b: &str, k| (format!("added {row}"), None, s(b), k);
    // 新行和下一行有两格一样，下一行的这两格又都改了
    let got = run(json!([
        { "op": "insert_rows", "table": 1, "after_row": 1, "rows": [["丁", "90", "通过"]] },
        { "op": "set_cells", "table": 1, "cells": [
            { "row": 2, "col": 2, "text": "59" }, { "row": 2, "col": 3, "text": "不通过" }] },
    ]));
    assert_eq!(
        got,
        [
            added(2, "丁", 0),
            added(2, "90", 0),
            added(2, "通过", 0),
            changed(3, "90", "59", 1),
            changed(3, "通过", "不通过", 1),
        ]
    );
    // 末尾加一行，最后一行的格子改成和新行一样
    let got = run(json!([
        { "op": "set_cells", "table": 1, "cells": [
            { "row": 4, "col": 2, "text": "61" }, { "row": 4, "col": 3, "text": "补考" }] },
        { "op": "insert_rows", "table": 1, "after_row": 4, "rows": [["戊", "60", "通过"]] },
    ]));
    assert_eq!(
        got,
        [
            changed(4, "60", "61", 0),
            changed(4, "通过", "补考", 0),
            added(5, "戊", 1),
            added(5, "60", 1),
            added(5, "通过", 1),
        ]
    );
    // 删一行又改它下面的行
    let got = run(json!([
        { "op": "delete_rows", "table": 1, "which": [2] },
        { "op": "set_cells", "table": 1, "cells": [{ "row": 3, "col": 2, "text": "90" }] },
    ]));
    assert_eq!(
        got.iter().map(|g| g.0.as_str()).collect::<Vec<_>>(),
        ["deleted 2", "deleted 2", "deleted 2", "changed 2"],
        "{got:?}"
    );
    assert_eq!((got[3].1.clone(), got[3].2.clone()), (s("85"), s("90")));
    // 加列：每行多一格，别的格不动
    let got = run(json!([
        { "op": "insert_columns", "table": 1, "after_col": 2, "texts": ["等级", "通过", "90", "丙"] },
    ]));
    assert_eq!(
        got,
        [
            added(1, "等级", 0),
            added(2, "通过", 0),
            added(3, "90", 0),
            added(4, "丙", 0),
        ]
    );
}

#[test]
fn style_changes_outside_paragraphs_list_nothing() {
    let out = both(
        "word_style",
        json!({ "file": sample("polish"), "page": { "paper": "A4", "margins_cm": { "top": 2.5 } } }),
        "polish.docx",
    );
    assert_eq!(items(&out), Vec::<Value>::new());
    assert!(
        out.text
            .contains("逐段对照：读回来各段的字、样式名、粗斜体下划线、批注、修订、公式都没变")
    );
}

#[test]
fn comment_added_before_others_does_not_flag_renumbered_ones() {
    // 加在第 1 段最前面：它成了批注 1，原来的批注 1–6 变成 2–7，那几段不算变了
    let out = both(
        "word_comment",
        json!({ "file": sample("v05-comments"), "ops": [
            { "op": "add", "para": 1, "starts_with": "请检查", "quote": "请检查", "text": "开头也看看。" },
            { "op": "resolve", "comment": 5 },
        ]}),
        "v05-comments.docx",
    );
    let list = items(&out);
    let short: Vec<(String, String)> = list
        .iter()
        .map(|i| {
            (
                i["label"].as_str().unwrap().to_string(),
                i["note"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    assert_eq!(
        short,
        vec![
            ("第 1 段".into(), "加了批注 1".into()),
            ("批注 1".into(), String::new()),
            ("批注 6".into(), "标了已解决".into()),
        ],
        "{list:#?}"
    );
    assert_eq!(list[1]["kind"], "added");
    assert_eq!(list[1]["container"]["in"], "comment");
    assert_eq!(list[1]["after"], "开头也看看。");
    assert_eq!(list[2]["kind"], "changed");
}

#[test]
fn accepting_a_paragraph_mark_merges_two_paragraphs() {
    let out = both(
        "word_revise",
        json!({ "file": sample("v05-revisions"), "accept": [8] }),
        "v05-revisions.docx",
    );
    let list: Vec<_> = items(&out).iter().map(brief).collect();
    assert_eq!(
        list,
        vec![
            ("deleted".into(), 8, Some(8), s("上一段的末尾"), None),
            (
                "changed".into(),
                8,
                Some(9),
                s("下一段的开头。"),
                s("上一段的末尾下一段的开头。")
            ),
        ]
    );
    let all = items(&out);
    assert_eq!(all[0]["note"], "并进了第 8 段");
    assert_eq!(all[1]["note"], "第 8、9 段并成了一段");
    // 别的修订编号挪了（9 → 8……），那些段不算变了
    assert!(out.text.contains("- 第 8 段（原第 9 段）：「下一段的开头。」 → 「上一段的末尾下一段的开头。」（第 8、9 段并成了一段）"), "{}", out.text);
}

#[test]
fn accepting_a_style_revision_notes_the_style() {
    let out = both(
        "word_revise",
        json!({ "file": sample("v05-revisions"), "accept": [11] }),
        "v05-revisions.docx",
    );
    let list = items(&out);
    assert_eq!(list.len(), 1, "{list:#?}");
    assert_eq!(list[0]["para"], 13);
    let note = list[0]["note"].as_str().unwrap();
    assert!(note.contains("修订 11 已接受或拒绝"), "{note}");
}

#[test]
fn inserting_a_display_formula_adds_one_paragraph() {
    let out = both(
        "word_math_edit",
        json!({ "file": sample("extras"), "ops": [
            { "op": "insert", "para": 13, "starts_with": "设", "latex": "\\sum_{i=1}^{n} i=\\frac{n(n+1)}{2}", "number": "auto" }
        ]}),
        "extras.docx",
    );
    let list = items(&out);
    assert_eq!(list.len(), 1, "{list:#?}");
    assert_eq!(list[0]["kind"], "added");
    assert_eq!(list[0]["para"], 14);
    assert_eq!(list[0]["note"], "公式 1 个");
}

#[test]
fn created_files_list_every_paragraph_as_added() {
    let out = both(
        "word_create",
        json!({ "markdown": "# 租房调研\n\n结论：选朝阳那套。\n\n- 采光好\n- 通勤 35 分钟" }),
        "租房调研.docx",
    );
    let list: Vec<_> = items(&out).iter().map(brief).collect();
    assert_eq!(
        list,
        vec![
            ("added".into(), 1, None, None, s("# 租房调研")),
            ("added".into(), 2, None, None, s("结论：选朝阳那套。")),
            ("added".into(), 3, None, None, s("- 采光好")),
            ("added".into(), 4, None, None, s("- 通勤 35 分钟")),
        ]
    );
    assert!(
        out.text
            .contains("逐段对照（新文件 4 段）：\n- 第 1 段：「# 租房调研」"),
        "{}",
        out.text
    );
    assert!(out.text.starts_with("写好了「租房调研.docx」"));
}

#[test]
fn more_than_200_paragraphs_are_capped() {
    let md: String = (1..=250).map(|i| format!("第 {i} 段的字。\n\n")).collect();
    let out = both(
        "word_create",
        json!({ "markdown": md, "name": "长.docx" }),
        "长.docx",
    );
    let total = out.data["paragraphs"].as_u64().unwrap();
    assert!(total >= 250);
    assert_eq!(items(&out).len(), 200);
    assert_eq!(out.data["items_more"], json!(total - 200));
    assert!(
        out.text
            .contains(&format!("逐段对照（新文件 {total} 段，这里列前 20 段）"))
    );
    assert_eq!(out.text.matches("\n- 第 ").count(), 20);
    assert!(out.text.contains("（data.items 里有前 200 段）"));
    // 每条 before/after 最多 400 字，文字里每条截 120 字
    let long = "长".repeat(500);
    let out = call(
        "word_create",
        json!({ "markdown": long, "name": "一段.docx" }),
    )
    .unwrap();
    let after = items(&out)[0]["after"].as_str().unwrap().to_string();
    assert_eq!(after.chars().count(), 401);
    assert!(after.ends_with('…'));
    assert!(out.text.contains(&format!("「{}…」", "长".repeat(120))));
}

/// 清单里每个写工具的第一个例子：带 `check_only` 的和不带的对照一样、不交文件
#[test]
fn every_write_tool_previews_its_first_example() {
    let tools = [
        "word_create",
        "word_edit",
        "word_format",
        "word_style",
        "word_math_edit",
        "word_comment",
        "word_revise",
    ];
    for spec in engine_word::tools::manifest()
        .iter()
        .filter(|t| tools.contains(&t.name.as_str()))
    {
        assert!(
            spec.params["properties"]["check_only"].is_object(),
            "{}",
            spec.name
        );
        let mut args = spec.examples[0].args.clone();
        if let Some(f) = args["file"].as_str() {
            let stem = f.rsplit('/').next().unwrap().trim_end_matches(".docx");
            args["file"] = json!(sample(stem));
        }
        let name = args["name"].as_str().map(String::from).unwrap_or_else(|| {
            match args["file"].as_str() {
                Some(f) => f.rsplit('/').next().unwrap().to_string(),
                None => "租房调研.docx".into(),
            }
        });
        both(&spec.name, args, &name);
    }
}

/// 真实副本上把整份读两遍、对齐的代价（只读）：每份文件和自己比、和改了一段的比
///
///   ENGINE_WORD_REAL=<local/word> cargo test --release --features samples --test preview -- --ignored --nocapture
#[test]
#[ignore = "真实副本只在本机：ENGINE_WORD_REAL=<目录>"]
fn real_preview_timing() {
    use engine_word::{Document, preview};
    use std::time::Instant;
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    fn walk(d: &std::path::Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                if p.file_name().is_some_and(|n| n != "baseline") {
                    walk(&p, out);
                }
            } else if p.extension().is_some_and(|x| x == "docx") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(&root, &mut files);
    let mut rows = Vec::new();
    for f in &files {
        let bytes = std::fs::read(f).unwrap();
        let Ok(doc) = Document::open(&bytes) else {
            continue;
        };
        let t = Instant::now();
        let Ok(r) = preview::read_all(&doc) else {
            continue;
        };
        let read = t.elapsed();
        let t = Instant::now();
        let p = preview::diff(Some(&doc), &bytes).unwrap();
        let whole = t.elapsed();
        assert!(
            p.items.is_empty(),
            "{}：和自己比不该有变化：{:#?}",
            f.display(),
            &p.items[..p.items.len().min(3)]
        );
        let paras = r.paras.len() + r.notes.len() + r.headers.len() + r.comments.len();
        let xml = doc.package().get(doc.main_part()).map_or(0, <[u8]>::len);
        rows.push((
            whole,
            read,
            paras,
            xml,
            f.strip_prefix(&root).unwrap().display().to_string(),
        ));
    }
    rows.sort_by_key(|a| std::cmp::Reverse(a.0));
    println!(
        "{} 份；最慢的几份（diff 整份 = 打开新文件 + 读两遍 + 对齐）：",
        rows.len()
    );
    for (whole, read, paras, xml, name) in rows.iter().take(6) {
        println!(
            "  {:>6.1} ms（读一遍 {:>6.1} ms）{paras:>5} 段 document.xml {:>6} KB  {name}",
            whole.as_secs_f64() * 1e3,
            read.as_secs_f64() * 1e3,
            xml / 1024
        );
    }
}

/// 每条带 op、index：哪一项点名改的就是哪一项，跟着变的标 follow（`src/origin.rs`）
#[test]
fn items_name_the_request_item_they_come_from() {
    let refs = {
        let path =
            std::env::temp_dir().join(format!("engine-word-items-{}.docx", std::process::id()));
        std::fs::write(&path, engine_word::samples::build_refs().write().unwrap()).unwrap();
        path.to_string_lossy().into_owned()
    };
    let who = |out: &Output| -> Vec<(String, u64, bool, Option<String>)> {
        items(out)
            .iter()
            .map(|it| {
                (
                    it["op"].as_str().unwrap().to_string(),
                    it["index"].as_u64().unwrap(),
                    it["follow"].as_bool().unwrap_or(false),
                    it["after"]
                        .as_str()
                        .or(it["before"].as_str())
                        .map(String::from),
                )
            })
            .collect()
    };
    // word_ref：补表题、补图题、改超链接的字；删图题让交叉引用跟着变
    let out = call(
        "word_ref",
        json!({ "file": &refs, "check_only": true, "ops": [
            { "op": "add_caption", "table": 2, "title": "另一张" },
            { "op": "add_caption", "image": 3, "title": "第三张" },
            { "op": "edit_link", "link": 1, "url": "https://example.com/", "text": "官方网站" },
        ] }),
    )
    .unwrap();
    let w = who(&out);
    assert!(
        w.contains(&("add_caption".into(), 0, false, s("表 2 另一张"))),
        "{w:?}"
    );
    assert!(
        w.contains(&("add_caption".into(), 1, false, s("图 3 第三张"))),
        "{w:?}"
    );
    assert!(
        w.contains(&(
            "edit_link".into(),
            2,
            false,
            s("正文第一段，详见官方网站。")
        )),
        "{w:?}"
    );
    let out = call(
        "word_ref",
        json!({ "file": &refs, "check_only": true, "ops": [
            { "op": "delete_caption", "para": 4, "starts_with": "图 1" },
        ] }),
    )
    .unwrap();
    let w = who(&out);
    assert_eq!(
        w[0],
        ("delete_caption".into(), 0, false, s("图 1 系统结构")),
        "{w:?}"
    );
    assert!(
        w.len() > 1 && w[1..].iter().all(|x| x.0 == "delete_caption" && x.2),
        "{w:?}"
    );
    // word_note：删脚注 1 让正文里的「脚注 2」改成 1（跟着变）；加的脚注按它在正文的段
    let out = call(
        "word_note",
        json!({ "file": &refs, "check_only": true, "ops": [
            { "op": "delete", "note": 1, "was": "第一条" },
            { "op": "add", "para": 25, "starts_with": "结尾", "text": "新脚注" },
        ] }),
    )
    .unwrap();
    for it in items(&out) {
        let (op, k) = (it["op"].as_str().unwrap(), it["index"].as_u64().unwrap());
        assert!(matches!((op, k), ("delete", 0) | ("add", 1)), "{it}");
        if it["kind"] == "added" {
            assert_eq!((op, k), ("add", 1), "{it}");
        }
        if it["kind"] == "deleted" {
            assert_eq!((op, k), ("delete", 0), "{it}");
        }
    }
    // word_table：每项各是各的（新表格整张算 create）
    let out = call(
        "word_table",
        json!({ "file": sample("v05-tables"), "check_only": true, "ops": [
            { "op": "set_cells", "table": 1, "cells": [{ "row": 1, "col": 1, "text": "X" }] },
            { "op": "insert_rows", "table": 6, "after_row": 1, "rows": [["a", "b"]] },
            { "op": "create", "para": 1, "starts_with": "以下", "head": ["甲", "乙"], "rows": [["1", "2"]] },
        ] }),
    )
    .unwrap();
    let w = who(&out);
    assert!(
        w.contains(&("set_cells".into(), 0, false, s("**X**"))),
        "{w:?}"
    );
    assert_eq!(
        w.iter()
            .filter(|x| x.0 == "insert_rows" && x.1 == 1)
            .count(),
        2,
        "{w:?}"
    );
    assert_eq!(
        w.iter().filter(|x| x.0 == "create" && x.1 == 2).count(),
        4,
        "{w:?}"
    );
    // word_comment：回复批注 1 和删批注 2 分得开（两条批在同一段）
    let out = call(
        "word_comment",
        json!({ "file": sample("v05-comments"), "check_only": true, "ops": [
            { "op": "reply", "comment": 1, "text": "好" },
            { "op": "delete", "comment": 2 },
        ] }),
    )
    .unwrap();
    for it in items(&out) {
        let want = if it["kind"] == "deleted" {
            ("delete", 1)
        } else {
            ("reply", 0)
        };
        assert_eq!(
            (it["op"].as_str().unwrap(), it["index"].as_u64().unwrap()),
            want,
            "{it}"
        );
    }
    // word_edit 每处是 edit；word_revise 的 accept、reject 各按数组里的下标
    let out = call(
        "word_edit",
        json!({ "file": &refs, "check_only": true, "edits": [
            { "para": 25, "starts_with": "结尾", "text": "结尾。" },
            { "in": "footnote", "note": 2, "para": 1, "starts_with": "第二条", "text": "第二条脚注改了。" },
        ] }),
    )
    .unwrap();
    let w = who(&out);
    assert_eq!(w[0], ("edit".into(), 0, false, s("结尾。")), "{w:?}");
    assert_eq!(
        w[1],
        ("edit".into(), 1, false, s("第二条脚注改了。")),
        "{w:?}"
    );
    let out = call(
        "word_revise",
        json!({ "file": sample("v05-revisions"), "check_only": true, "accept": [1, 2], "reject": [3] }),
    )
    .unwrap();
    let w: Vec<(String, u64)> = who(&out).into_iter().map(|x| (x.0, x.1)).collect();
    assert_eq!(
        w,
        [
            ("accept".to_string(), 0),
            ("accept".to_string(), 1),
            ("reject".to_string(), 0)
        ],
        "{w:?}"
    );
    // 整次一项的：新建
    let out = call(
        "word_create",
        json!({ "markdown": "# 标题\n\n一段。", "check_only": true }),
    )
    .unwrap();
    assert!(
        items(&out)
            .iter()
            .all(|it| it["op"] == "create" && it["index"] == 0 && it.get("follow").is_none())
    );
}

/// 删了被交叉引用的题注：提醒说清用 word_edit 改掉或删掉（word_edit 本身不删带书签的段）
#[test]
fn deleting_a_referenced_caption_warns_where_the_refs_break() {
    let dir = std::env::temp_dir().join(format!("engine-word-lost-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let refs = dir.join("refs.docx");
    std::fs::write(&refs, engine_word::samples::build_refs().write().unwrap()).unwrap();
    let refs = refs.to_string_lossy().into_owned();
    // word_edit 不删带书签的段（题注的「_Ref…」在里面）
    let e = call(
        "word_edit",
        json!({ "file": &refs, "check_only": true, "edits": [
            { "para": 4, "starts_with": "图 1", "text": "" },
        ] }),
    )
    .unwrap_err();
    assert_eq!(e.kind, "not_editable", "{}", e.message);
    // word_table 删带表题的表：先给「表 1」加交叉引用，再删表格 1
    let out = call(
        "word_ref",
        json!({ "file": &refs, "name": "cited.docx", "ops": [
            { "op": "add_cross_ref", "para": 25, "starts_with": "结尾", "to": { "caption": "表 1" } },
        ] }),
    )
    .unwrap();
    let cited = dir.join("cited.docx");
    match &out.attachments[0].content {
        engine_core::call::AttachmentContent::Bytes(b) => std::fs::write(&cited, b).unwrap(),
        _ => panic!("附件不是字节"),
    }
    let out = call(
        "word_table",
        json!({ "file": cited.to_string_lossy(), "check_only": true, "ops": [
            { "op": "delete", "table": 1, "was": "表 1" },
        ] }),
    )
    .unwrap();
    let warnings: Vec<&str> = out.data["warnings"]
        .as_array()
        .map(|l| l.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("_Ref") && w.contains("word_edit")),
        "{warnings:?}\n{}",
        out.text
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 只动看不见的地方的项（换图、加书签）也有一条：字一样，`note` 说干了什么，按文档顺序
#[test]
fn invisible_changes_get_an_item_too() {
    let dir = std::env::temp_dir().join(format!("engine-word-unseen-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let refs = dir.join("refs.docx");
    std::fs::write(&refs, engine_word::samples::build_refs().write().unwrap()).unwrap();
    let refs = refs.to_string_lossy().into_owned();
    let out = call(
        "word_ref",
        json!({ "file": &refs, "check_only": true, "ops": [
            { "op": "add_link", "para": 25, "starts_with": "结尾", "quote": "结尾", "url": "https://example.com/" },
            { "op": "add_bookmark", "para": 15, "starts_with": "这里", "bookmark": "结论", "quote": "关键结论" },
        ] }),
    )
    .unwrap();
    let list = items(&out);
    let mark: Vec<&Value> = list
        .iter()
        .filter(|it| it["op"] == "add_bookmark")
        .collect();
    assert_eq!(mark.len(), 1, "{list:#?}");
    assert_eq!(mark[0]["index"], 1);
    assert_eq!(mark[0]["kind"], "changed");
    assert_eq!(mark[0]["para"], 15);
    assert_eq!(mark[0]["before"], mark[0]["after"]);
    assert_eq!(mark[0]["before"], "这里有关键结论，后面还有字。");
    assert_eq!(mark[0]["note"], "加了书签「结论」");
    assert!(mark[0].get("follow").is_none());
    // 按文档顺序：第 15 段的在第 25 段的前面
    let at = |op: &str| list.iter().position(|it| it["op"] == op).unwrap();
    assert!(at("add_bookmark") < at("add_link"), "{list:#?}");
    assert!(out.text.contains("加了书签「结论」"), "{}", out.text);

    let out = call(
        "word_image",
        json!({ "file": &refs, "check_only": true, "ops": [
            { "op": "replace", "image": 2, "was": "图 2", "src": "samples/images/wide.png" }
        ] }),
    )
    .unwrap();
    let list = items(&out);
    assert_eq!(list.len(), 1, "{list:#?}");
    assert_eq!(list[0]["op"], "replace");
    assert_eq!(list[0]["index"], 0);
    assert_eq!(list[0]["note"], "换了图片 2");
    assert_eq!(list[0]["before"], list[0]["after"]);
    let _ = std::fs::remove_dir_all(&dir);
}
