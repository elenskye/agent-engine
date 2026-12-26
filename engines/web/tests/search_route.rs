//! 新搜索的选路、翻参数、重试和实际用量。
#![cfg(feature = "fake")]

use engine_web::engine_core::{
    Cancel,
    call::{Ctx, Keys, LocalHost, Prices, Usage, Zeroizing},
    spend::Ledger,
};
use engine_web::tools::{Web, toolkit_with};
use engine_web::transport::{Method, Request, Response, Transport};
use engine_web::{Error, Fake, SeenUrls};
use serde_json::{Value, json};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

const PARALLEL: &str = "https://api.parallel.ai/v1/search";
const DEEPSEEK: &str = "https://api.deepseek.com/v1/tools/search";
const QIANFAN: &str = "https://qianfan.baidubce.com/v2/ai_search/web_search";
const ALL: TestKeys = TestKeys(&["parallel", "deepseek", "qianfan"]);

struct TestKeys(&'static [&'static str]);

impl Keys for TestKeys {
    fn get(&self, name: &str) -> Option<Zeroizing<String>> {
        self.contains(name)
            .then(|| Zeroizing::new(format!("{name}-test")))
    }

    fn contains(&self, name: &str) -> bool {
        self.0.contains(&name)
    }
}

fn reply(body: Value) -> Response {
    Response::with(200, "application/json", body.to_string())
}

fn web(fake: Arc<Fake>) -> Web {
    Web {
        ledger: Ledger::Off,
        ..Web::new(fake)
    }
}

#[test]
fn routes_by_language_and_key_names_and_quotes_each_rate() {
    let fake = Arc::new(Fake::new());
    let kit = toolkit_with(web(fake.clone()));
    let cancel = Cancel::new();
    let host = LocalHost::default();
    for (q, source, depth, count, keys, service, unit, units, usd) in [
        (
            "轨道交通",
            "auto",
            "fast",
            10,
            &ALL,
            "deepseek",
            "request",
            1.0,
            0.00075,
        ),
        (
            "轨道交通",
            "auto",
            "fast",
            10,
            &TestKeys(&["qianfan", "parallel"]),
            "qianfan",
            "request",
            1.0,
            0.005,
        ),
        (
            "轨道交通",
            "auto",
            "fast",
            12,
            &TestKeys(&["parallel"]),
            "parallel",
            "search_fast",
            3.0,
            0.003,
        ),
        (
            "軌道の交通",
            "auto",
            "fast",
            10,
            &ALL,
            "parallel",
            "search_fast",
            1.0,
            0.001,
        ),
        (
            "交通ｶﾀｶﾅ",
            "auto",
            "fast",
            10,
            &ALL,
            "parallel",
            "search_fast",
            1.0,
            0.001,
        ),
        (
            "𠀀站", "auto", "fast", 10, &ALL, "deepseek", "request", 1.0, 0.00075,
        ),
        (
            "metro 中",
            "auto",
            "basic",
            12,
            &TestKeys(&["deepseek"]),
            "parallel",
            "search",
            1.4,
            0.007,
        ),
        (
            "metro", "auto", "advanced", 20, &ALL, "parallel", "search", 3.0, 0.015,
        ),
        (
            "metro", "deepseek", "fast", 10, &ALL, "deepseek", "request", 1.0, 0.00075,
        ),
        (
            "metro", "qianfan", "fast", 10, &ALL, "qianfan", "request", 1.0, 0.005,
        ),
        (
            "轨道交通",
            "parallel",
            "basic",
            8,
            &ALL,
            "parallel",
            "search",
            1.0,
            0.005,
        ),
    ] {
        let ctx = Ctx {
            keys,
            ..host.ctx(&cancel)
        };
        let prepared = kit
            .prepare(
                "web_search",
                &json!({
                    "query":q, "source":source, "depth":depth, "max_results":count
                }),
                &ctx,
            )
            .unwrap();
        let quote = prepared.quote().unwrap();
        assert_eq!(
            (quote.service.as_str(), quote.unit.as_str(), quote.units),
            (service, unit, units)
        );
        assert!((quote.usd - usd).abs() < 1e-12);
        assert!(!prepared.needs_confirm());
    }

    for keys in [&TestKeys(&[]), &TestKeys(&["deepseek", "qianfan"])] {
        let ctx = Ctx {
            keys,
            ..host.ctx(&cancel)
        };
        let error = kit
            .call("web_search", &json!({"query":"metro"}), &ctx)
            .unwrap_err();
        assert_eq!(error.kind, "auth");
        assert!(error.hint.contains("keys.parallel") && error.hint.contains("keys.qianfan"));
    }
    let ctx = Ctx {
        keys: &ALL,
        ..host.ctx(&cancel)
    };
    for args in [
        json!({"query":"  "}),
        json!({"query":"字".repeat(201)}),
        json!({"query":"metro","objective":"a".repeat(501)}),
        json!({"query":"轨道交通","domains":["x".repeat(128)]}),
    ] {
        assert_eq!(
            kit.call("web_search", &args, &ctx).unwrap_err().kind,
            "bad_args"
        );
    }
    assert!(fake.requests().is_empty());
}

