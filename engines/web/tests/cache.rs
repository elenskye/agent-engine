//! App 持有的缓存（`PageCache`）和段落的稳定编号（`Block::key`）。模拟服务数请求次数，不连外网。
#![cfg(feature = "fake")]

use engine_web::engine_core::Cancel;
use engine_web::engine_core::call::{LocalHost, Zeroizing};
use engine_web::tools::{self, Web};
use engine_web::transport::Method;
use engine_web::{Error, ExtractOptions, Fake, FetchOptions, HostPacer, PageCache, extract, fetch};
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};

const ARTICLE: &str = "https://news.example.com/city/2026/line5-south.html";

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("tests/fixtures/html/{name}")).unwrap()
}

fn story(n: u32) -> String {
    if n == 1 {
        "https://news.example.com/city/2026/metro-history.html".into()
    } else {
        format!("https://news.example.com/city/2026/metro-history_{n}.html")
    }
}

fn fake() -> Arc<Fake> {
    let mut fake = Fake::new()
        .page(ARTICLE, "text/html; charset=utf-8", fixture("zh-news.html"))
        .redirect(
            "https://news.example.com/old/line5.html",
            "/city/2026/line5-south.html",
        );
    for n in 1..=3 {
        fake = fake.page(
            &story(n),
            "text/html; charset=utf-8",
            fixture(&format!("story-{n}.html")),
        );
    }
    Arc::new(fake)
}

/// 发到这个网址的请求有几次。
fn hits(fake: &Fake, url: &str) -> usize {
    fake.requests()
        .iter()
        .filter(|r| r.method == Method::Get && r.url == url)
        .count()
}

fn cached_toolkit(fake: Arc<Fake>) -> engine_web::engine_core::call::Toolkit<Web> {
    let mut web = Web::new(fake);
    web.fetch.cache = Some(Arc::new(PageCache::new()));
    tools::toolkit_with(web)
}

#[test]
fn reading_on_with_offset_and_finding_after_fetching_do_not_refetch() {
    let fake = fake();
    let tk = cached_toolkit(fake.clone());
    let host = LocalHost::default();
    let cancel = Cancel::new();
    let ctx = host.ctx(&cancel);

    let first = tk
        .call(
            "web_fetch",
            &json!({"url": ARTICLE, "max_chars": 500}),
            &ctx,
        )
        .unwrap();
    assert!(!first.text.contains("缓存："), "第一次是现抓的");
    assert!(first.data.get("cached_at").is_none());
    let next = first.next.clone().expect("没交完");
    let second = tk.call("web_fetch", &next, &ctx).unwrap();
    assert_eq!(hits(&fake, ARTICLE), 1, "接着读不重抓");
    assert!(
        second.text.contains(
            "缓存：刚才（不到 1 分钟前）取的（App 的缓存，没有重抓；要最新的加 fresh: true）"
        ),
        "{}",
        second.text
    );
    assert!(second.data["cached_at"].as_str().unwrap().ends_with('Z'));

    let found = tk
        .call(
            "web_find",
            &json!({"url": ARTICLE, "query": "起步 2 元可乘 6 公里"}),
            &ctx,
        )
        .unwrap();
    assert_eq!(
        hits(&fake, ARTICLE),
        1,
        "web_find 跟在 web_fetch 后面不重抓"
    );
    assert_eq!(found.data["total"], 1);
    assert!(found.text.contains("缓存："));

    let fresh = tk
        .call("web_fetch", &json!({"url": ARTICLE, "fresh": true}), &ctx)
        .unwrap();
    assert_eq!(hits(&fake, ARTICLE), 2, "fresh 重抓");
    assert!(!fresh.text.contains("缓存："));
    assert!(fresh.data.get("cached_at").is_none());
    tk.call("web_fetch", &json!({"url": ARTICLE}), &ctx)
        .unwrap();
    assert_eq!(hits(&fake, ARTICLE), 2, "重抓的换掉了旧的，接着用");
}

#[test]
fn merged_pages_are_read_on_from_the_cache() {
    let fake = fake();
    let tk = cached_toolkit(fake.clone());
    let host = LocalHost::default();
    let cancel = Cancel::new();
    let ctx = host.ctx(&cancel);
    let first = tk
        .call(
            "web_fetch",
            &json!({"url": story(1), "max_chars": 800}),
            &ctx,
        )
        .unwrap();
    assert!(first.text.contains("多页：合成了 3 页"));
    let mut next = first.next.clone().expect("没交完");
    loop {
        let out = tk.call("web_fetch", &next, &ctx).unwrap();
        match out.next {
            Some(n) => next = n,
            None => break,
        }
    }
    for n in 1..=3 {
        assert_eq!(hits(&fake, &story(n)), 1, "第 {n} 页只抓了一次");
    }
}

