//! 调用方开关、日志和用量。每个测试经 context 指定自己的底。

mod common;

use engine_core::{
    callers::{CallerKind, CallerReport, Counts, UsageReport},
    runtime::{Called, Context, Engine, Options},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn engine(dir: &Path, args: &[&str], extra: Value) -> (i32, String) {
    let mut context = json!({"ledger": dir});
    context
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let mut child = Command::new(common::bin())
        .args(args)
        .args(["--context", "-"])
        .current_dir(dir)
        .env("ENGINE_CACHE_DIR", dir.join("cache"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(context.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.code().is_some(), "{output:?}");
    (
        output.status.code().unwrap(),
        String::from_utf8(output.stdout).unwrap(),
    )
}

fn json_output(dir: &Path, args: &[&str], context: Value, expected_code: i32) -> Value {
    let mut args = args.to_vec();
    args.push("--json");
    let (code, out) = engine(dir, &args, context);
    assert_eq!(code, expected_code, "{args:?}: {out}");
    serde_json::from_str(&out).unwrap()
}

fn tool_is_listed(manifest: &Value, name: &str) -> bool {
    manifest["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool["name"] == name)
}

#[test]
fn help_lists_management_commands() {
    for flag in ["help", "--help"] {
        let output = Command::new(common::bin()).arg(flag).output().unwrap();
        assert!(output.status.success());
        let help = String::from_utf8(output.stderr).unwrap();
        assert!(help.contains("engine callers set"));
        assert!(help.contains("engine usage"));
    }
}

#[test]
fn defaults_match_the_reviewed_table() {
    let dir = tempfile::tempdir().unwrap();
    let report: CallerReport =
        serde_json::from_value(json_output(dir.path(), &["callers"], json!({}), 0)).unwrap();
    // 非 Mac 只少 PDF 的 17 件，图片识别仍在清单里。
    let total = if cfg!(target_os = "macos") { 88 } else { 71 };
    assert_eq!(report.tools.len(), total);
    assert_eq!(
        report
            .callers
            .iter()
            .map(|caller| caller.id.as_str())
            .collect::<Vec<_>>(),
        [
            "pith", "pomelo", "claude", "chatgpt", "gemini", "agy", "muse", "other"
        ]
    );
    let pith = ["web_tavily", "web_crawl", "web_map"];
    let pomelo = [
        "pdf_edit",
        "pdf_redact",
        "pdf_searchable",
        "pdf_compose_images",
        "pdf_assemble",
        "pdf_split",
        "txt_edit",
        "word_format",
        "word_style",
        "word_math_edit",
        "word_clean",
        "word_compare",
        "word_note",
        "word_ref",
        "word_readback",
        "ppt_template_info",
        "ppt_pages",
        "ppt_readback",
        "ppt_create",
        "ppt_edit",
        "ppt_object",
        "ppt_chart",
        "image_prep",
        "audio_prep",
        "image_render_svg",
        "web_search",
        "web_paper",
        "web_papers",
        "web_citations",
        "web_paper_pdf",
    ];
    let external = [
        "audio_transcribe_cloud",
        "pdf_mathpix",
        "web_tavily",
        "web_search",
        "web_crawl",
        "web_map",
        "web_paper",
        "web_papers",
        "web_citations",
        "web_paper_pdf",
    ];
    for caller in &report.callers {
        let (kind, names): (_, &[_]) = match caller.id.as_str() {
            "pith" => (CallerKind::App, &pith),
            "pomelo" => (CallerKind::App, &pomelo),
            _ => (CallerKind::Agent, &external),
        };
        assert_eq!(caller.kind, kind);
        let expected: BTreeSet<_> = names
            .iter()
            .copied()
            .filter(|name| cfg!(target_os = "macos") || !name.starts_with("pdf_"))
            .collect();
        let actual: BTreeSet<_> = report
            .tools
            .iter()
            .filter(|tool| !tool.callers[&caller.id].default)
            .map(|tool| tool.name.as_str())
            .collect();
        assert_eq!(actual, expected, "{}", caller.id);
        for tool in &report.tools {
            let cell = tool.callers[&caller.id];
            assert_eq!(cell.on, cell.default);
        }
    }
    for name in ["ppt_read", "ppt_find", "image_ocr", "image_find"] {
        let tool = report.tools.iter().find(|t| t.name == name).unwrap();
        assert!(tool.callers["pomelo"].on);
        if name.starts_with("image_") {
            assert!(tool.callers.values().all(|cell| cell.on));
        }
    }
    assert!(report.warning.is_none());
}

#[test]
fn renamed_tool_inherits_old_switch_unless_the_new_name_is_set() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let file = dir.join("engine/callers.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(
        &file,
        json!({"version":1,"callers":{
            "pith":{"word_check":false},
            "pomelo":{"word_check":false,"word_count":true}
        }})
        .to_string(),
    )
    .unwrap();
    let report: CallerReport =
        serde_json::from_value(json_output(dir, &["callers"], json!({}), 0)).unwrap();
    assert!(!report.tools.iter().any(|t| t.name == "word_check"));
    let tool = report
        .tools
        .iter()
        .find(|t| t.name == "word_count")
        .unwrap();
    assert!(!tool.callers["pith"].on);
    assert!(tool.callers["pomelo"].on);
    assert!(!tool_is_listed(
        &json_output(dir, &["tools"], json!({"caller":"pith"}), 0),
        "word_count"
    ));
    assert!(tool_is_listed(
        &json_output(dir, &["tools"], json!({"caller":"pomelo"}), 0),
        "word_count"
    ));

    // 只存旧名：旧版 engine 只认它，重开时也只删它，存两份会被另一份盖回来
    json_output(
        dir,
        &["callers", "set", "claude", "txt_read", "off"],
        json!({}),
        0,
    );
    let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(saved["callers"]["pith"], json!({"word_check":false}));
    assert_eq!(saved["callers"]["pomelo"], json!({"word_check":true}));

    json_output(
        dir,
        &["callers", "set", "pith", "word_count", "on"],
        json!({}),
        0,
    );
    assert!(tool_is_listed(
        &json_output(dir, &["tools"], json!({"caller":"pith"}), 0),
        "word_count"
    ));
    let saved: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    assert!(saved["callers"]["pith"].get("word_check").is_none());
}

#[test]
fn sets_a_tool_and_an_engine_and_resets_to_sparse_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let set = json_output(
        dir,
        &["callers", "set", "pomelo", "word_compare", "on"],
        json!({"caller":"ignored", "overrides":{"unknown_tool":{"disabled":true}}}),
        0,
    );
    assert!(tool_is_listed(&set, "word_compare"));
    let pomelo = json!({"app":"Pomelo Dev"});
    assert!(tool_is_listed(
        &json_output(dir, &["tools"], pomelo, 0),
        "word_compare"
    ));

    let group = if cfg!(target_os = "macos") {
        "pdf"
    } else {
        "web"
    };
    let set = json_output(
        dir,
        &["callers", "set", "claude", group, "off"],
        json!({}),
        0,
    );
    let selected: Vec<_> = set["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|tool| tool["engine"] == group)
        .collect();
    assert!(
        !selected.is_empty()
            && selected
                .iter()
                .all(|tool| tool["callers"]["claude"]["on"] == false)
    );
    let visible = json_output(dir, &["tools"], json!({"caller":"claude"}), 0);
    assert!(
        visible["tools"]
            .as_array()
            .unwrap()
            .iter()
            .all(|tool| tool["engine"] != group)
    );

    let reset = json_output(dir, &["callers", "reset", "claude"], json!({}), 0);
    assert!(reset["tools"].as_array().unwrap().iter().all(|tool| {
        let cell = &tool["callers"]["claude"];
        cell["on"] == cell["default"]
    }));
    let path = dir.join("engine/callers.json");
    let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        saved,
        json!({"version":1,"callers":{"pomelo":{"word_compare":true}}})
    );

    for (args, extra) in [
        (
            &["callers", "set", "pomelo", "word_compare", "on"][..],
            json!({"ledger":"off"}),
        ),
        (&["callers", "reset"][..], json!({"ledger":"off"})),
        (
            &["callers", "set", "unknown", "word_compare", "on"][..],
            json!({}),
        ),
        (
            &["callers", "set", "pomelo", "unknown", "on"][..],
            json!({}),
        ),
        (
            &["callers", "set", "pomelo", "word_compare", "yes"][..],
            json!({}),
        ),
        (&["tools"][..], json!({"caller":"unknown"})),
    ] {
        let bad = json_output(dir, args, extra, 2);
        assert_eq!(bad["error"]["kind"], "bad_args");
    }
    let (code, table) = engine(dir, &["callers"], json!({}));
    assert_eq!(code, 0);
    assert!(table.contains("引擎\t工具\t短名") && table.contains("开*"));
    json_output(dir, &["callers", "reset"], json!({}), 0);
    let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(saved, json!({"version":1,"callers":{}}));
}

#[test]
fn switches_hide_tools_and_app_overrides_cannot_enable_them() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    for caller in ["pith", "pomelo", "other"] {
        json_output(
            dir,
            &["callers", "set", caller, "txt_info", "off"],
            json!({}),
            0,
        );
        let context = json!({"caller":caller});
        let (code, list) = engine(dir, &["list"], context.clone());
        assert_eq!(code, 0);
        assert!(!list.contains("txt_info"));
        let manifest = json_output(dir, &["tools"], context.clone(), 0);
        assert!(!tool_is_listed(&manifest, "txt_info"));
        let (code, index) = engine(dir, &["tools", "--index"], context.clone());
        assert_eq!(code, 0);
        assert!(!index.contains("txt_info："));
        for args in [
            &["describe", "txt_info"][..],
            &["call", "txt_info", "{}"][..],
        ] {
            let disabled = json_output(dir, args, context.clone(), 1);
            assert_eq!(disabled["error"]["kind"], "disabled");
            assert_eq!(disabled["error"]["retry"], false);
        }
    }
    let (code, list) = engine(dir, &["list"], json!({"ledger":"off"}));
    assert_eq!(code, 0);
    assert!(list.contains("txt_info"));
    assert!(tool_is_listed(
        &json_output(dir, &["tools"], json!({"ledger":"off"}), 0),
        "txt_info"
    ));
    let force_on = json!({"caller":"pith","overrides":{"txt_info":{"disabled":false}}});
    let disabled = json_output(dir, &["call", "txt_info", "{}"], force_on.clone(), 1);
    assert_eq!(disabled["error"]["kind"], "disabled");
    assert!(!tool_is_listed(
        &json_output(dir, &["tools"], force_on, 0),
        "txt_info"
    ));

    let app_hidden = json!({"caller":"pith","overrides":{"txt_info":{"disabled":true}}});
    let unknown = json_output(dir, &["call", "txt_info", "{}"], app_hidden, 2);
    assert_eq!(unknown["error"]["message"], "没有这个工具。");
    let app_hidden_only = json!({"caller":"claude","overrides":{"txt_info":{"disabled":true}}});
    let unknown = json_output(dir, &["call", "txt_info", "{}"], app_hidden_only, 2);
    assert_eq!(unknown["error"]["message"], "没有这个工具。");
}

#[test]
fn call_log_records_results_and_usage_without_file_details() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let file = dir.join("example.txt");
    fs::write(&file, "青山不改，绿水长流。").unwrap();
    let calls = dir.join("engine/calls");
    fs::create_dir_all(&calls).unwrap();
    let old = calls.join("2000-01-01.jsonl");
    fs::write(&old, "").unwrap();
    let context = json!({"caller":"claude","app":"Pith"});
    let params = json!({"file": file}).to_string();
    json_output(dir, &["call", "txt_info", &params], context.clone(), 0);
    let missing = json!({"file": dir.join("missing.txt")}).to_string();
    let error = json_output(dir, &["call", "txt_info", &missing], context.clone(), 1);
    assert_eq!(error["error"]["kind"], "file");
    let quote = json_output(
        dir,
        &["call", "txt_info", &params],
        json!({"caller":"claude","app":"Pith","overrides":{"txt_info":{"confirm":{"kind":"always"}}}}),
        3,
    );
    assert!(quote.get("quote").is_some());
    json_output(dir, &["call", "unknown_tool", "{}"], context.clone(), 2);
    assert!(!old.exists());
    let mut rows = Vec::new();
    let mut files: Vec<_> = fs::read_dir(calls)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort_unstable();
    for path in files {
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("example.txt") && !text.contains("missing.txt"));
        for line in text.lines() {
            let row: Value = serde_json::from_str(line).unwrap();
            let timestamp = row["t"].as_str().unwrap();
            assert_eq!(timestamp.len(), 20);
            assert!(timestamp.ends_with('Z'));
            assert_eq!(&timestamp[..10], path.file_stem().unwrap());
            rows.push(row);
        }
    }
    assert_eq!(rows.len(), 3);
    for (row, outcome) in rows.iter().zip(["ok", "file", "quote"]) {
        assert_eq!(row.as_object().unwrap().len(), 7);
        assert_eq!(row["caller"], "claude");
        assert_eq!(row["app"], "Pith");
        assert_eq!(row["tool"], "txt_info");
        assert_eq!(row["outcome"], outcome);
        assert!(row["ms"].is_u64());
        assert_eq!(row["usd"].as_f64(), Some(0.0));
    }
    let report: UsageReport =
        serde_json::from_value(json_output(dir, &["usage"], json!({}), 0)).unwrap();
    let counts = Counts {
        calls: 3,
        errors: 1,
        usd: 0.0,
    };
    assert_eq!(report.callers["claude"].last_24h, counts);
    assert_eq!(report.tools["txt_info"].callers["claude"].last_30d, counts);
    assert_eq!(report.tools["txt_info"].total.last_30d, counts);
    let (code, table) = engine(dir, &["usage"], json!({}));
    assert_eq!(code, 0);
    assert!(table.contains("txt_info / claude\t3 / 1 / 0.0000"));
    for service in ["tavily", "parallel", "deepseek", "qianfan"] {
        let rows = table
            .lines()
            .filter(|row| row.starts_with(&format!("web / {service}\t")))
            .count();
        assert_eq!(rows, 1, "{service}");
    }

    let bad = json_output(dir, &["call", "txt_info", "{"], context, 2);
    assert_eq!(bad["error"]["kind"], "bad_args");
    json_output(
        dir,
        &["call", "txt_info", &params],
        json!({"ledger":"off"}),
        0,
    );
    let report: UsageReport =
        serde_json::from_value(json_output(dir, &["usage"], json!({}), 0)).unwrap();
    assert_eq!(report.tools["txt_info"].total.last_24h.calls, 4);
    assert_eq!(report.tools["txt_info"].total.last_24h.errors, 2);
}

