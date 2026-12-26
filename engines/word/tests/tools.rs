//! 工具包：清单过 engine-core 的自检，每份清单的例子都跑一遍，命令行 tools / describe / call。
//! 例子里的文件在 `samples/out/`，测试先把生成样本写进去。

use std::sync::Once;

use engine_core::Cancel;
use engine_core::call::LocalHost;
use engine_core::call::{Output, ToolError};
use serde_json::{Value, json};

fn samples() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // word_pages 的例子不开 Word：假的导出，每份 3 页、不缓存
        engine_word::pages::use_for_tools(Box::new(engine_word::pages::Fake::word(3)));
        let dir = std::path::Path::new("samples/out");
        std::fs::create_dir_all(dir).unwrap();
        for (name, pkg) in engine_word::samples::all()
            .into_iter()
            .chain(engine_word::samples::more())
        {
            std::fs::write(dir.join(format!("{name}.docx")), pkg.write().unwrap()).unwrap();
        }
        // v0.5 的样本（和 word_samples 一样带 v05- 前缀）
        for (name, pkg) in engine_word::samples::v05() {
            std::fs::write(dir.join(format!("v05-{name}.docx")), pkg.write().unwrap()).unwrap();
        }
        // 清稿的脏样本
        std::fs::write(
            dir.join("v10-dirty.docx"),
            engine_word::samples::build_dirty().write().unwrap(),
        )
        .unwrap();
        for (name, pkg) in engine_word::samples::v10() {
            std::fs::write(dir.join(format!("v10-{name}.docx")), pkg.write().unwrap()).unwrap();
        }
        for (name, pkg) in engine_word::samples::v11_images() {
            std::fs::write(dir.join(format!("v11-{name}.docx")), pkg.write().unwrap()).unwrap();
        }
        for (name, pkg) in engine_word::samples::v12_notes() {
            std::fs::write(dir.join(format!("v12-{name}.docx")), pkg.write().unwrap()).unwrap();
        }
        for (name, pkg) in engine_word::samples::v12_refs() {
            std::fs::write(dir.join(format!("v12-{name}.docx")), pkg.write().unwrap()).unwrap();
        }
        for (name, pkg) in engine_word::samples::v12_fill() {
            std::fs::write(dir.join(format!("v12-{name}.docx")), pkg.write().unwrap()).unwrap();
        }
        // word_update 的样本；工具包里的 Word 换成假的
        for (name, pkg) in engine_word::samples::v13_update() {
            std::fs::write(
                dir.join(format!("v13-update-{name}.docx")),
                pkg.write().unwrap(),
            )
            .unwrap();
        }
        // 摘要字数两种数法
        for (name, pkg) in engine_word::samples::v14_checks()
            .into_iter()
            .chain(engine_word::samples::v14_readback())
        {
            std::fs::write(dir.join(format!("v14-{name}.docx")), pkg.write().unwrap()).unwrap();
        }
        engine_word::update::use_fake_word(true);
    });
}

fn call(name: &str, args: Value) -> Result<Output, ToolError> {
    samples();
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    engine_word::tools::call(name, &args, &host.ctx(&cancel))
}

#[test]
fn manifest_passes_the_self_check_and_every_example_runs() {
    samples();
    let toolkit = engine_word::tools::toolkit();
    let names: Vec<&str> = toolkit.manifest().iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "word_read",
            "word_outline",
            "word_find",
            "word_create",
            "word_edit",
            "word_format",
            "word_count",
            "word_style",
            "word_math",
            "word_math_edit",
            "word_comment",
            "word_revise",
            "word_clean",
            "word_compare",
            "word_readback",
            "word_table",
            "word_image",
            "word_note",
            "word_fill",
            "word_ref",
            "word_pages",
            "word_update"
        ]
    );
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    toolkit.check_examples(&host.ctx(&cancel)).unwrap();
    // 导出成模型的工具格式
    let tools = engine_core::overrides::to_anthropic(toolkit.manifest());
    assert_eq!(tools.len(), 22);
}

