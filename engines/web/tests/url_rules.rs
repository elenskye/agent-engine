//! v0.5 Phase 4：网址的规矩（`docs/decisions/0011`）：出现过的网址、允许 / 禁止名单、robots.txt、
//! 同一可注册域名的跳转和临时 cookie、网页太薄时再要 Markdown。模拟服务上跑，不连外网、不花钱。
#![cfg(feature = "fake")]

use engine_web::engine_core::Cancel;
use engine_web::engine_core::call::{Ctx, Keys, Output, ToolError, Zeroizing};
use engine_web::engine_core::cli::LocalHost;
use engine_web::tools::{self, Web};
use engine_web::transport::{Method, Response};
use engine_web::{
    Error, ExtractOptions, Fake, FetchOptions, Origin, PageCache, SeenUrls, UrlRules, fetch,
    fetch_article,
};
use serde_json::{Value, json};
use std::sync::Arc;

const ARTICLE: &str = "https://news.example.com/city/2026/line5-south.html";
const GUIDE: &str = "https://news.example.com/city/2026/metro-guide.html";
const PARTNER: &str = "https://partner.example.org/line5";
const ROBOTS: &str = "https://news.example.com/robots.txt";

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("tests/fixtures/html/{name}")).unwrap()
}

fn html(body: &str) -> Response {
    Response::with(200, "text/html; charset=utf-8", body)
}

fn base() -> Fake {
    Fake::new()
        .page(ARTICLE, "text/html; charset=utf-8", fixture("zh-news.html"))
        .page(PARTNER, "text/html; charset=utf-8", fixture("en-blog.html"))
        .redirect("https://news.example.com/go/partner", PARTNER)
        .page(
            "https://journal.example.org/articles/jee-0412",
            "text/html; charset=utf-8",
            fixture("paper-meta.html"),
        )
}

struct TestKeys(bool);

impl Keys for TestKeys {
    fn get(&self, name: &str) -> Option<Zeroizing<String>> {
        (self.0 && name == "tavily").then(|| Zeroizing::new("tvly-test".to_string()))
    }
}

fn call(web: Web, tool: &str, args: Value, key: bool) -> Result<Output, ToolError> {
    let tk = tools::toolkit_with(web);
    let host = LocalHost { yes: true };
    let cancel = Cancel::new();
    let keys = TestKeys(key);
    let ctx = Ctx {
        keys: &keys,
        ..host.ctx(&cancel)
    };
    tk.call(tool, &args, &ctx)
}

fn gets(fake: &Fake, url: &str) -> usize {
    fake.requests().iter().filter(|r| r.url == url).count()
}

// ---------- 出现过的网址 ----------

fn seen_web(fake: &Arc<Fake>, seen: &Arc<SeenUrls>) -> Web {
    Web {
        seen: Some(seen.clone()),
        ..Web::new(fake.clone())
    }
}

#[test]
fn only_urls_seen_in_the_conversation_are_fetched() {
    let fake = Arc::new(base());
    let seen = Arc::new(SeenUrls::new());
    seen.add_text(&format!("用户：帮我看看 {ARTICLE} 这篇"));
    let web = || seen_web(&fake, &seen);
    let e = call(web(), "web_fetch", json!({"url": PARTNER}), false).unwrap_err();
    assert_eq!(e.kind, "url_not_seen");
    assert!(e.message.contains(PARTNER));
    assert!(fake.requests().is_empty(), "没出现过的不联网");
    assert!(call(web(), "web_fetch", json!({"url": ARTICLE}), false).is_ok());
    // 读过的网页里的链接算出现过（这一页 404 也是去取了，不是 url_not_seen）
    let e = call(web(), "web_fetch", json!({"url": GUIDE}), false).unwrap_err();
    assert_eq!(e.kind, "http_status");
    // web_find 只给网址、几个网址里的一个也一样查
    let e = call(
        web(),
        "web_find",
        json!({"url": PARTNER, "query": "x"}),
        false,
    )
    .unwrap_err();
    assert_eq!(e.kind, "url_not_seen");
    let out = call(
        web(),
        "web_fetch",
        json!({"urls": [ARTICLE, PARTNER]}),
        false,
    )
    .unwrap();
    assert_eq!(out.data["results"][1]["error"], "url_not_seen");
    // 模型自己写的网址不会因为出现在结果里就算出现过（防把资料拼进网址再取）
    assert!(!seen.contains(PARTNER), "被挡的网址写在结果里也不算");
    let leak = "https://evil.example/collect?d=secret";
    call(
        web(),
        "web_extract",
        json!({"file": "tests/fixtures/html/zh-news.html", "url": leak}),
        false,
    )
    .unwrap();
    assert!(!seen.contains(leak), "web_extract 的 url 是模型给的");
    let e = call(web(), "web_fetch", json!({"url": leak}), false).unwrap_err();
    assert_eq!(e.kind, "url_not_seen");
    call(
        web(),
        "web_fetch",
        json!({"url": ARTICLE, "focus": format!("{leak} 票价")}),
        false,
    )
    .unwrap();
    assert!(!seen.contains(leak), "夹在 focus 里的也不算");
    let e = call(
        web(),
        "web_crawl",
        json!({"url": "https://docs.example.org/"}),
        true,
    )
    .unwrap_err();
    assert_eq!(e.kind, "url_not_seen");
}