#[test]
fn translates_parallel_filters_and_deduplicates_only_fragments() {
    let excerpt = "长".repeat(310);
    let fake = Arc::new(Fake::new().reply(Method::Post, PARALLEL, reply(json!({
        "search_id":"test-parallel",
        "warnings":null,
        "results":[
            {"title":" Metro\r\n opening ", "url":"https://a.example/story?key=1#first", "publish_date":"2026-11-20", "excerpts":[&excerpt, "Second excerpt."]},
            {"title":"Same", "url":"https://a.example/story?key=1#second","publish_date":null},
            {"title":"Another", "url":"https://a.example/story?key=2","publish_date":null}
        ],
        "usage":[{"name":"sku_search","count":1}]
    }))));
    let seen = Arc::new(SeenUrls::new());
    let kit = toolkit_with(Web {
        seen: Some(seen.clone()),
        ..web(fake.clone())
    });
    let host = LocalHost::default();
    let cancel = Cancel::new();
    let ctx = Ctx {
        keys: &ALL,
        ..host.ctx(&cancel)
    };
    let out = kit
        .call(
            "web_search",
            &json!({
                "query":"metro", "objective":"opening date", "depth":"advanced", "max_results":12,
                "recency":"month", "domains":["a.example"], "exclude_domains":["spam.example"]
            }),
            &ctx,
        )
        .unwrap();
    let request = &fake.requests()[0];
    assert_eq!(request.header("x-api-key"), Some("parallel-test"));
    assert_eq!(request.header("authorization"), None);
    let body = request.json();
    assert_eq!(body["search_queries"], json!(["metro"]));
    assert_eq!(body["objective"], "opening date");
    assert_eq!(body["mode"], "advanced");
    assert_eq!(body["advanced_settings"]["max_results"], 12);
    let policy = &body["advanced_settings"]["source_policy"];
    assert_eq!(policy["include_domains"], json!(["a.example"]));
    assert_eq!(policy["exclude_domains"], json!(["spam.example"]));
    assert_eq!(policy["after_date"].as_str().unwrap().len(), 10);
    let results = out.data["results"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["title"], "Metro opening");
    assert_eq!(results[0]["url"], "https://a.example/story?key=1");
    assert_eq!(results[0]["published"], "2026-11-20");
    assert_eq!(
        results[0]["content"],
        format!("{excerpt}\n\nSecond excerpt.")
    );
    assert_eq!(out.text.matches('长').count(), 300);
    assert!(!out.text.contains("Second excerpt."));
    assert_eq!(out.data["request_id"], "test-parallel");
    assert!(seen.contains("https://a.example/story?key=1"));
    assert!(seen.contains("https://a.example/story?key=2"));
    let usage = out.usage.unwrap();
    assert_eq!(
        (usage.units, usage.usd, usage.estimated),
        (1.0, 0.005, false)
    );
}

