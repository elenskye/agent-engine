//! 取页选路、逐页失败、换家前的费用确认和各家账本。
#![cfg(feature = "fake")]

use engine_web::engine_core::{
    Cancel,
    call::{Ctx, Keys, LocalHost, Usage, Zeroizing},
    command::{Context, Kits, Program},
    spend::Ledger,
};
use engine_web::tools::{Web, toolkit_with};
use engine_web::transport::{Method, Request, Response, Transport};
use engine_web::{Error, Fake, Fallback, Fallen, PageCache, SeenUrls};
use serde_json::{Value, json};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const A: &str = "https://www.rust-lang.org/";
const B: &str = "https://www.rust-lang.org/missing";
const TAVILY: &str = "https://api.tavily.com/extract";
const PARALLEL: &str = "https://api.parallel.ai/v1/extract";
const DEEPSEEK: &str = "https://api.deepseek.com/v1/tools/fetch";

struct TestKeys(&'static [&'static str]);

impl Keys for TestKeys {
    fn get(&self, name: &str) -> Option<Zeroizing<String>> {
        self.0
            .contains(&name)
            .then(|| Zeroizing::new(format!("{name}-test")))
    }
}

fn local_misses() -> Fake {
    Fake::new()
        .reply(Method::Get, A, Response::new(403))
        .reply(Method::Get, B, Response::new(403))
}

fn json_reply(status: u16, body: &str) -> Response {
    Response::with(status, "application/json", body)
}

fn parallel_error() -> Response {
    json_reply(
        200,
        &json!({
            "results": [],
            "errors": [{"url": A, "error_type": "http_error", "http_status_code": 404}],
            "usage": [],
        })
        .to_string(),
    )
}

fn deepseek_page() -> Response {
    json_reply(200, include_str!("fixtures/deepseek-fetch.json"))
}

fn deepseek_missing() -> Response {
    json_reply(404, include_str!("fixtures/deepseek-fetch-missing.json"))
}

fn run(
    web: Web,
    keys: TestKeys,
    args: Value,
) -> Result<engine_web::engine_core::call::Output, engine_web::engine_core::call::ToolError> {
    let cancel = Cancel::new();
    let host = LocalHost::default();
    toolkit_with(web).call(
        "web_fetch",
        &args,
        &Ctx {
            keys: &keys,
            ..host.ctx(&cancel)
        },
    )
}

struct AppFallback(bool);

impl Fallback for AppFallback {
    fn name(&self) -> &str {
        "模拟 App"
    }

    fn fetch(&self, url: &str, _: &Cancel) -> Result<Fallen, Error> {
        if self.0 {
            Ok(Fallen {
                url: url.into(),
                content_type: Some("text/markdown".into()),
                body: b"# App\n\nFrom the app.".to_vec(),
            })
        } else {
            Err(Error::Network)
        }
    }
}

#[test]
fn tavily_key_keeps_the_old_route_even_if_tavily_fails() {
    let fake = Arc::new(
        local_misses()
            .reply(
                Method::Post,
                TAVILY,
                json_reply(
                    200,
                    r#"{"results":[],"failed_results":[],"usage":{"credits":0}}"#,
                ),
            )
            .reply(Method::Post, DEEPSEEK, deepseek_page()),
    );
    let web = Web {
        fallback: Some(Arc::new(AppFallback(true))),
        ..Web::new(fake.clone())
    };
    let out = run(
        web,
        TestKeys(&["tavily", "parallel", "deepseek"]),
        json!({"url": A, "via": "auto"}),
    )
    .unwrap();
    assert_eq!(out.data["via"], "app");
    assert!(
        out.data["fallback_from"]
            .as_str()
            .unwrap()
            .contains("Tavily 也没取到")
    );
    assert_eq!(
        fake.requests()
            .iter()
            .filter(|r| r.method == Method::Post)
            .map(|r| r.url.as_str())
            .collect::<Vec<_>>(),
        [TAVILY]
    );
}

#[test]
fn uses_parallel_to_extract_markdown_after_the_local_attempt() {
    let fake = Arc::new(local_misses().reply(
        Method::Post,
        PARALLEL,
        json_reply(200, include_str!("fixtures/parallel-extract.json")),
    ));
    let out = run(
        Web::new(fake.clone()),
        TestKeys(&["parallel", "deepseek"]),
        json!({"url": A, "via": "auto"}),
    )
    .unwrap();
    assert_eq!(out.data["via"], "parallel");
    assert_eq!(out.data["fallback_from"], "网站回了 HTTP 403。");
    assert_eq!(out.data["title"], "Rust Programming Language");
    assert_eq!(out.usage.unwrap().usd, 0.001);
    let requests = fake.requests();
    let request = requests.iter().find(|r| r.url == PARALLEL).unwrap();
    assert_eq!(request.header("x-api-key"), Some("parallel-test"));
    assert_eq!(
        request.json(),
        json!({"urls": [A], "advanced_settings": {"full_content": true}})
    );
    assert!(!requests.iter().any(|r| r.url == DEEPSEEK));
}

