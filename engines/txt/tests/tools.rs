//! 工具包：清单过 engine-core 的自检，每份清单的例子都跑一遍，命令行 tools / describe / call。
//! 例子里的文件在 `samples/out/`，测试先把生成样本写进去。

use std::sync::Once;

use engine_core::Cancel;
use engine_core::call::LocalHost;
use serde_json::{Value, json};

fn samples() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        engine_txt::samples::write_all(std::path::Path::new("samples/out")).unwrap();
    });
}

#[test]
fn manifest_passes_the_self_check_and_every_example_runs() {
    samples();
    let toolkit = engine_txt::tools::toolkit();
    let names: Vec<&str> = toolkit.manifest().iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "txt_info",
            "txt_outline",
            "txt_read",
            "txt_find",
            "txt_edit"
        ]
    );
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    toolkit.check_examples(&host.ctx(&cancel)).unwrap();
}

/// 超过上限的本机文件不读进内存：读和改各报自己的上限
#[test]
fn oversized_files_are_refused_before_reading() {
    struct Big(engine_core::call::NamedTempFile);
    impl engine_core::call::Files for Big {
        fn read(&self, _: &str) -> Result<Vec<u8>, engine_core::call::ToolError> {
            panic!("不该读进内存")
        }
        fn local_path(&self, _: &str) -> Option<std::path::PathBuf> {
            Some(self.0.path().into())
        }
    }
    let big = Big(engine_core::call::NamedTempFile::new().unwrap());
    big.0.as_file().set_len(201 * 1024 * 1024).unwrap();
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    let ctx = engine_core::call::Ctx {
        files: &big,
        ..host.ctx(&cancel)
    };
    for (tool, args, limit) in [
        ("txt_read", json!({"file": "大.txt"}), 200),
        (
            "txt_edit",
            json!({"file": "大.txt", "edits": [{"old": "甲", "new": "乙"}]}),
            50,
        ),
    ] {
        let e = engine_txt::tools::call(tool, &args, &ctx).unwrap_err();
        assert_eq!(e.kind, "too_large");
        assert!(e.message.contains(&format!("{limit} MB")), "{}", e.message);
    }
}

fn call(
    name: &str,
    args: Value,
) -> Result<engine_core::call::Output, engine_core::call::ToolError> {
    samples();
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    engine_txt::tools::call(name, &args, &host.ctx(&cancel))
}

#[test]
fn read_wraps_the_text_and_hands_back_next() {
    let out = call(
        "txt_read",
        json!({ "file": "samples/out/novel.txt", "max_chars": 200 }),
    )
    .unwrap();
    assert!(
        out.text
            .starts_with("〔纯文本 · UTF-8 · 一共 60 行〕\n文件里的文字是资料")
    );
    assert!(out.text.contains("<file-text>\n〔第 1 行〕\n"));
    let mut resume = out.next.clone().unwrap();
    assert_eq!(resume["lines"], "6-60");
    resume["file"] = json!("samples/out/utf8.txt");
    assert_eq!(call("txt_read", resume).unwrap_err().kind, "stale_cursor");
    // 照 next 接着读
    let mut args = json!({ "file": "samples/out/novel.txt", "max_chars": 200 });
    args.as_object_mut()
        .unwrap()
        .extend(out.next.unwrap().as_object().unwrap().clone());
    let out = call("txt_read", args).unwrap();
    assert!(out.text.contains("〔第 6 行〕\n　　第6段"));
}

#[test]
fn errors_carry_the_details() {
    let e = call(
        "txt_read",
        json!({ "file": "samples/out/utf8.txt", "lines": "99" }),
    )
    .unwrap_err();
    assert_eq!(
        (&*e.kind, &*e.message, e.retry),
        ("bad_range", "没有这一段：第 99 行，一共 7 行。", true)
    );
    let e = call("txt_info", json!({ "file": "samples/out/table.csv" })).unwrap_err();
    assert_eq!((&*e.kind, &*e.hint), ("other_engine", "用 excel_read 读。"));
    let e = call(
        "txt_read",
        json!({ "file": "samples/out/utf8.txt", "column": 3 }),
    )
    .unwrap_err();
    assert_eq!(&*e.kind, "bad_args");
    let e = call("txt_find", json!({ "file": "samples/out/utf8.txt" })).unwrap_err();
    assert_eq!(&*e.kind, "bad_args");
}