#[test]
fn translates_and_truncates_deepseek_and_qianfan() {
    let fake = Arc::new(Fake::new()
        .reply(Method::Post, DEEPSEEK, reply(json!({"results":[{
            "title":" 搜索\n结果 ", "url":"https://d.example/article",
            "date":"2026-12-01T22:10:20Z","summary":" ", "snippet":"短摘录",
            "site_name":"示例网","rerank_score":2.6,"authority":3
        }]})))
        .reply(Method::Post, QIANFAN, reply(json!({"request_id":"qf-id","references":[{
            "title":"还是搜索结果","url":"https://q.example/article","date":"2026-11-02 13:14:15",
            "content":null,"snippet":"网页摘要","website":"千帆示例网","rerank_score":1
        }]}))));
    let kit = toolkit_with(web(fake.clone()));
    let host = LocalHost::default();
    let cancel = Cancel::new();
    let ctx = Ctx {
        keys: &ALL,
        ..host.ctx(&cancel)
    };
    let mut args = json!({
        "query": format!("a{}","词".repeat(150)), "objective":"句".repeat(170),
        "recency":"day","domains":["d.example","q.example"],"exclude_domains":["x.example","y.example"],
        "max_results":5,"source":"deepseek"
    });
    let out = kit.call("web_search", &args, &ctx).unwrap();
    assert!(out.text.starts_with("DeepSeek 查询已截短"));
    let hit = &out.data["results"][0];
    assert_eq!(
        (
            &hit["title"],
            &hit["published"],
            &hit["content"],
            &hit["site"],
            &hit["score"]
        ),
        (
            &json!("搜索 结果"),
            &json!("2026-12-01"),
            &json!("短摘录"),
            &json!("示例网"),
            &json!(2.6)
        )
    );
    args["source"] = json!("qianfan");
    let out = kit.call("web_search", &args, &ctx).unwrap();
    assert!(out.text.starts_with("千帆查询已截短"));
    let hit = &out.data["results"][0];
    assert_eq!(
        (
            &hit["published"],
            &hit["content"],
            &hit["site"],
            &hit["score"]
        ),
        (
            &json!("2026-11-02"),
            &json!("网页摘要"),
            &json!("千帆示例网"),
            &json!(1.0)
        )
    );
    assert_eq!(out.data["request_id"], "qf-id");
    args["recency"] = json!("year");
    kit.call("web_search", &args, &ctx).unwrap();

    let requests = fake.requests();
    assert_eq!(
        requests[0].header("authorization"),
        Some("Bearer deepseek-test")
    );
    let body = requests[0].json();
    let q = body["query"].as_str().unwrap();
    assert_eq!(q.chars().count(), 128);
    assert!(q.starts_with("a词") && q.contains(" after:"));
    assert!(q.ends_with(" (site:d.example OR site:q.example) -site:x.example -site:y.example"));
    assert_eq!(body["count"], 5);
    assert_eq!(body["ori_question"].as_str().unwrap().chars().count(), 128);
    assert_eq!(
        requests[1].header("authorization"),
        Some("Bearer qianfan-test")
    );
    let body = requests[1].json();
    assert_eq!(
        body["messages"],
        json!([{"role":"user","content":format!("a{}", "词".repeat(23))}])
    );
    assert_eq!(body["search_source"], "baidu_search_v2");
    assert_eq!(
        body["resource_type_filter"],
        json!([{"type":"web","top_k":5}])
    );
    assert_eq!(
        body["search_filter"]["range"]["page_time"],
        json!({"gte":"now-1d/d","lte":"now/d"})
    );
    assert_eq!(
        body["search_filter"]["match"]["site"],
        json!(["d.example", "q.example"])
    );
    assert_eq!(body["block_websites"], json!(["x.example", "y.example"]));
    assert!(body.get("search_recency_filter").is_none());
    assert_eq!(requests[2].json()["search_recency_filter"], "year");
    assert!(requests[2].json()["search_filter"].get("range").is_none());
}

