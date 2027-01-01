//! 渲染（`docs/design.md` §6）：要开 JavaScript 才有正文的页，在本机离屏渲染、取渲染后的 HTML，
//! 再照同一条路取正文（站点规则、文献信息、图、多页照用）。
//!
//! - 渲染器是 [`Renderer`]，App 放进 `FetchOptions::renderer`：Mac 上开了 feature `render` 用 [`webkit`]
//!   （离屏 WKWebView，`osascript` 子进程，连接都经引擎自己的 SOCKS5 代理）；模拟服务（feature `fake`）也能当渲染器。
//! - 什么时候渲染由 `FetchOptions::render`（[`RenderMode`]）定：默认 `Auto` 只渲染太薄的页（先试网站的 Markdown 版），
//!   `Always` 每页都渲染，`Off` 不渲染。挡程序的验证页不拿渲染再试（不绕网站的防护）。
//! - [`render`] 照抓取的规矩查网址（名单、robots.txt、内网），渲染出的 HTML 在 `PageCache` 里另存一格。
//! - 只跑网页自己的脚本、为了让字显示出来：不点、不填、不登录，不带 App 的 Cookie；结果照样是资料。

#[cfg(feature = "render")]
mod socks;
#[cfg(feature = "render")]
mod webkit;

#[cfg(feature = "render")]
pub use webkit::WebKit;

use crate::cache::{How, Sender, Variant, Want};
use crate::fetch::{check_host, robots_check};
use crate::transport::Transport;
use crate::{Error, FetchOptions, Fetched, LIMITS, Origin, UrlRules, check_url, same_site};
use engine_core::Cancel;
use std::sync::Arc;
use std::time::Duration;
use url::Url;

/// 渲染一次最多等多久（网页加载、脚本跑完、页面安静下来，整次）。
pub const RENDER_TIMEOUT: Duration = Duration::from_secs(30);

/// 什么时候渲染（`FetchOptions::render`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RenderMode {
    /// 不渲染（App 关掉；模型给 `render: true` 也不渲染，报 `render_failed`）。
    Off,
    /// 网页太薄（要开 JavaScript、没读到正文）、网站也没给 Markdown 版时渲染。默认。
    #[default]
    Auto,
    /// 每页都先渲染（工具的 `render: true`）；没成就照 `Auto` 走。
    Always,
}

/// 交给渲染器的一次渲染：网址已经照抓取的规矩查过（名单、robots.txt、内网）。
#[non_exhaustive]
pub struct RenderJob<'a> {
    pub url: &'a Url,
    /// App 放开了内网（`FetchOptions::allow_private`）：渲染里的连接也放开。
    pub allow_private: bool,
    /// App 的名单：禁止名单管渲染里的每个连接，允许名单管页面本身（子资源可以来自别的网站，如 CDN）。
    pub rules: &'a UrlRules,
    /// 渲染后的 HTML 最多多少字节。
    pub max_bytes: u64,
    /// 整次最多多久。
    pub timeout: Duration,
    /// App 的 User-Agent：取产品名和版本写在 WebKit 的 User-Agent 末尾。
    pub user_agent: &'a str,
    /// App 给的代理（`FetchOptions::proxy`）：页面的每个连接都要经过它。
    pub proxy: Option<&'a str>,
}

/// 渲染出的页面。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedPage {
    /// 渲染完时的网址（网页自己用脚本换过网址就是新的）。
    pub url: String,
    /// 渲染后的 HTML（去掉了脚本、样式；网页里的 JSON 数据块留着）。
    pub html: String,
    /// 超过大小上限，只留了前面一部分。
    pub truncated: bool,
}

