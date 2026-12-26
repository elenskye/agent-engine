//! 渲染和后备（`docs/design.md` §6、§7）：模拟的渲染器（`Fake` 也是渲染器）和模拟的后备上跑，不开 WebKit、不连外网。
//! 真的 WebKit 在 `src/render/webkit.rs` 的测试里（本机起夹具），现网的在 `tests/real.rs`（`#[ignore]`）。
#![cfg(feature = "fake")]

use engine_web::engine_core::Cancel;
use engine_web::engine_core::call::{Ctx, Keys, LocalHost, Zeroizing};
use engine_web::tools::{self, Web};
use engine_web::transport::{Method, Response};
use engine_web::{
    Error, ExtractOptions, Fake, Fallback, Fallen, FetchOptions, PageCache, RenderJob, RenderMode,
    RenderedPage, Renderer, UrlRules, fetch_article, render,
};
use serde_json::json;
use std::sync::{Arc, Mutex};

const SHELL: &str = "https://app.example.com/dashboard";
const SHOP: &str = "https://shop.example.com/item/42";
const ARTICLE: &str = "https://news.example.com/city/2026/line5-south.html";

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("tests/fixtures/html/{name}")).unwrap()
}

/// 渲染后的仪表盘。
fn dashboard() -> String {
    format!(
        "<html><head><title>Dashboard · Orbit</title></head><body><main><article><h1>本月概况</h1><p>{}</p><p>本月新增用户 1,280 人，比上月多 12%。</p></article></main></body></html>",
        "这一段是脚本跑完以后才显示出来的正文。".repeat(20)
    )
}

fn fake() -> Fake {
    Fake::new()
        .page(SHELL, "text/html", fixture("spa-shell.html"))
        .page(SHOP, "text/html; charset=UTF-8", fixture("bot-check.html"))
        .page(ARTICLE, "text/html; charset=utf-8", fixture("zh-news.html"))
        .rendered(SHELL, &dashboard())
        .rendered(ARTICLE, &dashboard())
}

struct TestKeys(Option<&'static str>);

impl Keys for TestKeys {
    fn get(&self, name: &str) -> Option<Zeroizing<String>> {
        (name == "tavily")
            .then_some(self.0)
            .flatten()
            .map(|k| Zeroizing::new(k.to_string()))
    }
}

/// 模拟的 App 后备：记下要了哪些网址，交回写好的。
struct AppFallback {
    reply: Result<Fallen, Error>,
    asked: Mutex<Vec<String>>,
}

impl AppFallback {
    fn ok(body: &str) -> Arc<Self> {
        Arc::new(Self {
            reply: Ok(Fallen {
                url: String::new(),
                content_type: Some("text/markdown".into()),
                body: body.as_bytes().to_vec(),
            }),
            asked: Mutex::default(),
        })
    }

    fn failing() -> Arc<Self> {
        Arc::new(Self {
            reply: Err(Error::FallbackFailed {
                name: "Claude web_fetch".into(),
                why: "模型这次没取到。".into(),
            }),
            asked: Mutex::default(),
        })
    }
}

impl Fallback for AppFallback {
    fn name(&self) -> &str {
        "Claude web_fetch"
    }
    fn fetch(&self, url: &str, _: &Cancel) -> Result<Fallen, Error> {
        self.asked.lock().unwrap().push(url.to_string());
        self.reply.clone()
    }
}

/// 工具包：`render` 是交不交模拟的渲染器。
fn web(fake: &Arc<Fake>, render: bool) -> Web {
    let mut web = Web::new(fake.clone());
    if render {
        web.fetch.renderer = Some(fake.clone());
    }
    web
}

fn ctx<'a>(host: &'a LocalHost, cancel: &'a Cancel, keys: &'a TestKeys) -> Ctx<'a> {
    Ctx {
        keys,
        ..host.ctx(cancel)
    }
}

#[test]
fn render_true_renders_and_says_so() {
    let fake = Arc::new(fake());
    let tk = tools::toolkit_with(web(&fake, true));
    let (host, cancel) = (LocalHost::default(), Cancel::new());
    let out = tk
        .call(
            "web_fetch",
            &json!({"url": SHELL, "render": true}),
            &ctx(&host, &cancel, &TestKeys(None)),
        )
        .unwrap();
    assert!(
        out.text.contains("用 WebKit 渲染过（render: true）"),
        "{}",
        out.text
    );
    assert!(out.text.contains("本月新增用户 1,280 人"));
    assert_eq!(out.data["via"], "local");
    assert_eq!(out.data["rendered"], true);
    assert_eq!(fake.renders(), [SHELL]);
}

