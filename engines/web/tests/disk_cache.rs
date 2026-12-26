//! 磁盘上的缓存、robots.txt、站点间隔跨调用有效（`docs/design.md` §8）。几份 `PageCache::on_disk` 指同一个
//! 临时目录，当作几个 `engine` 进程；模拟服务数请求次数，不连外网，不碰真的缓存目录。
#![cfg(feature = "fake")]

use engine_web::engine_core::Cancel;
use engine_web::engine_core::call::{Ctx, Keys, LocalHost, Zeroizing};
use engine_web::engine_core::spend::Ledger;
use engine_web::tools::{self, Web};
use engine_web::transport::{Method, Response};
use engine_web::{Error, Fake, FetchOptions, Origin, PageCache, fetch};
use serde_json::{Map, json};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const A: &str = "https://news.example.com/a.html";
const B: &str = "https://news.example.com/b.html";
const C: &str = "https://news.example.com/c.html";

struct TavilyKey;

impl Keys for TavilyKey {
    fn get(&self, name: &str) -> Option<Zeroizing<String>> {
        (name == "tavily").then(|| Zeroizing::new("tavily-test".into()))
    }
}

fn site() -> Arc<Fake> {
    let mut fake = Fake::new();
    for (url, body) in [(A, "<p>甲</p>"), (B, "<p>乙</p>"), (C, "<p>丙</p>")] {
        fake = fake.page(url, "text/html; charset=utf-8", body);
    }
    for i in 0..40 {
        fake = fake.page(
            &format!("https://news.example.com/n/{i}.html"),
            "text/html",
            format!("<p>第 {i} 页</p>"),
        );
    }
    Arc::new(
        fake.redirect("https://news.example.com/old.html", A)
            .page(
                "https://docs.example.org/robots.txt",
                "text/plain",
                "User-agent: pith\nDisallow: /private/\n",
            )
            .page(
                "https://docs.example.org/private/x",
                "text/html",
                "<p>私</p>",
            )
            .page(
                "https://docs.example.org/robots-hit",
                "text/html",
                "<p>公</p>",
            ),
    )
}

fn hits(fake: &Fake, url: &str) -> usize {
    fake.requests()
        .iter()
        .filter(|r| r.method == Method::Get && r.url == url)
        .count()
}

fn opts(cache: PageCache) -> FetchOptions {
    FetchOptions {
        cache: Some(Arc::new(cache)),
        ..FetchOptions::default()
    }
}

fn get(url: &str, o: &FetchOptions, fake: &Fake) -> engine_web::Fetched {
    fetch(url, o, fake, &Cancel::new()).unwrap()
}

#[test]
fn another_process_reads_what_one_stored() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = site();
    let first = opts(PageCache::on_disk(tmp.path()));
    let got = get(A, &first, &fake);
    assert!(got.cached_at.is_none());
    // 另一份（另一个进程）指同一个目录
    let second = opts(PageCache::on_disk(tmp.path()));
    let hit = get(A, &second, &fake);
    assert!(hit.cached_at.is_some(), "跨进程命中");
    assert_eq!(hit.bytes, got.bytes);
    assert_eq!(hits(&fake, A), 1);
    // 跳转过的：两个网址都指同一份
    get("https://news.example.com/old.html", &first, &fake);
    let via_old = get("https://news.example.com/old.html", &second, &fake);
    assert_eq!(via_old.redirects, ["https://news.example.com/old.html"]);
    assert_eq!(via_old.url, A);
    assert_eq!(hits(&fake, A), 2, "重抓旧网址时跟到了 A");
    let direct = get(A, &second, &fake);
    assert!(direct.redirects.is_empty() && direct.cached_at.is_some());
    assert_eq!(second.cache.as_ref().unwrap().len(), 1);
    // fresh 重抓，换掉旧的
    let fresh = FetchOptions {
        fresh: true,
        ..second.clone()
    };
    assert!(get(A, &fresh, &fake).cached_at.is_none());
    assert_eq!(hits(&fake, A), 3);
    // forget、clear
    second.cache.as_ref().unwrap().forget(A);
    assert!(get(A, &first, &fake).cached_at.is_none());
    first.cache.as_ref().unwrap().clear();
    assert!(first.cache.as_ref().unwrap().is_empty());
}

