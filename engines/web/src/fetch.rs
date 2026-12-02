//! 抓取：网址 → 字节。规矩见 `docs/design.md` §3，从 Peck 的 `web.rs` 和 Pith 的 `download.rs` 搬来。
//!
//! - 网址只认 http(s)，不带用户名密码，要有主机。
//! - 默认不抓本机和内网：名字是本机的（`localhost`、`*.local`……）、IP 是内网的、解析出来有一个内网地址的，都拒；
//!   检查过的地址钉住再连（`Request::pinned`）。App 可以放开（`allow_private`）。
//! - 自己跟跳转，每一跳重新查；默认只跟同一个网站（只差 `www.`、`http` → `https`），跳到别的网站交回新网址；
//!   App 放开时，跳到别的网站不带 App 给的 Cookie 和 Authorization。
//! - 超时、大小上限 App 可以改，但不超过引擎的上限（[`LIMITS`]）。超了大小按收到的处理，标 `truncated`。
//! - App 给了缓存（[`PageCache`]）就先查它，命中不联网；`fresh` 绕过（v0.5，`docs/decisions/0010`）。
//! - 网址的规矩（v0.5，`docs/decisions/0011`）：App 的允许 / 禁止名单（[`UrlRules`]）每一跳都查；模型发起的
//!   （[`Origin::Model`]）先看网站的 robots.txt；同一网站按可注册域名算（公共后缀表）；跳转里网站设的 cookie 只在这一次抓取里带。

use crate::Error;
use crate::cache::{How, PageCache, Variant, Want};
use crate::cookies::Jar;
use crate::render::{RenderMode, Renderer};
use crate::robots::{Robots, Verdict};
use crate::transport::{Request, Transport};
use engine_core::Cancel;
use engine_core::call::Zeroizing;
use std::collections::HashMap;
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use url::Url;

/// App 能改到的上限。
pub struct Limits {
    pub timeout: Duration,
    pub max_bytes: u64,
    pub max_redirects: u32,
}

/// 引擎的上限：超时 120 s、50 MB、跳转 10 次。
pub const LIMITS: Limits = Limits {
    timeout: Duration::from_secs(120),
    max_bytes: 50 * 1024 * 1024,
    max_redirects: 10,
};

/// 抓取的设置。App 交进来；`Default` 是引擎的默认值。
#[derive(Clone)]
pub struct FetchOptions {
    /// 整个请求的超时（每一跳各算），默认 30 s。
    pub timeout: Duration,
    /// 连接的超时，默认 15 s。
    pub connect_timeout: Duration,
    /// 最多收多少字节（解压后），默认 10 MB。
    pub max_bytes: u64,
    /// 最多跟几次跳转，默认 5。
    pub max_redirects: u32,
    /// 跳到别的网站也跟（默认不跟，交 [`Error::RedirectElsewhere`]）。用户自己给的网址可以放开。
    pub follow_other_sites: bool,
    /// 本机和内网地址也抓（默认不抓）。
    pub allow_private: bool,
    /// App 给；默认 `engine-web/版本`。
    pub user_agent: String,
    /// App 给的请求头（Cookie、Accept-Language……）。值不进日志、错误信息。同名的覆盖引擎的默认值（`Accept`）。
    pub headers: Vec<(String, Zeroizing<String>)>,
    /// 代理（`http://…`、`socks5://…`）。走代理时只按名字和 IP 查内网，不解析。
    pub proxy: Option<String>,
    /// 同一站点两次请求的间隔（App 持有，几个抓取共用一份）。
    pub pacer: Option<Arc<HostPacer>>,
    /// 网页缓存（App 持有，几个抓取共用一份；v0.5）。不给就每次都抓。
    pub cache: Option<Arc<PageCache>>,
    /// 不看缓存、重抓（抓到的换掉缓存里的）。
    pub fresh: bool,
    /// 谁发起的（v0.5）：默认 [`Origin::User`]；工具包里的调用都是 [`Origin::Model`]，要先看 robots.txt。
    pub origin: Origin,
    /// App 的允许 / 禁止名单（v0.5），两种来源都管、每一跳都查。
    pub rules: UrlRules,
    /// 这一次先要 Markdown（`Accept: text/markdown,text/html;q=0.9`，v0.5）；缓存里和网页分开存。默认不要。
    pub markdown: bool,
    /// 网页正文太薄（要开 JavaScript、没读到正文）时再要一次网站给的 Markdown 版（v0.5，`docs/decisions/0011`）：
    /// `fetch_article` 和工具包照它做。默认要。
    pub markdown_rescue: bool,
    /// 什么时候渲染（v0.5 Phase 5，`docs/decisions/0009`）：默认 [`RenderMode::Auto`]，网页太薄、网站也没给 Markdown 版时
    /// 渲染；App 交了 `renderer` 才起作用。`fetch_article` 和工具包照它做，`fetch` 本身不渲染。
    pub render: RenderMode,
    /// 渲染器（App 持有）：Mac 上开了 feature `render` 用 [`crate::webkit`]。不给就不渲染。
    pub renderer: Option<Arc<dyn Renderer>>,
}