/// 渲染器（App 持有、放进 `FetchOptions::renderer`）。同步的；长任务逐段查 `cancel`。
pub trait Renderer: Send + Sync {
    /// 给人、给模型看的名字（结果里写「用 WebKit 渲染过」）。
    fn name(&self) -> &str;
    /// 渲染一页。超时、出错交 [`Error::RenderFailed`]；这台机器不能渲染交 [`Error::Unsupported`]。
    fn render(&self, job: &RenderJob<'_>, cancel: &Cancel) -> Result<RenderedPage, Error>;
    /// 会不会让每个连接都走 [`RenderJob::proxy`]。默认不会：App 给了代理时就不拿它渲染，免得绕开代理。
    fn uses_proxy(&self) -> bool {
        false
    }
}

/// 这台机器上默认的渲染器：Mac 上开了 feature `render` 是 WebKit，别的是 `None`。App 放进 `FetchOptions::renderer`。
pub fn webkit() -> Option<Arc<dyn Renderer>> {
    #[cfg(all(feature = "render", target_os = "macos"))]
    {
        Some(Arc::new(WebKit::new()))
    }
    #[cfg(not(all(feature = "render", target_os = "macos")))]
    {
        None
    }
}

/// 渲染一个网址：和 [`crate::fetch`] 一样先查网址（名单、模型发起的看 robots.txt、内网），给了缓存就先查渲染过的那一格；
/// 渲染完的网址要在同一个网站、也照名单查。交回的 `Fetched` 是渲染后的 HTML（`text/html; charset=utf-8`，
/// 网址换过时 `redirects` 是原来的网址）。App 没交渲染器交 [`Error::Unsupported`]。
pub fn render(
    url: &str,
    opts: &FetchOptions,
    transport: &dyn Transport,
    cancel: &Cancel,
) -> Result<Fetched, Error> {
    cancel.check().map_err(|_| Error::Cancelled)?;
    let start = check_url(url)?;
    opts.rules.check(&start)?;
    if opts.origin == Origin::Model {
        robots_check(&start, opts, transport, cancel)?;
    }
    let Some(renderer) = &opts.renderer else {
        return Err(Error::Unsupported);
    };
    let max_bytes = opts.max_bytes.min(LIMITS.max_bytes);
    if let Some(cache) = opts.cache.as_ref().filter(|_| !opts.fresh) {
        let want = Want {
            allow_private: opts.allow_private,
            follow_other_sites: false,
            max_bytes,
            variant: Variant::Rendered,
            sender: Sender::rendered(&opts.user_agent),
        };
        if let Some(hit) = cache.get(&start, &want) {
            return Ok(hit);
        }
    }
    let proxy = opts
        .proxy
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty());
    if proxy.is_some() && !renderer.uses_proxy() {
        return Err(Error::RenderFailed {
            why: "App 给了代理，这个渲染器不经过它，就没有渲染。".into(),
        });
    }
    if !opts.allow_private {
        check_host(&start, proxy.is_some(), transport, cancel)?;
    }
    let job = RenderJob {
        url: &start,
        allow_private: opts.allow_private,
        rules: &opts.rules,
        max_bytes,
        timeout: opts.timeout.min(RENDER_TIMEOUT),
        user_agent: &opts.user_agent,
        proxy,
    };
    let page = renderer.render(&job, cancel)?;
    cancel.check().map_err(|_| Error::Cancelled)?;
    let end = check_url(&page.url).map_err(|_| Error::RenderFailed {
        why: "渲染完的网址不对。".into(),
    })?;
    if !same_site(&start, &end) {
        return Err(Error::RenderFailed {
            why: format!("网页用脚本跳到了别的网站（{end}）。"),
        });
    }
    opts.rules.check(&end)?;
    let got = Fetched {
        url: end.to_string(),
        status: 200,
        content_type: Some("text/html; charset=utf-8".into()),
        bytes: page.html.into_bytes(),
        truncated: page.truncated,
        redirects: if end == start {
            Vec::new()
        } else {
            vec![start.to_string()]
        },
        cached_at: None,
    };
    if let Some(cache) = &opts.cache {
        let how = How {
            checked: !opts.allow_private,
            left_site: false,
            limit: max_bytes,
            variant: Variant::Rendered,
            sender: Sender::rendered(&opts.user_agent),
        };
        cache.put(&start, &got, how);
    }
    Ok(got)
}

