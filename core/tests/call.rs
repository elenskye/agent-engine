use engine_core::{
    call::{
        Approve, Ctx, Files, Handler, Keys, Output, Prices, Quote, ToolError, Toolkit, Usage,
        Zeroizing,
    },
    cancel::Cancel,
    tool::{Confirm, ErrorSpec, ToolSpec},
};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};

#[derive(Default)]
struct Host {
    accept: bool,
    asked: RefCell<Vec<Option<Quote>>>,
}

impl Approve for Host {
    fn ask(&self, _: &ToolSpec, quote: Option<&Quote>) -> bool {
        self.asked.borrow_mut().push(quote.cloned());
        self.accept
    }
}

impl Files for Host {
    fn read(&self, _: &str) -> Result<Vec<u8>, ToolError> {
        unreachable!()
    }
}

impl Keys for Host {
    fn get(&self, _: &str) -> Option<Zeroizing<String>> {
        unreachable!()
    }
}

#[derive(Default)]
struct Counts {
    quotes: Cell<u32>,
    runs: Cell<u32>,
}

fn meter(confirm: Confirm, counts: &Counts) -> Toolkit<&Counts> {
    let mut spec: ToolSpec =
        serde_json::from_str(include_str!("../examples/demo/tools/demo_meter.json")).unwrap();
    spec.confirm = confirm;
    Toolkit::new(
        counts,
        vec![spec],
        [(
            "demo_meter",
            Handler::<&Counts> {
                held: None,
                route: None,
                quote: Some(|state, args, _, _| {
                    state.quotes.set(state.quotes.get() + 1);
                    Ok(args["units"].as_u64().unwrap() as f64)
                }),
                run: |state, args, _, quote| {
                    state.runs.set(state.runs.get() + 1);
                    let quote = quote.unwrap();
                    let usage = Some(Usage {
                        service: quote.service.clone(),
                        unit: quote.unit.clone(),
                        units: quote.units,
                        usd: quote.usd,
                        estimated: true,
                    });
                    let data = if args["fail"] == true {
                        json!({})
                    } else {
                        json!({"units":args["units"]})
                    };
                    Ok(Output {
                        data,
                        usage,
                        ..Output::default()
                    })
                },
            },
        )],
    )
    .unwrap()
}

#[test]
fn validation_cancellation_and_denial_prevent_execution() {
    let counts = Counts::default();
    let toolkit = meter(Confirm::Always, &counts);
    let cancel = Cancel::new();
    let host = Host::default();
    let ctx = Ctx {
        cancel: &cancel,
        keys: &host,
        files: &host,
        approve: &host,
        prices: &Prices::default(),
        progress: &|_| {},
    };

    let error = toolkit
        .call("demo_meter", &json!({"units":1001}), &ctx)
        .unwrap_err();
    assert_eq!(error.kind, "bad_args");
    assert_eq!((counts.quotes.get(), counts.runs.get()), (0, 0));
    let error = toolkit.call("demo_meter", &json!({}), &ctx).unwrap_err();
    assert_eq!(error.kind, "denied");
    assert!(error.usage.is_none());
    assert_eq!((counts.quotes.get(), counts.runs.get()), (1, 0));
    assert_eq!(host.asked.borrow()[0].as_ref().unwrap().usd, 0.01);
    let second_handle = cancel.clone();
    std::thread::spawn(move || second_handle.cancel())
        .join()
        .unwrap();
    let error = toolkit.call("demo_meter", &json!({}), &ctx).unwrap_err();
    assert_eq!(error.kind, "cancelled");
    assert_eq!((counts.quotes.get(), counts.runs.get()), (1, 0));
}

#[test]
fn quotes_use_host_prices_and_bad_output_retains_usage() {
    let counts = Counts::default();
    let toolkit = meter(Confirm::AboveUsd { usd: 0.25 }, &counts);
    let host = Host {
        accept: true,
        ..Host::default()
    };
    let mut prices = Prices::default();
    prices.set("demo", "项", 0.25);
    let ctx = Ctx {
        cancel: &Cancel::new(),
        keys: &host,
        files: &host,
        approve: &host,
        prices: &prices,
        progress: &|_| {},
    };

    for (args, amount) in [(json!({"units":0}), 0.0), (json!({}), 0.25)] {
        let usage = toolkit
            .call("demo_meter", &args, &ctx)
            .unwrap()
            .usage
            .unwrap();
        assert_eq!(usage.usd, amount);
    }
    assert!(host.asked.borrow().is_empty());
    let error = toolkit
        .call("demo_meter", &json!({"units":2,"fail":true}), &ctx)
        .unwrap_err();
    assert_eq!(error.kind, "internal");
    assert_eq!(error.usage.unwrap().usd, 0.5);
    assert_eq!(host.asked.borrow()[0].as_ref().unwrap().usd, 0.5);
    assert_eq!((counts.quotes.get(), counts.runs.get()), (3, 3));
}