#[test]
fn thin_pages_render_by_themselves_and_full_ones_do_not() {
    let fake = Arc::new(fake());
    let tk = tools::toolkit_with(web(&fake, true));
    let (host, cancel) = (LocalHost::default(), Cancel::new());
    let c = ctx(&host, &cancel, &TestKeys(None));
    let out = tk.call("web_fetch", &json!({"url": SHELL}), &c).unwrap();
    assert!(
        out.text
            .contains("渲染：用 WebKit 渲染过（网页要开 JavaScript 才有正文）"),
        "{}",
        out.text
    );
    assert_eq!(out.data["rendered"], true);
    // 正文够的页不渲染（虽然渲染器写了它）
    let out = tk.call("web_fetch", &json!({"url": ARTICLE}), &c).unwrap();
    assert!(out.data.get("rendered").is_none());
    assert!(out.text.contains("南延段全长 12.6 公里"));
    assert_eq!(fake.renders(), [SHELL]);
    // web_find 只给网址时也渲染
    let out = tk
        .call("web_find", &json!({"url": SHELL, "query": "新增用户"}), &c)
        .unwrap();
    assert_eq!(out.data["total"], 1, "{}", out.text);
    assert!(out.text.contains("用 WebKit 渲染过"));
}

#[test]
fn bot_check_pages_are_not_rendered() {
    let fake = Arc::new(fake().rendered(SHOP, &dashboard()));
    let tk = tools::toolkit_with(web(&fake, true));
    let (host, cancel) = (LocalHost::default(), Cancel::new());
    let c = ctx(&host, &cancel, &TestKeys(None));
    for args in [json!({"url": SHOP}), json!({"url": SHOP, "render": true})] {
        let err = tk.call("web_fetch", &args, &c).unwrap_err();
        assert_eq!(err.kind, "bot_check");
    }
    assert!(fake.renders().is_empty(), "验证页不拿渲染再试");
}

#[test]
fn failed_renders_keep_the_page_or_report_render_failed() {
    let fake = Arc::new(
        Fake::new()
            .page(SHELL, "text/html", fixture("spa-shell.html"))
            .page(ARTICLE, "text/html; charset=utf-8", fixture("zh-news.html"))
            .render_fails(
                SHELL,
                Error::RenderFailed {
                    why: "WebKit 没在限时内渲染完。".into(),
                },
            ),
    );
    let tk = tools::toolkit_with(web(&fake, true));
    let (host, cancel) = (LocalHost::default(), Cancel::new());
    let c = ctx(&host, &cancel, &TestKeys(None));
    let err = tk
        .call("web_fetch", &json!({"url": SHELL}), &c)
        .unwrap_err();
    assert_eq!(err.kind, "render_failed");
    assert!(err.message.contains("没在限时内渲染完"), "{}", err.message);
    assert!(err.hint.contains("via: auto"));
    // 有正文的页要渲染没成：交回没渲染的，写明
    let out = tk
        .call("web_fetch", &json!({"url": ARTICLE, "render": true}), &c)
        .unwrap();
    assert!(
        out.text.contains("渲染没成") && out.text.contains("南延段全长 12.6 公里"),
        "{}",
        out.text
    );
    assert_eq!(out.data["rendered"], false);
    assert!(
        out.data["render_error"]
            .as_str()
            .unwrap()
            .contains("模拟的渲染器没有这一页")
    );
}