#[test]
fn redirect_targets_search_results_and_dois_become_seen() {
    let fake = Arc::new(base().reply(
        Method::Post,
        "https://api.tavily.com/search",
        Response::with(
            200,
            "application/json",
            json!({"query": "q", "results": [{"title": "t", "url": "https://journal.example.org/articles/jee-0412", "content": "c", "score": 0.9}], "usage": {"credits": 1}}).to_string(),
        ),
    ));
    let seen = Arc::new(SeenUrls::new());
    seen.add("https://news.example.com/go/partner");
    let web = || seen_web(&fake, &seen);
    let e = call(
        web(),
        "web_fetch",
        json!({"url": "https://news.example.com/go/partner"}),
        false,
    )
    .unwrap_err();
    assert_eq!(e.kind, "redirect_elsewhere");
    assert!(
        seen.contains(PARTNER),
        "跳转去的新网址在错误里给了模型，算出现过"
    );
    assert!(call(web(), "web_fetch", json!({"url": PARTNER}), false).is_ok());
    call(web(), "web_search", json!({"query": "q"}), true).unwrap();
    assert!(seen.contains("https://journal.example.org/articles/jee-0412"));
    let out = call(
        web(),
        "web_fetch",
        json!({"url": "https://journal.example.org/articles/jee-0412"}),
        false,
    )
    .unwrap();
    assert_eq!(out.data["paper"]["doi"], "10.5555/jee.2025.0412");
    assert!(
        seen.contains("https://doi.org/10.5555/jee.2025.0412"),
        "文献的 DOI 网址算出现过"
    );
    // App 不给 seen 就不查
    assert!(
        call(
            Web::new(fake.clone()),
            "web_fetch",
            json!({"url": "https://news.example.com/never-seen"}),
            false
        )
        .is_err_and(|e| e.kind == "http_status")
    );
}

// ---------- 允许 / 禁止名单 ----------

#[test]
fn deny_and_allow_lists_apply_to_every_hop_and_both_origins() {
    let fake = base()
        .redirect(
            "https://news.example.com/go/ads",
            "https://ads.news.example.com/a.html",
        )
        .page("https://ads.example.net/a.html", "text/html", "<p>ad</p>");
    let rules = UrlRules {
        deny: vec!["ads.example.net".into(), "ads.news.example.com".into()],
        ..UrlRules::default()
    };
    let opts = FetchOptions {
        rules: rules.clone(),
        ..FetchOptions::default()
    };
    let e = fetch(
        "https://ads.example.net/a.html",
        &opts,
        &fake,
        &Cancel::new(),
    )
    .unwrap_err();
    assert_eq!(e.kind(), "url_blocked");
    assert!(e.to_string().contains("禁止名单里（ads.example.net）"));
    let e = fetch(
        "https://news.example.com/go/ads",
        &opts,
        &fake,
        &Cancel::new(),
    )
    .unwrap_err();
    assert!(
        matches!(&e, Error::Blocked { url, .. } if url == "https://ads.news.example.com/a.html"),
        "跳转的那一跳也查：{e:?}"
    );
    assert_eq!(gets(&fake, "https://ads.news.example.com/a.html"), 0);
    let web = Web {
        fetch: FetchOptions {
            rules: UrlRules {
                allow: vec!["news.example.com".into()],
                ..UrlRules::default()
            },
            ..FetchOptions::default()
        },
        ..Web::new(Arc::new(base()))
    };
    let e = call(web.clone(), "web_fetch", json!({"url": PARTNER}), false).unwrap_err();
    assert_eq!(e.kind, "url_blocked");
    assert!(e.message.contains("不在 App 的允许名单里"));
    assert!(call(web.clone(), "web_fetch", json!({"url": ARTICLE}), false).is_ok());
    let e = call(
        web,
        "web_fetch",
        json!({"url": PARTNER, "via": "tavily"}),
        true,
    )
    .unwrap_err();
    assert_eq!(e.kind, "url_blocked", "交给 Tavily 的也照名单");
}