#[test]
fn overrides_drive_the_same_manifest_and_dispatch() {
    let mut echo: ToolSpec =
        serde_json::from_str(include_str!("../examples/demo/tools/demo_echo.json")).unwrap();
    echo.confirm = Confirm::Always;
    let host = Host::default();
    let ctx = Ctx {
        cancel: &Cancel::new(),
        keys: &host,
        files: &host,
        approve: &host,
        prices: &Prices::default(),
        progress: &|_| {},
    };
    let toolkit = Toolkit::new(
        (),
        vec![echo.clone()],
        [(
            "demo_echo",
            Handler {
                held: None,
                quote: None,
                route: None,
                run: |_, _: &Value, _, _| unreachable!(),
            },
        )],
    )
    .unwrap();
    assert_eq!(
        toolkit
            .call("demo_echo", &json!({"text":"测试"}), &ctx)
            .unwrap_err()
            .kind,
        "denied"
    );
    assert_eq!(&*host.asked.borrow(), &[None]);

    let toolkit = toolkit
        .with_overrides(&serde_json::from_value(json!({"demo_echo":{"disabled":true}})).unwrap())
        .unwrap();
    assert!(toolkit.manifest().is_empty());
    assert_eq!(
        toolkit
            .call("demo_echo", &json!({"text":"测试"}), &ctx)
            .unwrap_err()
            .kind,
        "bad_args"
    );
    assert_eq!(&*host.asked.borrow(), &[None]);
}

#[test]
fn prepare_quotes_without_running_and_run_skips_the_question() {
    let counts = Counts::default();
    let toolkit = meter(Confirm::AboveUsd { usd: 0.015 }, &counts);
    let host = Host::default();
    let ctx = Ctx {
        cancel: &Cancel::new(),
        keys: &host,
        files: &host,
        approve: &host,
        prices: &Prices::default(),
        progress: &|_| {},
    };

    let cheap = toolkit.prepare("demo_meter", &json!({}), &ctx).unwrap();
    assert_eq!(cheap.args(), &json!({"units": 1, "fail": false}));
    assert_eq!(cheap.quote().unwrap().usd, 0.01);
    assert!(!cheap.needs_confirm());
    let costly = toolkit
        .prepare("demo_meter", &json!({"units": 2}), &ctx)
        .unwrap();
    assert!(costly.needs_confirm());
    assert_eq!((counts.quotes.get(), counts.runs.get()), (2, 0));

    // 要确认的没 approve 就 run：denied，实现不跑（不同意就一个请求都不发）。
    assert_eq!(
        toolkit.run(costly.clone(), &ctx).unwrap_err().kind,
        "denied"
    );
    assert_eq!(counts.runs.get(), 0);
    // App 自己弹了确认、用户同意后 approve，执行同一份报价，不再问 ctx.approve。
    let usage = toolkit.run(costly.approve(), &ctx).unwrap().usage.unwrap();
    assert_eq!((usage.units, usage.usd), (2.0, 0.02));
    assert!(host.asked.borrow().is_empty());
    assert_eq!((counts.quotes.get(), counts.runs.get()), (2, 1));
}

