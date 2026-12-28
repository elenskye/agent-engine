//! 抓取的规矩（模拟服务，不连外网）：跳转、内网、大小、取消、Cookie。Peck `web.rs`、Pith `download.rs` 的抓取测试搬到这里。
#![cfg(feature = "fake")]

use engine_web::engine_core::Cancel;
use engine_web::engine_core::call::Zeroizing;
use engine_web::transport::{Method, Response};
use engine_web::{Binary, Error, Fake, FetchOptions, HostPacer, Origin, PageCache, fetch};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn opts() -> FetchOptions {
    FetchOptions::default()
}

#[test]
fn pages_come_back_with_the_final_url_and_type() {
    let fake = Fake::new()
        .redirect("https://news.example.com/old", "/new")
        .redirect(
            "https://news.example.com/new",
            "https://www.news.example.com/final",
        )
        .page(
            "https://www.news.example.com/final",
            "text/html; charset=gbk",
            "<p>到了</p>",
        );
    let got = fetch(
        "https://news.example.com/old",
        &opts(),
        &fake,
        &Cancel::new(),
    )
    .unwrap();
    assert_eq!(got.url, "https://www.news.example.com/final");
    assert_eq!(got.content_type.as_deref(), Some("text/html; charset=gbk"));
    assert_eq!(got.bytes, "<p>到了</p>".as_bytes());
    assert_eq!(
        got.redirects,
        [
            "https://news.example.com/old",
            "https://news.example.com/new"
        ]
    );
    let seen = fake.requests();
    assert_eq!(seen.len(), 3);
    assert!(
        seen[0].header("accept").unwrap().starts_with("text/html"),
        "默认的 Accept"
    );
    assert_eq!(
        seen[0].pinned,
        ["93.184.216.34:443".parse().unwrap()],
        "检查过的地址钉住再连"
    );
}

#[test]
fn pages_that_only_say_redirecting_are_followed() {
    let small = |to: &str| {
        format!(
            r#"<!DOCTYPE html><title>Redirecting&hellip;</title><meta http-equiv="refresh" content="{to}"><a href="x">Continue</a>"#
        )
    };
    let docs = "https://docs.example.org";
    let fake = Fake::new()
        .page(&format!("{docs}/stable/loss.html"), "text/html", small("0; url=../2.16/loss.html?a=1&amp;b=2"))
        .page(&format!("{docs}/2.16/loss.html?a=1&b=2"), "text/html", "<p>正文</p>")
        .page(&format!("{docs}/away"), "text/html", small("0;URL='https://other.example.com/x'"))
        // 这几样不是跳转页：过一会儿才刷新、刷新自己、写在 noscript 里、网页本身有内容
        .page(&format!("{docs}/slow"), "text/html", small("30; url=/next"))
        .page(&format!("{docs}/self"), "text/html", small("0; url=/self#top"))
        .page(
            &format!("{docs}/noscript"),
            "text/html",
            r#"<noscript><meta http-equiv="refresh" content="0;url=/enable"></noscript><p>正文</p>"#,
        )
        .page(
            &format!("{docs}/long"),
            "text/html",
            format!("{}{}", small("0; url=/next"), "长文章。".repeat(2000)),
        );
    let cancel = Cancel::new();
    let get = |path: &str| fetch(&format!("{docs}{path}"), &opts(), &fake, &cancel);
    let got = get("/stable/loss.html").unwrap();
    assert_eq!(got.url, format!("{docs}/2.16/loss.html?a=1&b=2"));
    assert_eq!(got.redirects, [format!("{docs}/stable/loss.html")]);
    assert_eq!(
        get("/away").unwrap_err(),
        Error::RedirectElsewhere {
            to: "https://other.example.com/x".into()
        }
    );
    for path in ["/slow", "/self", "/noscript", "/long"] {
        assert_eq!(get(path).unwrap().url, format!("{docs}{path}"), "{path}");
    }
}