#[test]
fn expiry_and_limits_drop_the_oldest() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = site();
    let short = opts(PageCache::on_disk_with_limits(
        tmp.path(),
        Duration::from_millis(80),
        10,
        1 << 20,
    ));
    get(A, &short, &fake);
    assert!(get(A, &short, &fake).cached_at.is_some());
    std::thread::sleep(Duration::from_millis(120));
    assert!(get(A, &short, &fake).cached_at.is_none(), "过期了重抓");

    let tmp = tempfile::tempdir().unwrap();
    let two = opts(PageCache::on_disk_with_limits(
        tmp.path(),
        PageCache::TTL,
        2,
        1 << 20,
    ));
    get(A, &two, &fake);
    std::thread::sleep(Duration::from_millis(5));
    get(B, &two, &fake);
    std::thread::sleep(Duration::from_millis(5));
    get(C, &two, &fake);
    let cache = two.cache.as_ref().unwrap();
    assert_eq!(cache.len(), 2);
    assert!(get(A, &two, &fake).cached_at.is_none(), "最早存的 A 被扔了");
    assert_eq!(page_files(tmp.path()), 2, "扔掉的页文件也删了");

    // 比总上限还大的不存
    let tmp = tempfile::tempdir().unwrap();
    let tiny = opts(PageCache::on_disk_with_limits(
        tmp.path(),
        PageCache::TTL,
        10,
        4,
    ));
    get(A, &tiny, &fake);
    assert!(get(A, &tiny, &fake).cached_at.is_none());
}

fn page_files(dir: &Path) -> usize {
    std::fs::read_dir(dir.join("pages"))
        .map(|l| {
            l.flatten()
                .filter(|e| !e.file_name().to_string_lossy().ends_with(".tmp"))
                .count()
        })
        .unwrap_or(0)
}

#[test]
fn a_broken_index_is_rebuilt_and_a_held_lock_only_skips_the_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = site();
    let o = opts(PageCache::on_disk(tmp.path()));
    get(A, &o, &fake);
    std::fs::write(tmp.path().join("pages.json"), b"{not json").unwrap();
    assert!(get(A, &o, &fake).cached_at.is_none(), "读不懂当没有");
    assert!(get(A, &o, &fake).cached_at.is_some(), "重抓时重建了");
    assert_eq!(page_files(tmp.path()), 1, "旧的页文件清掉了");

    // 别人一直拿着锁：等 2 秒后照常抓，不报错
    let lock = std::fs::File::open(tmp.path().join("lock")).unwrap();
    lock.lock().unwrap();
    let start = Instant::now();
    let got = get(B, &o, &fake);
    assert!(got.cached_at.is_none());
    assert!(start.elapsed() >= Duration::from_secs(2));
    drop(lock);
    assert!(get(B, &o, &fake).cached_at.is_none(), "拿不到锁时没存");
}