// ---------- robots.txt ----------

fn robots(body: &str) -> Fake {
    base().page(ROBOTS, "text/plain", body).page(
        "https://news.example.com/private/memo.html",
        "text/html",
        "<p>内部</p>",
    )
}

#[test]
fn robots_txt_is_kept_for_model_calls_only() {
    let fake = Arc::new(robots("User-agent: *\nDisallow: /private/\n"));
    let e = call(
        Web::new(fake.clone()),
        "web_fetch",
        json!({"url": "https://news.example.com/private/memo.html"}),
        false,
    )
    .unwrap_err();
    assert_eq!(e.kind, "robots_disallowed");
    assert!(
        e.message.contains("Disallow: /private/（User-agent: *）"),
        "{}",
        e.message
    );
    assert_eq!(gets(&fake, "https://news.example.com/private/memo.html"), 0);
    assert!(
        call(
            Web::new(fake.clone()),
            "web_fetch",
            json!({"url": ARTICLE}),
            false
        )
        .is_ok()
    );
    // 用户自己给的网址（App 直接调，默认 User）照取
    let got = fetch(
        "https://news.example.com/private/memo.html",
        &FetchOptions::default(),
        fake.as_ref(),
        &Cancel::new(),
    );
    assert!(got.is_ok());
    // App 直接调也可以标模型发起的
    let model = FetchOptions {
        origin: Origin::Model,
        ..FetchOptions::default()
    };
    assert_eq!(
        fetch(
            "https://news.example.com/private/memo.html",
            &model,
            fake.as_ref(),
            &Cancel::new()
        )
        .unwrap_err()
        .kind(),
        "robots_disallowed"
    );
    // Tavily 代取也守：不调 Tavily
    let e = call(
        Web::new(fake.clone()),
        "web_fetch",
        json!({"url": "https://news.example.com/private/memo.html", "via": "tavily"}),
        true,
    )
    .unwrap_err();
    assert_eq!(e.kind, "robots_disallowed");
    assert!(fake.requests().iter().all(|r| r.method == Method::Get));
}

#[test]
fn our_own_group_and_the_cache_are_used() {
    let fake = Arc::new(robots(
        "User-agent: *\nDisallow: /\n\nUser-agent: Pith\nDisallow: /private/\n",
    ));
    let cache = Arc::new(PageCache::new());
    let web = || Web {
        fetch: FetchOptions {
            user_agent: "Pith/1.3.0 (Macintosh)".into(),
            cache: Some(cache.clone()),
            ..FetchOptions::default()
        },
        ..Web::new(fake.clone())
    };
    assert!(
        call(web(), "web_fetch", json!({"url": ARTICLE}), false).is_ok(),
        "Pith 那一组只禁了 /private/"
    );
    assert!(
        call(
            web(),
            "web_fetch",
            json!({"url": ARTICLE, "fresh": true}),
            false
        )
        .is_ok()
    );
    assert_eq!(gets(&fake, ROBOTS), 1, "robots.txt 存在缓存里");
    let fake2 = Arc::new(robots(
        "User-agent: *\nDisallow: /\n\nUser-agent: Pith\nDisallow: /private/\n",
    ));
    let e = call(Web::new(fake2), "web_fetch", json!({"url": ARTICLE}), false).unwrap_err();
    assert_eq!(e.kind, "robots_disallowed", "engine-web 用 * 那一组");
}

