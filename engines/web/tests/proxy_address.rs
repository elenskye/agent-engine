//! 代理软件的假地址（fake-ip，198.18.0.0/15）：核实真实地址在公网才放行。模拟服务，不连外网。
//! 核实的结果在进程里按主机存着，所以每个测试用自己的主机名。
#![cfg(feature = "fake")]

use engine_web::engine_core::Cancel;
use engine_web::engine_core::call::{Ctx, Keys, LocalHost, Zeroizing};
use engine_web::tools::{self, Web};
use engine_web::transport::{Method, Request, Response, Transport};
use engine_web::{Error, Fake, Fallback, Fallen, FetchOptions, Fetched, Origin, fetch, render};
use serde_json::json;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const PUBLIC: &str = "93.184.216.34";
const SERVICES: [&str; 4] = [
    "https://223.5.5.5/resolve",
    "https://1.1.1.1/dns-query",
    "https://223.6.6.6/resolve",
    "https://1.0.0.1/dns-query",
];

fn query(service: usize, host: &str, kind: u16) -> String {
    format!("{}?name={host}&type={kind}", SERVICES[service])
}

fn get(url: &str, fake: &dyn Transport) -> Result<Fetched, Error> {
    fetch(url, &FetchOptions::default(), fake, &Cancel::new())
}

/// 发过的 DoH 请求。
fn asked(fake: &Fake) -> Vec<engine_web::Seen> {
    fake.requests()
        .into_iter()
        .filter(|s| SERVICES.iter().any(|d| s.url.starts_with(d)))
        .collect()
}

fn page(host: &str) -> String {
    format!("https://{host}/a")
}

#[test]
fn a_public_site_behind_the_proxy_is_read_at_its_fake_address() {
    let host = "public.fake.example";
    let fake = Fake::new()
        .behind_proxy("Public.Fake.Example", &[PUBLIC, "2606:4700::1111"])
        .page(&page(host), "text/plain", "正文");
    let opts = FetchOptions {
        user_agent: "Pith/9.9".into(),
        headers: vec![("Cookie".into(), Zeroizing::new("sid=secret".into()))],
        ..Default::default()
    };
    let got = fetch(&page(host), &opts, &fake, &Cancel::new()).unwrap();
    assert_eq!(got.bytes, "正文".as_bytes());
    let last = fake.requests().pop().unwrap();
    assert_eq!(
        last.pinned,
        ["198.18.0.7:443".parse().unwrap()],
        "钉的是系统给的假地址，不是真实地址"
    );
    let asked = asked(&fake);
    assert_eq!(asked.len(), 2, "第一家的 A、AAAA 各一次");
    for q in &asked {
        assert_eq!(q.pinned, ["223.5.5.5:443".parse().unwrap()]);
        assert_eq!(
            q.headers,
            [("Accept".into(), "application/dns-json".into())]
        );
        assert!(q.body.is_none() && !q.url.contains("/a"), "只发主机名");
    }
}

#[test]
fn a_private_real_address_is_refused() {
    for (host, real) in [
        ("v4.private.example", &["10.0.0.5"][..]),
        ("one-of-two.private.example", &[PUBLIC, "192.168.1.1"]),
        ("ula.private.example", &[PUBLIC, "fd00::1"]),
        ("mapped.private.example", &[PUBLIC, "::ffff:10.0.0.1"]),
        ("loop.private.example", &["127.0.0.1"]),
        ("fake-again.private.example", &["198.18.0.9"]),
    ] {
        let fake = Fake::new()
            .behind_proxy(host, real)
            .page(&page(host), "text/plain", "内网");
        assert_eq!(
            get(&page(host), &fake).unwrap_err(),
            Error::PrivateAddress,
            "{host}"
        );
        assert_eq!(fake.requests().len(), 2, "只问过 DoH，没去连：{host}");
    }
}

#[test]
fn mixed_answers_and_literal_addresses_are_refused_without_asking() {
    let fake = Fake::new()
        .addrs("mixed.fake.example", &["198.18.0.7", "10.0.0.5"])
        .addrs("mixed-public.fake.example", &["198.18.0.7", PUBLIC])
        .addrs("mixed-v6.fake.example", &["198.18.0.7", "fd00::1"]);
    for url in [
        "https://mixed.fake.example/a",
        "https://mixed-public.fake.example/a",
        "https://mixed-v6.fake.example/a",
        "https://198.18.0.7/a",
        "https://198.19.255.1/a",
        // 十进制写法也是 198.18.0.7
        "https://3323068423/a",
        "https://[::ffff:198.18.0.7]/a",
    ] {
        assert_eq!(get(url, &fake).unwrap_err(), Error::PrivateAddress, "{url}");
    }
    assert!(fake.requests().is_empty());
}