#[test]
fn redirects_to_other_sites_stop_with_the_new_url() {
    let fake = Fake::new()
        .redirect(
            "https://a.example.com/away",
            "https://b.example.org/elsewhere",
        )
        .redirect("https://a.example.com/down", "http://a.example.com/plain")
        .redirect("https://a.example.com/loop", "/loop")
        .reply(
            Method::Get,
            "https://a.example.com/nowhere",
            Response::new(302),
        );
    let cancel = Cancel::new();
    assert_eq!(
        fetch("https://a.example.com/away", &opts(), &fake, &cancel).unwrap_err(),
        Error::RedirectElsewhere {
            to: "https://b.example.org/elsewhere".into()
        }
    );
    assert_eq!(
        fetch("https://a.example.com/down", &opts(), &fake, &cancel).unwrap_err(),
        Error::InsecureRedirect {
            to: "http://a.example.com/plain".into()
        },
        "https → http 不跟（放开别的网站也不跟）"
    );
    let follow = FetchOptions {
        follow_other_sites: true,
        ..opts()
    };
    assert!(matches!(
        fetch("https://a.example.com/down", &follow, &fake, &cancel),
        Err(Error::InsecureRedirect { .. })
    ));
    assert_eq!(
        fetch("https://a.example.com/loop", &opts(), &fake, &cancel).unwrap_err(),
        Error::TooManyRedirects
    );
    assert_eq!(
        fake.requests()
            .iter()
            .filter(|s| s.url.ends_with("/loop"))
            .count(),
        6,
        "跟 5 次（一共请求 6 次）"
    );
    assert_eq!(
        fetch("https://a.example.com/nowhere", &opts(), &fake, &cancel).unwrap_err(),
        Error::HttpStatus { status: 302 },
        "要跳转但没说跳到哪"
    );
}

#[test]
fn other_sites_can_be_followed_without_the_apps_cookie() {
    let fake = Fake::new()
        .redirect("https://a.example.com/s", "https://b.example.org/t")
        .page("https://b.example.org/t", "text/plain", "到了");
    let opts = FetchOptions {
        follow_other_sites: true,
        headers: vec![
            ("Cookie".into(), Zeroizing::new("sid=secret".into())),
            ("Accept-Language".into(), Zeroizing::new("zh-CN".into())),
        ],
        ..opts()
    };
    let got = fetch("https://a.example.com/s", &opts, &fake, &Cancel::new()).unwrap();
    assert_eq!(got.url, "https://b.example.org/t");
    let seen = fake.requests();
    assert_eq!(seen[0].header("cookie"), Some("sid=secret"));
    assert_eq!(seen[1].header("cookie"), None, "到别的网站不带 Cookie");
    assert_eq!(seen[1].header("accept-language"), Some("zh-CN"));
}

#[test]
fn local_and_private_hosts_are_refused() {
    let fake = Fake::new()
        .host("intranet.example.com", "10.0.0.5")
        .host("rebind.example.com", "127.0.0.1")
        .host("gone.example.com", "")
        .redirect("https://public.example.com/r", "http://127.0.0.1/admin");
    let cancel = Cancel::new();
    for url in [
        "http://localhost:5173/",
        "http://dev.localhost/",
        "http://printer.local/",
        "http://db.internal/",
        "http://127.0.0.1:8080/",
        "http://[::1]/",
        "http://10.0.0.5/",
        "http://169.254.169.254/latest/meta-data/",
        "https://intranet.example.com/",
        "https://rebind.example.com/",
    ] {
        assert_eq!(
            fetch(url, &opts(), &fake, &cancel).unwrap_err(),
            Error::PrivateAddress,
            "{url}"
        );
    }
    assert_eq!(
        fetch("https://public.example.com/r", &opts(), &fake, &cancel).unwrap_err(),
        Error::RedirectElsewhere {
            to: "http://127.0.0.1/admin".into()
        }
    );
    let follow = FetchOptions {
        follow_other_sites: true,
        ..opts()
    };
    assert_eq!(
        fetch("https://public.example.com/r", &follow, &fake, &cancel).unwrap_err(),
        Error::PrivateAddress,
        "跟到别的网站也每一跳都查"
    );
    assert_eq!(
        fetch("https://gone.example.com/", &opts(), &fake, &cancel).unwrap_err(),
        Error::UnknownHost
    );
    assert!(
        fake.requests().iter().all(|s| !s.url.contains("127.0.0.1")
            && !s.url.contains("intranet")
            && !s.url.contains("localhost")),
        "内网地址一个请求都不发"
    );
    // App 放开以后照常抓，不钉地址
    let open = FetchOptions {
        allow_private: true,
        ..opts()
    };
    let fake = fake.page("http://localhost:5173/", "text/plain", "dev server");
    assert_eq!(
        fetch("http://localhost:5173/", &open, &fake, &cancel)
            .unwrap()
            .bytes,
        b"dev server"
    );
    assert!(fake.requests().last().unwrap().pinned.is_empty());
}