#[test]
fn parallel_errors_fall_through_to_deepseek_but_explicit_parallel_stops() {
    for response in [Response::new(401), parallel_error()] {
        let fake = Arc::new(
            local_misses()
                .reply(Method::Post, PARALLEL, response)
                .reply(Method::Post, DEEPSEEK, deepseek_page()),
        );
        let keys = || TestKeys(&["parallel", "deepseek"]);
        let explicit = run(
            Web::new(fake.clone()),
            keys(),
            json!({"url": A, "via": "parallel"}),
        )
        .unwrap_err();
        assert!(matches!(explicit.kind.as_str(), "auth" | "no_article"));
        assert!(
            !fake
                .requests()
                .iter()
                .any(|r| r.url == A || r.url == DEEPSEEK)
        );
        let out = run(
            Web::new(fake.clone()),
            keys(),
            json!({"url": A, "via": "auto"}),
        )
        .unwrap();
        assert_eq!(out.data["via"], "deepseek");
        assert_eq!(out.data["fallback_from"], "网站回了 HTTP 403。");
        assert_eq!(out.usage.unwrap().usd, 0.00075);
        let requests = fake.requests();
        let request = requests.iter().find(|r| r.url == DEEPSEEK).unwrap();
        assert_eq!(
            request.header("authorization"),
            Some("Bearer deepseek-test")
        );
        assert_eq!(request.json(), json!({"url": A}));
    }
}

#[test]
fn deepseek_404_goes_to_app_and_all_failures_keep_the_local_error() {
    let fake = Arc::new(
        local_misses()
            .reply(Method::Post, PARALLEL, parallel_error())
            .reply(Method::Post, DEEPSEEK, deepseek_missing()),
    );
    for success in [true, false] {
        let web = Web {
            fallback: Some(Arc::new(AppFallback(success))),
            ..Web::new(fake.clone())
        };
        let result = run(
            web,
            TestKeys(&["parallel", "deepseek"]),
            json!({"url": A, "via": "auto"}),
        );
        let why = if success {
            let out = result.unwrap();
            assert_eq!(out.data["via"], "app");
            out.data["fallback_from"].as_str().unwrap().to_owned()
        } else {
            let error = result.unwrap_err();
            assert_eq!(error.kind, "http_status");
            assert!(error.message.contains("模拟 App"));
            error.message
        };
        assert!(why.starts_with("网站回了 HTTP 403。"));
        assert!(why.contains("Parallel 也没取到") && why.contains("http_error，HTTP 404"));
        assert!(why.contains("DeepSeek 也没取到"));
    }
}

#[test]
fn quotes_follow_keys_and_a_second_service_needs_its_own_approval() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(local_misses().reply(Method::Post, PARALLEL, parallel_error()));
    let web = Web {
        ledger: Ledger::At(dir.path().into()),
        ..Web::new(fake.clone())
    };
    web.book_for("deepseek")
        .record_usage(
            "模拟",
            &Usage {
                service: "deepseek".into(),
                unit: "request".into(),
                units: 1.0,
                usd: 20.0,
                estimated: false,
            },
        )
        .unwrap();
    let kit = toolkit_with(web);
    let host = LocalHost::default();
    let cancel = Cancel::new();
    for (names, via, service, units) in [
        (
            &["tavily", "parallel", "deepseek"][..],
            "auto",
            "tavily",
            1.0,
        ),
        (&["parallel", "deepseek"], "auto", "parallel", 2.0),
        (&["deepseek"], "auto", "deepseek", 2.0),
        (&[][..], "auto", "tavily", 0.0),
        (&["parallel"], "local", "tavily", 0.0),
        (&["tavily"], "parallel", "parallel", 2.0),
        (&[][..], "deepseek", "deepseek", 2.0),
    ] {
        let ctx = Ctx {
            keys: &TestKeys(names),
            ..host.ctx(&cancel)
        };
        let prepared = kit
            .prepare("web_fetch", &json!({"urls": [A, B], "via": via}), &ctx)
            .unwrap();
        let quote = prepared.quote().unwrap();
        assert_eq!((&*quote.service, quote.units), (service, units));
        assert_eq!(prepared.needs_confirm(), service == "deepseek");
    }
    let ctx = Ctx {
        keys: &TestKeys(&["parallel", "deepseek"]),
        ..host.ctx(&cancel)
    };
    let err = kit
        .call("web_fetch", &json!({"url": A, "via": "auto"}), &ctx)
        .unwrap_err();
    assert!(err.message.contains("改用 DeepSeek 需先确认费用"));
    assert!(!fake.requests().iter().any(|r| r.url == DEEPSEEK));
}

// 仍用模拟回复，允许向测试的临时账本记账；可在第一笔 DeepSeek 请求完成时取消。
struct Metered(Fake, bool);

impl Transport for Metered {
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, Error> {
        self.0.resolve(host, port)
    }

    fn send(&self, req: &Request, cancel: &Cancel) -> Result<Response, Error> {
        let response = self.0.send(req, cancel)?;
        if self.1 && req.url == DEEPSEEK {
            cancel.cancel();
        }
        Ok(response)
    }
}