/// 正则里照字面的写法（WebKit 内容规则的 `url-filter` 用）。
#[cfg(any(feature = "render", test))]
pub(crate) fn literal(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 8);
    for c in value.chars() {
        if ".*+?^$(){}|[]\\/".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// App 的禁止名单 → WebKit 内容规则的网址式样（每个连接、每种资源都拦；`url-filter` 不认 `|`，一条拆成几条）。
#[cfg(any(feature = "render", test))]
pub(crate) fn deny_filters(rules: &UrlRules) -> Vec<String> {
    let mut out = Vec::new();
    for rule in rules
        .deny
        .iter()
        .map(|r| r.trim())
        .filter(|r| !r.is_empty())
    {
        if rule.contains("://") {
            if let Ok(u) = Url::parse(rule) {
                out.push(format!("^{}", literal(u.as_str())));
            }
        } else if rule.contains('/') {
            if let Ok(u) = Url::parse(&format!("https://{rule}")) {
                let rest = u.as_str().trim_start_matches("https://");
                out.push(format!("^https?://{}", literal(rest)));
            }
        } else {
            let domain = rule
                .trim_start_matches("*.")
                .trim_start_matches('.')
                .trim_end_matches('.')
                .to_ascii_lowercase();
            out.push(format!("^[^:]+://{}[:/]", literal(&domain)));
            out.push(format!("^[^:]+://[^/:@]*\\.{}[:/]", literal(&domain)));
        }
    }
    out
}

/// 页面本身（主文档、框架）只能在同一个网站（同一个可注册域名）：https 的页不降成 http。
#[cfg(any(feature = "render", test))]
pub(crate) fn document_filters(url: &Url) -> Vec<String> {
    let scheme = if url.scheme() == "https" {
        "https"
    } else {
        "https?"
    };
    let host = url.host_str().unwrap_or("").trim_end_matches('.');
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare.parse::<std::net::IpAddr>().is_ok() {
        return vec![format!("^{scheme}://{}[:/]", literal(host))];
    }
    let site = crate::fetch::site_of(host);
    vec![
        format!("^{scheme}://{}[:/]", literal(&site)),
        format!("^{scheme}://[^/:@]*\\.{}[:/]", literal(&site)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(filter: &str, url: &str) -> bool {
        // 测试里用 regex 照 WebKit 的意思比（不分大小写）
        regex::RegexBuilder::new(filter)
            .case_insensitive(true)
            .build()
            .unwrap()
            .is_match(url)
    }

    #[test]
    fn documents_stay_on_the_same_site() {
        let f = document_filters(&Url::parse("https://www.nature.com/articles/x").unwrap());
        let ok = |u: &str| f.iter().any(|p| matches(p, u));
        assert!(ok("https://www.nature.com/a"));
        assert!(ok("https://idp.nature.com/login"));
        assert!(ok("https://nature.com/"));
        assert!(!ok("http://www.nature.com/a"), "https 不降成 http");
        assert!(!ok("https://nature.com.evil.net/"));
        assert!(!ok("https://evilnature.com/"));
        assert!(!ok("https://user@nature.com.evil.net/"));
        let ip = document_filters(&Url::parse("http://127.0.0.1:8080/").unwrap());
        assert!(ip.iter().any(|p| matches(p, "http://127.0.0.1:8080/x")));
        assert!(!ip.iter().any(|p| matches(p, "http://127.0.0.10/x")));
        for p in f.iter().chain(&ip) {
            assert!(!p.contains('|'), "WebKit 的 url-filter 不认 |：{p}");
        }
    }

    #[test]
    fn deny_rules_become_url_filters() {
        let rules = UrlRules {
            allow: Vec::new(),
            deny: vec![
                "ads.example.com".into(),
                "example.org/private/".into(),
                "https://cdn.example.net/track".into(),
            ],
        };
        let f = deny_filters(&rules);
        let hit = |u: &str| f.iter().any(|p| matches(p, u));
        assert!(hit("https://ads.example.com/a.js"));
        assert!(hit("wss://x.ads.example.com/socket"));
        assert!(!hit("https://example.com/"));
        assert!(!hit("https://badads.example.com/"));
        assert!(hit("http://example.org/private/a"));
        assert!(!hit("https://example.org/public"));
        assert!(hit("https://cdn.example.net/track?id=1"));
        assert!(!hit("http://cdn.example.net/track"));
        assert_eq!(literal("a.b/c?d"), "a\\.b\\/c\\?d");
    }
}