#[test]
fn without_a_renderer_auto_stays_quiet_and_render_true_fails() {
    let fake = Arc::new(fake());
    let tk = tools::toolkit_with(web(&fake, false));
    let (host, cancel) = (LocalHost::default(), Cancel::new());
    let c = ctx(&host, &cancel, &TestKeys(None));
    let err = tk
        .call("web_fetch", &json!({"url": SHELL}), &c)
        .unwrap_err();
    assert_eq!(err.kind, "no_article", "没有渲染器就不渲染");
    let err = tk
        .call("web_fetch", &json!({"url": SHELL, "render": true}), &c)
        .unwrap_err();
    assert_eq!(err.kind, "render_failed");
    assert!(err.message.contains("只有 Mac 上有"), "{}", err.message);
    // App 关了渲染：模型给 render: true 也不渲染
    let mut off = web(&fake, true);
    off.fetch.render = RenderMode::Off;
    let tk = tools::toolkit_with(off);
    let err = tk
        .call("web_fetch", &json!({"url": SHELL, "render": true}), &c)
        .unwrap_err();
    assert_eq!(err.kind, "render_failed");
    let err = tk
        .call("web_fetch", &json!({"url": SHELL}), &c)
        .unwrap_err();
    assert_eq!(err.kind, "no_article");
    assert!(fake.renders().is_empty());
}

#[test]
fn rendered_pages_are_cached_apart_and_fresh_renders_again() {
    let fake = Arc::new(fake());
    let mut w = web(&fake, true);
    w.fetch.cache = Some(Arc::new(PageCache::new()));
    let tk = tools::toolkit_with(w);
    let (host, cancel) = (LocalHost::default(), Cancel::new());
    let c = ctx(&host, &cancel, &TestKeys(None));
    tk.call("web_fetch", &json!({"url": SHELL}), &c).unwrap();
    let again = tk
        .call("web_fetch", &json!({"url": SHELL, "offset": 100}), &c)
        .unwrap();
    assert!(again.text.contains("缓存里的"), "{}", again.text);
    assert_eq!(fake.renders().len(), 1, "接着读不再渲染");
    let gets = fake.requests().len();
    tk.call("web_fetch", &json!({"url": SHELL, "fresh": true}), &c)
        .unwrap();
    assert_eq!(fake.renders().len(), 2, "fresh 重新渲染");
    assert!(fake.requests().len() > gets, "fresh 也重抓原件");
}

#[test]
fn renders_that_leave_the_site_or_hit_the_deny_list_fail() {
    let fake = Arc::new(
        Fake::new()
            .page(SHELL, "text/html", fixture("spa-shell.html"))
            .rendered_at(SHELL, "https://elsewhere.example.net/landing", &dashboard()),
    );
    let tk = tools::toolkit_with(web(&fake, true));
    let (host, cancel) = (LocalHost::default(), Cancel::new());
    let c = ctx(&host, &cancel, &TestKeys(None));
    let err = tk
        .call("web_fetch", &json!({"url": SHELL}), &c)
        .unwrap_err();
    assert_eq!(err.kind, "render_failed");
    assert!(err.message.contains("别的网站"), "{}", err.message);

    let fake = Arc::new(
        Fake::new()
            .page(SHELL, "text/html", fixture("spa-shell.html"))
            .rendered_at(SHELL, "https://app.example.com/private/x", &dashboard()),
    );
    let mut w = web(&fake, true);
    w.fetch.rules = UrlRules {
        allow: Vec::new(),
        deny: vec!["app.example.com/private/".into()],
    };
    let err = tools::toolkit_with(w)
        .call("web_fetch", &json!({"url": SHELL}), &c)
        .unwrap_err();
    assert_eq!(err.kind, "url_blocked", "渲染完到了禁止名单里的网址");
    assert!(err.message.contains("/private/x"), "{}", err.message);
}

#[test]
fn markdown_versions_come_before_rendering() {
    let shell = String::from_utf8(fixture("spa-shell.html"))
        .unwrap()
        .replace(
            "</head>",
            r#"<link rel="alternate" type="text/markdown" href="/dashboard.md"></head>"#,
        );
    let fake = Arc::new(
        Fake::new()
            .page(SHELL, "text/html", shell)
            .reply(
                Method::Get,
                "https://app.example.com/dashboard.md",
                Response::with(
                    200,
                    "text/markdown",
                    format!(
                        "# 仪表盘说明\n\n{}",
                        "网站自己给的 Markdown 版正文。".repeat(30)
                    ),
                ),
            )
            .rendered(SHELL, &dashboard()),
    );
    let tk = tools::toolkit_with(web(&fake, true));
    let (host, cancel) = (LocalHost::default(), Cancel::new());
    let c = ctx(&host, &cancel, &TestKeys(None));
    let out = tk.call("web_fetch", &json!({"url": SHELL}), &c).unwrap();
    assert!(out.data["markdown_source"].is_string(), "{}", out.text);
    assert!(fake.renders().is_empty(), "有 Markdown 版就不渲染");
    let out = tk
        .call("web_fetch", &json!({"url": SHELL, "render": true}), &c)
        .unwrap();
    assert_eq!(out.data["rendered"], true, "render: true 直接渲染");
}

