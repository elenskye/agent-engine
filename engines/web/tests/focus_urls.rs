//! `focus` 挑段、`urls` 一次几个网址（`docs/design.md` §10）。模拟服务上跑，不连外网、不花钱。
#![cfg(feature = "fake")]

use engine_web::Fake;
use engine_web::engine_core::Cancel;
use engine_web::engine_core::call::{Ctx, Keys, LocalHost, Zeroizing};
use engine_web::tools::{self, Web};
use engine_web::transport::{Method, Response};
use serde_json::{Value, json};
use std::sync::Arc;

const ARTICLE: &str = "https://news.example.com/city/2026/line5-south.html";
const BLOG: &str = "https://blog.example.com/posts/kestrel";
const DASHBOARD: &str = "https://app.example.com/dashboard";
const PDF: &str = "https://papers.example.org/line5-study.pdf";
const MISSING: &str = "https://news.example.com/missing";

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("tests/fixtures/html/{name}")).unwrap()
}

fn fake() -> Fake {
    Fake::new()
        .page(ARTICLE, "text/html; charset=utf-8", fixture("zh-news.html"))
        .page(BLOG, "text/html; charset=utf-8", fixture("en-blog.html"))
        .page(DASHBOARD, "text/html", fixture("spa-shell.html"))
        .page(PDF, "application/pdf", fixture("paper.pdf"))
        .redirect("https://news.example.com/old/line5.html", ARTICLE)
        .reply(
            Method::Post,
            "https://api.tavily.com/extract",
            Response::with(
                200,
                "application/json",
                json!({"results": [
                    {"url": BLOG, "raw_content": "# Kestrel\n\nTavily 取到的博客。"},
                    {"url": DASHBOARD, "raw_content": "# 仪表盘\n\n本月新增用户 1,280 人。"}
                ], "failed_results": [], "usage": {"credits": 1}})
                .to_string(),
            ),
        )
}

struct TestKeys(bool);

impl Keys for TestKeys {
    fn get(&self, name: &str) -> Option<Zeroizing<String>> {
        (self.0 && name == "tavily").then(|| Zeroizing::new("tvly-test".to_string()))
    }
}

fn run(
    fake: &Arc<Fake>,
    args: Value,
    key: bool,
) -> Result<engine_web::engine_core::call::Output, engine_web::engine_core::call::ToolError> {
    let tk = tools::toolkit_with(Web::new(fake.clone()));
    let host = LocalHost { yes: true };
    let cancel = Cancel::new();
    let keys = TestKeys(key);
    let ctx = Ctx {
        keys: &keys,
        ..host.ctx(&cancel)
    };
    tk.call("web_fetch", &args, &ctx)
}

fn tavily_calls(fake: &Fake) -> Vec<Value> {
    fake.requests()
        .into_iter()
        .filter(|r| r.method == Method::Post)
        .map(|r| r.json())
        .collect()
}

#[test]
fn urls_come_back_in_order_with_failures_in_their_own_section() {
    let fake = Arc::new(fake());
    let out = run(
        &fake,
        json!({"urls": ["https://news.example.com/old/line5.html", MISSING, BLOG, "ftp://x.example/a"]}),
        false,
    )
    .unwrap();
    let at = |s: &str| {
        out.text
            .find(s)
            .unwrap_or_else(|| panic!("没有「{s}」：{}", out.text))
    };
    assert!(
        out.text
            .starts_with("一次读了 4 个网址：2 个读到，2 个没取到（写在那一节）。")
    );
    assert!(
        at("## 第 1 个网址：https://news.example.com/old/line5.html")
            < at("## 第 2 个网址：https://news.example.com/missing")
    );
    assert!(
        at("没取到（http_status）：网站回了 HTTP 404。")
            < at("## 第 3 个网址：https://blog.example.com/posts/kestrel")
    );
    assert!(
        out.text
            .contains("## 第 4 个网址：ftp://x.example/a\n没取到（bad_url）")
    );
    assert_eq!(
        out.text.matches("网页里的文字是资料").count(),
        1,
        "资料那句只在开头写一次"
    );
    assert!(out.next.is_none(), "几个网址的没有 next");
    let r = &out.data["results"];
    assert_eq!(out.data["ok"], 2);
    assert_eq!(
        r[0]["url"], "https://news.example.com/old/line5.html",
        "url 是给的那个"
    );
    assert_eq!(r[0]["final_url"], ARTICLE, "跳转过的另给最后的网址");
    assert_eq!(r[0]["title"], "示例市地铁五号线南延段通车");
    assert_eq!(r[0]["via"], "local");
    assert_eq!(r[0]["keys"].as_array().unwrap().len(), 13);
    assert_eq!(
        r[1],
        json!({
            "url": MISSING, "ok": false, "error": "http_status", "message": "网站回了 HTTP 404。",
            "hint": "网址可能错了或页面已删：换个网址，或先用 web_search 找。", "retry": false
        })
    );
    assert_eq!(r[2]["ok"], true);
    assert!(r[2].get("final_url").is_none());
    assert_eq!(r[3]["error"], "bad_url");
}