#[test]
fn batches_parallel_keeps_partial_results_and_accounts_for_each_provider() {
    let dir = tempfile::tempdir().unwrap();
    for (via, expected_ok, deepseek_requests) in [("parallel", 1, 0), ("auto", 2, 1)] {
        let fake = Metered(
            local_misses()
                .reply(
                    Method::Post,
                    PARALLEL,
                    json_reply(200, include_str!("fixtures/parallel-extract.json")),
                )
                .reply(Method::Post, DEEPSEEK, deepseek_page()),
            false,
        );
        let transport = Arc::new(fake);
        let web = Web {
            ledger: Ledger::At(dir.path().join(via)),
            ..Web::new(transport.clone())
        };
        let (parallel, deepseek) = (web.book_for("parallel"), web.book_for("deepseek"));
        let out = run(
            web,
            TestKeys(&["parallel", "deepseek"]),
            json!({"urls": [A, B], "via": via}),
        )
        .unwrap();
        assert_eq!(out.data["ok"], expected_ok);
        assert_eq!(out.data["results"][0]["via"], "parallel");
        if via == "parallel" {
            assert_eq!(out.data["results"][1]["ok"], false);
            assert!(
                out.data["results"][1]["message"]
                    .as_str()
                    .unwrap()
                    .contains("unknown，HTTP 404")
            );
        } else {
            assert_eq!(out.data["results"][1]["via"], "deepseek");
            assert_eq!(out.extra_usage.len(), 1);
            assert_eq!(
                (&*out.extra_usage[0].service, out.extra_usage[0].usd),
                ("deepseek", 0.00075)
            );
        }
        assert_eq!(out.usage.unwrap().usd, 0.001);
        let entries = parallel.entries(UNIX_EPOCH);
        assert_eq!(
            (entries.len(), entries[0].units, entries[0].usd),
            (1, 1.0, 0.001)
        );
        assert_eq!(deepseek.entries(UNIX_EPOCH).len(), deepseek_requests);
        if deepseek_requests == 1 {
            assert_eq!(deepseek.entries(UNIX_EPOCH)[0].usd, 0.00075);
        }
        let requests = transport.0.requests();
        let extract: Vec<_> = requests.iter().filter(|r| r.url == PARALLEL).collect();
        assert_eq!(extract.len(), 1);
        assert_eq!(extract[0].json()["urls"], json!([A, B]));
        assert_eq!(
            requests.iter().filter(|r| r.url == DEEPSEEK).count(),
            deepseek_requests
        );
    }
}

#[test]
fn cli_ignores_blank_tavily_and_totals_both_services_on_success_and_error() {
    for cancelled in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let transport = Arc::new(Metered(
            local_misses()
                .reply(
                    Method::Post,
                    PARALLEL,
                    json_reply(200, include_str!("fixtures/parallel-extract.json")),
                )
                .reply(Method::Post, DEEPSEEK, deepseek_page()),
            cancelled,
        ));
        let kits = |context: &Context| -> Result<Kits<'_>, String> {
            let web = Web {
                app: context.app().into(),
                ledger: context.ledger(),
                ..Web::new(transport.clone())
            };
            let kit = toolkit_with(web);
            let overrides = context.overrides_for(kit.manifest());
            Ok(vec![Box::new(kit.with_overrides(&overrides).unwrap())])
        };
        let program = Program {
            version: engine_web::VERSION,
            features: json!({}),
            kits: &kits,
            rules: Some(&[]),
        };
        let invoke = |args: &[&str], confirmed: bool, expected_code| {
            let mut context = json!({
                "caller":"pith", "ledger":dir.path(),
                "keys":{"tavily":"  \t\n", "parallel":"parallel-test", "deepseek":"deepseek-test"},
            });
            if confirmed {
                context["overrides"] = json!({"web_fetch":{"confirm":{"kind":"always"}}});
            }
            let input = context.to_string();
            let args: Vec<_> = args
                .iter()
                .copied()
                .chain(["--json", "--context", "-"])
                .map(Into::into)
                .collect();
            let mut out = Vec::new();
            let mut err = Vec::new();
            let code = engine_web::engine_core::command::run(
                &program,
                &args,
                &mut input.as_bytes(),
                &mut out,
                &mut err,
                &Cancel::new(),
            );
            assert_eq!(code, expected_code, "{}", String::from_utf8_lossy(&err));
            serde_json::from_slice::<Value>(&out).unwrap()
        };
        let args = json!({"urls":[A,B], "via":"auto"}).to_string();
        let invocation = ["call", "web_fetch", &args];
        let reply = invoke(&invocation, false, if cancelled { 1 } else { 0 });
        let result = if cancelled {
            assert_eq!(reply["error"]["kind"], "cancelled");
            &reply["error"]
        } else {
            &reply
        };
        assert_eq!(result["usage"]["service"], "parallel");
        assert_eq!(result["extra_usage"][0]["service"], "deepseek");

        let report = invoke(&["usage"], false, 0);
        for counts in [
            &report["tools"]["web_fetch"]["total"]["last_24h"],
            &report["tools"]["web_fetch"]["callers"]["pith"]["last_24h"],
            &report["callers"]["pith"]["last_24h"],
        ] {
            assert_eq!(counts["calls"], 1);
            assert_eq!(counts["errors"], u64::from(cancelled));
            assert!((counts["usd"].as_f64().unwrap() - 0.00175).abs() < 1e-12);
        }
        let ledger = Ledger::At(dir.path().into());
        for (service, usd) in [("parallel", 0.001), ("deepseek", 0.00075)] {
            let entries = ledger.book("web", service).entries(UNIX_EPOCH);
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].usd, usd);
        }
        let logs: Vec<_> = std::fs::read_dir(dir.path().join("engine/calls"))
            .unwrap()
            .collect();
        assert_eq!(logs.len(), 1);
        let log = std::fs::read_to_string(logs[0].as_ref().unwrap().path()).unwrap();
        let row: Value = serde_json::from_str(&log).unwrap();
        assert!((row["usd"].as_f64().unwrap() - 0.00175).abs() < 1e-12);
        let before = transport.0.requests();
        let posts: Vec<_> = before
            .iter()
            .filter(|r| r.method == Method::Post)
            .map(|r| r.url.as_str())
            .collect();
        assert_eq!(posts, [PARALLEL, DEEPSEEK]);
        let quote = invoke(&invocation, true, 3);
        assert_eq!(quote["quote"]["service"], "parallel");
        assert_eq!(quote["quote"]["usd"], 0.002);
        assert_eq!(transport.0.requests().len(), before.len());
    }
}