#[test]
fn falls_back_only_for_auto_deepseek_and_preserves_the_original_error() {
    let host = LocalHost::default();
    let cancel = Cancel::new();
    let ctx = Ctx {
        keys: &ALL,
        ..host.ctx(&cancel)
    };
    for (status, value, expected) in [
        (200, json!({"results":[]}), "没有搜到"),
        (401, json!({"error":{"message":"very-secret"}}), "密钥"),
    ] {
        let fake = Arc::new(Fake::new().with_search_examples().reply(
            Method::Post,
            DEEPSEEK,
            Response::with(status, "application/json", value.to_string()),
        ));
        let kit = toolkit_with(web(fake.clone()));
        let out = kit
            .call("web_search", &json!({"query":"地铁交通"}), &ctx)
            .unwrap();
        assert_eq!(out.data["source"], "qianfan");
        assert!(
            out.data["fallback_from"]
                .as_str()
                .unwrap()
                .contains(expected)
        );
        assert!(!out.text.contains("very-secret"));
        let usage = out.usage.unwrap();
        assert_eq!(
            (
                usage.service.as_str(),
                usage.unit.as_str(),
                usage.usd,
                usage.estimated
            ),
            ("qianfan", "request", 0.005, true)
        );
        assert_eq!(
            fake.requests()
                .iter()
                .map(|r| r.url.as_str())
                .collect::<Vec<_>>(),
            [DEEPSEEK, QIANFAN]
        );
    }

    let fake = Arc::new(
        Fake::new()
            .reply(Method::Post, DEEPSEEK, Response::new(402))
            .reply(
                Method::Post,
                QIANFAN,
                reply(json!({"code":216003,"message":"very-secret"})),
            ),
    );
    let kit = toolkit_with(web(fake.clone()));
    let err = kit
        .call("web_search", &json!({"query":"地铁交通"}), &ctx)
        .unwrap_err();
    assert_eq!(err.kind, "quota");
    assert!(err.hint.contains("千帆") && err.hint.contains("密钥"));
    assert!(!err.hint.contains("very-secret"));
    assert_eq!(fake.requests().len(), 2);
    let err = kit
        .call(
            "web_search",
            &json!({"query":"地铁交通","source":"deepseek"}),
            &ctx,
        )
        .unwrap_err();
    assert_eq!(err.kind, "quota");
    assert_eq!(fake.requests().len(), 3);

    let fake = Arc::new(Fake::new().reply(Method::Post, DEEPSEEK, Response::new(400)));
    let kit = toolkit_with(web(fake.clone()));
    let err = kit
        .call("web_search", &json!({"query":"地铁交通"}), &ctx)
        .unwrap_err();
    assert_eq!(err.kind, "bad_args");
    assert_eq!(fake.requests().len(), 1);
}

#[test]
fn fallback_checks_qianfan_ledger_and_price_before_sending() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::new().with_search_examples());
    let web = Web {
        ledger: Ledger::At(dir.path().to_owned()),
        ..web(fake.clone())
    };
    web.book_for("qianfan")
        .record_usage(
            "other-app",
            &Usage {
                service: "qianfan".into(),
                unit: "request".into(),
                units: 3999.0,
                usd: 19.999,
                estimated: true,
            },
        )
        .unwrap();
    let kit = toolkit_with(web);
    let host = LocalHost { yes: true };
    let cancel = Cancel::new();
    let ctx = Ctx {
        keys: &ALL,
        ..host.ctx(&cancel)
    };
    let args = json!({"query":"地铁冷门"});
    let out = kit.call("web_search", &args, &ctx).unwrap();
    assert_eq!(out.data["source"], "deepseek");
    assert!(out.data["results"].as_array().unwrap().is_empty());
    assert!(out.text.contains("千帆需先确认费用"));
    assert_eq!(fake.requests().len(), 1);
    let mut prices = Prices::new();
    prices.set("qianfan", "request", 0.0005);
    let out = kit
        .call(
            "web_search",
            &args,
            &Ctx {
                prices: &prices,
                ..ctx
            },
        )
        .unwrap();
    assert_eq!(out.data["source"], "qianfan");
    assert_eq!(out.usage.unwrap().usd, 0.0005);
    assert_eq!(fake.requests().len(), 3);
}