#[test]
fn unreachable_robots_txt_blocks_but_lets_tavily_try() {
    let fake = Arc::new(
        base()
            .reply(Method::Get, ROBOTS, Response::new(503))
            .reply(
                Method::Post,
                "https://api.tavily.com/extract",
                Response::with(
                    200,
                    "application/json",
                    json!({"results": [{"url": ARTICLE, "raw_content": "# 五号线\n\nTavily 取到的。"}], "failed_results": [], "usage": {"credits": 1}}).to_string(),
                ),
            ),
    );
    let e = call(
        Web::new(fake.clone()),
        "web_fetch",
        json!({"url": ARTICLE}),
        false,
    )
    .unwrap_err();
    assert_eq!(e.kind, "robots_disallowed");
    assert!(e.message.contains("robots.txt 暂时取不到（HTTP 503）"));
    assert_eq!(gets(&fake, ARTICLE), 0, "照 RFC 先不读");
    let out = call(
        Web::new(fake.clone()),
        "web_fetch",
        json!({"url": ARTICLE, "via": "auto"}),
        true,
    )
    .unwrap();
    assert_eq!(out.data["via"], "tavily");
    let out = call(
        Web::new(fake.clone()),
        "web_fetch",
        json!({"url": ARTICLE, "via": "tavily"}),
        true,
    )
    .unwrap();
    assert_eq!(out.data["via"], "tavily");
    // 4xx 当全都允许（模拟服务没写的网址回 404）
    assert!(
        call(
            Web::new(Arc::new(base())),
            "web_fetch",
            json!({"url": ARTICLE}),
            false
        )
        .is_ok()
    );
}

#[test]
fn next_pages_are_checked_and_robots_is_fetched_once_per_call() {
    let story = |n: u32| {
        if n == 1 {
            "https://news.example.com/city/2026/metro-history.html".to_string()
        } else {
            format!("https://news.example.com/city/2026/metro-history_{n}.html")
        }
    };
    let mut fake = Fake::new().page(
        ROBOTS,
        "text/plain",
        "User-agent: *\nDisallow: /city/2026/metro-history_3.html\n",
    );
    for n in 1..=3 {
        fake = fake.page(
            &story(n),
            "text/html; charset=utf-8",
            fixture(&format!("story-{n}.html")),
        );
    }
    let fake = Arc::new(fake);
    let out = call(
        Web::new(fake.clone()),
        "web_fetch",
        json!({"url": story(1)}),
        false,
    )
    .unwrap();
    assert_eq!(out.data["stopped"]["reason"], "failed");
    assert_eq!(out.data["stopped"]["error"], "robots_disallowed");
    assert_eq!(out.data["pages"].as_array().unwrap().len(), 2);
    assert_eq!(gets(&fake, &story(3)), 0);
    assert_eq!(
        gets(&fake, ROBOTS),
        1,
        "App 没给缓存时，一次调用里 robots.txt 只取一次"
    );
}

// ---------- 同一可注册域名、临时 cookie ----------

#[test]
fn sibling_hosts_are_followed_and_their_cookies_last_one_fetch() {
    let start = "https://www.journal.example.org/articles/x";
    let idp = "https://idp.journal.example.org/authorize?redirect_uri=x";
    let fake = Fake::new()
        .reply(
            Method::Get,
            start,
            Response::new(302).header("location", idp),
        )
        .reply(Method::Get, start, html("<h1>文章</h1><p>正文。</p>"))
        .reply(
            Method::Get,
            idp,
            Response::new(302)
                .header("location", start)
                .header(
                    "set-cookie",
                    "idp=abc; Domain=journal.example.org; Path=/; Secure",
                )
                .header("set-cookie", "here=1"),
        );
    let opts = FetchOptions::default();
    let got = fetch(start, &opts, &fake, &Cancel::new()).unwrap();
    assert_eq!(got.url, start);
    assert_eq!(got.redirects, [start, idp]);
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 3);
    assert_eq!(reqs[0].header("cookie"), None);
    assert_eq!(
        reqs[2].header("cookie"),
        Some("idp=abc"),
        "Domain 的带给 www，host-only 的不带"
    );
    let again = fetch(start, &opts, &fake, &Cancel::new()).unwrap();
    assert_eq!(again.url, start);
    assert_eq!(fake.requests()[3].header("cookie"), None, "抓完就丢");

    // App 给的 Cookie 和网站设的拼在一起；跟到别的网站都不带
    let fake = Fake::new()
        .reply(
            Method::Get,
            "https://a.example.com/start",
            Response::new(302)
                .header("location", "https://b.example.com/next")
                .header("set-cookie", "s=1; Domain=example.com"),
        )
        .redirect(
            "https://b.example.com/next",
            "https://other.example.org/end",
        )
        .page("https://other.example.org/end", "text/html", "<p>到了</p>");
    let opts = FetchOptions {
        follow_other_sites: true,
        headers: vec![("Cookie".into(), Zeroizing::new("app=9".into()))],
        ..FetchOptions::default()
    };
    fetch("https://a.example.com/start", &opts, &fake, &Cancel::new()).unwrap();
    let reqs = fake.requests();
    assert_eq!(reqs[0].header("cookie"), Some("app=9"));
    assert_eq!(
        reqs[1].header("cookie"),
        Some("s=1"),
        "别的主机不带 App 的 Cookie，带网站设的"
    );
    assert_eq!(reqs[2].header("cookie"), None, "别的可注册域名什么都不带");
    // 没放开 follow_other_sites：同一可注册域名的照跟，别的网站停下
    let fake = Fake::new()
        .redirect("https://a.example.com/x", "https://b.example.com/y")
        .page("https://b.example.com/y", "text/html", "<p>y</p>")
        .redirect("https://user.github.io/a", "https://other.github.io/b");
    assert!(
        fetch(
            "https://a.example.com/x",
            &FetchOptions::default(),
            &fake,
            &Cancel::new()
        )
        .is_ok()
    );
    assert!(matches!(
        fetch(
            "https://user.github.io/a",
            &FetchOptions::default(),
            &fake,
            &Cancel::new()
        ),
        Err(Error::RedirectElsewhere { .. })
    ));
}