#[test]
fn fetch_article_renders_through_the_rust_api() {
    let fake = Arc::new(fake());
    let opts = FetchOptions {
        renderer: Some(fake.clone()),
        ..FetchOptions::default()
    };
    let got = fetch_article(
        SHELL,
        &opts,
        fake.as_ref(),
        &Cancel::new(),
        &ExtractOptions::default(),
        1,
    )
    .unwrap();
    let r = got.rendering.unwrap();
    assert_eq!((r.by.as_str(), r.asked, r.failed), ("WebKit", false, None));
    assert!(got.article.markdown.contains("本月新增用户"));
    assert_eq!(got.first.url, SHELL, "first 是没渲染的原件");
    // 不交渲染器：照旧交回空正文
    let got = fetch_article(
        SHELL,
        &FetchOptions::default(),
        fake.as_ref(),
        &Cancel::new(),
        &ExtractOptions::default(),
        1,
    )
    .unwrap();
    assert!(got.rendering.is_none() && got.article.markdown.trim().is_empty());
    // 库里直接渲染：没有渲染器报 Unsupported
    assert_eq!(
        engine_web::render(
            SHELL,
            &FetchOptions::default(),
            fake.as_ref(),
            &Cancel::new()
        ),
        Err(Error::Unsupported)
    );
    // 内网照拦（渲染之前查）
    let private = Fake::new().host("intranet.example.com", "10.0.0.5");
    assert_eq!(
        engine_web::render(
            "https://intranet.example.com/",
            &opts,
            &private,
            &Cancel::new()
        ),
        Err(Error::PrivateAddress)
    );
}

/// 以前在 `pending-examples.json` 里的第二条：没有 Tavily 密钥时 `via: auto` 交 App 的后备。
#[test]
fn auto_falls_back_to_the_app_without_a_tavily_key() {
    let fake = Arc::new(fake());
    let fallback =
        AppFallback::ok("# 商品 42\n\n这件商品的说明是 App 的后备取回来的，写得够长才像正文。");
    let mut w = web(&fake, true);
    w.fallback = Some(fallback.clone());
    let tk = tools::toolkit_with(w);
    let (host, cancel) = (LocalHost::default(), Cancel::new());
    let c = ctx(&host, &cancel, &TestKeys(None));
    let out = tk
        .call("web_fetch", &json!({"url": SHOP, "via": "auto"}), &c)
        .unwrap();
    assert_eq!(out.data["via"], "app");
    assert_eq!(out.data["fallback"], "Claude web_fetch");
    assert!(
        out.data["fallback_from"]
            .as_str()
            .unwrap()
            .contains("验证页"),
        "{}",
        out.data
    );
    assert!(out.text.contains("来自：App 的后备（Claude web_fetch"));
    assert!(out.usage.is_none());
    assert_eq!(*fallback.asked.lock().unwrap(), [SHOP]);
    // via: local 不用后备
    let err = tk.call("web_fetch", &json!({"url": SHOP}), &c).unwrap_err();
    assert_eq!(err.kind, "bot_check");
    assert_eq!(fallback.asked.lock().unwrap().len(), 1);
}