#[test]
fn bad_urls_statuses_and_network_errors() {
    let fake = Fake::new()
        .reply(
            Method::Get,
            "https://x.example.com/gone",
            Response::with(404, "text/html", "<h1>没有</h1>"),
        )
        .fail(Method::Get, "https://x.example.com/slow", Error::Timeout);
    let cancel = Cancel::new();
    for url in [
        "ftp://x.example.com/",
        "https://u:p@x.example.com/",
        "x.example.com/a",
    ] {
        assert_eq!(
            fetch(url, &opts(), &fake, &cancel).unwrap_err(),
            Error::BadUrl,
            "{url}"
        );
    }
    assert_eq!(
        fetch("https://x.example.com/gone", &opts(), &fake, &cancel).unwrap_err(),
        Error::HttpStatus { status: 404 }
    );
    assert_eq!(
        fetch("https://x.example.com/slow", &opts(), &fake, &cancel).unwrap_err(),
        Error::Timeout
    );
}

#[test]
fn big_pages_are_cut_and_limits_stay_within_the_engines() {
    let fake = Fake::new().page("https://x.example.com/big", "text/plain", vec![b'a'; 5000]);
    let small = FetchOptions {
        max_bytes: 1000,
        ..opts()
    };
    let got = fetch("https://x.example.com/big", &small, &fake, &Cancel::new()).unwrap();
    assert_eq!((got.bytes.len(), got.truncated), (1000, true));
    let huge = FetchOptions {
        max_bytes: u64::MAX,
        max_redirects: 99,
        timeout: Duration::from_secs(3600),
        ..opts()
    };
    let fake = fake.redirect("https://x.example.com/loop", "/loop");
    assert_eq!(
        fetch("https://x.example.com/loop", &huge, &fake, &Cancel::new()).unwrap_err(),
        Error::TooManyRedirects
    );
    assert_eq!(
        fake.requests()
            .iter()
            .filter(|s| s.url.ends_with("/loop"))
            .count(),
        11,
        "跳转最多 10 次（引擎的上限）"
    );
}

#[test]
fn fetching_stops_when_cancelled() {
    let fake = Fake::new().page("https://x.example.com/", "text/plain", "x");
    let cancel = Cancel::new();
    cancel.cancel();
    assert_eq!(
        fetch("https://x.example.com/", &opts(), &fake, &cancel).unwrap_err(),
        Error::Cancelled
    );
    assert!(fake.requests().is_empty());
}

#[test]
fn same_site_requests_are_spaced_out() {
    let fake = Fake::new()
        .page("https://x.example.com/1", "text/plain", "1")
        .page("https://www.x.example.com/2", "text/plain", "2");
    let opts = FetchOptions {
        pacer: Some(Arc::new(HostPacer::new(Duration::from_millis(150)))),
        ..opts()
    };
    let start = Instant::now();
    fetch("https://x.example.com/1", &opts, &fake, &Cancel::new()).unwrap();
    fetch("https://www.x.example.com/2", &opts, &fake, &Cancel::new()).unwrap();
    assert!(
        start.elapsed() >= Duration::from_millis(140),
        "www. 算同一站"
    );
}