#[test]
fn processes_writing_at_once_do_not_break_the_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = site();
    let workers: Vec<_> = (0..4)
        .map(|w| {
            let dir = tmp.path().to_path_buf();
            let fake = fake.clone();
            std::thread::spawn(move || {
                // 每个线程自己开一份，当一个进程
                let o = opts(PageCache::on_disk(&dir));
                for round in 0..2 {
                    for i in 0..40 {
                        let i = (i + w * 10) % 40;
                        let url = format!("https://news.example.com/n/{i}.html");
                        let got = fetch(&url, &o, fake.as_ref(), &Cancel::new()).unwrap();
                        assert_eq!(
                            got.bytes,
                            format!("<p>第 {i} 页</p>").as_bytes(),
                            "第 {round} 轮 {url}"
                        );
                    }
                }
            })
        })
        .collect();
    for w in workers {
        w.join().unwrap();
    }
    let index: serde_json::Value =
        serde_json::from_slice(&std::fs::read(tmp.path().join("pages.json")).unwrap()).unwrap();
    let pages = index["pages"].as_object().unwrap();
    assert_eq!(pages.len(), 40, "每页一份");
    assert_eq!(page_files(tmp.path()), 40, "没有多出来、少掉的页文件");
    let o = opts(PageCache::on_disk(tmp.path()));
    for i in 0..40 {
        let got = get(&format!("https://news.example.com/n/{i}.html"), &o, &fake);
        assert!(got.cached_at.is_some());
        assert_eq!(got.bytes, format!("<p>第 {i} 页</p>").as_bytes());
    }
}

#[test]
fn pages_fetched_with_cookies_never_reach_the_disk() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = site();
    let mut o = opts(PageCache::on_disk(tmp.path()));
    o.headers = vec![("Cookie".into(), Zeroizing::new("sid=secret".into()))];
    get(A, &o, &fake);
    get(A, &o, &fake);
    assert_eq!(hits(&fake, A), 2);
    assert_eq!(page_files(tmp.path()), 0);
    // Accept-Language 不算
    o.headers = vec![("Accept-Language".into(), Zeroizing::new("zh-CN".into()))];
    get(A, &o, &fake);
    assert!(get(A, &o, &fake).cached_at.is_some());
    // 内存里的缓存照旧由 App 管（带 Cookie 也存）
    let mut mem = opts(PageCache::new());
    mem.headers = vec![("Cookie".into(), Zeroizing::new("sid=secret".into()))];
    get(B, &mem, &fake);
    assert!(get(B, &mem, &fake).cached_at.is_some());
}

#[test]
fn robots_txt_is_shared_but_read_for_each_caller() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = site();
    let model = |ua: &str| FetchOptions {
        origin: Origin::Model,
        user_agent: ua.into(),
        ..opts(PageCache::on_disk(tmp.path()))
    };
    let engine = model("engine-web/1.2.0");
    let pith = model("Pith/2.0.0");
    get("https://docs.example.org/private/x", &engine, &fake);
    assert!(matches!(
        fetch(
            "https://docs.example.org/private/x",
            &pith,
            fake.as_ref(),
            &Cancel::new()
        ),
        Err(Error::RobotsDisallowed { .. })
    ));
    get("https://docs.example.org/robots-hit", &pith, &fake);
    assert_eq!(
        hits(&fake, "https://docs.example.org/robots.txt"),
        1,
        "robots.txt 只取一次，存的是原文"
    );
}

#[test]
fn the_command_toolkit_reads_its_context() {
    let ok = |web: serde_json::Value| {
        Web::from_context(
            "测试",
            Ledger::Off,
            &serde_json::from_value::<Map<_, _>>(web).unwrap(),
        )
    };
    let web = ok(json!({})).unwrap();
    assert_eq!(web.app, "测试");
    assert!(web.fetch.cache.as_ref().unwrap().on_disk_dir().is_some());
    assert!(web.fetch.pacer.is_some());
    assert!(web.seen.is_none() && !web.app_article);
    let web = ok(json!({"cache": false, "article": true, "seen_urls": [A]})).unwrap();
    assert!(web.fetch.cache.is_none());
    assert!(web.fetch.pacer.is_some(), "间隔不跟着关");
    assert!(web.app_article && web.seen.as_ref().unwrap().contains(A));
    assert!(ok(json!({"cache": "no"})).is_err());
    assert!(ok(json!({"other": 1})).err().unwrap().contains("other"));
}