#[test]
fn maps_http_and_qianfan_body_errors_and_limits_retries() {
    let host = LocalHost::default();
    let cancel = Cancel::new();
    let ctx = Ctx {
        keys: &ALL,
        ..host.ctx(&cancel)
    };
    for (source, url, status, body, kind, calls) in [
        (
            "parallel",
            PARALLEL,
            401,
            json!({"error":{"message":"secret"}}),
            "auth",
            1,
        ),
        ("parallel", PARALLEL, 403, json!({}), "quota", 1),
        ("parallel", PARALLEL, 422, json!({}), "bad_args", 1),
        ("parallel", PARALLEL, 529, json!({}), "service", 4),
        (
            "deepseek",
            DEEPSEEK,
            401,
            json!({"error":{"message":"secret"}}),
            "auth",
            1,
        ),
        ("deepseek", DEEPSEEK, 402, json!({}), "quota", 1),
        ("deepseek", DEEPSEEK, 400, json!({}), "bad_args", 1),
        ("deepseek", DEEPSEEK, 408, json!({}), "service", 4),
        ("deepseek", DEEPSEEK, 429, json!({}), "rate_limited", 4),
        (
            "qianfan",
            QIANFAN,
            200,
            json!({"code":"BILLING_INSUFFICIENT_BALANCE"}),
            "quota",
            1,
        ),
        (
            "qianfan",
            QIANFAN,
            429,
            json!({"code":"QUOTA_USER_DAILY_FREE"}),
            "quota",
            1,
        ),
        (
            "qianfan",
            QIANFAN,
            200,
            json!({"code":"216003","message":"secret"}),
            "auth",
            1,
        ),
        (
            "qianfan",
            QIANFAN,
            200,
            json!({"code":"InvalidArgument"}),
            "bad_args",
            1,
        ),
        (
            "qianfan",
            QIANFAN,
            200,
            json!({"code":"RATE_LIMIT_SEARCH_QPS"}),
            "rate_limited",
            4,
        ),
        (
            "qianfan",
            QIANFAN,
            200,
            json!({"code":"InternalError"}),
            "service",
            4,
        ),
    ] {
        let response =
            Response::with(status, "application/json", body.to_string()).header("Retry-After", "0");
        let fake = Arc::new(Fake::new().reply(Method::Post, url, response));
        let kit = toolkit_with(web(fake.clone()));
        let err = kit
            .call(
                "web_search",
                &json!({"query":"地铁交通","source":source}),
                &ctx,
            )
            .unwrap_err();
        assert_eq!(err.kind, kind, "{source} HTTP {status} {body}");
        assert!(!err.message.contains("secret") && !err.hint.contains("secret"));
        assert_eq!(
            fake.requests().len(),
            calls,
            "{source} HTTP {status} {body}"
        );
    }
    let fake = Arc::new(
        Fake::new()
            .reply(
                Method::Post,
                PARALLEL,
                Response::new(429).header("retry-after", "0"),
            )
            .reply(
                Method::Post,
                PARALLEL,
                reply(json!({"results":[],"usage":[{"name":"sku_search","count":1}]})),
            ),
    );
    let kit = toolkit_with(web(fake.clone()));
    kit.call("web_search", &json!({"query":"metro"}), &ctx)
        .unwrap();
    assert_eq!(fake.requests().len(), 2);

    let fake = Arc::new(Fake::new().reply(
        Method::Post,
        PARALLEL,
        Response::new(503).header("retry-after", "30"),
    ));
    let kit = toolkit_with(web(fake.clone()));
    let stop = cancel.clone();
    let requests = fake.clone();
    let worker = std::thread::spawn(move || {
        while requests.requests().is_empty() {
            std::thread::yield_now();
        }
        stop.cancel();
    });
    let err = kit
        .call("web_search", &json!({"query":"metro"}), &ctx)
        .unwrap_err();
    worker.join().unwrap();
    assert_eq!(err.kind, "cancelled");
    assert_eq!(fake.requests().len(), 1);
}

struct Billable(Fake);

impl Transport for Billable {
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, Error> {
        self.0.resolve(host, port)
    }

    fn send(&self, req: &Request, cancel: &Cancel) -> Result<Response, Error> {
        self.0.send(req, cancel)
    }
}