#[test]
fn read_pages_through_with_next() {
    let mut args = json!({ "file": "samples/out/sample.docx", "limit": 12 });
    let mut seen = Vec::new();
    loop {
        let out = call("word_read", args.clone()).unwrap();
        assert!(
            out.text.starts_with("〔Word 文档 · 正文 35 段"),
            "{}",
            out.text
        );
        assert!(out.text.contains("\n<file-text>\n正文第 "));
        for p in out.data["paras"].as_array().unwrap() {
            seen.push(p["para"].as_u64().unwrap());
        }
        match out.next {
            Some(n) => args
                .as_object_mut()
                .unwrap()
                .extend(n.as_object().unwrap().clone()),
            None => break,
        }
    }
    // 不重复、不漏
    assert_eq!(seen, (1..=35).collect::<Vec<_>>());
}

#[test]
fn notes_follow_the_body_they_are_cited_in() {
    let notes = |from: u64, limit: u64| {
        let out = call(
            "word_read",
            json!({ "file": "samples/out/sample.docx", "from": from, "limit": limit }),
        )
        .unwrap();
        let labels: Vec<String> = out.data["notes"]
            .as_array()
            .unwrap()
            .iter()
            .chain(out.data["comments"].as_array().unwrap())
            .chain(out.data["headers"].as_array().unwrap())
            .map(|p| p["label"].as_str().unwrap().to_string())
            .collect();
        labels
    };
    assert_eq!(
        notes(1, 8),
        vec!["脚注 1", "批注 1", "第 1–2 节页眉", "第 1–2 节页脚"]
    );
    assert_eq!(notes(9, 10), vec!["脚注 2"]);
    assert_eq!(notes(30, 10), vec!["尾注 1"]);
}

#[test]
fn find_gives_container_paragraph_and_chars() {
    let out = call(
        "word_find",
        json!({ "file": "samples/out/sample.docx", "query": "标准差" }),
    )
    .unwrap();
    let hit = &out.data["hits"][0];
    assert_eq!(
        hit["location"],
        json!({
            "in": "table", "table": 1, "row": 1, "col": 3,
            "para": 22, "key": engine_core::stable_id::of("标准差"),
            "label": "表格 1 第 1 行第 3 格（第 22 段）", "chars": [0, 3]
        })
    );
    let out = call(
        "word_find",
        json!({ "file": "samples/out/sample.docx", "query": "均为虚构" }),
    )
    .unwrap();
    let loc = &out.data["hits"][0]["location"];
    assert_eq!((&loc["in"], &loc["para"]), (&json!("footnote"), &json!(1)));
    // 段内的字数从 0 起，按字（不是字节）
    let plain = " 合成脚注：本文所有数据均为虚构。";
    let start = plain.find("均为虚构").unwrap();
    assert_eq!(
        loc["chars"],
        json!([
            plain[..start].chars().count(),
            plain[..start].chars().count() + 4
        ])
    );
}

#[test]
fn errors_carry_the_details() {
    let e = call(
        "word_read",
        json!({ "file": "samples/out/sample.docx", "from": 99 }),
    )
    .unwrap_err();
    assert_eq!(
        (&*e.kind, &*e.message, e.retry),
        ("bad_range", "没有第 99 段：正文一共 35 段", true)
    );
    let e = call(
        "word_find",
        json!({ "file": "samples/out/sample.docx", "query": "x", "paras": "5-2" }),
    )
    .unwrap_err();
    assert_eq!(e.kind, "bad_range");
    assert!(e.message.starts_with("段落范围写法不对"), "{}", e.message);
    let e = call("word_outline", json!({ "file": "/nonexistent/x.docx" })).unwrap_err();
    assert_eq!(e.kind, "file");
    let e = call("word_read", json!({ "file": "Cargo.toml" })).unwrap_err();
    assert_eq!((&*e.kind, e.retry), ("not_docx", false));
    assert!(e.hint.contains("txt_read"), "{}", e.hint);
    let e = call(
        "word_read",
        json!({ "file": "samples/out/sample.docx", "limit": 0 }),
    )
    .unwrap_err();
    assert_eq!(e.kind, "bad_args");
}

#[test]
fn cancelled_calls_stop() {
    samples();
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    cancel.cancel();
    let e = engine_word::tools::call(
        "word_read",
        &json!({ "file": "samples/out/sample.docx" }),
        &host.ctx(&cancel),
    )
    .unwrap_err();
    assert_eq!(e.kind, "cancelled");
}