#[test]
fn tavily_comes_before_the_app_and_a_failed_fallback_reports_both() {
    // Tavily 回了空的：交 App 的后备，Tavily 的点数照记
    let fake = Arc::new(fake().reply(
        Method::Post,
        "https://api.tavily.com/extract",
        Response::with(
            200,
            "application/json",
            json!({"results": [], "failed_results": [{"url": SHOP, "error": "blocked"}], "usage": {"credits": 1}}).to_string(),
        ),
    ));
    let fallback =
        AppFallback::ok("# 商品 42\n\n这件商品的说明是 App 的后备取回来的，写得够长才像正文。");
    let mut w = web(&fake, true);
    w.fallback = Some(fallback.clone());
    let tk = tools::toolkit_with(w);
    let (host, cancel) = (LocalHost { yes: true }, Cancel::new());
    let c = ctx(&host, &cancel, &TestKeys(Some("tvly-test")));
    let out = tk
        .call("web_fetch", &json!({"url": SHOP, "via": "auto"}), &c)
        .unwrap();
    assert_eq!(out.data["via"], "app");
    assert!(
        out.data["fallback_from"]
            .as_str()
            .unwrap()
            .contains("Tavily 也没取到")
    );
    assert_eq!(out.usage.as_ref().map(|u| u.units), Some(1.0));
    // 后备也没成：报本机的错，说明里接上后备的原因
    let mut w = web(&fake, true);
    w.fallback = Some(AppFallback::failing());
    let err = tools::toolkit_with(w)
        .call("web_fetch", &json!({"url": SHOP, "via": "auto"}), &c)
        .unwrap_err();
    assert_eq!(err.kind, "bot_check");
    assert!(
        err.message.contains("Cloudflare") && err.message.contains("模型这次没取到"),
        "{}",
        err.message
    );
    assert!(err.usage.is_some(), "Tavily 花了的照记");
}

#[test]
fn several_urls_use_the_fallback_one_by_one() {
    let fake = Arc::new(fake());
    let fallback =
        AppFallback::ok("# 商品 42\n\n这件商品的说明是 App 的后备取回来的，写得够长才像正文。");
    let mut w = web(&fake, true);
    w.fallback = Some(fallback.clone());
    let tk = tools::toolkit_with(w);
    let (host, cancel) = (LocalHost::default(), Cancel::new());
    let c = ctx(&host, &cancel, &TestKeys(None));
    let out = tk
        .call(
            "web_fetch",
            &json!({"urls": [ARTICLE, SHOP, SHELL], "via": "auto"}),
            &c,
        )
        .unwrap();
    assert_eq!(out.data["ok"], 3, "{}", out.text);
    let results = out.data["results"].as_array().unwrap();
    assert_eq!(results[0]["via"], "local");
    assert_eq!(results[1]["via"], "app");
    assert_eq!(results[2]["rendered"], true);
    assert_eq!(*fallback.asked.lock().unwrap(), [SHOP]);
}

/// 会走代理的渲染器记下代理；不会的（trait 默认）不拿来用。
struct Proxied {
    honest: bool,
    seen: Mutex<Vec<Option<String>>>,
}

impl Renderer for Proxied {
    fn name(&self) -> &str {
        "Proxied"
    }

    fn uses_proxy(&self) -> bool {
        self.honest
    }

    fn render(&self, job: &RenderJob<'_>, _: &Cancel) -> Result<RenderedPage, Error> {
        self.seen.lock().unwrap().push(job.proxy.map(str::to_owned));
        Ok(RenderedPage {
            url: job.url.to_string(),
            html: dashboard(),
            truncated: false,
        })
    }
}

#[test]
fn renderers_get_the_app_proxy_or_do_not_run() {
    for (honest, proxy) in [
        (true, None),
        (false, None),
        (true, Some("socks5://127.0.0.1:1080")),
        (false, Some("socks5://127.0.0.1:1080")),
    ] {
        let renderer = Arc::new(Proxied {
            honest,
            seen: Mutex::default(),
        });
        let opts = FetchOptions {
            proxy: proxy.map(str::to_owned),
            renderer: Some(renderer.clone()),
            ..FetchOptions::default()
        };
        let got = render(SHELL, &opts, &fake(), &Cancel::new());
        let seen = renderer.seen.lock().unwrap();
        if honest || proxy.is_none() {
            assert!(got.is_ok());
            assert_eq!(*seen, [proxy.map(str::to_owned)]);
        } else {
            assert!(matches!(got, Err(Error::RenderFailed { .. })), "{got:?}");
            assert!(seen.is_empty());
        }
    }
}

#[test]
fn rendered_agent() {
    let fake = Arc::new(fake());
    let mut opts = FetchOptions {
        renderer: Some(fake.clone()),
        cache: Some(Arc::new(PageCache::new())),
        ..Default::default()
    };
    for agent in ["A/1", "B/2", "B/2"] {
        opts.user_agent = agent.into();
        render(SHELL, &opts, fake.as_ref(), &Cancel::new()).unwrap();
    }
    assert_eq!(fake.renders().len(), 2);
}