/// 谁发起的这次取页（v0.5，`docs/decisions/0011`）：robots.txt 只管模型发起的（工具包里出现过的网址也是）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Origin {
    /// 用户自己给的网址（App 直接调，比如贴一个网址进知识库）。默认。
    #[default]
    User,
    /// 模型调工具取的。
    Model,
}

/// App 的允许 / 禁止名单（v0.5）：每条是域名（含子域名，`example.com` 管 `a.example.com`）或网址前缀
/// （`https://example.com/docs/`；不写协议的 `example.com/docs/` 两种协议都算）。禁止优先；允许名单不空就只取名单里的。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UrlRules {
    pub allow: Vec<String>,
    pub deny: Vec<String>,
}

impl UrlRules {
    pub fn is_empty(&self) -> bool {
        self.allow.is_empty() && self.deny.is_empty()
    }

    /// 这个网址能不能取；不能就交 [`Error::Blocked`]，写明是哪一条。
    pub fn check(&self, url: &Url) -> Result<(), Error> {
        if let Some(rule) = self.deny.iter().find(|r| rule_matches(r, url)) {
            return Err(Error::Blocked {
                url: url.to_string(),
                rule: rule.trim().to_string(),
                allowlist: false,
            });
        }
        if !self.allow.is_empty() && !self.allow.iter().any(|r| rule_matches(r, url)) {
            return Err(Error::Blocked {
                url: url.to_string(),
                rule: String::new(),
                allowlist: true,
            });
        }
        Ok(())
    }
}

/// 一条名单对不对得上这个网址。
fn rule_matches(rule: &str, url: &Url) -> bool {
    let rule = rule.trim();
    if rule.is_empty() {
        return false;
    }
    let prefix = |p: &str| {
        Url::parse(p).is_ok_and(|mut p| {
            p.set_fragment(None);
            let mut u = url.clone();
            u.set_fragment(None);
            u.as_str().starts_with(p.as_str())
        })
    };
    if rule.contains("://") {
        return prefix(rule);
    }
    if rule.contains('/') {
        return prefix(&format!("https://{rule}")) || prefix(&format!("http://{rule}"));
    }
    let domain = rule
        .trim_start_matches("*.")
        .trim_start_matches('.')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let host = url
        .host_str()
        .unwrap_or("")
        .trim_end_matches('.')
        .to_ascii_lowercase();
    host == domain || host.ends_with(&format!(".{domain}"))
}

impl Default for FetchOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(30),
            connect_timeout: Duration::from_secs(15),
            max_bytes: 10 * 1024 * 1024,
            max_redirects: 5,
            follow_other_sites: false,
            allow_private: false,
            user_agent: format!("engine-web/{}", crate::VERSION),
            headers: Vec::new(),
            proxy: None,
            pacer: None,
            cache: None,
            fresh: false,
            origin: Origin::User,
            rules: UrlRules::default(),
            markdown: false,
            markdown_rescue: true,
            render: RenderMode::Auto,
            renderer: None,
        }
    }
}