#[test]
fn without_a_cache_every_call_fetches() {
    let fake = fake();
    let tk = tools::toolkit_with(Web::new(fake.clone()));
    let host = LocalHost::default();
    let cancel = Cancel::new();
    let ctx = host.ctx(&cancel);
    for _ in 0..2 {
        let out = tk
            .call("web_fetch", &json!({"url": ARTICLE}), &ctx)
            .unwrap();
        assert!(!out.text.contains("缓存："));
    }
    let fresh = tk
        .call("web_fetch", &json!({"url": ARTICLE, "fresh": true}), &ctx)
        .unwrap();
    assert!(fresh.text.contains("南延段全长 12.6 公里"));
    assert_eq!(hits(&fake, ARTICLE), 3, "v0.4 的行为不变");
}

#[test]
fn hits_skip_the_network_and_the_pacer_but_keep_the_rules() {
    let fake = fake();
    let cache = Arc::new(PageCache::new());
    let opts = FetchOptions {
        cache: Some(cache.clone()),
        pacer: Some(Arc::new(HostPacer::new(Duration::from_millis(400)))),
        ..FetchOptions::default()
    };
    let cancel = Cancel::new();
    let old = "https://news.example.com/old/line5.html";
    let got = fetch(old, &opts, fake.as_ref(), &cancel).unwrap();
    assert_eq!(got.url, ARTICLE);
    assert!(got.cached_at.is_none());
    let start = Instant::now();
    let again = fetch(old, &opts, fake.as_ref(), &cancel).unwrap();
    let direct = fetch(ARTICLE, &opts, fake.as_ref(), &cancel).unwrap();
    assert!(
        start.elapsed() < Duration::from_millis(200),
        "命中不等 HostPacer"
    );
    assert_eq!(again.redirects, [old], "跳转照记");
    assert!(again.cached_at.is_some() && direct.cached_at.is_some());
    assert!(direct.redirects.is_empty(), "直接问最后的网址：没有跳转");
    assert_eq!(direct.bytes, got.bytes);
    assert_eq!(
        hits(&fake, old) + hits(&fake, ARTICLE),
        2,
        "只抓了一次（一跳 + 一页）"
    );
    assert_eq!(cache.len(), 1);

    // 取消照查
    let stop = Cancel::new();
    stop.cancel();
    assert_eq!(
        fetch(ARTICLE, &opts, fake.as_ref(), &stop).unwrap_err(),
        Error::Cancelled
    );
}

#[test]
fn pages_fetched_with_looser_rules_are_not_served_under_stricter_ones() {
    let fake = Arc::new(
        Fake::new()
            .host("wiki.corp.example", "10.0.0.7")
            .page(
                "https://wiki.corp.example/a",
                "text/html",
                "<p>内网的页</p>",
            )
            .redirect(
                "https://news.example.com/go/partner",
                "https://partner.example.org/line5",
            )
            .page(
                "https://partner.example.org/line5",
                "text/html",
                "<p>合作方的页</p>",
            ),
    );
    let cache = Some(Arc::new(PageCache::new()));
    let cancel = Cancel::new();
    let loose = FetchOptions {
        cache: cache.clone(),
        allow_private: true,
        follow_other_sites: true,
        ..FetchOptions::default()
    };
    let strict = FetchOptions {
        cache,
        ..FetchOptions::default()
    };
    fetch(
        "https://wiki.corp.example/a",
        &loose,
        fake.as_ref(),
        &cancel,
    )
    .unwrap();
    assert_eq!(
        fetch(
            "https://wiki.corp.example/a",
            &strict,
            fake.as_ref(),
            &cancel
        )
        .unwrap_err(),
        Error::PrivateAddress,
        "放开内网抓的，这次不放开就照规矩拒"
    );
    fetch(
        "https://news.example.com/go/partner",
        &loose,
        fake.as_ref(),
        &cancel,
    )
    .unwrap();
    assert!(matches!(
        fetch(
            "https://news.example.com/go/partner",
            &strict,
            fake.as_ref(),
            &cancel
        ),
        Err(Error::RedirectElsewhere { .. })
    ));
    assert!(
        fetch(
            "https://news.example.com/go/partner",
            &loose,
            fake.as_ref(),
            &cancel
        )
        .unwrap()
        .cached_at
        .is_some(),
        "同样放开的照用"
    );
}

