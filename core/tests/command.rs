use engine_core::{
    Cancel,
    call::{Handler, Output, ToolError, Toolkit, Usage},
    callers::{Rule, Target},
    command::{self, Kits, Program, run_kit},
    spend::Ledger,
    tool::{Confirm, ToolSpec},
};
use serde_json::{Value, json};
use std::{
    fs, io,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

#[derive(Default)]
struct Counts {
    quotes: AtomicUsize,
    runs: AtomicUsize,
}

impl Counts {
    fn reset(&self) {
        self.quotes.store(0, Ordering::SeqCst);
        self.runs.store(0, Ordering::SeqCst);
    }

    fn get(&self) -> (usize, usize) {
        (
            self.quotes.load(Ordering::SeqCst),
            self.runs.load(Ordering::SeqCst),
        )
    }
}

fn kit_with(
    counts: Arc<Counts>,
    meter_confirm: Confirm,
    echo_confirm: Confirm,
    ledger: Ledger,
) -> Toolkit<Arc<Counts>> {
    let mut meter: ToolSpec =
        serde_json::from_str(include_str!("../examples/demo/tools/demo_meter.json")).unwrap();
    meter.confirm = meter_confirm;

    let mut echo: ToolSpec =
        serde_json::from_str(include_str!("../examples/demo/tools/demo_echo.json")).unwrap();
    echo.confirm = echo_confirm;

    let mut broken = meter.clone();
    broken.name = "demo_broken".into();
    broken.confirm = Confirm::Never;

    Toolkit::new(
        counts,
        vec![meter, echo, broken],
        [
            (
                "demo_meter",
                Handler::<Arc<Counts>>::metered(
                    |state, args, _, quote| {
                        state.runs.fetch_add(1, Ordering::SeqCst);
                        let quote = quote.unwrap();
                        Ok(Output {
                            text: format!("处理了 {} 项。", quote.units),
                            data: json!({"units": args["units"]}),
                            usage: Some(Usage {
                                service: quote.service.clone(),
                                unit: quote.unit.clone(),
                                units: quote.units,
                                usd: quote.usd,
                                estimated: true,
                            }),
                            ..Output::default()
                        })
                    },
                    |state, args, _, _| {
                        state.quotes.fetch_add(1, Ordering::SeqCst);
                        Ok(args["units"].as_f64().unwrap())
                    },
                ),
            ),
            (
                "demo_echo",
                Handler::<Arc<Counts>>::new(|state, args, _, _| {
                    state.runs.fetch_add(1, Ordering::SeqCst);
                    let text = args["text"].as_str().unwrap().to_owned();
                    Ok(Output {
                        data: json!({"text": text}),
                        text,
                        ..Output::default()
                    })
                }),
            ),
            (
                "demo_broken",
                Handler::<Arc<Counts>>::metered(
                    |state, _, _, _| {
                        state.runs.fetch_add(1, Ordering::SeqCst);
                        unreachable!("prepare 出错时不应该执行")
                    },
                    |state, _, _, _| {
                        state.quotes.fetch_add(1, Ordering::SeqCst);
                        Err(ToolError::of("file"))
                    },
                ),
            ),
        ],
    )
    .unwrap()
    .with_ledger(ledger)
}

fn cli(kit: &Toolkit<Arc<Counts>>, args: &[&str]) -> (u8, Value, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_kit(kit, args, &mut out, &mut err);
    let text = String::from_utf8(out).unwrap();
    let stdout = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (code, stdout, String::from_utf8(err).unwrap())
}

fn run_program(counts: &Arc<Counts>, rules: &[Rule<'_>], args: &[&str]) -> (u8, Value, String) {
    let counts = Arc::clone(counts);
    let kits = move |ctx: &command::Context| -> Result<Kits<'_>, String> {
        Ok(vec![Box::new(kit_with(
            Arc::clone(&counts),
            Confirm::Never,
            Confirm::Never,
            ctx.ledger(),
        ))])
    };
    let program = Program {
        version: engine_core::VERSION,
        features: json!({}),
        kits: &kits,
        rules: Some(rules),
    };
    let args: Vec<_> = args.iter().map(std::ffi::OsString::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = command::run(
        &program,
        &args,
        &mut io::empty(),
        &mut out,
        &mut err,
        &Cancel::new(),
    );
    let text = String::from_utf8(out).unwrap();
    let stdout = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (code, stdout, String::from_utf8(err).unwrap())
}

fn read_call_log(ledger_dir: &Path) -> Vec<Value> {
    let calls_dir = ledger_dir.join("engine/calls");
    let mut entries = Vec::new();
    for file in fs::read_dir(calls_dir).unwrap() {
        let content = fs::read_to_string(file.unwrap().path()).unwrap();
        for line in content.lines().filter(|l| !l.trim().is_empty()) {
            entries.push(serde_json::from_str(line).unwrap());
        }
    }
    entries
}

#[test]
fn quote_only_never_runs_and_reports_confirm_and_free_tools() {
    let counts = Arc::new(Counts::default());

    // 计费工具，清单要求每次确认（confirm: true, why: null）
    let always = kit_with(
        Arc::clone(&counts),
        Confirm::Always,
        Confirm::Always,
        Ledger::Off,
    );
    let (code, reply, _) = cli(
        &always,
        &[
            "call",
            "demo_meter",
            r#"{"units":2}"#,
            "--quote-only",
            "--json",
        ],
    );
    assert_eq!(code, 0, "{reply}");
    assert_eq!(counts.get(), (1, 0));
    assert_eq!(
        reply,
        json!({
            "tool": "demo_meter",
            "quote": {"service": "demo", "unit": "项", "units": 2.0, "usd": 0.02},
            "why": null,
            "confirm": true,
        })
    );
    let (code, text, _) = cli(
        &always,
        &["call", "demo_meter", r#"{"units":2}"#, "--quote-only"],
    );
    assert_eq!(code, 0);
    assert_eq!(counts.get(), (2, 0));
    let text = text.as_str().unwrap();
    assert!(text.contains("报价 $0.0200（demo 2 项）"), "{text}");
    assert!(text.contains("要先问用户"), "{text}");

    // 免费工具，清单要求每次确认
    let (code, reply, _) = cli(
        &always,
        &[
            "call",
            "demo_echo",
            r#"{"text":"hi"}"#,
            "--quote-only",
            "--json",
        ],
    );
    assert_eq!(code, 0, "{reply}");
    assert_eq!(counts.get(), (2, 0));
    assert_eq!(
        reply,
        json!({"tool": "demo_echo", "quote": null, "why": null, "confirm": true})
    );
    let (code, text, _) = cli(
        &always,
        &["call", "demo_echo", r#"{"text":"hi"}"#, "--quote-only"],
    );
    assert_eq!(code, 0);
    let text = text.as_str().unwrap();
    assert!(text.contains("不花钱"), "{text}");
    assert!(text.contains("要先问用户"), "{text}");

    // 计费工具，不需确认（confirm: false）与超 $3（confirm: true + why）
    counts.reset();
    let never = kit_with(
        Arc::clone(&counts),
        Confirm::Never,
        Confirm::Never,
        Ledger::Off,
    );
    let (code, reply, _) = cli(
        &never,
        &[
            "call",
            "demo_meter",
            r#"{"units":2}"#,
            "--quote-only",
            "--json",
        ],
    );
    assert_eq!(code, 0, "{reply}");
    assert_eq!(counts.get(), (1, 0));
    assert_eq!(
        reply,
        json!({
            "tool": "demo_meter",
            "quote": {"service": "demo", "unit": "项", "units": 2.0, "usd": 0.02},
            "why": null,
            "confirm": false,
        })
    );
    let (code, text, _) = cli(
        &never,
        &["call", "demo_meter", r#"{"units":2}"#, "--quote-only"],
    );
    assert_eq!(code, 0);
    let text = text.as_str().unwrap();
    assert!(text.contains("报价 $0.0200（demo 2 项）"), "{text}");
    assert!(!text.contains("要先问用户"), "{text}");

    let (code, reply, _) = cli(
        &never,
        &[
            "call",
            "demo_meter",
            r#"{"units":400}"#,
            "--quote-only",
            "--json",
        ],
    );
    assert_eq!(code, 0, "{reply}");
    assert_eq!(counts.get(), (3, 0));
    assert_eq!(reply["confirm"], json!(true));
    assert!(
        reply["why"].as_str().unwrap().contains("超过 $3"),
        "{reply}"
    );
    let (code, text, _) = cli(
        &never,
        &["call", "demo_meter", r#"{"units":400}"#, "--quote-only"],
    );
    assert_eq!(code, 0);
    let text = text.as_str().unwrap();
    assert!(text.contains("报价 $4.0000（demo 400 项）"), "{text}");
    assert!(text.contains("超过 $3"), "{text}");
    assert!(text.contains("要先问用户"), "{text}");

    // 不计费工具且不需确认
    let (code, reply, _) = cli(
        &never,
        &[
            "call",
            "demo_echo",
            r#"{"text":"hi"}"#,
            "--quote-only",
            "--json",
        ],
    );
    assert_eq!(code, 0, "{reply}");
    assert_eq!(
        reply,
        json!({"tool": "demo_echo", "quote": null, "why": null, "confirm": false})
    );
    let (code, text, _) = cli(
        &never,
        &["call", "demo_echo", r#"{"text":"hi"}"#, "--quote-only"],
    );
    assert_eq!(code, 0);
    let text = text.as_str().unwrap();
    assert!(text.contains("不花钱"), "{text}");
    assert!(!text.contains("要先问用户"), "{text}");
    assert_eq!(counts.get().1, 0);
}

#[test]
fn quote_only_preserves_errors_disabled_and_rejects_yes_conflict() {
    let counts = Arc::new(Counts::default());
    let kit = kit_with(
        Arc::clone(&counts),
        Confirm::Never,
        Confirm::Never,
        Ledger::Off,
    );

    // prepare 参数错 -> 退出码 2
    let (code, reply, _) = cli(
        &kit,
        &[
            "call",
            "demo_meter",
            r#"{"units":1001}"#,
            "--quote-only",
            "--json",
        ],
    );
    assert_eq!((code, &reply["error"]["kind"]), (2, &json!("bad_args")));

    // prepare 报价阶段出错 -> 退出码 1
    let (code, reply, _) = cli(
        &kit,
        &[
            "call",
            "demo_broken",
            r#"{"units":1}"#,
            "--quote-only",
            "--json",
        ],
    );
    assert_eq!((code, &reply["error"]["kind"]), (1, &json!("file")));
    assert_eq!(counts.get().1, 0);

    // 与 --yes 冲突 -> 用法错误，退出码 2
    for args in [
        &[
            "call",
            "demo_meter",
            r#"{"units":2}"#,
            "--quote-only",
            "--yes",
            "--json",
        ][..],
        &[
            "call",
            "demo_meter",
            r#"{"units":2}"#,
            "--yes",
            "--quote-only",
        ],
    ] {
        let (code, stdout, stderr) = cli(&kit, args);
        assert_eq!((code, &stdout), (2, &json!("")), "{args:?}");
        assert!(stderr.contains("用法"), "{stderr}");
    }
    assert_eq!(counts.get().1, 0);

    // 工具被开关关掉 -> disabled（退出码 1）
    let dir = tempfile::tempdir().unwrap();
    let ctx_path = dir.path().join("ctx.json");
    fs::write(
        &ctx_path,
        json!({"ledger": dir.path().to_str().unwrap()}).to_string(),
    )
    .unwrap();
    let rules = [Rule {
        callers: &["other"],
        target: Target::Tools(&["demo_meter"]),
        on: false,
    }];
    let (code, reply, _) = run_program(
        &counts,
        &rules,
        &[
            "call",
            "demo_meter",
            r#"{"units":2}"#,
            "--quote-only",
            "--json",
            "--context",
            ctx_path.to_str().unwrap(),
        ],
    );
    assert_eq!((code, &reply["error"]["kind"]), (1, &json!("disabled")));
    assert_eq!(counts.get().1, 0);
}

#[test]
fn quote_only_logs_quote_outcome_with_zero_usd() {
    let counts = Arc::new(Counts::default());
    let dir = tempfile::tempdir().unwrap();
    let ctx_path = dir.path().join("ctx.json");
    fs::write(
        &ctx_path,
        json!({"ledger": dir.path().to_str().unwrap()}).to_string(),
    )
    .unwrap();

    let (code, reply, _) = run_program(
        &counts,
        &[],
        &[
            "call",
            "demo_meter",
            r#"{"units":2}"#,
            "--quote-only",
            "--json",
            "--context",
            ctx_path.to_str().unwrap(),
        ],
    );
    assert_eq!(code, 0, "{reply}");
    assert_eq!(counts.get(), (1, 0));

    let entries = read_call_log(dir.path());
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0]["tool"], "demo_meter");
    assert_eq!(entries[0]["outcome"], "quote");
    assert_eq!(entries[0]["usd"], 0.0);
}

#[test]
fn max_usd_blocks_above_limit_allows_at_or_below_and_rejects_invalid() {
    let counts = Arc::new(Counts::default());
    let kit = kit_with(
        Arc::clone(&counts),
        Confirm::Never,
        Confirm::Never,
        Ledger::Off,
    );

    // 低于上限：执行
    let (code, reply, _) = cli(
        &kit,
        &[
            "call",
            "demo_meter",
            r#"{"units":2}"#,
            "--max-usd",
            "0.05",
            "--json",
        ],
    );
    assert_eq!(code, 0, "{reply}");
    assert_eq!(counts.get(), (1, 1));

    // 等于上限（以及在 1e-9 容差内）：执行
    let (code, reply, _) = cli(
        &kit,
        &[
            "call",
            "demo_meter",
            r#"{"units":2}"#,
            "--max-usd",
            "0.02",
            "--json",
        ],
    );
    assert_eq!(code, 0, "{reply}");
    assert_eq!(counts.get(), (2, 2));

    let (code, reply, _) = cli(
        &kit,
        &[
            "call",
            "demo_meter",
            r#"{"units":2}"#,
            "--max-usd",
            "0.0199999995",
            "--json",
        ],
    );
    assert_eq!(code, 0, "{reply}");
    assert_eq!(counts.get(), (3, 3));

    // 超过上限（不带 --yes 与带 --yes 都不执行，返回退出码 3 与 Reply::Quote）
    for extra in [&[][..], &["--yes"][..]] {
        let mut args = vec![
            "call",
            "demo_meter",
            r#"{"units":2}"#,
            "--max-usd",
            "0.01",
            "--json",
        ];
        args.extend_from_slice(extra);
        let (code, reply, _) = cli(&kit, &args);
        assert_eq!(code, 3, "{args:?}: {reply}");
        assert_eq!(reply["tool"], "demo_meter");
        assert_eq!(
            reply["quote"],
            json!({"service": "demo", "unit": "项", "units": 2.0, "usd": 0.02})
        );
        let why = reply["why"].as_str().unwrap();
        assert!(why.contains("这一次预计"), "{why}");
        assert!(why.contains("超过同意的"), "{why}");
        assert!(
            reply["hint"]
                .as_str()
                .unwrap()
                .contains("--yes --max-usd 0.0200"),
            "{reply}"
        );
    }
    assert_eq!(counts.get().1, 3, "超过上限时不能执行");

    // 与 --quote-only 同写：超过上限时 confirm = true 且 why 写超过同意的上限
    let (code, reply, _) = cli(
        &kit,
        &[
            "call",
            "demo_meter",
            r#"{"units":2}"#,
            "--quote-only",
            "--max-usd",
            "0.01",
            "--json",
        ],
    );
    assert_eq!(code, 0, "{reply}");
    assert_eq!(reply["confirm"], json!(true));
    assert!(
        reply["why"].as_str().unwrap().contains("超过同意的"),
        "{reply}"
    );
    assert_eq!(counts.get().1, 3);

    // 与 --quote-only 同写：未超过上限时照常 confirm = false
    let (code, reply, _) = cli(
        &kit,
        &[
            "call",
            "demo_meter",
            r#"{"units":2}"#,
            "--quote-only",
            "--max-usd",
            "0.05",
            "--json",
        ],
    );
    assert_eq!(code, 0, "{reply}");
    assert_eq!(reply["confirm"], json!(false));
    assert_eq!(reply["why"], Value::Null);

    // 没有报价的工具不受 --max-usd 影响
    let (code, reply, _) = cli(
        &kit,
        &[
            "call",
            "demo_echo",
            r#"{"text":"ok"}"#,
            "--max-usd",
            "0",
            "--json",
        ],
    );
    assert_eq!(code, 0, "{reply}");
    assert_eq!(counts.get().1, 4);

    // 非法值 -> 用法错误（退出码 2），不执行
    for bad in ["-1", "-0.01", "NaN", "inf", "-inf", "abc", ""] {
        let (code, stdout, stderr) = cli(
            &kit,
            &[
                "call",
                "demo_meter",
                r#"{"units":2}"#,
                "--max-usd",
                bad,
                "--json",
            ],
        );
        assert_eq!((code, &stdout), (2, &json!("")), "bad={bad}");
        assert!(stderr.contains("用法"), "bad={bad}: {stderr}");
    }
    let (code, stdout, stderr) = cli(&kit, &["call", "demo_meter", r#"{"units":2}"#, "--max-usd"]);
    assert_eq!((code, &stdout), (2, &json!("")));
    assert!(stderr.contains("用法"), "{stderr}");
    assert_eq!(counts.get().1, 4);
}

#[test]
fn help_lists_quote_only_and_max_usd_on_separate_lines() {
    let counts = Arc::new(Counts::default());
    let kit = kit_with(counts, Confirm::Never, Confirm::Never, Ledger::Off);
    let (code, _, stderr) = cli(&kit, &["help"]);
    assert_eq!(code, 0);
    let quote_line = stderr.lines().find(|l| l.contains("--quote-only"));
    let max_line = stderr.lines().find(|l| l.contains("--max-usd"));
    assert!(quote_line.is_some(), "{stderr}");
    assert!(max_line.is_some(), "{stderr}");
    assert_ne!(quote_line, max_line, "两个选项应各占一行：\n{stderr}");
}

#[test]
fn quote_only_and_max_usd_belong_to_call_alone() {
    let dir = tempfile::tempdir().unwrap();
    let ledger = dir.path().join("ledger");
    let context = dir.path().join("context.json");
    fs::write(&context, json!({"ledger": ledger}).to_string()).unwrap();
    let context = context.to_str().unwrap();
    let counts = Arc::new(Counts::default());
    let rules = [Rule {
        callers: &[],
        target: Target::All,
        on: true,
    }];
    let run = |args: &[&str]| run_program(&counts, &rules, args);
    for option in [&["--quote-only"][..], &["--max-usd", "1"]] {
        for command in [
            &["callers", "set", "other", "demo_echo", "off"][..],
            &["callers", "reset"],
            &["usage"],
            &["tools"],
            &["list"],
            &["describe", "demo_echo"],
            &["version"],
        ] {
            let args = [command, option, &["--context", context]].concat();
            let (code, stdout, stderr) = run(&args);
            assert_eq!((code, &stdout), (2, &json!("")), "{args:?}");
            assert!(stderr.contains("只用于 engine call"), "{args:?}: {stderr}");
        }
    }
    // 开关没被改动
    assert!(!ledger.join("engine/callers.json").exists());
    let (code, ..) = run(&[
        "call",
        "demo_echo",
        r#"{"text":"hi"}"#,
        "--context",
        context,
    ]);
    assert_eq!(code, 0);
}