impl fmt::Debug for FetchOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FetchOptions")
            .field("timeout", &self.timeout)
            .field("max_bytes", &self.max_bytes)
            .field("max_redirects", &self.max_redirects)
            .field("follow_other_sites", &self.follow_other_sites)
            .field("allow_private", &self.allow_private)
            .field("cache", &self.cache)
            .field("fresh", &self.fresh)
            .field("origin", &self.origin)
            .field("rules", &self.rules)
            .field("markdown", &self.markdown)
            .field("markdown_rescue", &self.markdown_rescue)
            .field("render", &self.render)
            .field("renderer", &self.renderer.as_ref().map(|r| r.name()))
            .field(
                "headers",
                &self.headers.iter().map(|(n, _)| n).collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

/// 默认的 `Accept`：先要网页（日期、站名、文献信息都在网页的 `<head>` 里），再要 Markdown（Peck 的写法）。
const ACCEPT: &str =
    "text/html,application/xhtml+xml,text/markdown;q=0.9,text/plain;q=0.8,*/*;q=0.5";
/// 要 Markdown 版时（`FetchOptions::markdown`，v0.5）。
const ACCEPT_MARKDOWN: &str =
    "text/markdown,text/html;q=0.9,application/xhtml+xml;q=0.9,text/plain;q=0.8,*/*;q=0.5";

/// robots.txt 最多存多久（RFC 9309：不超过 24 小时）。
const ROBOTS_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// robots.txt 暂时取不到（5xx、连不上）时，多久以后再试。
const ROBOTS_RETRY: Duration = Duration::from_secs(60);

/// 抓到的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    /// 最后的网址（跟过跳转之后）。
    pub url: String,
    pub status: u16,
    pub content_type: Option<String>,
    pub bytes: Vec<u8>,
    /// 超过大小上限，只收了前面那部分。
    pub truncated: bool,
    /// 跳过的网址（按顺序，不含最后那个）。
    pub redirects: Vec<String>,
    /// 从缓存里拿的：原来是什么时候取的（v0.5）；现抓的是 `None`。
    pub cached_at: Option<SystemTime>,
}

/// 抓一个网址：自己跟跳转，每一跳查网址和地址。2xx 交回字节；别的状态码交 [`Error::HttpStatus`]。
/// 给了缓存就先查（命中时 `cached_at` 有值），抓到的存进去。
pub fn fetch(
    url: &str,
    opts: &FetchOptions,
    transport: &dyn Transport,
    cancel: &Cancel,
) -> Result<Fetched, Error> {
    cancel.check().map_err(|_| Error::Cancelled)?;
    let start = check_url(url)?;
    // 名单、robots.txt 在查缓存之前查
    opts.rules.check(&start)?;
    if opts.origin == Origin::Model {
        robots_check(&start, opts, transport, cancel)?;
    }
    let max_bytes = opts.max_bytes.min(LIMITS.max_bytes);
    if let Some(cache) = opts.cache.as_ref().filter(|_| !opts.fresh) {
        let want = Want {
            allow_private: opts.allow_private,
            follow_other_sites: opts.follow_other_sites,
            max_bytes,
            variant: Variant::of(opts.markdown),
        };
        if let Some(hit) = cache.get(&start, &want) {
            return Ok(hit);
        }
    }
    let (got, left_site) = fetch_live(start.clone(), opts, transport, cancel)?;
    if let Some(cache) = &opts.cache {
        let how = How {
            checked: !opts.allow_private,
            left_site,
            limit: max_bytes,
            variant: Variant::of(opts.markdown),
        };
        cache.put(&start, &got, how);
    }
    Ok(got)
}