#[test]
fn records_only_actual_service_usage_and_marks_estimates() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::new().with_search_examples());
    let mut web = Web {
        ledger: Ledger::At(dir.path().to_owned()),
        app: "test-app".into(),
        ..web(fake)
    };
    let host = LocalHost::default();
    let cancel = Cancel::new();
    let mut prices = Prices::default();
    prices.set("parallel", "search_fast", 0.002);
    let ctx = Ctx {
        keys: &ALL,
        prices: &prices,
        ..host.ctx(&cancel)
    };
    let query = json!({"query":"地铁冷门"});
    toolkit_with(web.clone())
        .call("web_search", &query, &ctx)
        .unwrap();
    for service in ["parallel", "deepseek", "qianfan"] {
        assert!(web.book_for(service).entries(UNIX_EPOCH).is_empty());
    }

    web.transport = Arc::new(Billable(Fake::new().with_search_examples()
        .reply(Method::Post, PARALLEL, reply(json!({
            "results":[], "usage":[{"name":"sku_search","count":1}]
        })))
        .reply(Method::Post, PARALLEL, reply(json!({
            "results":[], "usage":[{"name":"other_sku","count":2},{"name":"sku_search","count":1}]
        })))));
    let kit = toolkit_with(web.clone());
    for (args, service, amount, estimated) in [
        (json!({"query":"metro"}), "parallel", 0.002, false),
        (
            json!({"query":"metro","max_results":12}),
            "parallel",
            0.006,
            true,
        ),
        (json!({"query":"地铁交通"}), "deepseek", 0.00075, false),
        (query, "qianfan", 0.005, true),
    ] {
        let out = kit.call("web_search", &args, &ctx).unwrap();
        let usage = out.usage.unwrap();
        assert_eq!(usage.service, service);
        assert_eq!(usage.estimated, estimated);
        assert!((usage.usd - amount).abs() < 1e-12);
        let last = web.book_for(service).entries(UNIX_EPOCH).pop().unwrap();
        assert_eq!(last.app, "test-app");
        assert_eq!(last.usd, usage.usd);
        assert_eq!(last.estimated, estimated);
    }
    assert_eq!(web.book_for("parallel").entries(UNIX_EPOCH).len(), 2);
    assert_eq!(web.book_for("deepseek").entries(UNIX_EPOCH).len(), 1);
    assert_eq!(web.book_for("qianfan").entries(UNIX_EPOCH).len(), 1);
    assert!(web.book().entries(UNIX_EPOCH).is_empty());
}

#[test]
fn parse_failure_still_records_parallel_and_qianfan_usage() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Billable(
        Fake::new()
            .reply(
                Method::Post,
                PARALLEL,
                reply(json!({"usage": [{"name": "sku_search", "count": 1}], "results": null})),
            )
            .reply(
                Method::Post,
                QIANFAN,
                reply(json!({"request_id": "qf-1", "references": "malformed"})),
            ),
    );
    let web = Web {
        ledger: Ledger::At(dir.path().to_owned()),
        app: "test-app".into(),
        ..Web::new(Arc::new(fake))
    };
    let kit = toolkit_with(web.clone());
    let host = LocalHost::default();
    let cancel = Cancel::new();
    let ctx = Ctx {
        keys: &ALL,
        ..host.ctx(&cancel)
    };

    let err = kit
        .call("web_search", &json!({"query": "metro"}), &ctx)
        .unwrap_err();
    assert_eq!(err.kind, "service");
    let usage = err.usage.unwrap();
    assert_eq!(
        (&*usage.service, usage.units, usage.usd, usage.estimated),
        ("parallel", 1.0, 0.001, false)
    );
    assert_eq!(web.book_for("parallel").entries(UNIX_EPOCH).len(), 1);

    let err = kit
        .call(
            "web_search",
            &json!({"query": "轨道交通", "source": "qianfan"}),
            &ctx,
        )
        .unwrap_err();
    assert_eq!(err.kind, "service");
    let usage = err.usage.unwrap();
    assert_eq!(
        (&*usage.service, usage.units, usage.usd, usage.estimated),
        ("qianfan", 1.0, 0.005, true)
    );
    assert_eq!(web.book_for("qianfan").entries(UNIX_EPOCH).len(), 1);
}