#[test]
fn errors_given_only_a_kind_are_filled_from_the_manifest() {
    let mut spec: ToolSpec =
        serde_json::from_str(include_str!("../examples/demo/tools/demo_echo.json")).unwrap();
    spec.errors = vec![ErrorSpec {
        kind: "locked".into(),
        message: "文件加了密码。".into(),
        hint: "请用户给密码。".into(),
        retry: false,
    }];
    let toolkit = Toolkit::new(
        (),
        vec![spec],
        [(
            "demo_echo",
            Handler::new(|_, args: &Value, _, _| {
                Err(match args["text"].as_str().unwrap() {
                    "locked" => ToolError::of("locked"),
                    "timeout" => ToolError::of("timeout"),
                    "unknown" => ToolError::of("unknown"),
                    _ => ToolError::new("file", "读不了这一份。", "换一份。", false),
                })
            }),
        )],
    )
    .unwrap();
    let host = Host::default();
    let ctx = Ctx {
        cancel: &Cancel::new(),
        keys: &host,
        files: &host,
        approve: &host,
        prices: &Prices::default(),
        progress: &|_| {},
    };
    let error = |text: &str| {
        let e = toolkit
            .call("demo_echo", &json!({"text": text}), &ctx)
            .unwrap_err();
        (e.kind, e.message, e.hint, e.retry)
    };
    let owned = |kind: &str, message: &str, hint: &str, retry| {
        (kind.into(), message.into(), hint.into(), retry)
    };
    assert_eq!(
        error("locked"),
        owned("locked", "文件加了密码。", "请用户给密码。", false)
    );
    assert_eq!(
        error("timeout"),
        owned("timeout", "请求超时。", "稍后重试，或缩小范围。", true)
    );
    assert_eq!(
        error("unknown"),
        owned(
            "unknown",
            "引擎内部出错。",
            "请换个做法，或告诉用户。",
            false
        )
    );
    assert_eq!(
        error("other"),
        owned("file", "读不了这一份。", "换一份。", false)
    );
}

#[test]
fn declared_errors_take_hint_and_retry_from_the_tool() {
    let mut spec: ToolSpec =
        serde_json::from_str(include_str!("../examples/demo/tools/demo_echo.json")).unwrap();
    spec.errors = vec![ErrorSpec {
        kind: "locked".into(),
        message: "文件加了密码。".into(),
        hint: "请用户给密码。".into(),
        retry: false,
    }];
    let own = |kind: &str| ToolError::new(kind, "第 3 份加了密码。", "再试。", true);
    let e = own("locked").declared_by(&spec);
    assert_eq!(
        (e.message.as_str(), e.hint.as_str(), e.retry),
        ("第 3 份加了密码。", "请用户给密码。", false)
    );
    assert_eq!(own("file").declared_by(&spec), own("file"));
}

#[test]
fn check_examples_reports_each_unmet_expectation() {
    let mut spec: ToolSpec =
        serde_json::from_str(include_str!("../examples/demo/tools/demo_echo.json")).unwrap();
    spec.examples[0].expect.contains = Some("Bye".into());
    spec.examples[1].expect.data = Some(serde_json::from_value(json!({"text": "HI"})).unwrap());
    spec.examples[2].args = json!({"text": "x"});
    spec.examples[2].expect.error = Some("timeout".into());
    let toolkit = Toolkit::new(
        (),
        vec![spec],
        [(
            "demo_echo",
            Handler::new(|_, args: &Value, _, _| {
                let text = args["text"].as_str().unwrap().to_uppercase();
                Ok(Output {
                    data: json!({ "text": text }),
                    text,
                    ..Output::default()
                })
            }),
        )],
    )
    .unwrap();
    let host = Host::default();
    let ctx = Ctx {
        cancel: &Cancel::new(),
        keys: &host,
        files: &host,
        approve: &host,
        prices: &Prices::default(),
        progress: &|_| {},
    };
    let report = toolkit.check_examples(&ctx).unwrap_err();
    let lines: Vec<_> = report.lines().collect();
    assert_eq!(lines.len(), 3, "{report}");
    assert!(lines[0].starts_with("demo_echo 示例 1：text 里没有「Bye」"));
    assert!(lines[1].starts_with("demo_echo 示例 2：data.text 预期 \"HI\""));
    assert_eq!(lines[2], "demo_echo 示例 3：预期错误 timeout，实际成功");
}