/// 真去抓：交回抓到的，和跳转里有没有跳到别的网站。
fn fetch_live(
    start: Url,
    opts: &FetchOptions,
    transport: &dyn Transport,
    cancel: &Cancel,
) -> Result<(Fetched, bool), Error> {
    let max_redirects = opts.max_redirects.min(LIMITS.max_redirects);
    let mut current = start;
    let start_host = host_of(&current);
    let mut redirects = Vec::new();
    let mut left_site = false;
    // 这一次抓取里网站设的 cookie（抓完就丢）
    let mut jar = Jar::default();
    for hop in 0..=max_redirects {
        cancel.check().map_err(|_| Error::Cancelled)?;
        if hop > 0 {
            opts.rules.check(&current)?;
            if opts.origin == Origin::Model {
                robots_check(&current, opts, transport, cancel)?;
            }
        }
        let pinned = if opts.allow_private {
            Vec::new()
        } else {
            check_host(&current, opts.proxy.is_some(), transport)?
        };
        if let Some(pacer) = &opts.pacer {
            pacer.wait(&host_of(&current), cancel)?;
        }
        let mut req = Request::get(current.as_str());
        req.pinned = pinned;
        req.user_agent = opts.user_agent.clone();
        req.proxy = opts.proxy.clone();
        req.timeout = opts.timeout.min(LIMITS.timeout);
        req.connect_timeout = opts.connect_timeout.min(req.timeout);
        req.max_bytes = opts.max_bytes.min(LIMITS.max_bytes);
        let elsewhere = host_of(&current) != start_host;
        if !opts
            .headers
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case("accept"))
        {
            req = req.header(
                "Accept",
                if opts.markdown {
                    ACCEPT_MARKDOWN
                } else {
                    ACCEPT
                },
            );
        }
        let from_jar = jar.header(&current);
        let mut cookie_sent = false;
        for (name, value) in &opts.headers {
            let is_cookie = name.eq_ignore_ascii_case("cookie");
            // 跟到别的网站：App 的 Cookie、Authorization 不带过去
            if elsewhere && (is_cookie || name.eq_ignore_ascii_case("authorization")) {
                continue;
            }
            if let (true, Some(extra)) = (is_cookie, &from_jar) {
                let both = format!("{}; {extra}", value.as_str());
                req.headers.push((name.clone(), Zeroizing::new(both)));
                cookie_sent = true;
                continue;
            }
            req.headers.push((name.clone(), value.clone()));
        }
        if let (false, Some(extra)) = (cookie_sent, from_jar) {
            req.headers.push(("Cookie".into(), Zeroizing::new(extra)));
        }
        let resp = transport.send(&req, cancel)?;
        if matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
            jar.take(
                &current,
                resp.headers
                    .iter()
                    .filter(|(n, _)| n == "set-cookie")
                    .map(|(_, v)| v.as_str()),
            );
            let next = resp
                .header_value("location")
                .and_then(|l| current.join(l.trim()).ok())
                .ok_or(Error::HttpStatus {
                    status: resp.status,
                })?;
            if current.scheme() == "https"
                && next.scheme() == "http"
                && host_of(&current) == host_of(&next)
            {
                // 同一个网站降成 http 也不跟（Peck 的规矩），说明里讲清是降成了 http
                return Err(Error::InsecureRedirect {
                    to: next.to_string(),
                });
            }
            if !same_site(&current, &next) {
                if !opts.follow_other_sites {
                    return Err(Error::RedirectElsewhere {
                        to: next.to_string(),
                    });
                }
                left_site = true;
            }
            if hop == max_redirects {
                return Err(Error::TooManyRedirects);
            }
            redirects.push(current.to_string());
            current = check_url(next.as_str())?;
            continue;
        }
        if !(200..300).contains(&resp.status) {
            return Err(Error::HttpStatus {
                status: resp.status,
            });
        }
        let got = Fetched {
            url: current.to_string(),
            status: resp.status,
            content_type: resp.header_value("content-type").map(str::to_string),
            truncated: resp.truncated,
            bytes: resp.body,
            redirects,
            cached_at: None,
        };
        return Ok((got, left_site));
    }
    Err(Error::TooManyRedirects)
}

/// 网址能不能抓：http(s)、不带用户名密码、有主机。
pub fn check_url(raw: &str) -> Result<Url, Error> {
    let url = Url::parse(raw.trim()).map_err(|_| Error::BadUrl)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host_str().is_none_or(str::is_empty)
    {
        return Err(Error::BadUrl);
    }
    Ok(url)
}

/// 主机能不能抓：名字是本机的拒；IP 是内网的拒；解析出来有一个内网地址就拒。交回要钉住的地址
/// （走代理时不解析，交回空的，由代理去连）。
pub(crate) fn check_host(
    url: &Url,
    proxied: bool,
    transport: &dyn Transport,
) -> Result<Vec<SocketAddr>, Error> {
    let host = url
        .host_str()
        .unwrap_or("")
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let port = url.port_or_known_default().unwrap_or(443);
    if local_name(&host) {
        return Err(Error::PrivateAddress);
    }
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return if is_public(ip) {
            Ok(vec![SocketAddr::new(ip, port)])
        } else {
            Err(Error::PrivateAddress)
        };
    }
    if proxied {
        return Ok(Vec::new());
    }
    let addrs = transport.resolve(bare, port)?;
    if addrs.is_empty() {
        return Err(Error::UnknownHost);
    }
    if addrs.iter().any(|ip| !is_public(*ip)) {
        return Err(Error::PrivateAddress);
    }
    Ok(addrs
        .into_iter()
        .map(|ip| SocketAddr::new(ip, port))
        .collect())
}