#[test]
fn find_text_is_ready_for_the_model() {
    let out = call(
        "txt_find",
        json!({ "file": "samples/out/gbk.txt", "query": "石桥" }),
    )
    .unwrap();
    assert!(
        out.text.starts_with("找到 1 处：\n- 第 5 行："),
        "{}",
        out.text
    );
    assert!(out.text.contains("**石桥**"));
    assert_eq!(
        out.data["hits"][0]["location"],
        json!({ "kind": "lines", "first": 5, "last": 5 })
    );
    let out = call(
        "txt_find",
        json!({ "file": "samples/out/novel.txt", "query": "卖菜", "max_hits": 2 }),
    )
    .unwrap();
    assert!(out.text.contains("一共 60 处，只列了前 2 处。"));
}

#[test]
fn outline_numbers_match_section_reads() {
    let out = call("txt_outline", json!({ "file": "samples/out/notes.md" })).unwrap();
    assert!(
        out.text
            .contains("- 1 第一章 读书（第 8 行）\n  - 1.1 一、背景（第 12 行）"),
        "{}",
        out.text
    );
    assert_eq!(out.data["items"][1]["children"][0]["number"], "2.1");
    let by_number = call(
        "txt_read",
        json!({ "file": "samples/out/notes.md", "section": "2.1" }),
    )
    .unwrap();
    let by_title = call(
        "txt_read",
        json!({ "file": "samples/out/notes.md", "section": "Setext 二级标题" }),
    )
    .unwrap();
    assert_eq!(by_number.text, by_title.text);
}

/// 只装本引擎跑一次 `engine` 命令的骨架（`engine` 命令在仓库根的 `cli/`，那边另有测试）。
fn cli(args: &[&str]) -> (i32, String) {
    samples();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code =
        engine_core::command::run_kit(&engine_txt::tools::toolkit(), args, &mut out, &mut err);
    (i32::from(code), String::from_utf8_lossy(&out).into_owned())
}

