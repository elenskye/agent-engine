use super::demo;
use engine_core::{
    Cancel,
    call::{
        Approve, AttachmentContent, Ctx, Files, Keys, Kit, LocalHost, NamedTempFile, Prices, Quote,
        ToolError, Zeroizing,
    },
    command::run_kit,
    overrides::Override,
    spend::Ledger,
    tool::{Confirm, ToolSpec},
};
use serde_json::{Value, json};
use std::{fs, io::Write, path::Path};

/// App 一侧的宿主：同意确认，交一个模拟密钥。
struct Host;

impl Approve for Host {
    fn ask(&self, _: &ToolSpec, _: Option<&Quote>) -> bool {
        true
    }
}

impl Files for Host {
    fn read(&self, path: &str) -> Result<Vec<u8>, ToolError> {
        fs::read(path).map_err(|_| ToolError::of("file"))
    }
}

impl Keys for Host {
    fn get(&self, _: &str) -> Option<Zeroizing<String>> {
        Some(Zeroizing::new("demo".into()))
    }
}

#[test]
fn all_manifest_examples_run() {
    let ctx = Ctx {
        cancel: &Cancel::new(),
        keys: &Host,
        files: &Host,
        approve: &Host,
        prices: &Prices::default(),
        progress: &|_| {},
    };
    demo().check_examples(&ctx).unwrap();
}

#[test]
fn local_host_runs_free_examples_and_errors_come_from_the_manifest() {
    let demo = demo()
        .with_overrides(&serde_json::from_value(json!({"demo_meter": {"disabled": true}})).unwrap())
        .unwrap();
    let host = LocalHost { yes: true };
    let cancel = Cancel::new();
    demo.check_examples(&host.ctx(&cancel)).unwrap();

    let error = demo
        .call(
            "demo_read",
            &json!({"file": "examples/demo/missing.txt"}),
            &host.ctx(&cancel),
        )
        .unwrap_err();
    assert_eq!(
        (&*error.kind, &*error.message, error.retry),
        ("file", "文件读不了。", false)
    );
    let mut binary = NamedTempFile::new().unwrap();
    binary.write_all(&[0xff, 0xfe, 0x00]).unwrap();
    let error = demo
        .call(
            "demo_find",
            &json!({"file": binary.path().to_str().unwrap(), "query": "x"}),
            &host.ctx(&cancel),
        )
        .unwrap_err();
    assert_eq!(
        (&*error.kind, &*error.message, &*error.hint),
        ("not_text", "文件不是 UTF-8 文本。", "请换一份 UTF-8 文本。")
    );
}

#[test]
fn temporary_attachments_are_cleaned_up_when_released() {
    let host = LocalHost::default();
    let cancel = Cancel::new();
    let result = demo()
        .call(
            "demo_read",
            &json!({"file": "examples/demo/sample.txt", "attachment": "temp_file"}),
            &host.ctx(&cancel),
        )
        .unwrap();
    let AttachmentContent::TempFile(file) = &result.attachments[0].content else {
        panic!("预期临时文件附件");
    };
    let path = file.path().to_owned();
    assert_eq!(fs::read(&path).unwrap(), include_bytes!("sample.txt"));
    drop(result);
    assert!(!path.exists());
}

#[test]
fn find_returns_original_text_and_locations() {
    let host = LocalHost::default();
    let cancel = Cancel::new();
    let output = demo()
        .call(
            "demo_find",
            &json!({"file": "examples/demo/sample.txt", "query": "self-attention", "context": 5}),
            &host.ctx(&cancel),
        )
        .unwrap();
    let hit = &output.data["hits"][0];
    assert_eq!(hit["matched"], "self-\nattention");
    assert_eq!(
        (&hit["before"], &hit["after"]),
        (&json!("uses "), &json!(" in E"))
    );
    assert_eq!(hit["location"], json!({"paragraph": 2, "line": 5}));
    assert_eq!(
        (&hit["how"], &hit["source"]),
        (&json!("phrase"), &json!("text"))
    );
    assert!(output.text.starts_with("找到 1 处："));
}