#[test]
fn reading_on_in_a_new_call_does_not_refetch() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = site();
    let call = || {
        let mut web = Web::new(fake.clone());
        web.fetch.cache = Some(Arc::new(PageCache::on_disk(tmp.path())));
        tools::toolkit_with(web)
            .call(
                "web_fetch",
                &json!({"url": A}),
                &LocalHost::default().ctx(&Cancel::new()),
            )
            .unwrap()
    };
    // 每次一份新的工具包，当两次 engine 调用
    assert!(!call().text.contains("缓存："));
    let again = call();
    assert!(again.text.contains("缓存："), "{}", again.text);
    assert!(again.data["cached_at"].is_string());
    assert_eq!(hits(&fake, A), 1);
}

#[test]
fn a_declared_oversized_original_says_how_big_and_never_goes_to_paid_services() {
    let url = "https://papers.example.org/big.pdf";
    let pdf = Response::with(200, "application/pdf", b"%PDF-1.7\n".to_vec())
        .header("Content-Length", "734003200");
    let fake = Arc::new(Fake::new().reply(Method::Get, url, pdf));
    let toolkit = tools::toolkit_with(Web::new(fake.clone()));
    let cancel = Cancel::new();
    let host = LocalHost::default();
    let ctx = Ctx {
        keys: &TavilyKey,
        ..host.ctx(&cancel)
    };
    for (tool, args) in [
        ("web_fetch", json!({"url": url})),
        ("web_fetch", json!({"url": url, "via": "auto"})),
        ("web_find", json!({"url": url, "query": "x"})),
    ] {
        let e = toolkit.call(tool, &args, &ctx).unwrap_err();
        assert_eq!(e.kind, "file_too_large", "{args}");
        assert_eq!(
            e.message,
            "这份文件（PDF）有 700.0 MB，超过 10.0 MB 的上限，没有下载。"
        );
        assert!(!e.retry && e.hint.contains("浏览器里下载"));
    }
    assert!(fake.requests().iter().all(|r| r.method == Method::Get));
}

#[test]
fn an_oversized_original_is_not_handed_back_in_part() {
    let mut pdf = b"%PDF-1.7\n".to_vec();
    pdf.resize(4096, b' ');
    let fake = Arc::new(
        Fake::new()
            .page("https://papers.example.org/big.pdf", "application/pdf", pdf)
            .page(
                "https://news.example.com/long.html",
                "text/html",
                format!("<title>长</title><p>{}</p>", "字".repeat(2000)),
            ),
    );
    let mut web = Web::new(fake);
    web.fetch.max_bytes = 2048;
    let toolkit = tools::toolkit_with(web);
    let ctx = LocalHost::default();
    let cancel = Cancel::new();
    let e = toolkit
        .call(
            "web_fetch",
            &json!({"url": "https://papers.example.org/big.pdf"}),
            &ctx.ctx(&cancel),
        )
        .unwrap_err();
    assert_eq!(e.kind, "file_too_large");
    assert_eq!(e.message, "这份文件（PDF）超过 2 KB 的上限，没有交回半截。");
    assert!(!e.retry && e.hint.contains("浏览器里下载"));
    // urls 里只算那一节
    let out = toolkit
        .call(
            "web_fetch",
            &json!({"urls": ["https://papers.example.org/big.pdf", "https://news.example.com/long.html"]}),
            &ctx.ctx(&cancel),
        )
        .unwrap();
    assert!(
        out.text.contains("没取到（file_too_large）"),
        "{}",
        out.text
    );
    assert!(out.attachments.is_empty());
    // 网页超了照旧读前面
    let page = toolkit
        .call(
            "web_fetch",
            &json!({"url": "https://news.example.com/long.html"}),
            &ctx.ctx(&cancel),
        )
        .unwrap();
    assert_eq!(page.data["body_truncated"], true);
    assert!(page.text.contains("只读了前面一部分"));
    let found = toolkit
        .call(
            "web_find",
            &json!({"url": "https://news.example.com/long.html", "query": "字字"}),
            &ctx.ctx(&cancel),
        )
        .unwrap();
    assert!(found.text.contains("只在前面那部分里找"), "{}", found.text);
}