#[test]
fn corrupt_settings_use_defaults_and_report_a_warning() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let path = dir.join("engine/callers.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, b"partial JSON").unwrap();
    let report = json_output(dir, &["callers"], json!({}), 0);
    assert_eq!(report["warning"], "开关文件读不了，现在用的是默认值。");
    let tools = json_output(dir, &["tools"], json!({"caller":"pith"}), 0);
    assert!(tool_is_listed(&tools, "txt_info"));
    assert!(tool_is_listed(&tools, "web_find"));
    assert!(!tool_is_listed(&tools, "web_tavily"));
    let changed = json_output(
        dir,
        &["callers", "set", "pith", "txt_info", "off"],
        json!({}),
        0,
    );
    assert!(changed["warning"].is_null());
    assert_eq!(json_output(dir, &["callers"], json!({}), 0), changed);
}

#[test]
fn runtime_uses_the_same_reports_and_switches() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.txt");
    fs::write(&file, "青山不改。").unwrap();
    let ledger = dir.path().to_str();
    let client = Engine::at(common::bin());
    // Pith 默认已开新搜索，Pomelo 默认关；这里打开 Pomelo 那一格测试开关生效
    client
        .set_caller("pomelo", "web_search", true, ledger)
        .unwrap();
    let search_tools = client
        .manifest(&Context {
            caller: Some("pomelo".into()),
            ledger: ledger.map(str::to_owned),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(search_tools.get("web_search").unwrap().spec.rates.len(), 3);
    let original = client.callers(ledger).unwrap();
    let changed = client
        .set_caller("claude", "txt_info", false, ledger)
        .unwrap();
    assert_ne!(original, changed);
    let context = Context {
        caller: Some("claude".into()),
        app: Some("Pith".into()),
        ledger: ledger.map(str::to_owned),
        read: vec![file.clone()],
        ..Default::default()
    };
    assert!(client.manifest(&context).unwrap().get("txt_info").is_none());
    let result = client
        .call(
            "txt_info",
            &json!({"file":file}),
            &context,
            &Options::default(),
        )
        .unwrap();
    assert!(matches!(result, Called::Failed(error) if error.kind == "disabled"));
    assert_eq!(
        client.reset_callers(Some("claude"), ledger).unwrap(),
        original
    );
    assert!(client.manifest(&context).unwrap().get("txt_info").is_some());
    assert_eq!(
        client.usage(ledger).unwrap().tools["txt_info"].callers["claude"]
            .last_24h
            .errors,
        1
    );
    assert!(
        client
            .set_caller("claude", "txt_info", false, Some("off"))
            .is_err()
    );
}