/// 名字就是本机、内网的（小写、不带结尾的点）。
pub fn local_name(host: &str) -> bool {
    host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
}

/// 公网地址：不是回环、私有网段、链路本地、100.64/10（运营商 NAT）、未指定、广播、组播、192.0.0/24、
/// IPv6 的 ULA / 链路本地；IPv4 映射的 IPv6 照 IPv4 看（Peck 的 `is_public`）。
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || o[0] == 0
                || (o[0] == 100 && (64..128).contains(&o[1]))
                || (o[0] == 192 && o[1] == 0 && o[2] == 0))
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public(IpAddr::V4(v4));
            }
            let seg = v6.segments();
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (seg[0] & 0xfe00) == 0xfc00
                || (seg[0] & 0xffc0) == 0xfe80)
        }
    }
}

/// 同一个网站：同一个可注册域名（按公共后缀表：`idp.nature.com` 和 `www.nature.com` 是，`a.github.io` 和
/// `b.github.io` 不是；IP 要一样），协议一样或者 http → https（v0.5 起；v0.4 只认「只差 `www.`」）。
pub fn same_site(from: &Url, to: &Url) -> bool {
    let scheme_ok =
        from.scheme() == to.scheme() || (from.scheme() == "http" && to.scheme() == "https");
    scheme_ok && site_of(from.host_str().unwrap_or("")) == site_of(to.host_str().unwrap_or(""))
}

/// 可注册域名（公共后缀再加一级，小写）；IP、只有公共后缀的照原样。
pub(crate) fn site_of(host: &str) -> String {
    let h = host
        .trim_end_matches('.')
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if h.parse::<IpAddr>().is_ok() {
        return h;
    }
    psl::domain_str(&h).map_or(h.clone(), str::to_string)
}

/// 这个域名本身就是公共后缀（`com`、`github.io`、`co.uk`）。
pub(crate) fn is_public_suffix(domain: &str) -> bool {
    let d = domain.trim_end_matches('.').to_ascii_lowercase();
    psl::suffix_str(&d) == Some(d.as_str())
}

/// 不抓、只查名单和 robots.txt（交给 Tavily 的网址用；`docs/decisions/0011`）。
pub(crate) fn check_for_model(
    url: &Url,
    opts: &FetchOptions,
    transport: &dyn Transport,
    cancel: &Cancel,
) -> Result<(), Error> {
    opts.rules.check(url)?;
    robots_check(url, opts, transport, cancel)
}

/// 模型发起的取页先看 robots.txt（`docs/decisions/0011`）：存在 App 的缓存里（最多 24 小时），没给缓存就每次取。
pub(crate) fn robots_check(
    url: &Url,
    opts: &FetchOptions,
    transport: &dyn Transport,
    cancel: &Cancel,
) -> Result<(), Error> {
    if url.path() == "/robots.txt" {
        return Ok(());
    }
    let origin = url.origin().ascii_serialization();
    let robots = match opts.cache.as_ref().and_then(|c| c.robots(&origin)) {
        Some(r) => r,
        None => {
            let r = load_robots(&origin, opts, transport, cancel)?;
            if let Some(cache) = &opts.cache {
                let ttl = if matches!(r, Robots::Unreachable { .. }) {
                    ROBOTS_RETRY
                } else {
                    ROBOTS_TTL
                };
                cache.put_robots(&origin, r.clone(), ttl);
            }
            r
        }
    };
    let path = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_string(),
    };
    match robots.check(&path) {
        Verdict::Allowed => Ok(()),
        Verdict::Disallowed(rule) => Err(Error::RobotsDisallowed { rule }),
        Verdict::Unreachable(why) => Err(Error::RobotsUnreachable { why }),
    }
}