#[test]
fn nothing_is_asked_when_dns_is_normal_or_the_app_has_its_own_proxy() {
    let host = "normal.fake.example";
    let fake = Fake::new()
        .host("lan.fake.example", "10.0.0.5")
        .host("proxied.fake.example", "198.18.0.7")
        .page(&page(host), "text/plain", "x")
        .page(&page("proxied.fake.example"), "text/plain", "x");
    get(&page(host), &fake).unwrap();
    assert_eq!(
        get("https://lan.fake.example/", &fake).unwrap_err(),
        Error::PrivateAddress
    );
    let opts = FetchOptions {
        proxy: Some("http://127.0.0.1:7890".into()),
        ..Default::default()
    };
    fetch(&page("proxied.fake.example"), &opts, &fake, &Cancel::new()).unwrap();
    let open = FetchOptions {
        allow_private: true,
        ..Default::default()
    };
    fetch(&page("proxied.fake.example"), &open, &fake, &Cancel::new()).unwrap();
    assert!(asked(&fake).is_empty());
}

#[test]
fn the_next_service_is_asked_when_one_does_not_answer() {
    // 第一家连不上；第二家只答了 A；第三家答全
    let host = "second.fake.example";
    let fake = Fake::new()
        .fail(Method::Get, &query(0, host, 1), Error::Network)
        .fail(Method::Get, &query(0, host, 28), Error::Timeout)
        .reply(Method::Get, &query(1, host, 28), Response::new(302))
        .behind_proxy(host, &[PUBLIC])
        .page(&page(host), "text/plain", "x");
    get(&page(host), &fake).unwrap();
    let asked = asked(&fake);
    assert_eq!(asked.len(), 6);
    assert!(asked[4].url.starts_with(SERVICES[2]));
}

#[test]
fn no_service_answering_is_its_own_retryable_error() {
    // 没写回复的 DoH 都回 404；另一个主机每家都说有这个域名、没有地址
    let empty = "empty.fake.example";
    let fake = Fake::new()
        .host("dead.fake.example", "198.18.0.7")
        .behind_proxy(empty, &[]);
    for host in ["dead.fake.example", empty] {
        let e = get(&page(host), &fake).unwrap_err();
        assert_eq!(e, Error::ProxyAddress, "{host}");
    }
    assert_eq!(asked(&fake).len(), 16, "四家都问过");
    // 紧接着再读不重问
    get(&page(empty), &fake).unwrap_err();
    assert_eq!(asked(&fake).len(), 16);

    let host = LocalHost::default();
    let cancel = Cancel::new();
    let tk = tools::toolkit_with(Web::new(Arc::new(
        Fake::new().host("tool.fake.example", "198.18.0.7"),
    )));
    let url = page("tool.fake.example");
    for (tool, args) in [
        ("web_fetch", json!({"url": url})),
        ("web_fetch", json!({"url": url, "via": "auto"})),
        ("web_find", json!({"url": url, "query": "x"})),
    ] {
        let e = tk.call(tool, &args, &host.ctx(&cancel)).unwrap_err();
        assert_eq!(
            (e.kind.as_str(), e.retry),
            ("proxy_address", true),
            "{tool}"
        );
        assert_eq!(e.message, Error::ProxyAddress.to_string());
        assert!(e.hint.contains("fake-ip"), "{}", e.hint);
    }
}