#[test]
fn chinese_auto_without_keys_reports_chinese_candidates_and_skips_blank_keys() {
    struct BlankDeepSeek;
    impl Keys for BlankDeepSeek {
        fn get(&self, name: &str) -> Option<Zeroizing<String>> {
            match name {
                "deepseek" => Some(Zeroizing::new("   ".into())),
                "parallel" => Some(Zeroizing::new("parallel-test".into())),
                _ => None,
            }
        }
    }

    let fake = Arc::new(Fake::new());
    let kit = toolkit_with(web(fake));
    let host = LocalHost::default();
    let cancel = Cancel::new();
    let empty_ctx = Ctx {
        keys: &TestKeys(&[]),
        ..host.ctx(&cancel)
    };
    let err = kit
        .prepare("web_search", &json!({"query": "轨道交通"}), &empty_ctx)
        .unwrap_err();
    assert_eq!(err.kind, "auth");
    assert!(
        err.message.contains("deepseek")
            && err.message.contains("qianfan")
            && err.message.contains("parallel"),
        "{}",
        err.message
    );

    let blank_ctx = Ctx {
        keys: &BlankDeepSeek,
        ..host.ctx(&cancel)
    };
    let prepared = kit
        .prepare("web_search", &json!({"query": "轨道交通"}), &blank_ctx)
        .unwrap();
    assert_eq!(prepared.quote().unwrap().service, "parallel");
}

#[test]
fn overridden_confirm_blocks_qianfan_fallback() {
    use engine_web::engine_core::overrides::{Override, Overrides};
    use engine_web::engine_core::tool::Confirm;
    use std::collections::BTreeMap;

    let fake = Arc::new(
        Fake::new()
            .reply(Method::Post, DEEPSEEK, reply(json!({"results": []})))
            .reply(
                Method::Post,
                QIANFAN,
                reply(json!({
                    "request_id": "qf-blocked",
                    "references": [{"title": "千帆", "url": "https://qf.example/1", "content": "不应触发"}]
                })),
            ),
    );
    let overrides: Overrides = BTreeMap::from([(
        "web_search".into(),
        Override {
            confirm: Some(Confirm::AboveUsd { usd: 0.002 }),
            ..Default::default()
        },
    )]);
    let kit = toolkit_with(web(fake.clone()))
        .with_overrides(&overrides)
        .unwrap();
    let host = LocalHost::default();
    let cancel = Cancel::new();
    let ctx = Ctx {
        keys: &ALL,
        ..host.ctx(&cancel)
    };
    let out = kit
        .call("web_search", &json!({"query": "轨道交通"}), &ctx)
        .unwrap();
    assert_eq!(out.data["source"], "deepseek");
    assert!(out.text.contains("改用千帆需先确认费用"), "{}", out.text);
    assert!(out.text.contains("0.002"), "{}", out.text);
    assert!(
        fake.requests().iter().all(|r| r.url != QIANFAN),
        "超过覆盖的 above_usd 门槛时不得自动切到千帆"
    );
}

#[test]
fn the_agreed_cap_counts_what_was_really_spent_before_a_switch() {
    use engine_web::{
        Fake,
        engine_core::command,
        engine_core::spend::Ledger,
        tools::{Web, toolkit_with},
    };
    let fake = std::sync::Arc::new(Fake::new().with_search_examples());
    let kit = toolkit_with(Web {
        ledger: Ledger::Off,
        ..Web::new(fake.clone())
    });
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("context.json");
    std::fs::write(
        &path,
        r#"{"keys":{"deepseek":"mock","qianfan":"mock"},"ledger":"off"}"#,
    )
    .unwrap();
    let mut args = vec![
        "call",
        "web_search",
        r#"{"query":"地铁冷门"}"#,
        "--context",
        path.to_str().unwrap(),
        "--json",
        "--quote-only",
    ];
    let mut output = vec![];
    assert_eq!(
        command::run_kit(&kit, &args, &mut output, &mut std::io::stderr()),
        0
    );
    let q: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(q["quote"]["usd"], 0.00075);
    assert!(fake.requests().is_empty());
    args.pop();
    args.extend(["--yes", "--max-usd", "0.00075"]);
    // DeepSeek 没搜到、没花钱：0.005 正好够千帆一次
    for (cap, requests) in [("0.00075", 1), ("0.005", 3)] {
        *args.last_mut().unwrap() = cap;
        output.clear();
        let code = command::run_kit(&kit, &args, &mut output, &mut std::io::stderr());
        let text = String::from_utf8_lossy(&output);
        assert_eq!(fake.requests().len(), requests, "exit={code}, {text}");
    }
}