#[test]
fn paragraph_keys_survive_edits_elsewhere_on_the_page() {
    let page = |paras: &[&str]| {
        let body: String = paras.iter().map(|p| format!("<p>{p}</p>")).collect();
        format!(
            "<html><head><title>河边的城</title></head><body><article><h1>河边的城</h1><h2>水</h2>{body}</article></body></html>"
        )
    };
    let get = |html: String| {
        extract(
            html.as_bytes(),
            None,
            "https://news.example.com/river.html",
            &ExtractOptions::default(),
        )
        .unwrap()
    };
    let a = "河水在三月里涨起来，渡口的船一天要走二十趟，码头上的人从天亮忙到天黑。";
    let b = "四月以后水退下去，河滩上露出一片一片的鹅卵石，孩子们在上面跑来跑去。";
    let c = "到了秋天，岸边的芦苇都白了头，风一吹就像下了一场不会落地的雪。";
    let before = get(page(&[a, b, c]));
    let after = get(page(&[
        "新加的一段：今年的汛期比往年来得早。",
        a,
        "四月以后水退下去了。",
        c,
    ]));
    let key = |art: &engine_web::Article, text: &str| {
        art.blocks
            .iter()
            .find(|blk| blk.text == text)
            .map(|blk| blk.key.clone())
            .unwrap()
    };
    assert_eq!(key(&before, a), key(&after, a), "前面插了一段，编号不变");
    assert_eq!(
        key(&before, c),
        key(&after, c),
        "中间改了一段，后面的编号不变"
    );
    assert_eq!(key(&before, a).len(), 8);
    assert_eq!(
        key(&before, a),
        engine_web::engine_core::stable_id::of(a),
        "和 engine-txt 同一个算法"
    );
    let changed = after
        .blocks
        .iter()
        .find(|blk| blk.text.starts_with("四月"))
        .unwrap();
    assert_ne!(changed.key, key(&before, b), "改了字的编号变");
    // 段号挪了，编号没挪
    let pa = |art: &engine_web::Article| {
        art.blocks
            .iter()
            .find(|blk| blk.text == a)
            .unwrap()
            .paragraph
    };
    assert_eq!(pa(&after), pa(&before) + 1);
}

#[test]
fn tools_hand_keys_in_data_only() {
    let fake = fake();
    let tk = cached_toolkit(fake);
    let host = LocalHost::default();
    let cancel = Cancel::new();
    let ctx = host.ctx(&cancel);
    let page = tk
        .call("web_fetch", &json!({"url": ARTICLE}), &ctx)
        .unwrap();
    let keys: Vec<&str> = page.data["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k.as_str().unwrap())
        .collect();
    assert_eq!(keys.len() as u64, page.data["blocks"].as_u64().unwrap());
    assert!(
        keys.iter().all(|k| !page.text.contains(k)),
        "编号不进给模型的文字"
    );
    let found = tk
        .call(
            "web_find",
            &json!({"url": ARTICLE, "query": "起步 2 元可乘 6 公里"}),
            &ctx,
        )
        .unwrap();
    let hit = &found.data["hits"][0];
    let n = hit["location"]["paragraph"].as_u64().unwrap() as usize;
    assert_eq!(
        hit["key"].as_str().unwrap(),
        keys[n - 1],
        "web_find 的编号和 web_fetch 的对得上"
    );
    assert!(!found.text.contains(keys[n - 1]));

    // 合了几页的整篇不重
    let merged = tk
        .call("web_fetch", &json!({"url": story(1)}), &ctx)
        .unwrap();
    let all: Vec<&str> = merged.data["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k.as_str().unwrap())
        .collect();
    let unique: std::collections::HashSet<&&str> = all.iter().collect();
    assert_eq!(unique.len(), all.len());
}

#[test]
fn each_set_of_request_headers_has_its_own_copy() {
    let tmp = tempfile::tempdir().unwrap();
    for cache in [PageCache::new(), PageCache::on_disk(tmp.path())] {
        let on_disk = cache.on_disk_dir().is_some();
        let fake = fake();
        let cache = Arc::new(cache);
        let with = |agent: Option<&str>, headers: &[(&str, &str)], markdown| {
            let mut o = FetchOptions {
                cache: Some(cache.clone()),
                markdown,
                ..FetchOptions::default()
            };
            if let Some(agent) = agent {
                o.user_agent = agent.into();
            }
            for (name, value) in headers {
                o.headers
                    .push((name.to_string(), Zeroizing::new(value.to_string())));
            }
            o
        };
        let get = |o: &FetchOptions| {
            fetch(ARTICLE, o, &*fake, &Cancel::new())
                .unwrap()
                .cached_at
                .is_some()
        };
        let mut kinds = vec![
            with(None, &[], false),
            with(None, &[], true),
            with(Some("App/2"), &[], false),
            with(None, &[("Accept-Language", "zh")], false),
            with(None, &[("Accept-Language", "en")], false),
        ];
        // 带 Cookie 的磁盘上本来就不存
        if !on_disk {
            kinds.push(with(None, &[("Cookie", "id=secret-one")], false));
            kinds.push(with(None, &[("Cookie", "id=secret-two")], false));
        }
        for (i, o) in kinds.iter().enumerate() {
            assert!(!get(o), "第 {i} 套第一次要抓");
        }
        for (i, o) in kinds.iter().enumerate() {
            assert!(get(o), "第 {i} 套第二次从缓存拿");
        }
        assert_eq!(cache.len(), kinds.len());
        // forget 连各套请求头的一起扔，别的网址留着
        fetch(&story(1), &kinds[2], &*fake, &Cancel::new()).unwrap();
        cache.forget(ARTICLE);
        assert_eq!(cache.len(), 1);
    }
    let index = std::fs::read_to_string(tmp.path().join("pages.json")).unwrap();
    assert!(!index.contains("App/2"), "只存摘要");
}