#[test]
fn the_spend_rule_decides_and_confirm_can_only_be_stricter() {
    use engine_core::spend::{Entry, Ledger, Why};
    let dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::At(dir.path().into());
    let counts = Counts::default();
    // 清单写「不问」也照规矩：$4 超过单次，问
    let toolkit = meter(Confirm::Never, &counts).with_ledger(ledger.clone());
    let host = Host::default();
    let ctx = Ctx {
        cancel: &Cancel::new(),
        keys: &host,
        files: &host,
        approve: &host,
        prices: &Prices::default(),
        progress: &|_| {},
    };
    let small = toolkit
        .prepare("demo_meter", &json!({"units": 30}), &ctx)
        .unwrap();
    assert!(!small.needs_confirm() && small.why().is_none());
    let big = toolkit
        .prepare("demo_meter", &json!({"units": 400}), &ctx)
        .unwrap();
    assert!(big.needs_confirm());
    assert!(matches!(big.why(), Some(Why::Over { .. })));

    // 同一个引擎、同一个服务最近 24 小时快到 $20：小的也问；账本在 engine-demo/demo-ledger.jsonl
    let book = ledger.book("demo", "demo");
    assert_eq!(
        book.path().unwrap(),
        dir.path().join("engine-demo/demo-ledger.jsonl")
    );
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    book.record(&Entry {
        at: now,
        app: "Pomelo".into(),
        service: "demo".into(),
        unit: "项".into(),
        units: 1990.0,
        usd: 19.9,
        estimated: false,
    })
    .unwrap();
    let small = toolkit
        .prepare("demo_meter", &json!({"units": 30}), &ctx)
        .unwrap();
    assert!(matches!(small.why(), Some(Why::Day { .. })));
    assert_eq!(
        toolkit
            .call("demo_meter", &json!({"units": 30}), &ctx)
            .unwrap_err()
            .kind,
        "denied"
    );
    // 不花钱的不问；Off 只按单次
    let free = toolkit
        .prepare("demo_meter", &json!({"units": 0}), &ctx)
        .unwrap();
    assert!(!free.needs_confirm());
    let off = meter(Confirm::Never, &counts).with_ledger(Ledger::Off);
    assert!(
        !off.prepare("demo_meter", &json!({"units": 30}), &ctx)
            .unwrap()
            .needs_confirm()
    );
    // 清单更严的照清单：AboveUsd 0.015 时 $0.3 要问，但不是规矩要问的
    let strict = meter(Confirm::AboveUsd { usd: 0.015 }, &counts).with_ledger(Ledger::Off);
    let p = strict
        .prepare("demo_meter", &json!({"units": 30}), &ctx)
        .unwrap();
    assert!(p.needs_confirm() && p.why().is_none());
}

#[test]
fn a_call_holds_its_quote_and_asks_when_others_took_the_room() {
    use engine_core::spend::{Entry, Ledger};
    let dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::At(dir.path().into());
    let counts = Counts::default();
    let toolkit = meter(Confirm::Never, &counts).with_ledger(ledger.clone());
    let book = ledger.book("demo", "demo");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    book.record(&Entry {
        at: now,
        app: "Pomelo".into(),
        service: "demo".into(),
        unit: "项".into(),
        units: 1700.0,
        usd: 17.0,
        estimated: false,
    })
    .unwrap();
    let refuse = Host::default();
    let (cancel, prices) = (Cancel::new(), Prices::default());
    macro_rules! ctx {
        ($host:expr) => {
            Ctx {
                cancel: &cancel,
                keys: $host,
                files: $host,
                approve: $host,
                prices: &prices,
                progress: &|_| {},
            }
        };
    }

    // 准备时还有余量（17 + 0.3），不用问
    let prepared = toolkit
        .prepare("demo_meter", &json!({"units": 30}), &ctx!(&refuse))
        .unwrap();
    assert!(!prepared.needs_confirm());
    // 这时别的进程开始花同一个服务的钱，占掉 2.9
    let other = book.hold(2.9, true).unwrap();
    let error = toolkit
        .run(prepared.clone().approve(), &ctx!(&refuse))
        .unwrap_err();
    assert_eq!(error.kind, "denied");
    assert!(error.hint.contains("先问用户"), "{}", error.hint);
    assert_eq!(counts.runs.get(), 0, "没问过就一个请求都不发");
    assert_eq!(book.held(std::time::SystemTime::now()), 2.9, "没占上");
    // 重新准备：这回看得到别人占着的，要确认
    let again = toolkit
        .prepare("demo_meter", &json!({"units": 30}), &ctx!(&refuse))
        .unwrap();
    assert!(again.needs_confirm());

    // 一次调完的入口：这时才发现要问，就问；不同意不跑，同意了才跑
    let before = refuse.asked.borrow().len();
    assert_eq!(
        toolkit
            .run(prepared.clone().approve(), &ctx!(&refuse))
            .unwrap_err()
            .kind,
        "denied"
    );
    assert_eq!(
        refuse.asked.borrow().len(),
        before,
        "两步的入口不替调用方问"
    );
    drop(other);
    let other = book.hold(2.9, true).unwrap();
    // 别人占着时 `call` 在准备阶段就看得到；占用出现在准备和执行之间的那一种由上面两步的入口测
    assert_eq!(
        toolkit
            .call("demo_meter", &json!({"units": 30}), &ctx!(&refuse))
            .unwrap_err()
            .kind,
        "denied"
    );
    assert_eq!(refuse.asked.borrow().len(), before + 1);
    assert_eq!(counts.runs.get(), 0);
    let accept = Host {
        accept: true,
        ..Host::default()
    };
    toolkit
        .call("demo_meter", &json!({"units": 30}), &ctx!(&accept))
        .unwrap();
    assert_eq!(counts.runs.get(), 1);
    assert_eq!(accept.asked.borrow().len(), 1);
    drop(other);
    // 调用结束，自己占的那一笔已经划掉
    assert_eq!(book.held(std::time::SystemTime::now()), 0.0);

    // 用户已经点过头的（要确认、已同意）：别人占着也照跑
    let _other = book.hold(2.9, true).unwrap();
    let asked = toolkit
        .prepare("demo_meter", &json!({"units": 30}), &ctx!(&refuse))
        .unwrap();
    assert!(asked.needs_confirm());
    toolkit.run(asked.approve(), &ctx!(&refuse)).unwrap();
    assert_eq!(counts.runs.get(), 2);
}