/// 取一个网站的 robots.txt：跟最多 5 次跳转（可以跳到别的网站，地址照样查）；4xx、跳转太多当全都允许，
/// 5xx、429、连不上、超时当全都不允许（RFC 9309）。不带 App 的 Cookie。
fn load_robots(
    origin: &str,
    opts: &FetchOptions,
    transport: &dyn Transport,
    cancel: &Cancel,
) -> Result<Robots, Error> {
    let url = Url::parse(&format!("{origin}/robots.txt")).map_err(|_| Error::BadUrl)?;
    let ro = FetchOptions {
        timeout: opts.timeout.min(Duration::from_secs(10)),
        connect_timeout: opts.connect_timeout.min(Duration::from_secs(5)),
        max_bytes: crate::robots::MAX_BYTES as u64,
        max_redirects: 5,
        follow_other_sites: true,
        allow_private: opts.allow_private,
        user_agent: opts.user_agent.clone(),
        headers: vec![(
            "Accept".into(),
            Zeroizing::new("text/plain,*/*;q=0.5".into()),
        )],
        proxy: opts.proxy.clone(),
        pacer: opts.pacer.clone(),
        cache: None,
        fresh: false,
        origin: Origin::User,
        rules: opts.rules.clone(),
        markdown: false,
        markdown_rescue: false,
        render: RenderMode::Off,
        renderer: None,
    };
    Ok(match fetch_live(url, &ro, transport, cancel) {
        Ok((got, _)) => Robots::parse(&got.bytes, &product(&opts.user_agent)),
        Err(Error::HttpStatus { status }) if status == 429 || status >= 500 => {
            Robots::Unreachable {
                why: format!("HTTP {status}"),
            }
        }
        Err(Error::Network) => Robots::Unreachable {
            why: "连不上".into(),
        },
        Err(Error::Timeout) => Robots::Unreachable {
            why: "超时".into()
        },
        Err(
            Error::HttpStatus { .. }
            | Error::TooManyRedirects
            | Error::InsecureRedirect { .. }
            | Error::Blocked { .. },
        ) => Robots::AllowAll,
        Err(e) => return Err(e),
    })
}

