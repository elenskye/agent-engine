//! `engine` 命令：子命令、调用方的 context（允许读的文件、密钥、覆盖、附件放哪）、文字和 JSON 两种输出、长结果落文件、
//! 每个测试一个临时文件夹，账本也放在里面。

mod common;

use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

struct Run {
    code: i32,
    out: String,
    err: String,
}

fn engine(dir: &Path, args: &[&str], stdin: Option<&str>) -> Run {
    let mut child = Command::new(common::bin())
        .args(args)
        .current_dir(dir)
        .env("ENGINE_LEDGER_DIR", dir.join("ledger"))
        // 网页缓存、站点间隔也不碰共用的目录
        .env("ENGINE_CACHE_DIR", dir.join("cache"))
        // 环境变量里的密钥不算：外面的 Agent 只能用不花钱的工具
        .env("ENGINE_KEY_TAVILY", "tvly-not-a-key")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut input = child.stdin.take().unwrap();
        if let Some(text) = stdin {
            input.write_all(text.as_bytes()).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    Run {
        code: out.status.code().unwrap_or(-1),
        out: String::from_utf8_lossy(&out.stdout).into_owned(),
        err: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn temp() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn notes(dir: &Path) -> PathBuf {
    let file = dir.join("notes.md");
    fs::write(
        &file,
        "# 第一章\n\n青山不改，绿水长流。\n\n# 第二章\n\n后会有期，江湖再见。\n",
    )
    .unwrap();
    file
}

fn args(file: &Path, rest: &str) -> String {
    format!(
        r#"{{"file":{}{rest}}}"#,
        Value::from(file.to_str().unwrap())
    )
}

#[test]
fn renamed_word_tool_suggests_new_name() {
    let dir = temp();
    let run = engine(dir.path(), &["call", "word_check", "{}", "--json"], None);
    assert_eq!(run.code, 2);
    assert!(
        run.out.contains("已改名 word_count，参数不变"),
        "{}",
        run.out
    );
}

#[test]
fn version_list_and_tools() {
    let dir = temp();
    let run = engine(dir.path(), &["--version"], None);
    assert_eq!(run.code, 0);
    assert_eq!(run.out.trim(), format!("engine {}", engine_core_version()));

    let run = engine(dir.path(), &["version", "--json"], None);
    let v: Value = serde_json::from_str(&run.out).unwrap();
    assert_eq!(v["name"], "agent-engine");
    assert!(v["features"]["render"].is_boolean());
    assert_eq!(v["features"]["audio_local"], cfg!(feature = "audio-local"));

    let run = engine(dir.path(), &["list"], None);
    assert_eq!(run.code, 0);
    for tool in [
        "web_extract",
        "word_read",
        "word_count",
        "txt_find",
        "excel_read",
        "ppt_read",
        "ppt_find",
        "ppt_template_info",
        "ppt_pages",
        "ppt_readback",
        "ppt_create",
        "ppt_edit",
        "ppt_object",
        "ppt_chart",
        "excel_edit",
        "excel_create",
        "excel_sheet",
        "excel_format",
        "excel_chart",
        "excel_image",
        "excel_table",
        "excel_calc",
        "excel_pages",
        "image_info",
        "image_prep",
        "image_crop",
        "image_render_svg",
        "image_ocr",
        "image_find",
        "audio_info",
        "audio_prep",
        "audio_read",
        "audio_find",
        "audio_transcribe",
    ] {
        assert!(run.out.contains(tool), "list 里没有 {tool}");
    }
    let run = engine(
        dir.path(),
        &["list", "--context", "-"],
        Some(r#"{"app":"Pomelo"}"#),
    );
    assert!(
        run.out
            .contains("web_tavily  用 Tavily 搜  只看  （用 tavily 时花钱，要调用方给密钥）")
    );
    assert!(!run.out.lines().any(|line| line.starts_with("web_search  ")));
    assert!(
        run.out
            .lines()
            .any(|line| line.starts_with("audio_transcribe_cloud  "))
    );
    for tool in ["web_paper", "web_papers", "web_citations", "web_paper_pdf"] {
        assert!(
            !run.out
                .lines()
                .any(|line| line.starts_with(&format!("{tool}  "))),
            "Pomelo 默认不给 {tool}"
        );
    }
    assert!(run.out.contains(
        "web_fetch  读一个网页  只看  （用 tavily、parallel、deepseek 时花钱，要调用方给密钥）"
    ));
    let enabled = engine(
        dir.path(),
        &["callers", "set", "pomelo", "web_search", "on"],
        None,
    );
    assert_eq!(enabled.code, 0, "{}", enabled.out);
    let search = engine(
        dir.path(),
        &["describe", "web_search", "--context", "-"],
        Some(r#"{"app":"Pomelo"}"#),
    );
    assert_eq!(search.code, 0);
    let spec: Value = serde_json::from_str(&search.out).unwrap();
    assert_eq!(spec["cost"]["unit"], "search_fast");
    assert_eq!(spec["rates"].as_array().unwrap().len(), 3);
    assert_eq!(spec["rates"][2]["service"], "qianfan");
    #[cfg(target_os = "macos")]
    assert!(run.out.contains("pdf_find"));

    let run = engine(dir.path(), &["tools"], None);
    let v: Value = serde_json::from_str(&run.out).unwrap();
    assert_eq!(v["version"], engine_core_version());
    let tools = v["tools"].as_array().unwrap();
    let find = tools.iter().find(|t| t["name"] == "txt_find").unwrap();
    assert_eq!(find["engine"], "txt");
    assert!(find["params"]["properties"]["query"].is_object());

    let run = engine(dir.path(), &["describe", "txt_read"], None);
    let v: Value = serde_json::from_str(&run.out).unwrap();
    assert_eq!(v["name"], "txt_read");

    let run = engine(dir.path(), &["describe", "nope"], None);
    assert_eq!(run.code, 2);
    let run = engine(dir.path(), &["frobnicate"], None);
    assert_eq!(run.code, 2);
    assert!(run.err.contains("engine call"));
}

fn engine_core_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[test]
fn excel_create_and_edit_through_attachments() {
    let dir = temp();
    let run = engine(
        dir.path(),
        &[
            "call",
            "excel_create",
            r#"{"name":"预算","sheets":[{"name":"支出","rows":[["项目","金额"],["房租","3000"]]}]}"#,
            "--json",
            "--out",
            ".",
        ],
        None,
    );
    assert_eq!(run.code, 0, "{} {}", run.out, run.err);
    let created: Value = serde_json::from_str(&run.out).unwrap();
    assert_eq!(created["data"]["name"], "预算.xlsx");
    let original = dir.path().join("预算.xlsx");
    let before = fs::read(&original).unwrap();
    let edit = args(
        &original,
        r#","ops":[{"action":"set_cell","cell":"B2","value":"3200"}]"#,
    );
    let run = engine(
        dir.path(),
        &["call", "excel_edit", &edit, "--json", "--out", "."],
        None,
    );
    assert_eq!(run.code, 0, "{} {}", run.out, run.err);
    let edited: Value = serde_json::from_str(&run.out).unwrap();
    let attachment = Path::new(edited["attachments"][0]["path"].as_str().unwrap());
    assert_eq!(attachment.file_name().unwrap(), "预算-2.xlsx");
    assert_eq!(fs::read(&original).unwrap(), before);
    let run = engine(
        dir.path(),
        &["call", "excel_read", &args(attachment, r#","rows":"2""#)],
        None,
    );
    assert_eq!(run.code, 0, "{} {}", run.out, run.err);
    assert!(run.out.contains("2：A=房租 | B=3200"));
}

#[test]
fn call_prints_text_or_json() {
    let dir = temp();
    let file = notes(dir.path());
    let run = engine(
        dir.path(),
        &["call", "txt_find", &args(&file, r#","query":"江湖""#)],
        None,
    );
    assert_eq!(run.code, 0, "{}", run.out);
    assert!(run.out.contains("江湖"), "{}", run.out);
    assert!(!run.out.trim_start().starts_with('{'), "默认是文字");

    let run = engine(
        dir.path(),
        &[
            "call",
            "txt_find",
            &args(&file, r#","query":"江湖""#),
            "--json",
        ],
        None,
    );
    let v: Value = serde_json::from_str(&run.out).unwrap();
    assert!(v["data"]["hits"].as_array().is_some_and(|h| !h.is_empty()));

    // 参数从文件读
    let params = dir.path().join("args.json");
    fs::write(&params, args(&file, r#","query":"绿水""#)).unwrap();
    let at = format!("@{}", params.display());
    let run = engine(dir.path(), &["call", "txt_find", &at], None);
    assert_eq!(run.code, 0);
    assert!(run.out.contains("绿水"));

    // 错的参数：文字说明、退出码 2
    let run = engine(dir.path(), &["call", "txt_find", "{not json"], None);
    assert_eq!(run.code, 2);
    assert!(run.out.starts_with("出错（bad_args）"), "{}", run.out);
    let run = engine(
        dir.path(),
        &["call", "txt_find", r#"{"file":3}"#, "--json"],
        None,
    );
    assert_eq!(run.code, 2);
    let v: Value = serde_json::from_str(&run.out).unwrap();
    assert_eq!(v["error"]["kind"], "bad_args");
}

#[test]
fn a_named_file_is_read_by_its_name() {
    let dir = temp();
    let real = notes(dir.path());
    // 一份都不让读，只按名字给这一份
    let context = format!(
        r#"{{"read":[],"names":{{"笔记.md":{}}}}}"#,
        Value::from(real.to_str().unwrap())
    );
    let ok = engine(
        dir.path(),
        &[
            "call",
            "txt_find",
            r#"{"file":"笔记.md","query":"绿水长流"}"#,
            "--context",
            "-",
        ],
        Some(&context),
    );
    assert_eq!(ok.code, 0, "{}", ok.out);
    assert!(ok.out.contains("绿水长流"), "{}", ok.out);
    // 结果里只有名字，没有真路径
    assert!(!ok.out.contains(dir.path().to_str().unwrap()), "{}", ok.out);

    // 没给名字的照旧查 `read`：真路径也不让读
    let refused = engine(
        dir.path(),
        &["call", "txt_info", &args(&real, ""), "--context", "-"],
        Some(&context),
    );
    assert_eq!(refused.code, 1);
    // 名字指的文件没了
    let context = r#"{"read":[],"names":{"笔记.md":"/没有/这份.md"}}"#;
    let gone = engine(
        dir.path(),
        &[
            "call",
            "txt_info",
            r#"{"file":"笔记.md"}"#,
            "--context",
            "-",
        ],
        Some(context),
    );
    assert_eq!(gone.code, 1);
    assert!(gone.out.contains("出错（file）"), "{}", gone.out);
}

#[test]
fn context_limits_what_can_be_read() {
    let dir = temp();
    let allowed = dir.path().join("allowed");
    fs::create_dir(&allowed).unwrap();
    let inside = notes(&allowed);
    let outside = notes(dir.path());
    let context = format!(
        r#"{{"app":"测试","read":[{}]}}"#,
        Value::from(allowed.to_str().unwrap())
    );
    let ok = engine(
        dir.path(),
        &["call", "txt_info", &args(&inside, ""), "--context", "-"],
        Some(&context),
    );
    assert_eq!(ok.code, 0, "{}", ok.out);
    let refused = engine(
        dir.path(),
        &["call", "txt_info", &args(&outside, ""), "--context", "-"],
        Some(&context),
    );
    assert_eq!(refused.code, 1);
    assert!(
        refused.out.contains("不在调用方允许读的范围里"),
        "{}",
        refused.out
    );
    // 用 .. 绕出去也不行
    let sneaky = allowed.join("..").join("notes.md");
    let refused = engine(
        dir.path(),
        &["call", "txt_info", &args(&sneaky, ""), "--context", "-"],
        Some(&context),
    );
    assert_eq!(refused.code, 1);

    // context 写错了：退出码 2
    let run = engine(
        dir.path(),
        &["list", "--context", "-"],
        Some(r#"{"bogus":1}"#),
    );
    assert_eq!(run.code, 2);
    assert!(run.out.contains("context 不合规"));
    let run = engine(
        dir.path(),
        &["list", "--context", "-"],
        Some(r#"{"overrides":{"nope":{"disabled":true}}}"#),
    );
    assert_eq!(run.code, 2);
    assert!(run.out.contains("nope"));
    // 网页的 context：cache 能关，值不对就是写错了
    let run = engine(
        dir.path(),
        &["list", "--context", "-"],
        Some(r#"{"web":{"cache":false,"seen_urls":["https://example.com/"]}}"#),
    );
    assert_eq!(run.code, 0, "{}", run.out);
    let run = engine(
        dir.path(),
        &["list", "--context", "-"],
        Some(r#"{"web":{"cache":"no"}}"#),
    );
    assert_eq!(run.code, 2);
    assert!(run.out.contains("cache"), "{}", run.out);
}

#[test]
fn keys_only_come_from_the_context() {
    let dir = temp();
    // 对终端显式打开计费工具，再检查没有 context 的调用仍然拿不到密钥。
    let set = engine(
        dir.path(),
        &["callers", "set", "other", "web_tavily", "on"],
        None,
    );
    assert_eq!(set.code, 0, "{}", set.out);
    // 环境变量里有 ENGINE_KEY_TAVILY，也不用：没有密钥，花钱的工具报 auth，一个请求都不发
    let run = engine(
        dir.path(),
        &["call", "web_tavily", r#"{"query":"rust"}"#, "--json"],
        None,
    );
    assert_eq!(run.code, 1, "{}", run.out);
    let v: Value = serde_json::from_str(&run.out).unwrap();
    assert_eq!(v["error"]["kind"], "auth");
}

#[test]
fn cloud_transcribe_context_and_default_switch() {
    let dir = temp();
    let args = r#"{"file":"missing.wav"}"#;
    let run = engine(
        dir.path(),
        &["call", "audio_transcribe_cloud", args, "--json"],
        None,
    );
    assert_eq!(run.code, 1, "{}", run.out);
    assert_eq!(
        serde_json::from_str::<Value>(&run.out).unwrap()["error"]["kind"],
        "disabled"
    );
    let run = engine(
        dir.path(),
        &[
            "call",
            "audio_transcribe_cloud",
            args,
            "--json",
            "--context",
            "-",
        ],
        Some(r#"{"app":"Pith"}"#),
    );
    assert_eq!(run.code, 1, "{}", run.out);
    assert_eq!(
        serde_json::from_str::<Value>(&run.out).unwrap()["error"]["kind"],
        "auth"
    );
    let run = engine(
        dir.path(),
        &["list", "--context", "-"],
        Some(r#"{"audio":{"bad":true}}"#),
    );
    assert_eq!(run.code, 2, "{}", run.out);
    assert!(run.out.contains("bad"), "{}", run.out);
}

#[test]
fn overrides_can_ask_first_or_turn_tools_off() {
    let dir = temp();
    let file = notes(dir.path());
    let context = dir.path().join("context.json");
    fs::write(
        &context,
        r#"{"overrides":{"txt_info":{"confirm":{"kind":"always"}},"txt_outline":{"disabled":true}}}"#,
    )
    .unwrap();
    let ctx = context.to_str().unwrap();
    let ask = engine(
        dir.path(),
        &["call", "txt_info", &args(&file, ""), "--context", ctx],
        None,
    );
    assert_eq!(ask.code, 3, "{}", ask.out);
    assert!(ask.out.contains("要先问用户"));
    let yes = engine(
        dir.path(),
        &[
            "call",
            "txt_info",
            &args(&file, ""),
            "--context",
            ctx,
            "--yes",
        ],
        None,
    );
    assert_eq!(yes.code, 0, "{}", yes.out);
    let off = engine(
        dir.path(),
        &["call", "txt_outline", &args(&file, ""), "--context", ctx],
        None,
    );
    assert_eq!(off.code, 2);
    let list = engine(dir.path(), &["list", "--context", ctx], None);
    assert!(!list.out.contains("txt_outline"));
}

#[test]
fn long_text_goes_to_a_file() {
    let dir = temp();
    let file = dir.path().join("long.txt");
    fs::write(&file, "一二三四五六七八九十\n".repeat(500)).unwrap();
    let out = dir.path().join("out");
    let params = args(&file, "");
    let line = ["call", "txt_read", &params, "--max-inline", "100"];
    let line = [&line[..], &["--out", out.to_str().unwrap()]].concat();
    let run = engine(dir.path(), &line, None);
    assert_eq!(run.code, 0, "{}", run.out);
    assert!(run.out.contains("太长，只印了开头"), "{}", run.out);
    let full = out.join("txt_read-全文.md");
    let text = fs::read_to_string(&full).unwrap();
    assert!(text.chars().count() > 1000);
    assert!(run.out.chars().count() < 400, "{}", run.out);

    // 同一个 --out 再来：全文改名 -2、-3，照样说清只印了开头、全文在哪
    let run = engine(dir.path(), &line, None);
    assert!(run.out.contains("txt_read-全文-2.md）"), "{}", run.out);
    let run = engine(dir.path(), &[&line[..], &["--json"]].concat(), None);
    let reply: Value = serde_json::from_str(&run.out).unwrap();
    let path = reply["text_file"].as_str().unwrap();
    assert!(path.ends_with("txt_read-全文-3.md"), "{path}");
}

#[cfg(target_os = "macos")]
#[test]
fn pdf_tools_with_attachments_and_passwords() {
    use engine_pdf::samples::{LOCKED_PASSWORD, Sample};
    let dir = temp();
    let mixed = dir.path().join("mixed.pdf");
    fs::write(&mixed, Sample::Mixed.generate().unwrap()).unwrap();
    let run = engine(
        dir.path(),
        &[
            "call",
            "pdf_find",
            &args(&mixed, r#","query":"quiet valley""#),
        ],
        None,
    );
    assert_eq!(run.code, 0, "{}", run.out);
    assert!(run.out.contains("第 2 页"), "{}", run.out);

    let out = dir.path().join("pages");
    let context = format!(r#"{{"out":{}}}"#, Value::from(out.to_str().unwrap()));
    let run = engine(
        dir.path(),
        &[
            "call",
            "pdf_render",
            &args(&mixed, r#","page":1"#),
            "--context",
            "-",
        ],
        Some(&context),
    );
    assert_eq!(run.code, 0, "{}", run.out);
    let page = out.join("page-1.jpg");
    assert!(
        run.out.contains(&format!("附件：{}", page.display())),
        "{}",
        run.out
    );
    assert!(fs::metadata(&page).unwrap().len() > 1000);

    let locked = dir.path().join("locked.pdf");
    fs::write(&locked, Sample::Locked.generate().unwrap()).unwrap();
    let without = engine(
        dir.path(),
        &["call", "pdf_info", &args(&locked, ""), "--json"],
        None,
    );
    assert_ne!(without.code, 0, "{}", without.out);
    let key = format!("pdf_password:{}", locked.display());
    let context = format!(
        r#"{{"keys":{{{}:{}}}}}"#,
        Value::from(key.as_str()),
        Value::from(LOCKED_PASSWORD)
    );
    let with = engine(
        dir.path(),
        &["call", "pdf_info", &args(&locked, ""), "--context", "-"],
        Some(&context),
    );
    assert_eq!(with.code, 0, "{}", with.out);
    assert!(!with.out.contains(LOCKED_PASSWORD));
}

/// 给 Agent 的说明：名字和文件夹一样，提到的工具都真有（改了工具名要同一轮改说明）。
#[test]
fn skills_match_the_tools() {
    let dir = temp();
    let run = engine(dir.path(), &["callers", "--json"], None);
    let v: Value = serde_json::from_str(&run.out).unwrap();
    let names: Vec<&str> = v["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../skills");
    let mut seen = 0;
    for entry in fs::read_dir(&root).unwrap() {
        let folder = entry.unwrap().path();
        let name = folder.file_name().unwrap().to_str().unwrap().to_owned();
        let text = fs::read_to_string(folder.join("SKILL.md")).unwrap();
        assert!(
            text.starts_with(&format!("---\nname: {name}\ndescription: ")),
            "{name} 的开头不对"
        );
        let engine = name.strip_prefix("engine-").unwrap();
        // 正文里 `pdf_xxx` 这样的词都得是真的工具
        for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
            if let Some(rest) = word.strip_prefix(&format!("{engine}_"))
                && !rest.is_empty()
                && !word.contains("password")
                && cfg!(target_os = "macos") | (engine != "pdf")
            {
                assert!(names.contains(&word), "{name} 提到的 {word} 不是工具");
            }
        }
        seen += 1;
    }
    assert_eq!(seen, 8);
}

#[test]
fn calls_without_context_use_the_other_switches() {
    let dir = temp();
    let assert_hidden = |tool: &str| {
        let list = engine(dir.path(), &["list"], None);
        assert_eq!(list.code, 0, "{}", list.out);
        assert!(
            !list
                .out
                .lines()
                .any(|line| line.split_whitespace().next() == Some(tool))
        );
        let tools = engine(dir.path(), &["tools"], None);
        assert_eq!(tools.code, 0, "{}", tools.out);
        let manifest: Value = serde_json::from_str(&tools.out).unwrap();
        assert!(
            !manifest["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|spec| spec["name"] == tool)
        );
        let disabled = engine(dir.path(), &["call", tool, "{}", "--json"], None);
        assert_eq!(disabled.code, 1, "{}", disabled.out);
        let body: Value = serde_json::from_str(&disabled.out).unwrap();
        assert_eq!(body["error"]["kind"], "disabled");
    };
    let tool = if cfg!(target_os = "macos") {
        "pdf_mathpix"
    } else {
        "web_tavily"
    };
    assert_hidden(tool);

    let context = serde_json::json!({"ledger": dir.path().join("ledger")}).to_string();
    let set = engine(
        dir.path(),
        &[
            "callers",
            "set",
            "other",
            "txt_info",
            "off",
            "--context",
            "-",
        ],
        Some(&context),
    );
    assert_eq!(set.code, 0, "{}", set.out);
    assert_hidden("txt_info");
}

/// App 这一头（`engine_core::runtime`）：读清单、调用、附件在临时文件夹、要先问、限读、取消。
#[test]
fn apps_call_through_the_runtime_client() {
    use engine_core::runtime::{Called, Context, Engine, Options};
    use serde_json::json;
    let dir = temp();
    let file = notes(dir.path());
    let engine = Engine::at(common::bin());
    let (version, _) = engine.version().unwrap();
    assert_eq!(version, engine_core_version());

    let mut context = Context {
        app: Some("测试".into()),
        read: vec![file.clone()],
        ledger: Some("off".into()),
        ..Default::default()
    };
    let manifest = engine.manifest(&context).unwrap();
    assert_eq!(manifest.version, version);
    assert_eq!(manifest.get("txt_find").unwrap().engine, "txt");
    assert!(manifest.get("txt_find").unwrap().spec.summary.is_some());

    let found = engine
        .call(
            "txt_find",
            &json!({"file": file, "query": "后会有期"}),
            &context,
            &Options::default(),
        )
        .unwrap();
    let Called::Done(done) = found else {
        panic!("{found:?}")
    };
    assert!(done.text.contains("第二章"), "{}", done.text);

    // 不在 read 里的读不了
    let other = dir.path().join("other.md");
    fs::write(&other, "别的").unwrap();
    let denied = engine
        .call(
            "txt_info",
            &json!({"file": other}),
            &context,
            &Options::default(),
        )
        .unwrap();
    assert!(
        matches!(denied, Called::Failed(ref e) if e.kind == "file"),
        "{denied:?}"
    );

    // 覆盖要求先问：交回报价，yes 了再跑
    context.overrides.insert(
        "txt_info".into(),
        serde_json::from_value(json!({"confirm": {"kind": "always"}})).unwrap(),
    );
    let ask = engine
        .call(
            "txt_info",
            &json!({"file": file}),
            &context,
            &Options::default(),
        )
        .unwrap();
    assert!(matches!(ask, Called::Quote { .. }), "{ask:?}");
    let yes = engine
        .call(
            "txt_info",
            &json!({"file": file}),
            &context,
            &Options {
                yes: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(matches!(yes, Called::Done(_)), "{yes:?}");

    // 先取消了：交回 cancelled 或者没结果，不会挂住
    let cancel = engine_core::Cancel::new();
    cancel.cancel();
    let started = std::time::Instant::now();
    let _ = engine.call(
        "txt_read",
        &json!({"file": file}),
        &context,
        &Options {
            cancelled: Some(&|| cancel.is_cancelled()),
            ..Default::default()
        },
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
}

#[cfg(target_os = "macos")]
#[test]
fn runtime_attachments_live_until_the_result_is_dropped() {
    use engine_core::runtime::{Called, Context, Engine, Options};
    use engine_pdf::samples::Sample;
    use serde_json::json;
    let dir = temp();
    let mixed = dir.path().join("mixed.pdf");
    fs::write(&mixed, Sample::Mixed.generate().unwrap()).unwrap();
    let engine = Engine::at(common::bin());
    let context = Context {
        read: vec![dir.path().to_path_buf()],
        ledger: Some("off".into()),
        ..Default::default()
    };
    let called = engine
        .call(
            "pdf_render",
            &json!({"file": mixed, "page": 1}),
            &context,
            &Options::default(),
        )
        .unwrap();
    let Called::Done(done) = called else {
        panic!("{called:?}")
    };
    let page = done.attachments[0].clone();
    assert_eq!(page.filename(), "page-1.jpg");
    assert_eq!(page.mime_type, "image/jpeg");
    assert!(fs::metadata(&page.path).unwrap().len() > 1000);
    drop(done);
    assert!(!page.path.exists());
}

/// 短说明（core `docs/design.md` §1.1）：`engine tools` 默认短版，`--full` 长版；全家短版不超过长版的 45%。
#[test]
fn tools_are_brief_by_default() {
    fn words(schema: &Value) -> usize {
        let own = schema["description"]
            .as_str()
            .map_or(0, |d| d.chars().count());
        let props = schema["properties"]
            .as_object()
            .map_or(0, |p| p.values().map(words).sum());
        own + props + schema.get("items").map_or(0, words)
    }
    let size = |out: &str| -> usize {
        let v: Value = serde_json::from_str(out).unwrap();
        v["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| {
                assert!(t.get("details").is_none(), "交出去的没有 details");
                t["description"].as_str().unwrap().chars().count() + words(&t["params"])
            })
            .sum()
    };
    let dir = temp();
    let brief = engine(dir.path(), &["tools"], None);
    let full = engine(dir.path(), &["tools", "--full"], None);
    assert_eq!((brief.code, full.code), (0, 0));
    let (b, f) = (size(&brief.out), size(&full.out));
    assert!(b * 100 <= f * 45, "短版 {b} 字，长版 {f} 字");
    // describe 是长版
    let run = engine(dir.path(), &["describe", "excel_edit"], None);
    let spec: Value = serde_json::from_str(&run.out).unwrap();
    let all: Value = serde_json::from_str(&full.out).unwrap();
    let long = all["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "excel_edit")
        .unwrap();
    assert_eq!(spec["description"], long["description"]);
    eprintln!("短版 {b} 字，长版 {f} 字");
}

/// 全家预算直接读原清单，包含未编入当前平台或被调用方关闭的工具。
#[test]
fn tool_definition_budgets() {
    use engine_core::{
        overrides::to_openai,
        tool::{Detail, ToolSpec, definition_estimate, estimate, index},
    };
    // 豁免名单只许减，新工具不许进。
    const EXEMPT: &[&str] = &["excel_format", "pdf_edit"];
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engines");
    let mut specs = Vec::<ToolSpec>::new();
    for engine in [
        "audio", "excel", "image", "pdf", "ppt", "txt", "web", "word",
    ] {
        for entry in fs::read_dir(root.join(engine).join("tools")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "json") {
                specs.push(serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap());
            }
        }
    }
    specs.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(specs.len(), 88);
    assert!(specs.iter().all(|spec| spec.summary.is_some()));
    let directory = estimate(&index(&specs));
    assert!(directory <= 2200, "目录 {directory}");
    // 每件定义按 OpenAI 的 function 对象紧凑 JSON 估算，去掉外层 type。
    let before: usize = specs
        .iter()
        .map(|spec| definition_estimate(&spec.render(Detail::Brief)))
        .sum();
    let exported = to_openai(&specs);
    let mut after = 0;
    let mut over = Vec::new();
    for (spec, value) in specs.iter().zip(&exported) {
        let size = estimate(&value["function"].to_string());
        after += size;
        if size > 1000 {
            eprintln!("{} {size}", spec.name);
            over.push(spec.name.as_str());
        }
    }
    assert_eq!(over, EXEMPT);
    assert!(after < before, "导出压缩前 {before}，压缩后 {after}");
    eprintln!("目录 {directory}，导出压缩前 {before}，压缩后 {after}");
}

#[test]
fn tools_index_matches_filtered_manifest() {
    let dir = temp();
    let context = r#"{"app":"Pomelo","overrides":{"txt_read":{"disabled":true}}}"#;
    let manifest = engine(dir.path(), &["tools", "--context", "-"], Some(context));
    let listing = engine(
        dir.path(),
        &["tools", "--index", "--context", "-"],
        Some(context),
    );
    assert_eq!((manifest.code, listing.code), (0, 0));
    let json: Value = serde_json::from_str(&manifest.out).unwrap();
    let tools = json["tools"].as_array().unwrap();
    let mut expected = Vec::new();
    let mut previous = "";
    for tool in tools {
        let engine = tool["engine"].as_str().unwrap();
        if engine != previous {
            if !expected.is_empty() {
                expected.push(String::new());
            }
            expected.push(engine.into());
            previous = engine;
        }
        expected.push(format!(
            "{}：{}",
            tool["name"].as_str().unwrap(),
            tool["summary"].as_str().unwrap()
        ));
    }
    assert_eq!(listing.out, expected.join("\n") + "\n");
    assert!(!listing.out.contains("txt_read："));
    let conflict = engine(dir.path(), &["tools", "--index", "--full"], None);
    assert_eq!(conflict.code, 2);
    assert!(conflict.err.contains("--index"));
}

#[test]
fn transcripts_commands_and_audio_read() {
    use engine_audio::{samples, store::Store, transcript::Segment};
    use engine_core::spend::Ledger;
    let dir = temp();
    let file = dir.path().join("recording.wav");
    fs::write(&file, b"fake recording").unwrap();
    let store = Store::at(&Ledger::At(dir.path().join("ledger"))).unwrap();
    let segments = vec![Segment {
        n: 1,
        start_ms: 0,
        end_ms: 1000,
        speaker: None,
        text: "测试稿".into(),
        seam: false,
        words: vec![],
    }];
    samples::fake_transcript(&store, &file, segments.clone()).unwrap();
    let call = engine(
        dir.path(),
        &["call", "audio_read", &args(&file, ""), "--json"],
        None,
    );
    assert_eq!(call.code, 0, "{}", call.out);
    assert!(call.out.contains("测试稿"));
    let forbidden = engine(
        dir.path(),
        &[
            "call",
            "audio_read",
            &args(&file, ""),
            "--json",
            "--context",
            "-",
        ],
        Some(r#"{"read":[]}"#),
    );
    assert_eq!(forbidden.code, 1);
    let list = engine(dir.path(), &["transcripts", "list", "--json"], None);
    assert_eq!(list.code, 0, "{}", list.err);
    assert!(!list.out.contains("测试稿") && !list.out.contains("recording.wav"));
    assert!(list.out.contains("local"));
    let alternate = serde_json::json!({"ledger":dir.path().join("alternate")}).to_string();
    let list = engine(
        dir.path(),
        &["--json", "--context", "-", "transcripts", "list"],
        Some(&alternate),
    );
    assert_eq!(list.code, 0);
    assert_eq!(
        serde_json::from_str::<Value>(&list.out).unwrap()["recordings"],
        serde_json::json!([])
    );
    // 没有留底时清理的结果也是同一个样子
    let off = engine(
        dir.path(),
        &["transcripts", "clear", "--yes", "--json", "--context", "-"],
        Some(r#"{"ledger":"off"}"#),
    );
    assert_eq!(off.code, 0, "{}", off.err);
    assert_eq!(
        serde_json::from_str::<Value>(&off.out).unwrap(),
        serde_json::json!({"recordings":[],"removed":0,"skipped":0})
    );
    let clear = engine(dir.path(), &["transcripts", "clear", "--json"], None);
    assert_eq!(clear.code, 0);
    assert_eq!(store.list().unwrap().len(), 1);
    let older = engine(
        dir.path(),
        &["transcripts", "clear", "--older-than", "1", "--yes"],
        None,
    );
    assert_eq!(older.code, 0);
    assert_eq!(store.list().unwrap().len(), 1);
    let forget = engine(
        dir.path(),
        &["transcripts", "forget", file.to_str().unwrap(), "--json"],
        None,
    );
    assert_eq!(forget.code, 0, "{}", forget.err);
    assert!(store.list().unwrap().is_empty());
    samples::fake_transcript(&store, &file, segments).unwrap();
    let clear = engine(
        dir.path(),
        &["transcripts", "clear", "--yes", "--json"],
        None,
    );
    assert_eq!(clear.code, 0);
    assert!(store.list().unwrap().is_empty());
}

#[cfg(all(target_os = "macos", feature = "audio-local"))]
#[test]
#[ignore = "需要本机模型和对话 WAV，启动真实 engine 进程"]
fn audio_transcribe_sigterm_resume() {
    use engine_audio::{
        samples,
        store::{self, Store},
    };
    use engine_core::{Cancel, spend::Ledger};
    use serde_json::json;
    use std::io::{BufRead, BufReader};
    let dir = temp();
    let source_dir = std::env::var_os("ENGINE_AUDIO_SAMPLE_DIR").map(PathBuf::from);
    if source_dir.is_none() {
        samples::dialogues(dir.path()).unwrap();
    }
    let wav = fs::read(
        source_dir
            .as_deref()
            .unwrap_or(dir.path())
            .join("dialogue-zh.wav"),
    )
    .unwrap();
    // 生成样本由 samples::wav 写出，固定 PCM16 WAV 头。
    assert_eq!(&wav[36..40], b"data");
    let pcm: Vec<_> = wav[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect();
    let file = dir.path().join("long.wav");
    samples::wav(&file, 16000, 1, &pcm.repeat(8)).unwrap();
    let args = json!({"file":file,"language":"zh"}).to_string();
    let mut child = Command::new(common::bin())
        .args(["call", "audio_transcribe", &args, "--progress", "--json"])
        .env("ENGINE_LEDGER_DIR", dir.path().join("ledger"))
        .current_dir(dir.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut sent = false;
    for line in BufReader::new(child.stderr.take().unwrap()).lines() {
        let line = line.unwrap();
        if let Ok(value) = serde_json::from_str::<Value>(&line)
            && value["progress"]["message"]
                .as_str()
                .is_some_and(|s| s.starts_with("转写第 2/"))
        {
            assert!(
                Command::new("kill")
                    .args(["-TERM", &child.id().to_string()])
                    .status()
                    .unwrap()
                    .success()
            );
            sent = true;
            break;
        }
    }
    assert!(sent, "未处理到第二片");
    let stopped = child.wait_with_output().unwrap();
    assert!(!stopped.status.success());
    let store = Store::at(&Ledger::At(dir.path().join("ledger"))).unwrap();
    let recording = store::fingerprint_file(&file, &Cancel::new()).unwrap();
    let before = store.summaries(&recording).unwrap();
    assert_eq!(before.len(), 1);
    assert!(before[0].0.pieces >= 1);
    let run = engine(
        dir.path(),
        &["call", "audio_transcribe", &args, "--json"],
        None,
    );
    assert_eq!(run.code, 0, "{} {}", run.out, run.err);
    let done: Value = serde_json::from_str(&run.out).unwrap();
    assert_eq!(done["data"]["status"], "done");
    assert_eq!(done["data"]["id"], before[0].0.id());
    let listed = engine(dir.path(), &["transcripts", "list", "--json"], None);
    assert_eq!(listed.code, 0);
    assert!(listed.out.contains(&recording[..12]));
}

#[test]
fn transcripts_clear_says_what_it_kept_and_why() {
    use engine_audio::{samples, store::Store, transcript::Segment};
    use engine_core::spend::Ledger;
    let dir = temp();
    let store = Store::at(&Ledger::At(dir.path().join("ledger"))).unwrap();
    let segment = Segment {
        n: 1,
        start_ms: 0,
        end_ms: 1000,
        speaker: None,
        text: "测试稿".into(),
        seam: false,
        words: vec![],
    };
    // 一份可删，一份有没结清的付费请求，一份正在用
    let mut made = vec![];
    for name in ["plain", "pending", "busy"] {
        let file = dir.path().join(format!("{name}.wav"));
        fs::write(&file, name).unwrap();
        made.push(samples::fake_transcript(&store, &file, vec![segment.clone()]).unwrap());
    }
    let state = &made[1].state;
    let path = dir
        .path()
        .join("ledger/engine-audio/transcripts")
        .join(&state.settings.recording)
        .join(format!(
            "{}-{}/state.json",
            state.settings.fingerprint(),
            state.version
        ));
    let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    value["cloud"] = serde_json::json!({"upload": null, "requests": [{
        "id": "r1", "piece": 0, "start_ms": 0, "end_ms": 1000, "task": null, "answered": null,
        "estimate": {"service": "bailian", "unit": "second", "units": 1.0, "usd": 0.0, "estimated": true},
    }]});
    fs::write(&path, value.to_string()).unwrap();
    let working = store.begin(&made[2].state.settings).unwrap();
    let run = engine(
        dir.path(),
        &["transcripts", "clear", "--yes", "--json"],
        None,
    );
    assert_eq!(run.code, 0, "{} {}", run.out, run.err);
    let data: Value = serde_json::from_str(&run.out).unwrap();
    assert_eq!(data["removed"], 1, "{data}");
    assert_eq!(data["skipped"], 2, "{data}");
    let row = |k: usize| {
        data["recordings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["recording"] == made[k].state.settings.recording.as_str())
            .unwrap()
            .clone()
    };
    assert_eq!(
        (&row(0)["removed"], &row(0)["skipped"]),
        (&1.into(), &0.into())
    );
    assert!(row(1)["why"].as_str().unwrap().contains("付费请求"));
    assert!(row(2)["why"].as_str().unwrap().contains("正在"));
    let text = engine(dir.path(), &["transcripts", "clear", "--yes"], None).out;
    assert!(text.contains("删了 0 份稿，跳过 2 份"), "{text}");
    assert!(text.contains("付费请求") && text.contains("正在"), "{text}");
    // forget 一份正在用的，也得说没删掉
    let busy = dir.path().join("busy.wav");
    let run = engine(
        dir.path(),
        &["transcripts", "forget", busy.to_str().unwrap(), "--json"],
        None,
    );
    let data: Value = serde_json::from_str(&run.out).unwrap();
    assert_eq!((&data["removed"], &data["skipped"]), (&0.into(), &1.into()));
    assert!(data["why"].as_str().unwrap().contains("正在"));
    drop(working);
}

/// 只剩读不懂的稿、连音轨边界都没有：留着，也得说留着。
#[test]
fn transcripts_reports_a_lone_unreadable_version() {
    use engine_audio::{samples, store::Store};
    use engine_core::spend::Ledger;
    let dir = temp();
    let store = Store::at(&Ledger::At(dir.path().join("ledger"))).unwrap();
    let file = dir.path().join("newer.wav");
    fs::write(&file, "newer").unwrap();
    let made = samples::fake_transcript(&store, &file, vec![]).unwrap();
    let recording = dir
        .path()
        .join("ledger/engine-audio/transcripts")
        .join(&made.state.settings.recording);
    let path = recording.join(format!(
        "{}-1/state.json",
        made.state.settings.fingerprint()
    ));
    let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    value["format"] = 99.into();
    fs::write(&path, value.to_string()).unwrap();
    let _ = fs::remove_file(recording.join("tracks.json"));
    for args in [
        &["transcripts", "clear", "--yes", "--json"][..],
        &["transcripts", "forget", file.to_str().unwrap(), "--json"],
    ] {
        let run = engine(dir.path(), args, None);
        let data: Value = serde_json::from_str(&run.out).unwrap();
        assert_eq!((&data["removed"], &data["skipped"]), (&0.into(), &1.into()));
        assert!(run.out.contains("读不懂"), "{}", run.out);
        assert!(path.exists());
    }
}

#[test]
fn transcripts_shares_the_global_options() {
    let dir = temp();
    for args in [
        &["transcripts", "--help"][..],
        &["transcripts", "list", "-h"],
    ] {
        let run = engine(dir.path(), args, None);
        assert_eq!(run.code, 0, "{args:?} {}", run.err);
        assert!(run.err.contains("transcripts list|forget"));
    }
    for args in [
        &["transcripts", "clear", "--quote-only"][..],
        &["transcripts", "clear", "--max-usd", "1"],
        &["transcripts", "list", "--out", "x"],
        &["list", "--older-than", "1"],
        &["transcripts", "list", "--older-than", "1"],
        &["transcripts", "clear", "--older-than", "-1"],
    ] {
        let run = engine(dir.path(), args, None);
        assert_eq!(run.code, 2, "{args:?} {} {}", run.out, run.err);
    }
}

/// 相对的安装目录按调用安装脚本时所在的文件夹算，和运行时一样。
#[cfg(target_os = "macos")]
#[test]
fn install_resolves_relative_folders_where_it_was_called() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp();
    let repo = dir.path().join("repo");
    let script = |path: &Path, text: &str| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    script(
        &repo.join("scripts/install.sh"),
        &fs::read_to_string(root.join("scripts/install.sh")).unwrap(),
    );
    // 编译和签名换成空的，只看文件装到哪
    script(&dir.path().join("fake/cargo"), "#!/bin/sh\n");
    script(&dir.path().join("fake/codesign"), "#!/bin/sh\n");
    script(&repo.join("target/release/engine"), "#!/bin/sh\n");
    let mut sums = String::new();
    for name in [
        "lib/libonnxruntime.dylib",
        "lib/libsherpa-onnx-c-api.dylib",
        "sensevoice/model.int8.onnx",
        "sensevoice/tokens.txt",
    ] {
        let file = repo.join("local/audio/engine").join(name);
        script(&file, name);
        let out = Command::new("shasum")
            .args(["-a", "256"])
            .arg(&file)
            .output()
            .unwrap();
        let hash = String::from_utf8(out.stdout).unwrap();
        sums += &format!("{}  {name}\n", hash.split_whitespace().next().unwrap());
    }
    script(&repo.join("engines/audio/models.sha256"), &sums);
    let caller = dir.path().join("elsewhere");
    fs::create_dir(&caller).unwrap();
    let run = Command::new("sh")
        .arg(repo.join("scripts/install.sh"))
        .current_dir(&caller)
        .env(
            "PATH",
            format!(
                "{}:{}",
                dir.path().join("fake").display(),
                std::env::var("PATH").unwrap()
            ),
        )
        .env("ENGINE_AUDIO_DIR", "relative-model")
        .env("ENGINE_BIN_DIR", "relative-bin")
        .env_remove("PDFIUM_STATIC_LIB_PATH")
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(
        caller
            .join("relative-model/sensevoice/tokens.txt")
            .is_file()
    );
    assert!(caller.join("relative-bin/engine").is_file());
    assert!(!repo.join("relative-model").exists());
    assert!(!repo.join("relative-bin").exists());
}