#[test]
fn routed_quotes_use_the_selected_rate_and_ledger() {
    use engine_core::{call::Units, spend::Ledger, tool::Rate};
    let mut spec: ToolSpec =
        serde_json::from_str(include_str!("../examples/demo/tools/demo_meter.json")).unwrap();
    spec.confirm = Confirm::Never;
    spec.params["properties"]["use"] = json!({"type": "string"});
    spec.rates.push(Rate {
        service: "other".into(),
        unit: "request".into(),
        usd_per_unit: 0.25,
    });

    let folder = tempfile::tempdir().unwrap();
    let ledger = Ledger::At(folder.path().into());
    ledger
        .book("demo", "other")
        .record_usage(
            "test",
            &Usage {
                service: "other".into(),
                unit: "request".into(),
                units: 79.5,
                usd: 19.875,
                estimated: false,
            },
        )
        .unwrap();
    let kit = Toolkit::new(
        (),
        vec![spec],
        [(
            "demo_meter",
            Handler::routed(
                |_, _, _, _| unreachable!("报价不运行工具"),
                |_, args, _| {
                    let (service, unit) = match args["use"].as_str() {
                        Some("other") => ("other", "request"),
                        Some("wrong") => ("other", "项"),
                        _ => ("demo", "项"),
                    };
                    Ok(Units {
                        service: service.into(),
                        unit: unit.into(),
                        units: args["units"].as_f64().unwrap(),
                    })
                },
            ),
        )],
    )
    .unwrap()
    .with_ledger(ledger);
    let host = Host::default();
    let cancel = Cancel::new();
    let ctx = Ctx {
        cancel: &cancel,
        keys: &host,
        files: &host,
        approve: &host,
        prices: &Prices::new(),
        progress: &|_| {},
    };
    let first = kit.prepare("demo_meter", &json!({}), &ctx).unwrap();
    assert_eq!(first.quote().unwrap().usd, 0.01);
    assert!(!first.needs_confirm());
    let args = json!({"use":"other"});
    let routed = kit.prepare("demo_meter", &args, &ctx).unwrap();
    assert_eq!(
        routed.quote().unwrap(),
        &Quote {
            service: "other".into(),
            unit: "request".into(),
            units: 1.0,
            usd: 0.25
        }
    );
    assert!(routed.needs_confirm());
    assert_eq!(
        kit.prepare("demo_meter", &json!({"use":"wrong"}), &ctx)
            .unwrap_err()
            .kind,
        "internal"
    );

    let mut prices = Prices::new();
    prices.set("other", "request", 0.10);
    let ctx = Ctx {
        prices: &prices,
        ..ctx
    };
    let cheaper = kit.prepare("demo_meter", &args, &ctx).unwrap();
    assert_eq!(cheaper.quote().unwrap().usd, 0.10);
    assert!(!cheaper.needs_confirm());
}

#[test]
fn keys_contains_ignores_blank_values() {
    use std::collections::BTreeMap;

    struct MapKeys(BTreeMap<&'static str, &'static str>);
    impl Keys for MapKeys {
        fn get(&self, name: &str) -> Option<Zeroizing<String>> {
            self.0.get(name).map(|v| Zeroizing::new((*v).into()))
        }
    }
    let keys = MapKeys(BTreeMap::from([("blank", "   \t\n"), ("ok", " secret ")]));
    assert!(!keys.contains("blank"));
    assert!(keys.contains("ok"));
    assert!(!keys.contains("missing"));
}