#[test]
fn two_searches_switching_at_once_cannot_both_pass_the_day_limit() {
    // 第一次搜索正等千帆回复时，再来一次：第一次占着的要算进去
    struct Nested(Fake, Ledger, Mutex<Option<String>>);
    impl Transport for Nested {
        fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, Error> {
            self.0.resolve(host, port)
        }

        fn send(&self, req: &Request, cancel: &Cancel) -> Result<Response, Error> {
            if req.url == QIANFAN {
                let second = search(Arc::new(Fake::new().with_search_examples()), &self.1);
                *self.2.lock().unwrap() = Some(second);
            }
            self.0.send(req, cancel)
        }
    }
    fn search(transport: Arc<dyn Transport>, ledger: &Ledger) -> String {
        let kit = toolkit_with(Web {
            ledger: ledger.clone(),
            ..Web::new(transport)
        });
        let host = LocalHost::default();
        let cancel = Cancel::new();
        let ctx = Ctx {
            keys: &ALL,
            ..host.ctx(&cancel)
        };
        kit.call("web_search", &json!({"query":"地铁冷门"}), &ctx)
            .unwrap()
            .text
    }

    let dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::At(dir.path().to_owned());
    let spent = Usage {
        service: "qianfan".into(),
        unit: "request".into(),
        units: 3998.8,
        usd: 19.994,
        estimated: true,
    };
    let book = ledger.book("web", "qianfan");
    book.record_usage("other-app", &spent).unwrap();
    let nested = Arc::new(Nested(
        Fake::new().with_search_examples(),
        ledger.clone(),
        Mutex::default(),
    ));
    let first = search(nested.clone(), &ledger);
    assert!(first.contains("（千帆）"), "{first}");
    let second = nested.2.lock().unwrap().take().unwrap();
    assert!(second.contains("改用千帆需先确认费用"), "{second}");
}

#[test]
fn unreadable_replies_are_billed_as_estimates_by_every_service() {
    // 200、内容断在半路：服务多半收了费，照报价估着记；换过一家的两笔都报
    let cut = || {
        Response::with(
            200,
            "application/json",
            r#"{"results":[{"url":"https://news.ex"#,
        )
    };
    let good = json!({"request_id": "qf-1", "references": [{"url": "https://news.example.com/a", "title": "甲"}]});
    for (query, source, qianfan, expected, ok) in [
        ("metro", "auto", None, &[("parallel", 0.001)][..], false),
        (
            "轨道交通",
            "deepseek",
            None,
            &[("deepseek", 0.00075)],
            false,
        ),
        ("轨道交通", "qianfan", None, &[("qianfan", 0.005)], false),
        (
            "轨道交通",
            "auto",
            None,
            &[("deepseek", 0.00075), ("qianfan", 0.005)],
            false,
        ),
        (
            "轨道交通",
            "auto",
            Some(good),
            &[("deepseek", 0.00075), ("qianfan", 0.005)],
            true,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::new()
            .reply(Method::Post, PARALLEL, cut())
            .reply(Method::Post, DEEPSEEK, cut())
            .reply(Method::Post, QIANFAN, qianfan.map_or_else(cut, reply));
        let web = Web {
            ledger: Ledger::At(dir.path().to_owned()),
            ..Web::new(Arc::new(Billable(fake)))
        };
        let host = LocalHost::default();
        let cancel = Cancel::new();
        let ctx = Ctx {
            keys: &ALL,
            ..host.ctx(&cancel)
        };
        let result = toolkit_with(web.clone()).call(
            "web_search",
            &json!({"query": query, "source": source}),
            &ctx,
        );
        assert_eq!(result.is_ok(), ok, "{query} {source}");
        let mut used: Vec<_> = match result {
            Ok(out) => out.usage.into_iter().chain(out.extra_usage).collect(),
            Err(e) => {
                assert_eq!(e.kind, "service");
                e.usage
                    .map(|u| *u)
                    .into_iter()
                    .chain(e.extra_usage)
                    .collect()
            }
        };
        used.sort_by(|a, b| a.service.cmp(&b.service));
        let used: Vec<_> = used.iter().map(|u| (&*u.service, u.usd)).collect();
        assert_eq!(used, expected, "{query} {source}");
        for (service, usd) in expected {
            let entries = web.book_for(service).entries(UNIX_EPOCH);
            assert_eq!(entries.len(), 1, "{service}");
            assert_eq!((entries[0].usd, entries[0].estimated), (*usd, true));
        }
    }
}