/// User-Agent 的产品名（第一段，`/` 和空白之前，小写）：`Pith/1.3.0 (Macintosh)` → `pith`。
fn product(user_agent: &str) -> String {
    user_agent
        .split(|c: char| c == '/' || c.is_whitespace())
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// 去掉 `www.` 的小写主机名。
fn host_of(url: &Url) -> String {
    url.host_str()
        .unwrap_or("")
        .trim_end_matches('.')
        .to_ascii_lowercase()
        .trim_start_matches("www.")
        .to_string()
}

/// 同一站点两次请求之间至少隔多久（Pith 隔 1.5 s）。App 持有一份、几次抓取共用；要不要用由 App 定。
pub struct HostPacer {
    gap: Duration,
    next: Mutex<HashMap<String, Instant>>,
}

impl HostPacer {
    pub fn new(gap: Duration) -> Self {
        Self {
            gap,
            next: Mutex::new(HashMap::new()),
        }
    }

    /// 等到可以请求这个站点为止；等的时候每 50 ms 查一次取消。
    pub fn wait(&self, host: &str, cancel: &Cancel) -> Result<(), Error> {
        let until = {
            let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            let at = next.get(host).copied().filter(|t| *t > now).unwrap_or(now);
            next.insert(host.to_string(), at + self.gap);
            at
        };
        while Instant::now() < until {
            cancel.check().map_err(|_| Error::Cancelled)?;
            std::thread::sleep(
                Duration::from_millis(50).min(until.saturating_duration_since(Instant::now())),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_http_urls_without_credentials_are_fetched() {
        assert_eq!(check_url("ftp://example.com/a"), Err(Error::BadUrl));
        assert_eq!(check_url("file:///etc/hosts"), Err(Error::BadUrl));
        assert_eq!(
            check_url("https://user:pw@example.com/"),
            Err(Error::BadUrl)
        );
        assert_eq!(check_url("news/line5.html"), Err(Error::BadUrl));
        assert!(check_url(" https://example.com/docs ").is_ok());
    }

    #[test]
    fn private_addresses_are_not_public() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.9",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "192.0.0.8",
            "::1",
            "::",
            "fd00::1",
            "fe80::1",
            "ff02::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["93.184.216.34", "2606:4700::1111", "1.1.1.1", "100.128.0.1"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
        for host in ["localhost", "dev.localhost", "printer.local", "db.internal"] {
            assert!(local_name(host), "{host}");
        }
        assert!(!local_name("localhost.example.com"));
    }

    #[test]
    fn same_site_allows_www_and_https_only() {
        let u = |s: &str| Url::parse(s).unwrap();
        assert!(same_site(
            &u("http://example.com/a"),
            &u("https://www.example.com/b")
        ));
        assert!(same_site(
            &u("https://www.example.com/a"),
            &u("https://example.com/a/")
        ));
        assert!(
            !same_site(&u("https://example.com/a"), &u("http://example.com/a")),
            "https → http 不跟"
        );
        assert!(!same_site(
            &u("https://example.com/a"),
            &u("https://evil.example/a")
        ));
        assert!(
            same_site(
                &u("https://idp.nature.com/a"),
                &u("https://www.nature.com/b")
            ),
            "同一个可注册域名（v0.5）"
        );
        assert!(same_site(
            &u("https://a.bbc.co.uk/"),
            &u("https://www.bbc.co.uk/")
        ));
        assert!(
            !same_site(&u("https://a.github.io/"), &u("https://b.github.io/")),
            "github.io 是公共后缀"
        );
        assert!(!same_site(
            &u("https://bbc.co.uk/"),
            &u("https://itv.co.uk/")
        ));
        assert!(!same_site(&u("https://1.2.3.4/"), &u("https://1.2.3.5/")));
        assert!(
            is_public_suffix("com") && is_public_suffix("github.io") && is_public_suffix("co.uk")
        );
        assert!(!is_public_suffix("nature.com"));
    }

    #[test]
    fn rules_match_domains_and_prefixes_and_deny_wins() {
        let u = |s: &str| Url::parse(s).unwrap();
        let rules = UrlRules {
            allow: vec!["example.com".into(), "https://docs.other.org/guide/".into()],
            deny: vec!["ads.example.com".into(), "example.com/private/".into()],
        };
        assert!(rules.check(&u("https://www.example.com/a")).is_ok());
        assert!(rules.check(&u("https://docs.other.org/guide/x")).is_ok());
        assert_eq!(
            rules.check(&u("https://ads.example.com/x")),
            Err(Error::Blocked {
                url: "https://ads.example.com/x".into(),
                rule: "ads.example.com".into(),
                allowlist: false
            })
        );
        assert!(matches!(
            rules.check(&u("http://example.com/private/a")),
            Err(Error::Blocked {
                allowlist: false,
                ..
            })
        ));
        assert!(matches!(
            rules.check(&u("https://docs.other.org/blog")),
            Err(Error::Blocked {
                allowlist: true,
                ..
            })
        ));
        assert!(matches!(
            rules.check(&u("https://notexample.com/")),
            Err(Error::Blocked {
                allowlist: true,
                ..
            })
        ));
        assert!(
            UrlRules::default()
                .check(&u("https://any.example/"))
                .is_ok()
        );
        let prefix = UrlRules {
            deny: vec!["https://example.com".into()],
            ..UrlRules::default()
        };
        assert!(
            prefix.check(&u("https://example.com.evil.net/")).is_ok(),
            "前缀规范化成 https://example.com/ 再比"
        );
        assert_eq!(product("Pith/1.3.0 (Macintosh)"), "pith");
        assert_eq!(product("engine-web/0.5.0"), "engine-web");
    }

    #[test]
    fn pacer_spaces_requests_to_the_same_site() {
        let pacer = HostPacer::new(Duration::from_millis(120));
        let cancel = Cancel::new();
        let start = Instant::now();
        pacer.wait("example.com", &cancel).unwrap();
        pacer.wait("other.example", &cancel).unwrap();
        assert!(start.elapsed() < Duration::from_millis(60), "不同站点不等");
        pacer.wait("example.com", &cancel).unwrap();
        assert!(start.elapsed() >= Duration::from_millis(110));
        cancel.cancel();
        assert_eq!(
            pacer.wait("example.com", &cancel).unwrap_err(),
            Error::Cancelled
        );
    }
}