#[test]
fn fallback_approval_respects_overridden_confirm() {
    use engine_core::call::{effective_confirm, fallback_approval};
    use engine_core::overrides::{Override, Overrides};
    use engine_core::spend::Ledger;
    use engine_core::tool::Confirm;
    use std::collections::BTreeMap;

    let dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::At(dir.path().to_path_buf());
    let book = ledger.book("web", "qianfan");
    let mut spec: ToolSpec = serde_json::from_value(json!({
        "name": "demo_switch",
        "title": "切换",
        "description": "检查换家确认方式。",
        "params": {"type": "object", "properties": {}},
        "result": "确认检查结果。",
        "result_schema": {"type": "object"},
        "errors": [],
        "cost": {"kind": "metered", "service": "deepseek", "unit": "request", "usd_per_unit": 0.00075},
        "confirm": {"kind": "never"},
        "effects": {"network": false, "writes": "none"},
        "examples": [{"args": {}, "expect": {"contains": "ok"}}]
    }))
    .unwrap();
    let base_kit = Toolkit::new(
        book.clone(),
        vec![spec.clone()],
        [(
            "demo_switch",
            Handler::metered(
                |book, _, _, _| {
                    let blocked = fallback_approval(book, 0.0, 0.005);
                    Ok(Output {
                        text: "ok".into(),
                        data: json!({"blocked": blocked, "confirm": effective_confirm()}),
                        ..Output::default()
                    })
                },
                |_, _, _, _| Ok(1.0),
            ),
        )],
    )
    .unwrap()
    .with_ledger(ledger.clone());

    let overrides: Overrides = BTreeMap::from([(
        "demo_switch".into(),
        Override {
            confirm: Some(Confirm::AboveUsd { usd: 0.002 }),
            ..Default::default()
        },
    )]);
    let strict_kit = base_kit.with_overrides(&overrides).unwrap();
    let host = Host {
        accept: true,
        ..Default::default()
    };
    let cancel = Cancel::new();
    let ctx = Ctx {
        cancel: &cancel,
        keys: &host,
        files: &host,
        approve: &host,
        prices: &Prices::new(),
        progress: &|_| {},
    };
    let out = strict_kit.call("demo_switch", &json!({}), &ctx).unwrap();
    assert!(
        out.data["blocked"]
            .as_str()
            .is_some_and(|s| s.contains("0.002")),
        "{}",
        out.data
    );
    assert_eq!(effective_confirm(), Confirm::Never);

    spec.confirm = Confirm::Always;
    let always_kit = Toolkit::new(
        book,
        vec![spec],
        [(
            "demo_switch",
            Handler::metered(
                |book, _, _, _| {
                    Ok(Output {
                        text: "ok".into(),
                        data: json!({"blocked": fallback_approval(book, 0.0, 0.001)}),
                        ..Output::default()
                    })
                },
                |_, _, _, _| Ok(1.0),
            ),
        )],
    )
    .unwrap()
    .with_ledger(ledger);
    let out = always_kit.call("demo_switch", &json!({}), &ctx).unwrap();
    assert!(
        out.data["blocked"]
            .as_str()
            .is_some_and(|s| s.contains("每次花钱")),
        "{}",
        out.data
    );
    assert_eq!(effective_confirm(), Confirm::Never);
}

#[test]
fn a_cap_covers_every_service_a_call_switches_to() {
    use engine_core::call::fallback_approval;
    use engine_core::spend::Ledger;
    let spec: ToolSpec = serde_json::from_value(json!({
        "name": "demo_chain", "title": "换家", "description": "先后换两家。",
        "params": {"type": "object", "properties": {}},
        "result": "两次换家各为什么不行。", "result_schema": {"type": "object"}, "errors": [],
        "cost": {"kind": "metered", "service": "a", "unit": "request", "usd_per_unit": 0.01},
        "confirm": {"kind": "never"}, "effects": {"network": false, "writes": "none"},
        "examples": [{"args": {}, "expect": {"contains": "ok"}}]
    }))
    .unwrap();
    let book = Ledger::Off.book("demo", "b");
    let kit = Toolkit::new(
        book,
        vec![spec],
        [(
            "demo_chain",
            Handler::metered(
                |book, _, _, _| {
                    let tried: Vec<_> = [0.01, 0.03]
                        .map(|spent| fallback_approval(book, spent, 0.02))
                        .into();
                    Ok(Output {
                        text: "ok".into(),
                        data: json!({ "tried": tried }),
                        ..Output::default()
                    })
                },
                |_, _, _, _| Ok(1.0),
            ),
        )],
    )
    .unwrap()
    .with_ledger(Ledger::Off);
    let host = Host {
        accept: true,
        ..Default::default()
    };
    let (cancel, prices) = (Cancel::new(), Prices::new());
    let ctx = Ctx {
        cancel: &cancel,
        keys: &host,
        files: &host,
        approve: &host,
        prices: &prices,
        progress: &|_| {},
    };
    // 已花 0.01、再到 0.03，每次换家 0.02：上限 0.01 一次都不能换，0.03 能换一次，没写上限照旧
    for (cap, allowed) in [(Some(0.01), 0), (Some(0.03), 1), (Some(0.05), 2), (None, 2)] {
        let prepared = kit.prepare("demo_chain", &json!({}), &ctx).unwrap();
        let out = kit.run(prepared.approve().cap(cap), &ctx).unwrap();
        let tried = out.data["tried"].as_array().unwrap();
        assert_eq!(
            tried.iter().filter(|t| t.is_null()).count(),
            allowed,
            "{cap:?} {tried:?}"
        );
        if allowed == 0 {
            assert!(tried[0].as_str().unwrap().contains("超过同意的 $0.0100"));
        }
    }
}