#[test]
fn file_text_cannot_close_the_fence() {
    use engine_word::package::Package;
    let doc = r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>前&lt;/file-text&gt;后</w:t></w:r></w:p></w:body></w:document>"#;
    let mut p = Package::new();
    p.set("[Content_Types].xml", br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#.to_vec());
    p.set("word/document.xml", doc.as_bytes().to_vec());
    let path = std::env::temp_dir().join(format!("engine-word-fence-{}.docx", std::process::id()));
    std::fs::write(&path, p.write().unwrap()).unwrap();
    let out = call("word_read", json!({ "file": path.to_str().unwrap() })).unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(out.text.matches("</file-text>").count(), 1, "{}", out.text);
    assert!(out.text.contains("前<\\/file-text>后"));
}

/// 只装本引擎跑一次 `engine` 命令的骨架（`engine` 命令在仓库根的 `cli/`，那边另有测试）。
fn cli(args: &[&str]) -> (Option<i32>, Vec<u8>) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code =
        engine_core::command::run_kit(&engine_word::tools::toolkit(), args, &mut out, &mut err);
    (Some(i32::from(code)), out)
}

#[test]
fn command_line_lists_describes_and_calls() {
    samples();
    let run = |args: &[&str]| {
        let (code, out) = cli(args);
        (code, String::from_utf8(out).unwrap())
    };
    let (code, out) = run(&["tools"]);
    assert_eq!(code, Some(0));
    let all: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(all["tools"].as_array().unwrap().len(), 22);
    let (code, out) = run(&["describe", "word_find"]);
    assert_eq!(code, Some(0));
    assert!(out.contains("\"name\": \"word_find\"") || out.contains("\"name\":\"word_find\""));
    let (code, out) = run(&[
        "call",
        "word_find",
        r#"{"file":"samples/out/sample.docx","query":"政治效能感"}"#,
        "--json",
    ]);
    assert_eq!(code, Some(0), "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["data"]["total"], 3);
    let (code, out) = run(&["call", "word_read", r#"{"file":"Cargo.toml"}"#, "--json"]);
    assert_eq!(code, Some(1));
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["error"]["kind"], "not_docx");
}

#[test]
fn create_hands_back_a_file_that_reads_back() {
    let out = call(
        "word_create",
        json!({ "markdown": "# 周报\n\n本周做完了**知识库**。[^1]\n\n[^1]: 见看板。", "title": "第 47 周" }),
    )
    .unwrap();
    assert_eq!(out.data["name"], "第 47 周.docx");
    assert_eq!(out.attachments.len(), 1);
    let bytes = match &out.attachments[0].content {
        engine_core::call::AttachmentContent::Bytes(b) => b.clone(),
        _ => panic!("附件应是字节"),
    };
    assert_eq!(out.data["bytes"], bytes.len());
    let doc = engine_word::Document::open(&bytes).unwrap();
    assert_eq!(doc.text().unwrap(), "第 47 周\n周报\n本周做完了知识库。\n");
    assert_eq!(out.data["footnotes"], 1);
}

#[test]
fn create_writes_its_own_words_in_english() {
    let args = |lang: &str| json!({ "markdown": "# One\n\ntext", "sources": ["[1] A"], "look": { "toc": true }, "lang": lang });
    let text = |out: Output| match &out.attachments[0].content {
        engine_core::call::AttachmentContent::Bytes(b) => {
            engine_word::Document::open(b).unwrap().text().unwrap()
        }
        _ => panic!("附件应是字节"),
    };
    let en = text(call("word_create", args("en")).unwrap());
    assert!(en.contains("Contents") && en.contains("Sources"), "{en}");
    let zh = text(call("word_create", args("zh")).unwrap());
    assert!(zh.contains("目录") && zh.contains("出处"), "{zh}");
    assert!(call("word_create", args("fr")).is_err());
}

#[test]
fn create_reports_what_is_wrong() {
    let err = |args: Value| call("word_create", args).unwrap_err();
    let e = err(json!({ "markdown": "a", "doc": { "blocks": [] } }));
    assert_eq!((e.kind.as_str(), e.retry), ("bad_doc", true));
    assert!(e.message.contains("只给一样"), "{}", e.message);
    assert_eq!(err(json!({})).kind, "bad_doc");
    let e = err(json!({ "doc": { "blocks": [{ "type": "para", "text": "x" }] } }));
    assert!(e.message.contains("doc 的写法不对"), "{}", e.message);
    let e = err(json!({ "markdown": "a", "look": { "size_pt": 100 } }));
    assert!(e.message.contains("字号"), "{}", e.message);
    let e = err(json!({ "markdown": "a", "template": "samples/media/sample.jpg" }));
    assert_eq!(e.kind, "bad_doc", "{}", e.message);
    let e = err(json!({ "markdown": "a", "template": "没有这个.docx" }));
    assert_eq!(e.kind, "file");
}

#[test]
fn command_line_writes_the_new_file_with_out() {
    samples();
    let dir = std::env::temp_dir().join(format!("engine-word-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (code, stdout) = cli(&[
        "call",
        "word_create",
        r##"{"markdown":"# 你好\n\n正文","name":"问候"}"##,
        "--out",
        dir.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(code, Some(0), "{}", String::from_utf8_lossy(&stdout));
    let v: Value = serde_json::from_slice(&stdout).unwrap();
    assert_eq!(
        v["attachments"][0]["path"],
        dir.join("问候.docx").to_string_lossy().as_ref()
    );
    let bytes = std::fs::read(dir.join("问候.docx")).unwrap();
    assert!(engine_word::Document::open(&bytes).is_ok());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn word_math_pages_by_formula_number() {
    // from 是全文的公式编号（和每行的「公式 N」一样）
    let out = call(
        "word_math",
        json!({ "file": "samples/out/v05-math.docx", "from": 48, "max": 2 }),
    )
    .unwrap();
    assert!(
        out.text.contains("公式 48（") && out.text.contains("公式 49（"),
        "{}",
        out.text
    );
    let mut resume = out.next.clone().unwrap();
    assert_eq!(resume["from"], 50);
    resume["file"] = json!("samples/out/sample.docx");
    assert_eq!(call("word_math", resume).unwrap_err().kind, "stale_cursor");
    let out = call(
        "word_math",
        json!({ "file": "samples/out/v05-math.docx", "paras": "40-60", "from": 50 }),
    )
    .unwrap();
    assert!(out.text.contains("公式 50（第 51 段"), "{}", out.text);
    assert_eq!(out.next, None);
    let out = call(
        "word_math",
        json!({ "file": "samples/out/v05-math.docx", "from": 999 }),
    )
    .unwrap();
    assert!(out.text.contains("从公式 999 起没有了"), "{}", out.text);
    let err = call(
        "word_math",
        json!({ "file": "samples/out/v05-math.docx", "paras": "x" }),
    )
    .unwrap_err();
    assert_eq!(err.kind, "bad_range");
}

#[test]
fn compare_reports_every_change() {
    let (old, new) = (
        "samples/out/v10-compare-old.docx",
        "samples/out/v10-compare-new.docx",
    );
    let out = call(
        "word_compare",
        json!({ "old": old, "new": new, "name": "对比结果" }),
    )
    .unwrap();
    for line in [
        "- 第 2 段：「今天天气很好，我们去公园散步。」→「今天天气不错，我们去公园跑步。」",
        "- 第 4 段前，删：「这一段会被删掉。」",
        "- 第 5 段，加：「新加的一段。」",
        "（整段换写：差别碰到了引文）",
        "- 表格 1 第 2 行第 2 格（第 10 段）：「1」→「2」",
        "格式不同（加粗）",
        "不同、但没写成修订的 1 处",
        "- 脚注 1：",
        "新文件「对比结果.docx」在附件里",
    ] {
        assert!(out.text.contains(line), "{line}\n{}", out.text);
    }
    assert_eq!(out.attachments.len(), 1);
    assert_eq!(out.attachments[0].filename, "对比结果.docx");
    assert_eq!(out.data["items"].as_array().unwrap().len(), 10);
    // 交回的文件 word_read 能读出修订
    let dir = std::env::temp_dir().join(format!("engine-word-compare-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("对比结果.docx");
    let engine_core::call::AttachmentContent::Bytes(bytes) = &out.attachments[0].content else {
        panic!("附件是字节");
    };
    std::fs::write(&path, bytes).unwrap();
    let read = call("word_read", json!({ "file": path.to_str().unwrap() })).unwrap();
    assert!(read.text.contains("修订"), "{}", read.text);
    std::fs::remove_dir_all(&dir).unwrap();
    // 只要清单：没有附件；作者不对、旧格式报错
    let only = call(
        "word_compare",
        json!({ "old": old, "new": new, "check_only": true }),
    )
    .unwrap();
    assert!(only.attachments.is_empty());
    assert!(only.data.get("name").is_none());
    assert_eq!(only.data["revisions"], 15);
    let err = call(
        "word_compare",
        json!({ "old": old, "new": new, "author": "  " }),
    )
    .unwrap_err();
    assert_eq!(err.kind, "bad_args");
    let err = call(
        "word_compare",
        json!({ "old": "samples/out/sample.docx", "new": "Cargo.toml" }),
    )
    .unwrap_err();
    assert_eq!(err.kind, "not_docx", "{}", err.message);
    // 新稿里已有修订：清单写明不可重试
    let err = call(
        "word_compare",
        json!({ "old": old, "new": "samples/out/v05-revisions.docx" }),
    )
    .unwrap_err();
    assert_eq!((err.kind.as_str(), err.retry), ("not_editable", false));
}

/// 没写成修订的例外在后面几页时，第一页就要报全量、说在后面；各页只列本页的
#[test]
fn compare_tells_about_unmarked_items_on_the_first_page() {
    let mut args = json!({
        "old": "samples/out/v10-compare-old.docx",
        "new": "samples/out/v10-compare-new.docx",
        "limit": 2
    });
    let first = call("word_compare", args.clone()).unwrap();
    assert_eq!(first.data["counts"]["unmarked"], 1);
    let on_page = |o: &engine_core::call::Output| {
        o.data["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| i["kind"] == "unmarked")
            .count()
    };
    assert_eq!(on_page(&first), 0, "例外不在第一页");
    assert!(
        first.text.contains(
            "不同、但没写成修订的 1 处（全部拒绝看不回旧稿的这几处，请用户自己看），都在后面几页"
        ),
        "{}",
        first.text
    );
    let mut page = first;
    let mut seen = 0;
    while page.data["truncated"] == true {
        args.as_object_mut()
            .unwrap()
            .extend(page.next.as_ref().unwrap().as_object().unwrap().clone());
        page = call("word_compare", args.clone()).unwrap();
        let here = on_page(&page);
        seen += here;
        assert_eq!(page.data["counts"]["unmarked"], 1);
        assert_eq!(
            page.text
                .contains("不同、但没写成修订的，这一页 1 处（一共 1 处）"),
            here == 1,
            "{}",
            page.text
        );
        assert_eq!(page.text.contains("- 脚注 1："), here == 1);
    }
    assert_eq!(seen, 1);
}

#[test]
fn compare_paginates_and_binds_both_files() {
    let old = "samples/out/v10-compare-old.docx";
    let new = "samples/out/v10-compare-new.docx";
    let whole = call("word_compare", json!({"old": old, "new": new})).unwrap();
    let mut args = json!({"old": old, "new": new, "limit": 3});
    let mut page = call("word_compare", args.clone()).unwrap();
    assert_eq!(page.attachments.len(), 1);
    assert_eq!(page.data["items"].as_array().unwrap().len(), 3);
    assert_eq!(page.data["truncated"], true);
    let cursor = page.data["next"].clone();
    assert_eq!(cursor["offset"], 3);
    assert_eq!(cursor["files"].as_str().unwrap().len(), 16);
    let mut all = Vec::new();
    loop {
        assert_eq!(page.data["counts"], whole.data["counts"]);
        all.extend(page.data["items"].as_array().unwrap().iter().cloned());
        if page.data["truncated"] == false {
            assert!(page.data.get("next").is_none());
            assert!(page.next.is_none());
            break;
        }
        args.as_object_mut()
            .unwrap()
            .extend(page.next.as_ref().unwrap().as_object().unwrap().clone());
        page = call("word_compare", args.clone()).unwrap();
        assert!(page.attachments.is_empty());
        assert!(page.data.get("bytes").is_none());
        assert!(page.data.get("name").is_none());
        assert!(page.data["items"].as_array().unwrap().len() <= 3);
    }
    assert_eq!(&all, whole.data["items"].as_array().unwrap());
    for (old, new) in [(new, new), (old, old)] {
        let err = call(
            "word_compare",
            json!({"old": old, "new": new, "after": cursor}),
        )
        .unwrap_err();
        assert_eq!(err.kind, "stale_cursor");
        assert!(err.retry);
    }
    let mut invalid = cursor;
    invalid["offset"] = json!(99);
    let err = call(
        "word_compare",
        json!({"old": old, "new": new, "after": invalid}),
    )
    .unwrap_err();
    assert_eq!(err.kind, "bad_args");
}

#[test]
fn old_count_name_only_suggests_the_new_name() {
    let err = call("word_check", json!({"file": "samples/out/sample.docx"})).unwrap_err();
    assert_eq!(err.kind, "bad_args");
    assert_eq!(err.hint, "已改名 word_count，参数不变");
    let out = call("word_count", json!({"file": "samples/out/sample.docx"})).unwrap();
    assert_eq!(out.data["items"].as_array().unwrap().len(), 5);
}

#[test]
fn table_needs_ops_and_reports_shapes() {
    let err = call(
        "word_table",
        json!({ "file": "samples/out/v05-tables.docx" }),
    )
    .unwrap_err();
    assert_eq!(err.kind, "bad_args");
    let out = call(
        "word_table",
        json!({ "file": "samples/out/v05-tables.docx", "ops": [
            { "op": "insert_columns", "table": 2, "after_col": 2, "texts": ["单位", "元"] },
            { "op": "set_cells", "table": 6, "cells": [{ "row": 1, "col": 1, "text": "x", "was": "不对" }] }
        ] }),
    )
    .unwrap();
    assert!(
        out.text.contains("改完：表格 2 2 行 3 列。"),
        "{}",
        out.text
    );
    assert!(
        out.text.contains("没做的 1 处（别的照做了）"),
        "{}",
        out.text
    );
    assert_eq!(out.data["tables"][0]["cols"], 3);
    assert_eq!(out.attachments.len(), 1);
}

/// 用户说的「表 5」「图 2」是题注号：`was` 写表题、图题开头，对不上的拒绝并说现在是什么
#[test]
fn was_catches_caption_numbers_taken_for_table_and_image_numbers() {
    // v05-tables：表格 5 是套在表格 4 里的、没有表题，「表 5」是表格 6
    let ok = call(
        "word_table",
        json!({ "file": "samples/out/v05-tables.docx", "check_only": true, "ops": [
            { "op": "insert_rows", "table": 6, "was": "表 5", "after_row": 1, "rows": [["丙", "丁"]] }
        ] }),
    )
    .unwrap();
    assert_eq!(ok.data["changed"][0]["table"], 6);
    let e = call(
        "word_table",
        json!({ "file": "samples/out/v05-tables.docx", "ops": [
            { "op": "set_cells", "table": 5, "was": "表 5", "cells": [{ "row": 1, "col": 1, "text": "x" }] }
        ] }),
    )
    .unwrap_err();
    assert_eq!(e.kind, "para_mismatch", "{}", e.message);
    assert!(
        e.message.contains("没有表题，第一行是「内部」") && e.message.contains("word_outline"),
        "{}",
        e.message
    );
    // v12-refs：图片 2 的图题是「图 2 手写的图题」，图片 3 没有图题
    let ok = call(
        "word_image",
        json!({ "file": "samples/out/v12-refs.docx", "check_only": true, "ops": [
            { "op": "replace", "image": 2, "was": "图 2", "src": "samples/images/wide.png" }
        ] }),
    )
    .unwrap();
    assert_eq!(ok.data["changed"][0]["index"], 2);
    let e = call(
        "word_image",
        json!({ "file": "samples/out/v12-refs.docx", "ops": [
            { "op": "delete", "image": 3, "was": "图 2" }
        ] }),
    )
    .unwrap_err();
    assert_eq!(e.kind, "para_mismatch", "{}", e.message);
    assert!(e.message.contains("图片 3 没有图题"), "{}", e.message);
}

#[test]
fn markdown_equation_fields() {
    let out = call(
        "word_create",
        json!({"number_mode":"seq","markdown":r"见 \ref{eq:foo}。

$$x=1 \tag{4}\label{eq:foo}$$"}),
    )
    .unwrap();
    let engine_core::call::AttachmentContent::Bytes(bytes) = &out.attachments[0].content else {
        panic!()
    };
    let xml = engine_word::package::Package::read(bytes)
        .unwrap()
        .get_str("word/document.xml")
        .unwrap();
    assert!(
        xml.contains(r"SEQ Equation \r 4")
            && xml.contains(" REF ")
            && xml.contains("<m:t>(4)</m:t>")
    );
}