#[test]
fn a_name_that_does_not_exist_says_so() {
    let host = "gone.fake.example";
    let gone = || Response::with(200, "application/dns-json", r#"{"Status":3}"#);
    let fake = Fake::new()
        .host(host, "198.18.0.7")
        .reply(Method::Get, &query(0, host, 1), gone())
        .reply(Method::Get, &query(0, host, 28), gone());
    assert_eq!(get(&page(host), &fake).unwrap_err(), Error::UnknownHost);
    assert_eq!(asked(&fake).len(), 2, "不再问别家");
}

#[test]
fn every_hop_and_robots_txt_are_checked() {
    let (start, inside) = ("hop.fake-site.com", "intranet.fake-site.com");
    let fake = Fake::new()
        .behind_proxy(start, &[PUBLIC])
        .behind_proxy(inside, &["10.0.0.5"])
        .redirect(&page(start), &page(inside))
        .page(&page(inside), "text/plain", "内网");
    assert_eq!(get(&page(start), &fake).unwrap_err(), Error::PrivateAddress);
    assert!(!fake.requests().iter().any(|s| s.url == page(inside)));

    // robots.txt 跳到内网也拦
    let host = "robots.fake-site.com";
    let robots = format!("https://{host}/robots.txt");
    let fake = Fake::new()
        .behind_proxy(host, &[PUBLIC])
        .behind_proxy("robots-in.fake-site.com", &["10.0.0.5"])
        .redirect(&robots, "https://robots-in.fake-site.com/robots.txt");
    let model = FetchOptions {
        origin: Origin::Model,
        ..Default::default()
    };
    assert_eq!(
        fetch(&page(host), &model, &fake, &Cancel::new()).unwrap_err(),
        Error::PrivateAddress
    );
}

#[test]
fn one_host_is_asked_about_once() {
    let host = "cached.fake.example";
    let fake = Arc::new(
        Fake::new()
            .behind_proxy(host, &[PUBLIC])
            .page(&page(host), "text/plain", "x")
            .page("https://cached.fake.example/robots.txt", "text/plain", "")
            .rendered(&page(host), "<p>x</p>"),
    );
    let opts = FetchOptions {
        origin: Origin::Model,
        renderer: Some(fake.clone()),
        ..Default::default()
    };
    for _ in 0..3 {
        fetch(&page(host), &opts, fake.as_ref(), &Cancel::new()).unwrap();
    }
    render(&page(host), &opts, fake.as_ref(), &Cancel::new()).unwrap();
    assert_eq!(asked(&fake).len(), 2);
}

/// DoH 答得慢的模拟服务。
struct Slow {
    fake: Fake,
    wait: Duration,
    asked: AtomicUsize,
}

impl Transport for Slow {
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, Error> {
        self.fake.resolve(host, port)
    }
    fn send(&self, req: &Request, cancel: &Cancel) -> Result<Response, Error> {
        if req.url.contains("?name=") {
            self.asked.fetch_add(1, Ordering::SeqCst);
            let until = Instant::now() + self.wait.min(req.timeout);
            while Instant::now() < until {
                cancel.check().map_err(|_| Error::Cancelled)?;
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        self.fake.send(req, cancel)
    }
    fn simulated(&self) -> bool {
        true
    }
}

fn slow(host: &str, wait: Duration) -> Slow {
    Slow {
        fake: Fake::new()
            .behind_proxy(host, &[PUBLIC])
            .page(&page(host), "text/plain", "x"),
        wait,
        asked: AtomicUsize::new(0),
    }
}

#[test]
fn simultaneous_requests_share_one_lookup() {
    let host = "crowd.fake.example";
    let slow = slow(host, Duration::from_millis(200));
    std::thread::scope(|s| {
        for _ in 0..24 {
            s.spawn(|| get(&page(host), &slow).unwrap());
        }
    });
    assert_eq!(slow.asked.load(Ordering::SeqCst), 2);
}

#[test]
fn cancelling_stops_the_lookup_and_leaves_nothing_behind() {
    let host = "cancel.fake.example";
    let slow = slow(host, Duration::from_millis(1500));
    let cancel = Cancel::new();
    let started = Instant::now();
    std::thread::scope(|s| {
        // 一个在查、一个在等
        let jobs = [0, 1]
            .map(|_| s.spawn(|| fetch(&page(host), &FetchOptions::default(), &slow, &cancel)));
        std::thread::sleep(Duration::from_millis(100));
        cancel.cancel();
        for job in jobs {
            assert_eq!(job.join().unwrap().unwrap_err(), Error::Cancelled);
        }
    });
    assert!(started.elapsed() < Duration::from_millis(1400));
    assert_eq!(slow.asked.load(Ordering::SeqCst), 2, "取消后不换下一家");
    // 没留下「在查」或错的结论：再读照常核实
    get(&page(host), &slow).unwrap();
    assert_eq!(slow.asked.load(Ordering::SeqCst), 4);
}

#[test]
fn a_waiting_request_takes_over_when_the_one_asking_is_cancelled() {
    let host = "handover.fake.example";
    let slow = slow(host, Duration::from_millis(300));
    let (first, second) = (Cancel::new(), Cancel::new());
    let opts = FetchOptions::default();
    std::thread::scope(|s| {
        let asking = s.spawn(|| fetch(&page(host), &opts, &slow, &first));
        while slow.asked.load(Ordering::SeqCst) < 2 {
            std::thread::sleep(Duration::from_millis(2));
        }
        let waiting = s.spawn(|| fetch(&page(host), &opts, &slow, &second));
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(slow.asked.load(Ordering::SeqCst), 2, "第二个在等");
        first.cancel();
        assert_eq!(asking.join().unwrap().unwrap_err(), Error::Cancelled);
        assert_eq!(waiting.join().unwrap().unwrap().bytes, b"x");
    });
    assert_eq!(slow.asked.load(Ordering::SeqCst), 4, "接手的重新问了一遍");
}

/// 三家付费服务的密钥都有。
struct AllKeys;

impl Keys for AllKeys {
    fn get(&self, _: &str) -> Option<Zeroizing<String>> {
        Some(Zeroizing::new("test-key".into()))
    }
}

/// 记下被问了几次的 App 后备。
#[derive(Default)]
struct Counted(AtomicUsize);

impl Fallback for Counted {
    fn name(&self) -> &str {
        "后备"
    }
    fn fetch(&self, url: &str, _: &Cancel) -> Result<Fallen, Error> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(Fallen {
            url: url.into(),
            content_type: Some("text/markdown".into()),
            body: "后备取回的正文。".into(),
        })
    }
}

#[test]
fn unverified_and_private_hosts_never_go_to_paid_services_or_the_app() {
    let dead = page("dead.paid.example");
    let inside = page("inside.paid.example");
    let open = page("open.paid.example");
    let fake = Arc::new(
        Fake::new()
            .host("dead.paid.example", "198.18.0.7")
            .behind_proxy("inside.paid.example", &["10.0.0.5"])
            .behind_proxy("open.paid.example", &[PUBLIC]),
    );
    let fallback = Arc::new(Counted::default());
    let mut web = Web::new(fake.clone());
    web.fallback = Some(fallback.clone());
    let tk = tools::toolkit_with(web);
    let (host, cancel) = (LocalHost { yes: true }, Cancel::new());
    let ctx = Ctx {
        keys: &AllKeys,
        ..host.ctx(&cancel)
    };
    let paid = |fake: &Fake| {
        fake.requests()
            .iter()
            .filter(|s| s.method == Method::Post)
            .count()
    };
    for (url, kind) in [(&dead, "proxy_address"), (&inside, "private_address")] {
        for (tool, args) in [
            ("web_fetch", json!({"url": url, "via": "auto"})),
            ("web_fetch", json!({"url": url, "via": "tavily"})),
            ("web_crawl", json!({"url": url})),
            ("web_map", json!({"url": url})),
        ] {
            let e = tk.call(tool, &args, &ctx).unwrap_err();
            assert_eq!(e.kind, kind, "{tool} {args}");
            assert!(!e.message.is_empty() && !e.hint.is_empty(), "{tool}：{e:?}");
            assert_eq!(e.retry, kind == "proxy_address");
        }
    }
    assert_eq!(paid(&fake), 0, "没有交给付费服务");
    // 没有密钥、只有 App 的后备时也不交
    let e = tk
        .call(
            "web_fetch",
            &json!({"url": dead, "via": "auto"}),
            &host.ctx(&cancel),
        )
        .unwrap_err();
    assert_eq!(e.kind, "proxy_address");
    assert_eq!(fallback.0.load(Ordering::SeqCst), 0, "没有交给 App 的后备");
    // 对照：核实过是公网的照常交
    let _ = tk.call("web_map", &json!({"url": open}), &ctx);
    assert_eq!(paid(&fake), 1);
}

/// 网站都连不上；第 `stop_at` 次解析时取消。
struct StopsAt {
    resolved: AtomicUsize,
    stop_at: usize,
    cancel: Cancel,
}

impl Transport for StopsAt {
    fn resolve(&self, _: &str, _: u16) -> Result<Vec<IpAddr>, Error> {
        if self.resolved.fetch_add(1, Ordering::SeqCst) + 1 == self.stop_at {
            self.cancel.cancel();
        }
        Ok(vec![PUBLIC.parse().unwrap()])
    }
    fn send(&self, _: &Request, _: &Cancel) -> Result<Response, Error> {
        Err(Error::Network)
    }
    fn simulated(&self) -> bool {
        true
    }
}

#[test]
fn cancelling_a_batch_stops_before_the_next_host() {
    let cancel = Cancel::new();
    // 前三次是本机抓三个网址，第四次是交给付费服务前查第一个
    let transport = Arc::new(StopsAt {
        resolved: AtomicUsize::new(0),
        stop_at: 4,
        cancel: cancel.clone(),
    });
    let tk = tools::toolkit_with(Web::new(transport.clone()));
    let host = LocalHost { yes: true };
    let ctx = Ctx {
        keys: &AllKeys,
        ..host.ctx(&cancel)
    };
    let urls = ["a", "b", "c"].map(|n| page(&format!("{n}.batch.example")));
    let e = tk
        .call("web_fetch", &json!({"urls": urls, "via": "auto"}), &ctx)
        .unwrap_err();
    assert_eq!(e.kind, "cancelled");
    assert_eq!(transport.resolved.load(Ordering::SeqCst), 4);
}