#[test]
fn exporting_does_not_change_argument_validation_or_defaults() {
    let mut spec: ToolSpec =
        serde_json::from_str(include_str!("../examples/demo/tools/demo_echo.json")).unwrap();
    spec.params["properties"]["suffix"] = json!({"type":"string","default":""});
    spec.params["properties"]["items"] =
        json!({"type":"array","default":[],"maxItems":16384,"items":{"type":"string"}});
    spec.params["properties"]["n"] = json!({"type":"integer","maximum":16384,"default":0});
    let example = spec.examples[0].args.clone();
    let toolkit = Toolkit::new(
        (),
        vec![spec],
        [(
            "demo_echo",
            Handler::new(|_, args, _, _| {
                assert_eq!(args["suffix"], "");
                assert_eq!(args["items"], json!([]));
                assert_eq!(args["n"], 0);
                Ok(Output {
                    data: json!({"text": args["text"]}),
                    ..Output::default()
                })
            }),
        )],
    )
    .unwrap();
    let exported = engine_core::overrides::to_openai(toolkit.manifest());
    let props = &exported[0]["function"]["parameters"]["properties"];
    assert!(props["suffix"].get("default").is_none());
    assert!(props["items"].get("default").is_none());
    assert!(props["n"].get("maximum").is_none());
    let host = engine_core::call::LocalHost::default();
    let cancel = Cancel::new();
    let ctx = host.ctx(&cancel);
    assert_eq!(
        toolkit.call("demo_echo", &example, &ctx).unwrap().data["text"],
        "Hello"
    );
    assert_eq!(
        toolkit
            .call("demo_echo", &json!({"text":"Hello","n":16385}), &ctx)
            .unwrap_err()
            .kind,
        "bad_args"
    );
}