#[test]
fn fallback_requests_strip_fragments_and_keep_the_requested_url_for_display() {
    let raw = format!("{A}#local-fragment");
    let seen = Arc::new(SeenUrls::new());
    seen.add(A);
    for (via, service, endpoint, response) in [
        ("parallel", "parallel", PARALLEL, json_reply(200, include_str!("fixtures/parallel-extract.json"))),
        ("auto", "parallel", PARALLEL, json_reply(200, include_str!("fixtures/parallel-extract.json"))),
        ("deepseek", "deepseek", DEEPSEEK, deepseek_page()),
        ("auto", "deepseek", DEEPSEEK, deepseek_page()),
        ("tavily", "tavily", TAVILY, json_reply(200, &json!({"results":[{"url":A,"raw_content":"# Tavily\nReturned content"}],"usage":{"credits":1}}).to_string())),
    ] {
        let fake = Arc::new(local_misses()
            .reply(Method::Get, &raw, Response::new(403))
            .reply(Method::Post, endpoint, response));
        let names = match service {
            "parallel" => TestKeys(&["parallel"]),
            "deepseek" => TestKeys(&["deepseek"]),
            _ => TestKeys(&["tavily"]),
        };
        let web = Web { seen: Some(seen.clone()), ..Web::new(fake.clone()) };
        let out = run(web, names, json!({"url":raw,"via":via})).unwrap();
        assert_eq!(out.data["via"], service);
        assert_eq!(out.data["url"], raw);
        assert!(out.text.contains(&raw));
        let requests = fake.requests();
        let body = requests.iter().find(|r| r.url == endpoint).unwrap().json();
        if service == "deepseek" {
            assert_eq!(body["url"], A);
        } else {
            assert_eq!(body["urls"], json!([A]));
        }
    }

    struct Capture(Mutex<Vec<String>>);
    impl Fallback for Capture {
        fn name(&self) -> &str {
            "App"
        }
        fn fetch(&self, url: &str, cancel: &Cancel) -> Result<Fallen, Error> {
            self.0.lock().unwrap().push(url.into());
            AppFallback(true).fetch(url, cancel)
        }
    }
    let capture = Arc::new(Capture(Mutex::new(Vec::new())));
    let web = Web {
        seen: Some(seen),
        fallback: Some(capture.clone()),
        ..Web::new(Arc::new(local_misses().reply(
            Method::Get,
            &raw,
            Response::new(403),
        )))
    };
    let out = run(web, TestKeys(&[]), json!({"url":raw,"via":"auto"})).unwrap();
    assert_eq!(&*capture.0.lock().unwrap(), &[A]);
    assert_eq!(out.data["url"], raw);
    assert!(out.text.contains(&raw));
}

#[test]
fn cached_robots_do_not_skip_the_current_private_address_check() {
    let url = "https://changing.example/page";
    let robots = "https://changing.example/robots.txt";
    for status in [404, 429] {
        let fake = Arc::new(
            Fake::new()
                .host("changing.example", "10.0.0.2")
                .reply(Method::Get, robots, Response::new(status))
                .reply(Method::Get, url, Response::new(403)),
        );
        let mut web = Web::new(fake.clone());
        web.fetch.cache = Some(Arc::new(PageCache::default()));
        web.fetch.allow_private = true;
        let err = run(web.clone(), TestKeys(&[]), json!({"url":url})).unwrap_err();
        assert_eq!(
            err.kind,
            if status == 404 {
                "http_status"
            } else {
                "robots_disallowed"
            }
        );
        web.fetch.allow_private = false;
        web.fetch.proxy = Some("http://proxy.example:8080".into());
        for via in ["auto", "tavily", "parallel", "deepseek"] {
            let error = run(
                web.clone(),
                TestKeys(&["tavily", "parallel", "deepseek"]),
                json!({"url":url,"via":via}),
            )
            .unwrap_err();
            assert_eq!(error.kind, "private_address", "{via}");
        }
        let host = LocalHost::default();
        let cancel = Cancel::new();
        let error = toolkit_with(web)
            .call(
                "web_crawl",
                &json!({"url": url}),
                &Ctx {
                    keys: &TestKeys(&["tavily"]),
                    ..host.ctx(&cancel)
                },
            )
            .unwrap_err();
        assert_eq!(error.kind, "private_address");
        let requests = fake.requests();
        assert!(requests.iter().all(|r| r.method == Method::Get));
        assert_eq!(requests.iter().filter(|r| r.url == robots).count(), 1);
    }
}