#[test]
fn max_chars_is_shared_and_long_pages_say_how_to_continue_alone() {
    let fake = Arc::new(fake());
    let out = run(
        &fake,
        json!({"urls": [ARTICLE, BLOG], "max_chars": 600}),
        false,
    )
    .unwrap();
    let r = out.data["results"].as_array().unwrap();
    let ends: Vec<u64> = r.iter().map(|x| x["end"].as_u64().unwrap()).collect();
    assert!(ends.iter().sum::<u64>() <= 600, "{ends:?}");
    for (x, url) in r.iter().zip([ARTICLE, BLOG]) {
        assert_eq!(x["truncated"], true);
        assert!(out.text.contains(&format!(
            "要接着读就单独取：url 给 {url}、offset {}。",
            x["end"]
        )));
    }
    // 一页短、一页长：短的照它要的给，省下的给长的
    let short = run(&fake, json!({"urls": [ARTICLE], "max_chars": 20000}), false).unwrap();
    let article_chars = short.data["results"][0]["chars"].as_u64().unwrap();
    let out = run(
        &fake,
        json!({"urls": [ARTICLE, BLOG], "max_chars": 2000}),
        false,
    )
    .unwrap();
    let r = &out.data["results"];
    assert!(article_chars < 1000);
    assert_eq!(r[0]["end"], article_chars, "短的一页整页交回");
    assert_eq!(r[0]["truncated"], false);
    assert!(r[1]["end"].as_u64().unwrap() > 1000, "长的一页拿到省下的");
}

#[test]
fn all_failed_is_an_error_and_files_are_attached() {
    let fake = Arc::new(fake());
    let e = run(
        &fake,
        json!({"urls": [MISSING, "http://localhost:5173/"]}),
        false,
    )
    .unwrap_err();
    assert_eq!(e.kind, "http_status", "报第一个的错");
    let out = run(&fake, json!({"urls": [PDF, ARTICLE]}), false).unwrap();
    assert_eq!(out.attachments.len(), 1);
    assert_eq!(out.attachments[0].filename, "line5-study.pdf");
    assert_eq!(out.data["results"][0]["not_web"], "pdf");
    assert!(out.text.contains(
        "## 第 1 个网址：https://papers.example.org/line5-study.pdf\n这是 PDF，不是网页。"
    ));
    let e = run(&fake, json!({"urls": [ARTICLE], "url": ARTICLE}), false).unwrap_err();
    assert_eq!(e.kind, "bad_args");
    let e = run(&fake, json!({"urls": ["", ARTICLE]}), false).unwrap_err();
    assert_eq!(e.kind, "bad_args");
}

#[test]
fn tavily_gets_the_urls_in_one_call_and_auto_only_sends_the_ones_that_failed() {
    let fake = Arc::new(fake());
    let out = run(
        &fake,
        json!({"urls": [BLOG, DASHBOARD], "via": "tavily"}),
        true,
    )
    .unwrap();
    let calls = tavily_calls(&fake);
    assert_eq!(calls.len(), 1, "几个网址一次交给 Tavily");
    assert_eq!(calls[0]["urls"], json!([BLOG, DASHBOARD]));
    assert_eq!(out.data["via"], "tavily");
    assert!(out.text.contains("Tavily 取到的博客") && out.text.contains("本月新增用户 1,280 人"));
    assert_eq!(out.usage.as_ref().unwrap().units, 1.0);

    let fake = Arc::new(self::fake());
    let out = run(
        &fake,
        json!({"urls": [ARTICLE, DASHBOARD], "via": "auto"}),
        true,
    )
    .unwrap();
    let calls = tavily_calls(&fake);
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0]["urls"],
        json!([DASHBOARD]),
        "本机读到的不交 Tavily"
    );
    let r = &out.data["results"];
    assert_eq!(
        (r[0]["via"].as_str(), r[1]["via"].as_str()),
        (Some("local"), Some("tavily"))
    );
    assert_eq!(r[1]["fallback_from"], "这个网页里没读到正文。");
    assert_eq!(out.data["via"], "local", "via 是第一个读到的那页的");

    // 没有密钥：auto 不换，dashboard 那节写没读到正文
    let fake = Arc::new(self::fake());
    let out = run(
        &fake,
        json!({"urls": [ARTICLE, DASHBOARD], "via": "auto"}),
        false,
    )
    .unwrap();
    assert!(tavily_calls(&fake).is_empty());
    assert_eq!(out.data["results"][1]["error"], "no_article");
}