/// 只装 demo 跑一次 `engine` 命令，交回退出码、标准输出（JSON；不是 JSON 时是字符串）和标准错误。
fn cli(args: &[&str]) -> (u8, Value, String) {
    cli_with(&demo(), args)
}

fn cli_with(kit: &dyn Kit, args: &[&str]) -> (u8, Value, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_kit(kit, args, &mut out, &mut err);
    let text = String::from_utf8(out).unwrap();
    let stdout = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (code, stdout, String::from_utf8(err).unwrap())
}

#[test]
fn cli_lists_describes_and_calls() {
    let (code, all, _) = cli(&["tools"]);
    assert_eq!(code, 0);
    assert_eq!(all["version"], engine_core::VERSION);
    let tools = all["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 4);
    let meter = &tools[3];
    assert_eq!(
        (&meter["name"], &meter["engine"], &meter["title"]),
        (&json!("demo_meter"), &json!("demo"), &json!("模拟按项计费"))
    );
    assert_eq!(
        (&meter["cost"], &meter["confirm"]),
        (
            &json!({"kind": "metered", "service": "demo", "unit": "项", "usd_per_unit": 0.01}),
            &json!({"kind": "always"})
        )
    );
    let (code, list, _) = cli(&["list"]);
    assert_eq!(code, 0);
    assert_eq!(list.as_str().unwrap().lines().count(), 4);
    let (code, spec, _) = cli(&["describe", "demo_find"]);
    assert_eq!((code, &spec["name"]), (0, &json!("demo_find")));
    assert!(spec.get("details").is_none(), "describe 交拼好的长版");

    let echo = r#"{"text":"你好","style":"upper"}"#;
    let (code, result, _) = cli(&["call", "demo_echo", echo, "--json"]);
    assert_eq!(code, 0);
    assert_eq!(
        result,
        json!({"text": "你好", "data": {"text": "你好"}, "usage": null, "next": null})
    );
    // 不加 --json 印给人和 Agent 看的文字
    let (code, text, _) = cli(&["call", "demo_echo", echo]);
    assert_eq!((code, text), (0, json!("你好\n")));
    let (code, result, _) = cli(&[
        "call",
        "demo_find",
        r#"{"file":"examples/demo/sample.txt","query":"認知"}"#,
        "--json",
    ]);
    assert_eq!((code, &result["data"]["total"]), (0, &json!(2)));
}

#[test]
fn cli_quotes_charges_and_reports_errors_with_exit_codes() {
    // 花钱的不加 --yes：只报价，退出码 3，实现没跑（没有密钥也不报 auth）。
    let (code, reply, _) = cli(&["call", "demo_meter", r#"{"units":2}"#, "--json"]);
    assert_eq!(code, 3);
    assert_eq!(reply["tool"], "demo_meter");
    assert_eq!(
        reply["quote"],
        json!({"service": "demo", "unit": "项", "units": 2.0, "usd": 0.02})
    );
    assert!(reply["hint"].as_str().unwrap().contains("--yes"));
    let (code, text, _) = cli(&["call", "demo_meter", r#"{"units":2}"#]);
    assert_eq!(code, 3);
    assert!(text.as_str().unwrap().contains("--yes"), "{text}");
    // 加了 --yes 才执行；密钥只从 context 来，这里没交，所以是 auth 错误，退出码 1。
    let (code, reply, _) = cli(&["call", "demo_meter", r#"{"units":2}"#, "--yes", "--json"]);
    assert_eq!((code, &reply["error"]["kind"]), (1, &json!("auth")));
    // 报价为零不用确认。
    let (code, reply, _) = cli(&["call", "demo_meter", r#"{"units":0}"#, "--json"]);
    assert_eq!((code, &reply["data"]), (0, &json!({"units": 0})));

    // 参数不对、工具不认得：JSON 里的 bad_args，退出码 2
    for args in [
        &["call", "demo_echo", r#"{"text":1}"#, "--json"][..],
        &["call", "demo_echo", "not json", "--json"],
        &["call", "missing_tool", "{}", "--json"],
        &["describe", "missing_tool", "--json"],
    ] {
        let (code, reply, _) = cli(args);
        assert_eq!(
            (code, &reply["error"]["kind"]),
            (2, &json!("bad_args")),
            "{args:?}"
        );
    }
    // 命令本身用错：用法印在标准错误，退出码 2
    for args in [&["call", "demo_echo", "{}", "--bogus"][..], &["describe"]] {
        let (code, stdout, stderr) = cli(args);
        assert_eq!((code, &stdout), (2, &json!("")), "{args:?}");
        assert!(stderr.contains("用法"), "{args:?}");
    }
    let (code, reply, _) = cli(&["call", "demo_read", r#"{"file":"nope.txt"}"#, "--json"]);
    assert_eq!(
        (code, &reply["error"]["message"]),
        (1, &json!("文件读不了。"))
    );
    let (code, text, _) = cli(&["call", "demo_read", r#"{"file":"nope.txt"}"#]);
    assert_eq!(code, 1);
    assert!(text.as_str().unwrap().starts_with("出错（file）"), "{text}");
}

#[test]
fn cli_saves_attachments_without_overwriting() {
    let out = tempfile::tempdir().unwrap();
    let dir = out.path().to_str().unwrap();
    let call = |style: &str| {
        let args = format!(r#"{{"file":"examples/demo/sample.txt","attachment":"{style}"}}"#);
        let (code, reply, _) = cli(&["call", "demo_read", &args, "--out", dir, "--json"]);
        assert_eq!(code, 0, "{reply}");
        reply
    };
    let reply = call("temp_file");
    let saved = reply["attachments"][0]["path"].as_str().unwrap().to_owned();
    assert_eq!(fs::read(&saved).unwrap(), include_bytes!("sample.txt"));
    assert_eq!(reply["data"], json!({"bytes": 119}));
    // 同名文件已在：不覆盖，这一次的换个名字（-2）写在旁边。
    let reply = call("bytes");
    let second = reply["attachments"][0]["path"].as_str().unwrap();
    assert_ne!(second, saved);
    assert!(
        Path::new(second)
            .file_stem()
            .unwrap()
            .to_str()
            .unwrap()
            .ends_with("-2")
    );
    assert_eq!(fs::read(&saved).unwrap(), include_bytes!("sample.txt"));
    assert!(Path::new(second).is_file());
}

#[test]
fn cli_runs_cheap_paid_calls_and_asks_only_by_the_rule() {
    let dir = tempfile::tempdir().unwrap();
    let never = Override {
        confirm: Some(Confirm::Never),
        ..Override::default()
    };
    let toolkit = demo()
        .with_overrides(&[("demo_meter".to_string(), never)].into())
        .unwrap()
        .with_ledger(Ledger::At(dir.path().into()));
    let run = |units: u32, more: &[&str]| {
        let args = format!(r#"{{"units":{units}}}"#);
        let mut all = vec!["call", "demo_meter", &args, "--json"];
        all.extend_from_slice(more);
        let (code, reply, _) = cli_with(&toolkit, &all);
        (code, reply)
    };
    // $0.02：不用问，直接执行（没交 context，没有密钥，所以到了 auth）
    let (code, reply) = run(2, &[]);
    assert_eq!((code, &reply["error"]["kind"]), (1, &json!("auth")));
    // context 里交了密钥：照样不用问，执行、记账
    let context = dir.path().join("context.json");
    fs::write(&context, r#"{"keys":{"demo_key":"demo"}}"#).unwrap();
    let context = context.to_str().unwrap();
    let (code, reply) = run(2, &["--context", context]);
    assert_eq!((code, &reply["usage"]["usd"]), (0, &json!(0.02)), "{reply}");
    // $0.6：超过单次，只报价、说明为什么，退出码 3
    let (code, reply) = run(60, &["--context", context]);
    assert_eq!(code, 3);
    assert!(
        reply["why"].as_str().unwrap().contains("超过 $0.5"),
        "{reply}"
    );
    assert!(reply["hint"].as_str().unwrap().contains("--yes"));
}