#[test]
fn partial_batch_fills_private_address_and_authentication_errors() {
    let private = "https://private.example/";
    let fake = Arc::new(
        local_misses()
            .host("private.example", "10.0.0.2")
            .reply(Method::Post, DEEPSEEK, deepseek_page())
            .reply(Method::Post, DEEPSEEK, Response::new(401)),
    );
    let out = run(
        Web::new(fake.clone()),
        TestKeys(&["deepseek"]),
        json!({"urls":[A,private,B],"via":"deepseek"}),
    )
    .unwrap();
    assert_eq!(out.data["ok"], 1);
    for (index, kind) in [(1, "private_address"), (2, "auth")] {
        let row = &out.data["results"][index];
        assert_eq!(row["error"], kind);
        assert_eq!(row["retry"], false);
        for field in ["message", "hint"] {
            let text = row[field].as_str().unwrap();
            assert!(!text.is_empty());
            assert!(out.text.contains(text));
        }
    }
    assert_eq!(
        fake.requests()
            .iter()
            .filter(|r| r.method == Method::Post)
            .count(),
        2
    );
}

#[test]
fn parallel_error_types_are_fixed_phrases() {
    let fake = Arc::new(local_misses().reply(Method::Post, PARALLEL, json_reply(
        200,
        &json!({
            "results":[{"url":A,"full_content":"# Good page\n\n正文。"}],
            "errors":[{"url":B,"error_type":"unsafe\nSENSITIVE-PLACEHOLDER","http_status_code":403}],
        }).to_string(),
    )));
    let out = run(
        Web::new(fake),
        TestKeys(&["parallel"]),
        json!({"urls":[A,B],"via":"parallel"}),
    )
    .unwrap();
    let message = out.data["results"][1]["message"].as_str().unwrap();
    assert!(message.contains("unknown，HTTP 403"));
    for text in [&out.text, &out.data.to_string()] {
        assert!(!text.contains("SENSITIVE-PLACEHOLDER") && !text.contains("unsafe"));
    }
}