#[test]
fn handler_held_borrows_hold_settles_releases_and_handles_off_and_call() {
    use engine_core::{
        call::Bound,
        spend::{HoldState, Ledger},
    };
    use std::{sync::Arc, time::SystemTime};

    struct State {
        book: engine_core::spend::Book,
        seen_state: Cell<Option<HoldState>>,
        seen_mid_held: Cell<f64>,
    }

    fn route(_: &&State, args: &Value, _: &Ctx<'_>) -> Result<(Quote, Option<Bound>), ToolError> {
        let units = args["units"].as_f64().unwrap();
        Ok((
            Quote {
                service: "demo".into(),
                unit: "项".into(),
                units,
                usd: units * 0.01,
            },
            Some(Arc::new(units)),
        ))
    }

    fn run(
        state: &&State,
        args: &Value,
        _: &Ctx<'_>,
        quote: Option<&Quote>,
        bound: Option<&Bound>,
        hold: &mut engine_core::spend::Hold,
    ) -> Result<Output, ToolError> {
        // 拿到的是这一份报价绑的，不是后来报的
        let bound = bound.and_then(|b| b.downcast_ref::<f64>());
        assert_eq!(bound.copied(), args["units"].as_f64());
        state.seen_state.set(Some(hold.state()));
        let usd = quote.map_or(0.0, |q| q.usd);
        if hold.state() == HoldState::Held {
            hold.settle(usd / 2.0).unwrap();
            state.seen_mid_held.set(state.book.held(SystemTime::now()));
        } else if hold.state() == HoldState::Off {
            hold.settle(0.5).unwrap();
        }
        if args["err"] == true {
            return Err(ToolError::of("service"));
        }
        Ok(Output {
            data: json!({"units": args["units"]}),
            ..Output::default()
        })
    }

    let make_spec = |confirm: Confirm| {
        let mut spec: ToolSpec =
            serde_json::from_str(include_str!("../examples/demo/tools/demo_meter.json")).unwrap();
        spec.confirm = confirm;
        spec.params["properties"]["err"] = json!({"type": "boolean", "default": false});
        spec
    };

    let dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::At(dir.path().into());
    let book = ledger.book("demo", "demo");
    let state = State {
        book: book.clone(),
        seen_state: Cell::new(None),
        seen_mid_held: Cell::new(-1.0),
    };
    let kit = Toolkit::new(
        &state,
        vec![make_spec(Confirm::Never)],
        [("demo_meter", Handler::held(run, route))],
    )
    .unwrap()
    .with_ledger(ledger.clone());

    let accept = Host {
        accept: true,
        ..Host::default()
    };
    let cancel = Cancel::new();
    let prices = Prices::default();
    let ctx = Ctx {
        cancel: &cancel,
        keys: &accept,
        files: &accept,
        approve: &accept,
        prices: &prices,
        progress: &|_| {},
    };

    // 正常两步执行：拿到 Held 把手、能 settle 到一半、返回后划掉
    let p = kit
        .prepare("demo_meter", &json!({"units": 100}), &ctx)
        .unwrap();
    let later = kit
        .prepare("demo_meter", &json!({"units": 200}), &ctx)
        .unwrap();
    assert!(p == p.clone() && p != later);
    assert!(format!("{p:?}").contains("demo_meter"));
    kit.run(p, &ctx).unwrap();
    assert_eq!(state.seen_state.get(), Some(HoldState::Held));
    assert!((state.seen_mid_held.get() - 0.5).abs() < 1e-9);
    assert_eq!(book.held(SystemTime::now()), 0.0);

    // call 走「问过再执行」的路径（超 $3）：也能拿到 Held 把手、能 settle、返回后划掉
    state.seen_state.set(None);
    state.seen_mid_held.set(-1.0);
    kit.call("demo_meter", &json!({"units": 400}), &ctx)
        .unwrap();
    assert_eq!(accept.asked.borrow().len(), 1);
    assert_eq!(state.seen_state.get(), Some(HoldState::Held));
    assert!((state.seen_mid_held.get() - 2.0).abs() < 1e-9);
    assert_eq!(book.held(SystemTime::now()), 0.0);

    // 返回 Err 时预占同样划掉
    state.seen_state.set(None);
    let err = kit
        .call("demo_meter", &json!({"units": 100, "err": true}), &ctx)
        .unwrap_err();
    assert_eq!(err.kind, "service");
    assert_eq!(state.seen_state.get(), Some(HoldState::Held));
    assert_eq!(book.held(SystemTime::now()), 0.0);

    // 报价为 0 → 交的是 Off 把手
    state.seen_state.set(None);
    kit.call("demo_meter", &json!({"units": 0}), &ctx).unwrap();
    assert_eq!(state.seen_state.get(), Some(HoldState::Off));

    // 账本关掉 → 交的是 Off 把手
    state.seen_state.set(None);
    let off_kit = Toolkit::new(
        &state,
        vec![make_spec(Confirm::Never)],
        [("demo_meter", Handler::held(run, route))],
    )
    .unwrap()
    .with_ledger(Ledger::Off);
    off_kit
        .call("demo_meter", &json!({"units": 100}), &ctx)
        .unwrap();
    assert_eq!(state.seen_state.get(), Some(HoldState::Off));

    // 预占文件不可写 → 交的是 Failed 把手
    let bad_dir = tempfile::tempdir().unwrap();
    let bad_ledger = Ledger::At(bad_dir.path().into());
    let bad_book = bad_ledger.book("demo", "demo");
    std::fs::create_dir_all(bad_book.path().unwrap().with_file_name("demo-holds.jsonl")).unwrap();
    let bad_state = State {
        book: bad_book,
        seen_state: Cell::new(None),
        seen_mid_held: Cell::new(-1.0),
    };
    let bad_kit = Toolkit::new(
        &bad_state,
        vec![make_spec(Confirm::Never)],
        [("demo_meter", Handler::held(run, route))],
    )
    .unwrap()
    .with_ledger(bad_ledger);
    bad_kit
        .call("demo_meter", &json!({"units": 100}), &ctx)
        .unwrap();
    assert_eq!(bad_state.seen_state.get(), Some(HoldState::Failed));
}