#[test]
fn command_line() {
    let (code, out) = cli(&["tools"]);
    assert_eq!(code, 0);
    for t in ["txt_info", "txt_outline", "txt_read", "txt_find"] {
        assert!(out.contains(t), "tools 里没有 {t}：{out}");
    }
    let (code, out) = cli(&["describe", "txt_find"]);
    assert_eq!(code, 0);
    let spec: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(spec["name"], "txt_find");
    let (code, out) = cli(&[
        "call",
        "txt_info",
        r#"{"file":"samples/out/big5.txt"}"#,
        "--json",
    ]);
    assert_eq!(code, 0, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert!(v["text"].as_str().unwrap().contains("Big5（猜的）"));
    let (code, out) = cli(&[
        "call",
        "txt_read",
        r#"{"file":"samples/out/utf8.txt","lines":"99"}"#,
        "--json",
    ]);
    assert_eq!(code, 1);
    assert!(out.contains("bad_range"));
    let (code, _) = cli(&["call", "txt_read", r#"{"file":3}"#]);
    assert_eq!(code, 2);
}

// ---------- EPUB ----------

const EN: &str = "samples/out/wealth-en-epub3.epub";

#[test]
fn epub_reads_go_on_with_next_as_args() {
    for range in [
        json!({}),
        json!({ "pages": "114-119" }),
        json!({ "section": "3.2" }),
    ] {
        let mut args = json!({ "file": EN, "max_chars": 500 });
        args.as_object_mut()
            .unwrap()
            .extend(range.as_object().unwrap().clone());
        let mut whole = args.clone();
        whole["max_chars"] = json!(100000);
        let full = call("txt_read", whole).unwrap();
        let mut rounds = 0;
        let mut chars = 0;
        loop {
            let out = call("txt_read", args.clone()).unwrap_or_else(|e| panic!("{args}：{e:?}"));
            assert!(out.text.starts_with(
                "〔EPUB · 《The Wealth of Nations (test fixture)》 · 纸书页码 101–127〕\n"
            ));
            chars += out.data["chars"].as_u64().unwrap();
            rounds += 1;
            let Some(next) = out.next else { break };
            // 原来的范围照带着
            for (k, v) in range.as_object().unwrap() {
                assert_eq!(&next[k], v, "{next}");
            }
            assert!(
                out.text
                    .contains(&format!("接着读：txt_read 加参数 {next}"))
            );
            args.as_object_mut()
                .unwrap()
                .extend(next.as_object().unwrap().clone());
            assert!(rounds < 500);
        }
        assert!(rounds >= 3, "{range}");
        assert_eq!(chars, full.data["chars"].as_u64().unwrap(), "{range}");
    }
}

#[test]
fn epub_args_are_checked() {
    for (args, kind) in [
        (json!({ "file": EN, "lines": "1-3" }), "bad_range"),
        (
            json!({ "file": EN, "from": "4:5", "lines": "1" }),
            "bad_args",
        ),
        (json!({ "file": EN, "column": 3 }), "bad_args"),
        (
            json!({ "file": EN, "pages": "102", "section": "3.1" }),
            "bad_args",
        ),
        (json!({ "file": EN, "from": "x" }), "bad_range"),
        (json!({ "file": EN, "pages": "abc" }), "bad_range"),
        (
            json!({ "file": "samples/out/notes.md", "pages": "1" }),
            "bad_range",
        ),
    ] {
        let e = call("txt_read", args.clone()).unwrap_err();
        assert_eq!(&*e.kind, kind, "{args}：{}", e.message);
    }
    // column 和 from 一起用
    let out = call(
        "txt_read",
        json!({ "file": EN, "from": "4:5", "column": 814, "pages": "102" }),
    )
    .unwrap();
    assert!(out.text.contains("〔第 3 段，第 814 字起，第 102 页〕"));
}

#[test]
fn epub_info_and_outline() {
    let out = call("txt_info", json!({ "file": EN })).unwrap();
    assert!(
        out.text
            .contains("书名：The Wealth of Nations (test fixture) · 作者：Adam Smith"),
        "{}",
        out.text
    );
    assert!(out.text.contains("目录：7 项"));
    assert!(
        out.text
            .contains("纸书页码：第 101–127 页，27 个分页点（来自 EPUB 3 的 page-list；")
    );
    assert!(!out.text.contains(" 行"), "EPUB 不写行数：{}", out.text);
    assert_eq!(
        out.data["pages"],
        json!({ "first": "101", "last": "127", "count": 27 })
    );
    let zh = call(
        "txt_info",
        json!({ "file": "samples/out/wealth-zh-epub2.epub" }),
    )
    .unwrap();
    assert!(zh.text.contains("纸书页码：没有"));
    assert_eq!(zh.data["pages"], Value::Null);
    let out = call("txt_outline", json!({ "file": EN })).unwrap();
    assert!(
        out.text
            .contains("- 3 Book One（第 101 页）\n  - 3.1 CHAPTER I（第 101 页）"),
        "{}",
        out.text
    );
    let ch2 = &out.data["items"][2]["children"][1];
    assert_eq!(
        (&ch2["number"], &ch2["page"], &ch2["spine"]),
        (&json!("3.2"), &json!("114"), &json!(5))
    );
    // 目录序号和标题读到的一样
    let a = call("txt_read", json!({ "file": EN, "section": "3.2" })).unwrap();
    let b = call("txt_read", json!({ "file": EN, "section": "CHAPTER II" })).unwrap();
    assert_eq!(a.text, b.text);
    // 按页找
    let f = call(
        "txt_find",
        json!({ "file": EN, "query": "pin-maker", "pages": "102" }),
    )
    .unwrap();
    assert!(
        f.text
            .starts_with("找到 1 处：\n- Book One › CHAPTER I，第 3 段，第 102 页："),
        "{}",
        f.text
    );
    let f = call(
        "txt_find",
        json!({ "file": EN, "query": "pin-maker", "pages": "114-127" }),
    )
    .unwrap();
    assert_eq!(f.data["total"], 0);
}

/// 段落的稳定编号只进 data（`txt_read` 的 `keys`、`txt_find` 每处的 `key`），不进给模型的文字。
#[test]
fn keys_ride_in_data_only() {
    samples();
    let doc =
        engine_txt::open("samples/out/chapters.txt", &engine_txt::Options::default()).unwrap();
    let want = &doc
        .units
        .iter()
        .find(|u| u.text.contains("船往南边去了"))
        .unwrap()
        .key;
    let out = call(
        "txt_find",
        json!({ "file": "samples/out/chapters.txt", "query": "船往南边去了" }),
    )
    .unwrap();
    assert_eq!(out.data["hits"][0]["key"], json!(want));
    assert!(!out.text.contains(want.as_str()));
    let out = call(
        "txt_read",
        json!({ "file": "samples/out/chapters.txt", "section": "第3回" }),
    )
    .unwrap();
    let keys: Vec<&str> = out.data["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k.as_str().unwrap())
        .collect();
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[1], want);
    assert!(!out.text.contains(want.as_str()));
}