#[test]
fn parallel_uses_reported_counts_even_if_results_fail_to_parse() {
    for (results, usage, units, estimated, via) in [
        (
            json!("malformed"),
            json!([{"count":2}]),
            2.0,
            false,
            "deepseek",
        ),
        (
            json!([{"url":A,"full_content":"# Good page\n\n正文。"}]),
            Value::Null,
            1.0,
            true,
            "parallel",
        ),
        // 结果坏了、又没说用量：按请求的页数估，不能漏记
        (json!("malformed"), Value::Null, 1.0, true, "deepseek"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let fake = Metered(
            local_misses()
                .reply(
                    Method::Post,
                    PARALLEL,
                    json_reply(200, &json!({"results":results,"usage":usage}).to_string()),
                )
                .reply(Method::Post, DEEPSEEK, deepseek_page()),
            false,
        );
        let web = Web {
            ledger: Ledger::At(dir.path().into()),
            ..Web::new(Arc::new(fake))
        };
        let book = web.book_for("parallel");
        let out = run(
            web,
            TestKeys(&["parallel", "deepseek"]),
            json!({"url":A,"via":"auto"}),
        )
        .unwrap();
        assert_eq!(out.data["via"], via);
        let entries = book.entries(UNIX_EPOCH);
        assert_eq!(entries.len(), 1);
        assert_eq!(
            (entries[0].units, entries[0].usd, entries[0].estimated),
            (units, units * 0.001, estimated)
        );
        let used = out.usage.unwrap();
        assert_eq!(
            (&*used.service, used.units, used.estimated),
            ("parallel", units, estimated)
        );
        if via == "deepseek" {
            assert_eq!(out.extra_usage[0].service, "deepseek");
        }
    }
}

#[test]
fn explicit_services_obey_seen_urls_and_robots() {
    let fake = Arc::new(local_misses().page(
        "https://www.rust-lang.org/robots.txt",
        "text/plain",
        "User-agent: *\nDisallow: /missing\n",
    ));
    let web = Web {
        seen: Some(Arc::new(SeenUrls::new())),
        ..Web::new(fake.clone())
    };
    let err = run(
        web.clone(),
        TestKeys(&["parallel"]),
        json!({"url": A, "via": "parallel"}),
    )
    .unwrap_err();
    assert_eq!(err.kind, "url_not_seen");
    web.seen.as_ref().unwrap().add(B);
    let err = run(
        web,
        TestKeys(&["deepseek"]),
        json!({"url": B, "via": "deepseek"}),
    )
    .unwrap_err();
    assert_eq!(err.kind, "robots_disallowed");
    assert!(fake.requests().iter().all(|r| r.method != Method::Post));
}

#[test]
fn cancellation_stops_deepseek_between_urls_and_keeps_completed_usage() {
    let fake = Arc::new(Metered(
        local_misses().reply(Method::Post, DEEPSEEK, deepseek_page()),
        true,
    ));
    let web = Web {
        ledger: Ledger::Off,
        ..Web::new(fake.clone())
    };
    let err = run(
        web,
        TestKeys(&["deepseek"]),
        json!({"urls": [A, B], "via": "deepseek"}),
    )
    .unwrap_err();
    assert_eq!(err.kind, "cancelled");
    assert_eq!(err.usage.unwrap().units, 1.0);
    assert_eq!(
        fake.0
            .requests()
            .iter()
            .filter(|r| r.url == DEEPSEEK)
            .count(),
        1
    );
}

#[test]
fn parallel_single_page_accepts_redirected_url() {
    let doi = "https://doi.org/10.1038/nature14539";
    let final_url = "https://www.nature.com/articles/nature14539";
    let fake = Arc::new(
        local_misses()
            .reply(
                Method::Get,
                "https://doi.org/robots.txt",
                Response::new(404),
            )
            .reply(Method::Get, doi, Response::new(403))
            .reply(
                Method::Post,
                PARALLEL,
                json_reply(
                    200,
                    &json!({
                        "results": [{
                            "url": final_url,
                            "title": "Deep learning",
                            "full_content": "# Deep learning\n\n跳转后的论文正文。"
                        }],
                        "usage": [{"count": 1}]
                    })
                    .to_string(),
                ),
            ),
    );
    let out = run(
        Web::new(fake),
        TestKeys(&["parallel"]),
        json!({"url": doi, "via": "parallel"}),
    )
    .unwrap();
    assert_eq!(out.data["via"], "parallel");
    assert!(out.text.contains("跳转后的论文正文"), "{}", out.text);
    assert_eq!(out.usage.unwrap().usd, 0.001);
}

#[test]
fn zero_parallel_usage_is_omitted_from_extra_usage() {
    let fake = Arc::new(
        local_misses()
            .reply(
                Method::Post,
                PARALLEL,
                json_reply(
                    200,
                    &json!({
                        "results": [],
                        "errors": [{"url": A, "error_type": "connect_error"}],
                        "usage": []
                    })
                    .to_string(),
                ),
            )
            .reply(Method::Post, DEEPSEEK, deepseek_page()),
    );
    let out = run(
        Web::new(fake),
        TestKeys(&["parallel", "deepseek"]),
        json!({"url": A, "via": "auto"}),
    )
    .unwrap();
    assert_eq!(out.data["via"], "deepseek");
    assert_eq!(out.usage.as_ref().unwrap().service, "deepseek");
    assert!(out.extra_usage.is_empty(), "{:?}", out.extra_usage);
}

#[test]
fn overridden_confirm_blocks_fallback_to_second_fetch_service() {
    use engine_web::engine_core::overrides::{Override, Overrides};
    use engine_web::engine_core::tool::Confirm;
    use std::collections::BTreeMap;

    let fake = Arc::new(
        local_misses()
            .reply(
                Method::Post,
                PARALLEL,
                json_reply(
                    200,
                    &json!({
                        "results": [],
                        "errors": [{"url": A, "error_type": "connect_error"}],
                        "usage": []
                    })
                    .to_string(),
                ),
            )
            .reply(Method::Post, DEEPSEEK, deepseek_page()),
    );
    let overrides: Overrides = BTreeMap::from([(
        "web_fetch".into(),
        Override {
            confirm: Some(Confirm::Always),
            ..Default::default()
        },
    )]);
    let kit = toolkit_with(Web::new(fake.clone()))
        .with_overrides(&overrides)
        .unwrap();
    let cancel = Cancel::new();
    let host = LocalHost { yes: true };
    let ctx = Ctx {
        keys: &TestKeys(&["parallel", "deepseek"]),
        ..host.ctx(&cancel)
    };
    let err = kit
        .call("web_fetch", &json!({"url": A, "via": "auto"}), &ctx)
        .unwrap_err();
    assert!(
        err.message.contains("改用 DeepSeek 需先确认费用"),
        "{}",
        err.message
    );
    assert!(
        fake.requests().iter().all(|r| r.url != DEEPSEEK),
        "覆盖了 confirm=always 后不得静默切到第二家付费取页服务"
    );
}

#[test]
fn the_agreed_cap_counts_real_usage_before_switching() {
    // Parallel 报价 0.001：两单位没取到正文，花了 0.002，不能再换；取到一页、只剩一页没取到，能换；
    // 出错、没说收没收费的按报价算
    let silent =
        r#"{"results":[],"errors":[{"url":"https://example.com/a","error_type":"timeout"}]}"#;
    let broken = r#"{"results":"malformed","usage":[{"count":2}]}"#;
    let unknown = r#"{"results":"malformed"}"#;
    let one = include_str!("fixtures/parallel-extract.json");
    for (args, status, reply, cap, switched) in [
        (json!({"url": A, "via": "auto"}), 200, broken, "0.002", 0),
        (json!({"urls": [A, B], "via": "auto"}), 200, one, "0.002", 1),
        (json!({"url": A, "via": "auto"}), 200, silent, "0.001", 0),
        (json!({"url": A, "via": "auto"}), 200, unknown, "0.001", 0),
        (json!({"url": A, "via": "auto"}), 200, unknown, "0.002", 1),
        (json!({"url": A, "via": "auto"}), 500, "{}", "0.001", 0),
        (json!({"url": A, "via": "auto"}), 500, "{}", "0.002", 1),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let fake = local_misses()
            .reply(Method::Post, PARALLEL, json_reply(status, reply))
            .reply(Method::Post, DEEPSEEK, deepseek_page());
        let fake = Arc::new(Metered(fake, false));
        let kit = toolkit_with(Web {
            ledger: Ledger::At(dir.path().to_owned()),
            ..Web::new(fake.clone())
        });
        let file = dir.path().join("ctx.json");
        let context =
            json!({"keys": {"parallel": "fake", "deepseek": "fake"}, "ledger": dir.path()});
        std::fs::write(&file, context.to_string()).unwrap();
        let args = args.to_string();
        let file = file.to_str().unwrap();
        let line = ["call", "web_fetch", &args, "--yes", "--max-usd", cap];
        let line = [&line[..], &["--json", "--context", file]].concat();
        let mut out = vec![];
        engine_web::engine_core::command::run_kit(&kit, &line, &mut out, &mut std::io::stderr());
        let sent = fake
            .0
            .requests()
            .iter()
            .filter(|r| r.url == DEEPSEEK)
            .count();
        assert_eq!(sent, switched, "{cap} {}", String::from_utf8_lossy(&out));
    }
}

#[test]
fn malformed_parallel_batch_is_billed_by_requested_pages_and_keeps_the_error() {
    let dir = tempfile::tempdir().unwrap();
    let fake = local_misses().reply(
        Method::Post,
        PARALLEL,
        json_reply(200, r#"{"results":"malformed"}"#),
    );
    let web = Web {
        ledger: Ledger::At(dir.path().into()),
        ..Web::new(Arc::new(Metered(fake, false)))
    };
    let book = web.book_for("parallel");
    let args = json!({"urls": [A, B], "via": "parallel"});
    let (used, text) = match run(web, TestKeys(&["parallel"]), args) {
        Ok(out) => (out.usage, out.data.to_string()),
        Err(error) => (error.usage.map(|usage| *usage), error.kind),
    };
    assert!(text.contains("service"), "{text}");
    let used = used.unwrap();
    assert_eq!((used.units, used.estimated), (2.0, true));
    let entries = book.entries(UNIX_EPOCH);
    assert_eq!(entries.len(), 1);
    assert_eq!((entries[0].units, entries[0].estimated), (2.0, true));
}

#[test]
fn the_second_service_is_held_while_it_runs() {
    struct Watch(Fake, Ledger, Mutex<Vec<f64>>);
    impl Transport for Watch {
        fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, Error> {
            self.0.resolve(host, port)
        }

        fn send(&self, req: &Request, cancel: &Cancel) -> Result<Response, Error> {
            if req.method == Method::Post {
                let held = |service| self.1.book("web", service).held(SystemTime::now());
                self.2
                    .lock()
                    .unwrap()
                    .extend(["parallel", "deepseek"].map(held));
            }
            self.0.send(req, cancel)
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::At(dir.path().into());
    let fake = local_misses()
        .reply(Method::Post, PARALLEL, parallel_error())
        .reply(Method::Post, DEEPSEEK, deepseek_page());
    let watch = Arc::new(Watch(fake, ledger.clone(), Mutex::default()));
    let web = Web {
        ledger: ledger.clone(),
        ..Web::new(watch.clone())
    };
    let keys = TestKeys(&["parallel", "deepseek"]);
    let out = run(web, keys, json!({"url": A, "via": "auto"})).unwrap();
    assert_eq!(out.data["via"], "deepseek");
    // 首选那家只占报价那一笔，换过去的那家也占着；用完都划掉
    assert_eq!(*watch.2.lock().unwrap(), [0.001, 0.0, 0.001, 0.00075]);
    for service in ["parallel", "deepseek"] {
        assert_eq!(ledger.book("web", service).held(SystemTime::now()), 0.0);
    }
}

/// 429、5xx 会重试：写明马上重试，测试不等。
fn now(status: u16) -> Response {
    json_reply(status, "{}").header("retry-after", "0")
}

const CUT: &str = r#"{"results":[{"url":"https://www.rust-l"#;

#[test]
fn every_failure_of_a_paid_service_moves_on_and_is_billed_as_designed() {
    let empty = json!({"results": [], "failed_results": [], "errors": [], "usage": []}).to_string();
    // 每家：这样失败 → 请求几次、记账几笔（多少钱、是不是估算）、说明里写什么
    let failures = |service: &str| {
        let price = match service {
            "tavily" => 0.008,
            "parallel" => 0.001,
            _ => 0.00075,
        };
        let empty = match service {
            // Tavily 没说点数按报价估；另两家没取到不收费
            "tavily" => (
                Ok(json_reply(200, &empty)),
                1,
                Some((price, true)),
                "没取到",
            ),
            "parallel" => (Ok(json_reply(200, &empty)), 1, None, "没取到"),
            _ => (
                Ok(json_reply(200, r#"{"title":"T","content":" "}"#)),
                1,
                None,
                "没取到",
            ),
        };
        vec![
            (Err(Error::Timeout), 1, None, "超时"),
            (Err(Error::Network), 1, None, "连不上"),
            (Ok(now(401)), 1, None, "密钥"),
            (Ok(now(400)), 1, None, "参数"),
            (Ok(now(429)), 4, None, "限流"),
            (Ok(now(500)), 4, None, "出错"),
            (Ok(now(503)), 4, None, "出错"),
            (Ok(json_reply(200, CUT)), 1, Some((price, true)), "残缺"),
            empty,
        ]
    };
    for (service, endpoint) in [
        ("tavily", TAVILY),
        ("parallel", PARALLEL),
        ("deepseek", DEEPSEEK),
    ] {
        for (failure, requests, billed, said) in failures(service) {
            let dir = tempfile::tempdir().unwrap();
            let fake = match failure {
                Ok(response) => local_misses().reply(Method::Post, endpoint, response),
                Err(error) => local_misses().fail(Method::Post, endpoint, error),
            };
            // Parallel 后面还有 DeepSeek；Tavily、DeepSeek 后面只有 App
            let (keys, next) = match service {
                "tavily" => (TestKeys(&["tavily", "parallel", "deepseek"]), "app"),
                "parallel" => (TestKeys(&["parallel", "deepseek"]), "deepseek"),
                _ => (TestKeys(&["deepseek"]), "app"),
            };
            let fake = if next == "deepseek" {
                fake.reply(Method::Post, DEEPSEEK, deepseek_page())
            } else {
                fake
            };
            let transport = Arc::new(Metered(fake, false));
            let web = Web {
                ledger: Ledger::At(dir.path().into()),
                fallback: Some(Arc::new(AppFallback(true))),
                ..Web::new(transport.clone())
            };
            let book = web.book_for(service);
            let case = format!("{service}：{said}（{requests} 次）");
            let out = run(web, keys, json!({"url": A, "via": "auto"})).unwrap();
            assert_eq!(out.data["via"], next, "{case}");
            let sent = transport.0.requests();
            assert_eq!(
                sent.iter().filter(|r| r.url == endpoint).count(),
                requests,
                "{case}"
            );
            let posts = |url| sent.iter().filter(|r| r.url == url).count();
            if service == "tavily" {
                assert_eq!((posts(PARALLEL), posts(DEEPSEEK)), (0, 0), "{case}");
            }
            if next == "app" {
                let why = out.data["fallback_from"].as_str().unwrap();
                assert!(why.starts_with("网站回了 HTTP 403。"), "{case}：{why}");
                assert!(why.contains(said), "{case}：{why}");
            }
            let entries = book.entries(UNIX_EPOCH);
            let booked: Vec<_> = entries.iter().map(|e| (e.usd, e.estimated)).collect();
            assert_eq!(booked, Vec::from_iter(billed), "{case}");
            // 结果里报的和账本一致
            let reported: Vec<_> = out
                .usage
                .iter()
                .chain(&out.extra_usage)
                .filter(|u| u.service == service && u.usd > 0.0)
                .map(|u| (u.usd, u.estimated))
                .collect();
            assert_eq!(reported, booked, "{case}");
        }
    }
}

#[test]
fn local_outcomes_decide_whether_the_paid_chain_starts() {
    let robots = "https://www.rust-lang.org/robots.txt";
    let page = |status, kind: &str, body: &str| Response::with(status, kind, body.to_owned());
    for (local, starts) in [
        (Ok(Response::new(401)), true),
        (Ok(Response::new(403)), true),
        (Ok(Response::new(429)), true),
        (Err(Error::Timeout), true),
        (Err(Error::Network), true),
        (
            Ok(page(200, "text/html", "<html><body></body></html>")),
            true,
        ),
        (
            Ok(page(
                200,
                "text/html",
                include_str!("fixtures/html/bot-check.html"),
            )),
            true,
        ),
        // 页面没了、网站自己坏了、网址不对、原件太大：换一家也一样
        (Ok(Response::new(404)), false),
        (Ok(Response::new(500)), false),
        (Err(Error::UnknownHost), false),
        (
            Ok(Response::new(302).header("location", "https://other.example/")),
            false,
        ),
        (
            Ok(page(200, "application/pdf", "%PDF-1.7").header("content-length", "99999999")),
            false,
        ),
        (
            Ok(page(
                200,
                "text/html",
                "<article><h1>Rust</h1><p>A language empowering everyone.</p></article>",
            )),
            false,
        ),
    ] {
        let fake = Fake::new().reply(Method::Post, DEEPSEEK, deepseek_page());
        let case = format!("{local:?}").chars().take(60).collect::<String>();
        let fake = Arc::new(match local {
            Ok(response) => fake.reply(Method::Get, A, response),
            Err(error) => fake.fail(Method::Get, A, error),
        });
        let _ = run(
            Web::new(fake.clone()),
            TestKeys(&["deepseek"]),
            json!({"url": A, "via": "auto"}),
        );
        let posted = fake.requests().iter().any(|r| r.url == DEEPSEEK);
        assert_eq!(posted, starts, "{case}");
    }
    // robots.txt 明写不让的停下，暂时取不到的可以换
    for (reply, starts) in [
        (page(200, "text/plain", "User-agent: *\nDisallow: /"), false),
        (Response::new(503), true),
    ] {
        let fake = Arc::new(Fake::new().reply(Method::Get, robots, reply).reply(
            Method::Post,
            DEEPSEEK,
            deepseek_page(),
        ));
        let _ = run(
            Web::new(fake.clone()),
            TestKeys(&["deepseek"]),
            json!({"url": A, "via": "auto"}),
        );
        let sent = fake.requests();
        assert_eq!(sent.iter().any(|r| r.url == DEEPSEEK), starts);
        assert!(sent.iter().all(|r| r.url != A), "页面本身没去取");
    }
}

#[test]
fn a_render_that_works_saves_the_paid_request() {
    let shell = include_str!("fixtures/html/spa-shell.html");
    let article = "<article><h1>Dashboard</h1><p>Rendered text that is long enough to read as an article.</p></article>";
    for (rendered, via) in [(true, "local"), (false, "deepseek")] {
        let fake =
            Fake::new()
                .page(A, "text/html", shell)
                .reply(Method::Post, DEEPSEEK, deepseek_page());
        let fake = Arc::new(if rendered {
            fake.rendered(A, article)
        } else {
            fake.render_fails(
                A,
                Error::RenderFailed {
                    why: "超时了。".into(),
                },
            )
        });
        let mut web = Web::new(fake.clone());
        web.fetch.renderer = Some(fake.clone());
        let out = run(
            web,
            TestKeys(&["deepseek"]),
            json!({"url": A, "via": "auto"}),
        )
        .unwrap();
        assert_eq!(out.data["via"], via);
        assert_eq!(fake.renders(), [A]);
        assert_eq!(fake.requests().iter().any(|r| r.url == DEEPSEEK), !rendered);
    }
}