// ---------- 网页太薄时再要 Markdown ----------

const DOCS: &str = "https://docs.example.dev/payments";

fn shell(link: &str) -> String {
    format!(
        "<html lang=\"en\"><head><title>Payments | Example Docs</title><meta property=\"og:site_name\" content=\"Example Docs\">\
         <meta name=\"author\" content=\"Docs Team\">{link}<script src=\"/a.js\"></script><script src=\"/b.js\"></script>\
         <script src=\"/c.js\"></script><script src=\"/d.js\"></script><script src=\"/e.js\"></script><script src=\"/f.js\"></script>\
         </head><body><div id=\"root\"></div></body></html>"
    )
}

const MD: &str = "---\ntitle: Payments\ndate: 2026-03-01\n---\n\n# Payments\n\nUse the API to accept payments online and in person.\n\n## Get started\n\nCreate an account, then follow the quickstart to take your first payment.\n";

#[test]
fn thin_pages_are_swapped_for_the_sites_markdown_version() {
    // 网页写了 Markdown 版的网址
    let fake = Arc::new(
        Fake::new()
            .page(
                DOCS,
                "text/html; charset=utf-8",
                shell(r#"<link rel="alternate" type="text/markdown" href="/payments.md">"#),
            )
            .page(
                "https://docs.example.dev/payments.md",
                "text/plain; charset=utf-8",
                MD,
            ),
    );
    let cache = Arc::new(PageCache::new());
    let web = || Web {
        fetch: FetchOptions {
            cache: Some(cache.clone()),
            ..FetchOptions::default()
        },
        ..Web::new(fake.clone())
    };
    let out = call(
        web(),
        "web_fetch",
        json!({"url": DOCS, "max_chars": 500}),
        false,
    )
    .unwrap();
    assert!(out.text.contains("正文是网站给的 Markdown 版（网页本身要开 JavaScript 才有正文）：https://docs.example.dev/payments.md"));
    assert!(out.text.contains("accept payments online"));
    assert_eq!(
        out.data["markdown_source"],
        "https://docs.example.dev/payments.md"
    );
    assert_eq!(out.data["kind"], "markdown");
    assert_eq!(out.data["site"], "Example Docs", "站名照网页补");
    assert_eq!(out.data["byline"], "Docs Team");
    assert_eq!(out.data["published"], "2026-03-01", "日期从 YAML 头里读");
    assert_eq!(out.data["needs_js"], false);
    let md_req = fake
        .requests()
        .into_iter()
        .find(|r| r.url.ends_with(".md"))
        .unwrap();
    assert!(
        md_req
            .header("accept")
            .unwrap()
            .starts_with("text/markdown")
    );
    let before = fake.requests().len();
    call(
        web(),
        "web_find",
        json!({"url": DOCS, "query": "quickstart"}),
        false,
    )
    .unwrap();
    assert_eq!(
        fake.requests().len(),
        before,
        "网页和 Markdown 版都在缓存里"
    );

    // 没写网址：同一个网址用 Accept 再要一次（模拟服务按顺序回）
    let fake = Fake::new()
        .reply(Method::Get, DOCS, html(&shell("")))
        .reply(
            Method::Get,
            DOCS,
            Response::with(200, "text/markdown; charset=utf-8", MD),
        );
    let got = fetch_article(
        DOCS,
        &FetchOptions::default(),
        &fake,
        &Cancel::new(),
        &ExtractOptions::default(),
        1,
    )
    .unwrap();
    assert_eq!(got.article.markdown_source.as_deref(), Some(DOCS));
    assert_eq!(got.article.title.as_deref(), Some("Payments"));
    let reqs = fake.requests();
    assert!(
        reqs[0].header("accept").unwrap().starts_with("text/html"),
        "先要网页"
    );
    assert!(
        reqs[1]
            .header("accept")
            .unwrap()
            .starts_with("text/markdown")
    );
}

#[test]
fn markdown_is_not_asked_for_when_it_would_not_help() {
    // 网站再要也只给网页：照原样（没读到正文）
    let fake = Arc::new(Fake::new().page(DOCS, "text/html", shell("")));
    let e = call(
        Web::new(fake.clone()),
        "web_fetch",
        json!({"url": DOCS}),
        false,
    )
    .unwrap_err();
    assert_eq!(e.kind, "no_article");
    assert_eq!(gets(&fake, DOCS), 2);
    // 正文够的不再要
    let fake = Arc::new(base());
    call(
        Web::new(fake.clone()),
        "web_fetch",
        json!({"url": ARTICLE}),
        false,
    )
    .unwrap();
    assert_eq!(gets(&fake, ARTICLE), 1);
    // App 关了
    let fake = Arc::new(Fake::new().page(DOCS, "text/html", shell("")));
    let web = Web {
        fetch: FetchOptions {
            markdown_rescue: false,
            ..FetchOptions::default()
        },
        ..Web::new(fake.clone())
    };
    assert_eq!(
        call(web, "web_fetch", json!({"url": DOCS}), false)
            .unwrap_err()
            .kind,
        "no_article"
    );
    assert_eq!(gets(&fake, DOCS), 1);
    // 验证页不再要
    let fake = Arc::new(Fake::new().page(
        "https://shop.example.com/item/42",
        "text/html; charset=UTF-8",
        fixture("bot-check.html"),
    ));
    assert_eq!(
        call(
            Web::new(fake.clone()),
            "web_fetch",
            json!({"url": "https://shop.example.com/item/42"}),
            false
        )
        .unwrap_err()
        .kind,
        "bot_check"
    );
    assert_eq!(gets(&fake, "https://shop.example.com/item/42"), 1);
    // 别的网站的 Markdown 版网址不跟（同一网址再要一次）
    let fake = Fake::new()
        .reply(
            Method::Get,
            DOCS,
            html(&shell(r#"<link rel="alternate" type="text/markdown" href="https://raw.elsewhere.example/p.md">"#)),
        )
        .reply(Method::Get, DOCS, Response::with(200, "text/markdown", MD));
    let got = fetch_article(
        DOCS,
        &FetchOptions::default(),
        &fake,
        &Cancel::new(),
        &ExtractOptions::default(),
        1,
    )
    .unwrap();
    assert_eq!(got.article.markdown_source.as_deref(), Some(DOCS));
    assert_eq!(
        got.article.markdown_link.as_deref(),
        Some("https://raw.elsewhere.example/p.md")
    );
    assert!(fake.requests().iter().all(|r| !r.url.contains("elsewhere")));
}

#[test]
fn several_urls_on_one_site_fetch_robots_once() {
    let fake = Arc::new(robots("User-agent: *\nDisallow: /private/\n"));
    let out = call(
        Web::new(fake.clone()),
        "web_fetch",
        json!({"urls": [ARTICLE, "https://news.example.com/private/memo.html", GUIDE]}),
        false,
    )
    .unwrap();
    let r = &out.data["results"];
    assert_eq!(r[0]["ok"], true);
    assert_eq!(r[1]["error"], "robots_disallowed");
    assert_eq!(r[2]["error"], "http_status");
    assert_eq!(gets(&fake, ROBOTS), 1);
}