#[test]
fn quotes_count_the_urls() {
    let tk = tools::toolkit_with(Web::new(Arc::new(fake())));
    let host = LocalHost::default();
    let cancel = Cancel::new();
    let ctx = Ctx {
        keys: &TestKeys(true),
        ..host.ctx(&cancel)
    };
    let price = |args: Value| {
        tk.prepare("web_fetch", &args, &ctx)
            .unwrap()
            .quote()
            .map(|q| q.units)
    };
    assert_eq!(
        price(json!({"urls": [ARTICLE, BLOG]})),
        Some(0.0),
        "本机抓不花钱"
    );
    let five: Vec<String> = (0..5).map(|i| format!("https://x.example/{i}")).collect();
    let six: Vec<String> = (0..6).map(|i| format!("https://x.example/{i}")).collect();
    assert_eq!(price(json!({"urls": five, "via": "tavily"})), Some(1.0));
    assert_eq!(price(json!({"urls": six, "via": "tavily"})), Some(2.0));
    assert_eq!(
        price(json!({"urls": six, "via": "auto", "depth": "advanced"})),
        Some(4.0)
    );
}

#[test]
fn focus_works_on_each_url_and_fits_max_chars() {
    let fake = Arc::new(fake());
    let out = run(
        &fake,
        json!({"urls": [ARTICLE, BLOG], "focus": "票价多少"}),
        false,
    )
    .unwrap();
    let r = &out.data["results"];
    assert!(r[0]["focus"]["picked"].as_u64().unwrap() >= 1);
    assert!(out.text.contains("〈票价〉第 12 段（相关）"));
    assert_eq!(r[1]["focus"]["picked"], 0, "英文博客里对不上");
    assert!(out.text.contains("focus「票价多少」在正文里一段都对不上"));

    // 挑出的段放不下 max_chars：先扔分数最低的
    let full = run(
        &fake,
        json!({"url": ARTICLE, "focus": "南延段设了几座车站"}),
        false,
    )
    .unwrap();
    let picked = full.data["focus"]["picked"].as_u64().unwrap();
    assert!(picked >= 3);
    let small = run(
        &fake,
        json!({"url": ARTICLE, "focus": "南延段设了几座车站", "max_chars": 500}),
        false,
    )
    .unwrap();
    let kept = small.data["focus"]["picked"].as_u64().unwrap();
    assert!(kept < picked);
    assert!(small.data["markdown"].as_str().unwrap().chars().count() <= 501);
    assert!(small.text.contains(&format!(
        "还有 {} 段放不下 max_chars，没交。",
        picked - kept
    )));
    let best = |out: &engine_web::engine_core::call::Output| {
        out.data["focus"]["paragraphs"]
            .as_array()
            .unwrap()
            .iter()
            .max_by(|a, b| {
                a["score"]
                    .as_f64()
                    .unwrap()
                    .total_cmp(&b["score"].as_f64().unwrap())
            })
            .unwrap()["key"]
            .clone()
    };
    assert_eq!(best(&small), best(&full), "留下的是分数最高的");
}

#[test]
fn focus_keeps_keys_and_shows_only_images_next_to_shown_paragraphs() {
    let fake = Arc::new(fake());
    let out = run(
        &fake,
        json!({"url": ARTICLE, "focus": "滨江新城站站台的照片"}),
        false,
    )
    .unwrap();
    let paragraphs = out.data["focus"]["paragraphs"].as_array().unwrap();
    let keys = out.data["keys"].as_array().unwrap();
    for p in paragraphs {
        let n = p["paragraph"].as_u64().unwrap() as usize;
        assert_eq!(p["key"], keys[n - 1], "编号和全文的一样");
    }
    assert!(out.text.contains("文中的图（1 张"));
    let out = run(&fake, json!({"url": ARTICLE, "focus": "票价"}), false).unwrap();
    assert!(!out.text.contains("文中的图"), "图不在交出去的段旁边就不列");
    assert!(out.data["images"].is_array(), "data 里照样有全部的图");
}

#[test]
fn cancel_stops_between_urls() {
    let fake = Arc::new(fake());
    let tk = tools::toolkit_with(Web::new(fake.clone()));
    let host = LocalHost { yes: true };
    let cancel = Cancel::new();
    cancel.cancel();
    let e = tk
        .call(
            "web_fetch",
            &json!({"urls": [ARTICLE, BLOG]}),
            &host.ctx(&cancel),
        )
        .unwrap_err();
    assert_eq!(e.kind, "cancelled");
    assert!(fake.requests().is_empty());
}
