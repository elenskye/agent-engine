//! 模拟服务（feature `fake`）：按网址回写好的回复，记下每个请求。测试和 App 的模拟模式用它，不连外网。
//! 它也是模拟的渲染器（名字叫「WebKit」）：`rendered` 写好渲染后的 HTML，放进 `FetchOptions::renderer`。
//!
//! ```ignore
//! let fake = Arc::new(Fake::new()
//!     .page("https://news.example.com/a", "text/html; charset=utf-8", "<p>…</p>")
//!     .redirect("https://news.example.com/old", "/a")
//!     .host("intranet.example.com", "10.0.0.5")
//!     .rendered("https://app.example.com/", "<article>…</article>")
//!     .reply(Method::Post, "https://api.tavily.com/search", Response::with(200, "application/json", r#"{"results":[]}"#)));
//! opts.renderer = Some(fake.clone());
//! ```

use crate::render::{RenderJob, RenderedPage, Renderer};
use crate::transport::{Method, Request, Response, Transport};
use crate::{Error, doh};
use engine_core::Cancel;
use serde_json::json;
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;

/// 记下的一个请求（模拟服务里头的值照原样记，测试要核对）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub pinned: Vec<SocketAddr>,
}

impl Seen {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// 请求体当 JSON 读。
    pub fn json(&self) -> serde_json::Value {
        self.body
            .as_deref()
            .and_then(|b| serde_json::from_slice(b).ok())
            .unwrap_or_default()
    }
}

/// 一个网址写好的几次回复。
type Replies = VecDeque<Result<Response, Error>>;

#[derive(Default)]
pub struct Fake {
    /// 同一个网址的几次回复按顺序用，最后一个一直重复。
    routes: Mutex<HashMap<(Method, String), Replies>>,
    hosts: HashMap<String, Vec<IpAddr>>,
    seen: Mutex<Vec<Seen>>,
    /// 渲染：网址 → 渲染后的页面（或错）。
    renders: HashMap<String, Result<RenderedPage, Error>>,
    rendered_urls: Mutex<Vec<String>>,
    search_examples: bool,
}

impl Fake {
    pub fn new() -> Self {
        Self::default()
    }

    /// 用清单里的三家搜索服务样本。可以用 `reply` 为某个端点另配回复。
    pub fn with_search_examples(mut self) -> Self {
        self.search_examples = true;
        self
    }

    /// 一个 200 的页面。
    pub fn page(self, url: &str, content_type: &str, body: impl Into<Vec<u8>>) -> Self {
        self.reply(Method::Get, url, Response::with(200, content_type, body))
    }

    /// 一个 302 跳转。
    pub fn redirect(self, from: &str, to: &str) -> Self {
        self.reply(Method::Get, from, Response::new(302).header("location", to))
    }

    /// 写好的回复。同一个网址写几次就按顺序回（重试的测试用），最后一个一直重复。
    pub fn reply(self, method: Method, url: &str, resp: Response) -> Self {
        self.push(method, url, Ok(resp))
    }

    /// 这个网址连不上、超时这类。
    pub fn fail(self, method: Method, url: &str, error: Error) -> Self {
        self.push(method, url, Err(error))
    }

    fn push(self, method: Method, url: &str, resp: Result<Response, Error>) -> Self {
        self.routes
            .lock()
            .unwrap()
            .entry((method, url.to_string()))
            .or_default()
            .push_back(resp);
        self
    }

    /// 主机解析成这个地址（内网检查的测试用）。没写的主机解析成一个公网地址；写成空串表示解析不了。
    pub fn host(mut self, host: &str, ip: &str) -> Self {
        let ips = ip.parse().into_iter().collect();
        self.hosts.insert(host.to_ascii_lowercase(), ips);
        self
    }

    /// 主机解析成这几个地址（混着公网、内网的，多个假地址的）。
    pub fn addrs(mut self, host: &str, ips: &[&str]) -> Self {
        let ips = ips.iter().map(|ip| ip.parse().expect("要给 IP")).collect();
        self.hosts.insert(host.to_ascii_lowercase(), ips);
        self
    }

    /// 本机开着 fake-ip 的代理：主机解析成假地址 198.18.0.7，几家 DoH 都答真实地址是这些。
    pub fn behind_proxy(self, host: &str, real: &[&str]) -> Self {
        let real: Vec<IpAddr> = real.iter().map(|ip| ip.parse().expect("要给 IP")).collect();
        let host = host.to_ascii_lowercase();
        let mut fake = self.host(&host, "198.18.0.7");
        for service in doh::SERVICES {
            for kind in doh::TYPES {
                let answer: Vec<_> = real
                    .iter()
                    .filter(|ip| ip.is_ipv4() == (kind == 1))
                    .map(|ip| json!({"name": host, "type": kind, "TTL": 60, "data": ip}))
                    .collect();
                let body = json!({"Status": 0, "TC": false, "Answer": answer}).to_string();
                fake = fake.reply(
                    Method::Get,
                    &doh::query_url(service, &host, kind),
                    Response::with(200, "application/dns-json", body),
                );
            }
        }
        fake
    }