#[test]
fn originals_declared_over_the_limit_are_not_downloaded() {
    const LIMIT: u64 = 1000;
    let reply = |content_type: &str, len: &str, body: usize| {
        Response::with(200, content_type, vec![b' '; body]).header("Content-Length", len)
    };
    let url = |path: &str| format!("https://files.example.com/{path}");
    let fake = Fake::new()
        .redirect(&url("go"), "/big.zip")
        .reply(
            Method::Get,
            &url("big.zip"),
            reply("application/octet-stream", "5000", 5000),
        )
        .reply(
            Method::Get,
            &url("exact.pdf"),
            reply("application/pdf", "1000", 1000),
        )
        // 网页、说不清类型的：照旧读前面那部分
        .reply(
            Method::Get,
            &url("long.html"),
            reply("text/html", "5000", 5000),
        )
        .reply(
            Method::Get,
            &url("blob"),
            reply("application/octet-stream", "5000", 5000),
        )
        // 没有这个头、头写小了、写得不对：边读边数
        .page(&url("no-header.pdf"), "application/pdf", vec![b' '; 5000])
        .reply(
            Method::Get,
            &url("lies.pdf"),
            reply("application/pdf", "10", 5000),
        )
        .reply(
            Method::Get,
            &url("odd.pdf"),
            reply("application/pdf", "很大", 10),
        )
        // 压缩传输的头是压缩后的大小
        .reply(
            Method::Get,
            &url("packed.pdf"),
            reply("application/pdf", "1200", 900).header("Content-Encoding", "br"),
        )
        // 出错页、跳转的正文大不大不管
        .reply(
            Method::Get,
            &url("gone.pdf"),
            Response {
                status: 404,
                ..reply("application/pdf", "5000", 10)
            },
        )
        .reply(
            Method::Get,
            &url("robots.txt"),
            reply("application/octet-stream", "9000000", 40)
                .header("Content-Disposition", "attachment; filename=r.zip"),
        );
    let cancel = Cancel::new();
    let opts = FetchOptions {
        max_bytes: LIMIT,
        cache: Some(Arc::new(PageCache::new())),
        ..opts()
    };
    let too_large = Error::OriginalTooLarge {
        what: Binary::Archive,
        bytes: 5000,
        limit: LIMIT,
    };
    for path in ["big.zip", "go", "big.zip"] {
        assert_eq!(
            fetch(&url(path), &opts, &fake, &cancel).unwrap_err(),
            too_large,
            "{path}"
        );
    }
    assert!(opts.cache.as_ref().unwrap().is_empty(), "没下载的不进缓存");
    for (path, len, truncated) in [
        ("exact.pdf", 1000, false),
        ("long.html", 1000, true),
        ("blob", 1000, true),
        ("no-header.pdf", 1000, true),
        ("lies.pdf", 1000, true),
        ("odd.pdf", 10, false),
        ("packed.pdf", 900, false),
    ] {
        let got = fetch(&url(path), &opts, &fake, &cancel).unwrap();
        assert_eq!((got.bytes.len(), got.truncated), (len, truncated), "{path}");
    }
    assert_eq!(
        fetch(&url("gone.pdf"), &opts, &fake, &cancel).unwrap_err(),
        Error::HttpStatus { status: 404 }
    );
    let bigger = FetchOptions {
        max_bytes: 6000,
        ..opts.clone()
    };
    assert_eq!(
        fetch(&url("big.zip"), &bigger, &fake, &cancel)
            .unwrap()
            .bytes
            .len(),
        5000
    );
    let model = FetchOptions {
        origin: Origin::Model,
        ..opts
    };
    assert!(
        fetch(&url("exact.pdf"), &model, &fake, &cancel).is_ok(),
        "robots.txt 不管它说多大"
    );
}