    /// 到现在为止收到的请求。
    pub fn requests(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    /// 渲染这个网址得到这段 HTML（渲染完还在这个网址）。没写的网址渲染报 `RenderFailed`。
    pub fn rendered(self, url: &str, html: &str) -> Self {
        self.rendered_at(url, url, html)
    }

    /// 渲染这个网址时网页用脚本换到了 `end`。
    pub fn rendered_at(mut self, url: &str, end: &str, html: &str) -> Self {
        self.renders.insert(
            url.to_string(),
            Ok(RenderedPage {
                url: end.to_string(),
                html: html.to_string(),
                truncated: false,
            }),
        );
        self
    }

    /// 渲染这个网址出错。
    pub fn render_fails(mut self, url: &str, error: Error) -> Self {
        self.renders.insert(url.to_string(), Err(error));
        self
    }

    /// 到现在为止渲染过的网址。
    pub fn renders(&self) -> Vec<String> {
        self.rendered_urls.lock().unwrap().clone()
    }
}

impl Renderer for Fake {
    fn name(&self) -> &str {
        "WebKit"
    }

    fn uses_proxy(&self) -> bool {
        true
    }

    fn render(&self, job: &RenderJob<'_>, cancel: &Cancel) -> Result<RenderedPage, Error> {
        cancel.check().map_err(|_| Error::Cancelled)?;
        let url = job.url.as_str().to_string();
        self.rendered_urls.lock().unwrap().push(url.clone());
        match self.renders.get(&url) {
            Some(Ok(page)) => {
                let mut page = page.clone();
                if page.html.len() as u64 > job.max_bytes {
                    let mut cut = job.max_bytes as usize;
                    while !page.html.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    page.html.truncate(cut);
                    page.truncated = true;
                }
                Ok(page)
            }
            Some(Err(e)) => Err(e.clone()),
            None => Err(Error::RenderFailed {
                why: "模拟的渲染器没有这一页。".into(),
            }),
        }
    }
}

impl Transport for Fake {
    fn simulated(&self) -> bool {
        true
    }

    fn resolve(&self, host: &str, _port: u16) -> Result<Vec<IpAddr>, Error> {
        match self.hosts.get(&host.to_ascii_lowercase()) {
            Some(ips) if ips.is_empty() => Err(Error::UnknownHost),
            Some(ips) => Ok(ips.clone()),
            None => Ok(vec!["93.184.216.34".parse().unwrap()]),
        }
    }

    fn send(&self, req: &Request, cancel: &Cancel) -> Result<Response, Error> {
        cancel.check().map_err(|_| Error::Cancelled)?;
        self.seen.lock().unwrap().push(Seen {
            method: req.method,
            url: req.url.clone(),
            headers: req
                .headers
                .iter()
                .map(|(n, v)| (n.clone(), v.to_string()))
                .collect(),
            body: req.body.clone(),
            pinned: req.pinned.clone(),
        });
        let mut routes = self.routes.lock().unwrap();
        let reply = match routes.get_mut(&(req.method, req.url.clone())) {
            Some(queue) if queue.len() > 1 => queue.pop_front().unwrap(),
            Some(queue) => queue.front().cloned().unwrap(),
            None => Ok(self
                .search_example(req)
                .unwrap_or_else(|| Response::with(404, "text/html", "<h1>404</h1>"))),
        };
        let mut resp = reply?;
        if resp.body.len() as u64 > req.max_bytes {
            resp.body.truncate(req.max_bytes as usize);
            resp.truncated = true;
        }
        Ok(resp)
    }
}

impl Fake {
    fn search_example(&self, req: &Request) -> Option<Response> {
        if !self.search_examples || req.method != Method::Post {
            return None;
        }
        let body = match req.url.as_str() {
            "https://api.parallel.ai/v1/search" => {
                r#"{
                "search_id":"search_demo",
                "results":[{"url":"https://news.example.com/city/2026/line5-south.html",
                    "title":"Example City opens Line 5 extension","publish_date":"2026-11-20",
                    "excerpts":["Six new stations opened on Friday."]}],
                "warnings":null,"usage":[{"name":"sku_search","count":1}]
            }"#
            }
            "https://api.deepseek.com/v1/tools/search" => {
                let body: serde_json::Value = serde_json::from_slice(req.body.as_deref()?).ok()?;
                if body["query"].as_str()?.contains("冷门") {
                    r#"{"results":[]}"#
                } else {
                    r#"{"results":[{"url":"https://news.example.com/city/2026/line5-south.html",
                        "title":"示例市五号线新站开放","date":"2026-11-20T00:00:00Z",
                        "summary":"新增六座车站，首班车六点发车。","snippet":"五号线南延段",
                        "site_name":"示例市新闻","rerank_score":2.3,"authority":3}]}"#
                }
            }
            "https://qianfan.baidubce.com/v2/ai_search/web_search" => {
                r#"{
                "request_id":"demo-request",
                "references":[{"id":1,"url":"https://archive.example/metro/line5",
                    "title":"五号线老站改造简报","date":"2026-11-19 09:30:00",
                    "content":"南延前，老站增设了换乘通道。","snippet":"老站新增通道",
                    "website":"示例市档案","rerank_score":1}]
            }"#
            }
            _ => return None,
        };
        Some(Response::with(200, "application/json", body))
    }
}
