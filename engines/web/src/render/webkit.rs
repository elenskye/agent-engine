//! WebKit 渲染器（feature `render`，只在 Mac 上，`docs/decisions/0009`）：`sandbox-exec` 里的 `osascript -l JavaScript`
//! 跑 `web_render.js`，开离屏的 WKWebView。
//!
//! - 一次一个子进程（几个线程同时要渲染就排队），每次新开；取消、超时就杀子进程。不在引擎进程里开 WebKit。
//! - 每次不留数据的存储（`nonPersistentDataStore`），不带站主的 cookie 和登录；App 的 Cookie 头也不带进去。
//! - 连接都走引擎自己的 SOCKS5 代理（`socks.rs`，只听 127.0.0.1、随机端口、只活这一次）：照抓取的规矩查地址、钉 IP。
//! - 内容规则：页面本身只能在同一个网站；网址里写明的本机、内网地址拦下；App 的禁止名单每种资源都拦。关 WebRTC。
//! - 沙盒：子进程不能开别的 App（`lsopen`）、发 Apple Events、碰钥匙串（照 Peck）。

use super::socks::{Guard, Proxy};
use super::{RenderJob, RenderedPage, Renderer, deny_filters, document_filters};
use crate::Error;
use engine_core::Cancel;
use std::net::SocketAddr;
use std::time::Duration;

/// 离屏 WebKit 渲染器。`WebKit::new()`，放进 `FetchOptions::renderer`（或用 [`super::webkit`]）。
#[derive(Debug, Default)]
pub struct WebKit {
    /// 只有测试用：放开本机起的那一个夹具（内网照拦）。
    test_origin: Option<SocketAddr>,
}

impl WebKit {
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub(crate) fn for_fixture(addr: SocketAddr) -> Self {
        Self {
            test_origin: Some(addr),
        }
    }
}

impl Renderer for WebKit {
    fn name(&self) -> &str {
        "WebKit"
    }

    fn render(&self, job: &RenderJob<'_>, cancel: &Cancel) -> Result<RenderedPage, Error> {
        #[cfg(target_os = "macos")]
        {
            mac::render(job, cancel, self.test_origin)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (job, cancel, self.test_origin);
            Err(Error::Unsupported)
        }
    }
}

/// 页面安静多久算加载完（没有在跑的请求、DOM 没动）。
const QUIET: Duration = Duration::from_millis(750);
/// 加载完最多再等多久（一直有动静的页面到这里就取）。
const SETTLE: Duration = Duration::from_secs(5);

/// `App/1.2.3 (…)` → `App/1.2.3`：写在 WebKit 的 User-Agent 末尾。
fn app_name(user_agent: &str) -> String {
    user_agent
        .split_whitespace()
        .next()
        .filter(|p| p.contains('/'))
        .unwrap_or("")
        .to_string()
}

/// 给 `web_render.js` 的参数。
fn config(
    job: &RenderJob<'_>,
    rules_dir: &str,
    port: u16,
    test_origin: Option<SocketAddr>,
) -> serde_json::Value {
    serde_json::json!({
        "url": job.url.as_str(),
        "documents": document_filters(job.url),
        "deny": deny_filters(job.rules),
        "allowPrivate": job.allow_private,
        "testOrigin": test_origin.map(|a| format!("http://{a}")),
        "rulesDir": rules_dir,
        "limit": job.max_bytes,
        "proxyPort": port,
        // 脚本自己比子进程的限时早一秒收手，好交回原因
        "timeoutMs": job.timeout.saturating_sub(Duration::from_secs(1)).as_millis().max(1000) as u64,
        "quietMs": QUIET.as_millis() as u64,
        "settleMs": SETTLE.as_millis() as u64,
        "appName": app_name(job.user_agent),
    })
}

/// 子进程交回的 JSON → 页面或错。
fn parse(stdout: &[u8]) -> Result<RenderedPage, Error> {
    let v: serde_json::Value = serde_json::from_slice(stdout).map_err(|_| Error::RenderFailed {
        why: "WebKit 交回的结果看不懂。".into(),
    })?;
    if let Some(error) = v["error"].as_str() {
        let mut why: String = error.chars().take(200).collect();
        if !why.ends_with('。') {
            why.push('。');
        }
        return Err(Error::RenderFailed { why });
    }
    let (Some(url), Some(html)) = (v["url"].as_str(), v["html"].as_str()) else {
        return Err(Error::RenderFailed {
            why: "WebKit 没有交回网页。".into(),
        });
    };
    Ok(RenderedPage {
        url: url.to_string(),
        html: html.to_string(),
        truncated: v["partial"].as_bool().unwrap_or(false),
    })
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Instant;

    const SCRIPT: &str = include_str!("web_render.js");
    /// 沙盒：照 Peck，挡钥匙串、开别的 App、发 Apple Events。
    const PROFILE: &str = "(version 1)(allow default)\
        (deny mach-lookup (global-name \"com.apple.SecurityServer\") (global-name \"com.apple.securityd\") (global-name \"com.apple.securityd.xpc\"))\
        (deny lsopen)(deny appleevent-send)";
    /// 杀子进程前比脚本的限时多等的。
    const GRACE: Duration = Duration::from_secs(2);

    /// 一次只开一个 WebKit（同一个进程里几个线程同时要渲染就排队）。
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    pub(super) fn render(
        job: &RenderJob<'_>,
        cancel: &Cancel,
        test_origin: Option<SocketAddr>,
    ) -> Result<RenderedPage, Error> {
        let started = Instant::now();
        let limit = job.timeout + GRACE;
        let _turn = loop {
            match ONE_AT_A_TIME.try_lock() {
                Ok(guard) => break guard,
                Err(std::sync::TryLockError::Poisoned(e)) => break e.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => {
                    cancel.check().map_err(|_| Error::Cancelled)?;
                    if started.elapsed() >= limit {
                        return Err(Error::RenderFailed {
                            why: "等别的渲染等超时了。".into(),
                        });
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        };
        let dir = RulesDir::new()?;
        let proxy = Proxy::start(Guard {
            allow_private: job.allow_private,
            rules: job.rules.clone(),
            test_allow: test_origin,
        })
        .map_err(|_| Error::RenderFailed {
            why: "起不了渲染用的代理。".into(),
        })?;
        let cfg = config(job, &dir.path.to_string_lossy(), proxy.port, test_origin);
        let mut child = Command::new("/usr/bin/sandbox-exec")
            .args([
                "-p",
                PROFILE,
                "/usr/bin/osascript",
                "-l",
                "JavaScript",
                "-e",
                SCRIPT,
            ])
            .arg(cfg.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| Error::RenderFailed {
                why: "起不了 osascript。".into(),
            })?;
        // 边跑边读（结果可能有几 MB，不读满了管道子进程就卡住）
        let mut out = child.stdout.take().expect("stdout 接了管道");
        let mut err = child.stderr.take().expect("stderr 接了管道");
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = out.read_to_end(&mut buf);
            buf
        });
        let err_reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = (&mut err).take(64 * 1024).read_to_end(&mut buf);
            buf
        });
        let begun = Instant::now();
        let status = loop {
            if cancel.check().is_err() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::Cancelled);
            }
            if begun.elapsed() >= limit {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::RenderFailed {
                    why: "WebKit 没在限时内渲染完。".into(),
                });
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Error::RenderFailed {
                        why: "等不到 osascript。".into(),
                    });
                }
            }
        };
        drop(proxy);
        let stdout = reader.join().unwrap_or_default();
        let stderr = err_reader.join().unwrap_or_default();
        if !status.success() {
            let line = String::from_utf8_lossy(&stderr);
            let last = line.trim().lines().last().unwrap_or("").trim();
            log::debug!("osascript 出错：{last}");
            return Err(Error::RenderFailed {
                why: "osascript 出错了。".into(),
            });
        }
        parse(&stdout)
    }

    /// WebKit 内容规则编译进去的临时目录（`engine-web-` 开头，用完就删）。
    struct RulesDir {
        path: std::path::PathBuf,
    }

    impl RulesDir {
        fn new() -> Result<Self, Error> {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let path = std::env::temp_dir().join(format!(
                "engine-web-render-{}-{nanos}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::SeqCst)
            ));
            std::fs::create_dir(&path).map_err(|_| Error::RenderFailed {
                why: "建不了渲染用的临时目录。".into(),
            })?;
            Ok(Self { path })
        }
    }

    impl Drop for RulesDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    /// 沙盒里的 osascript 发不了 Apple Events（问 Finder 启动盘的名字要发一个；Finder 一直在跑，沙盒里报「没在跑」）。
    #[test]
    fn the_sandbox_blocks_apple_events() {
        let out = Command::new("/usr/bin/sandbox-exec")
            .args(["-p", PROFILE, "/usr/bin/osascript", "-e"])
            .arg("tell application \"Finder\" to get name of startup disk")
            .output()
            .unwrap();
        assert!(
            !out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::UrlRules;
    #[cfg(target_os = "macos")]
    use std::sync::{Arc, Mutex};

    #[test]
    fn config_and_results() {
        assert_eq!(app_name("Pith/1.3.0 (Macintosh)"), "Pith/1.3.0");
        assert_eq!(app_name("engine-web/0.5.0"), "engine-web/0.5.0");
        assert_eq!(app_name("Mozilla"), "");
        let url = url::Url::parse("https://www.example.com/a").unwrap();
        let rules = UrlRules::default();
        let job = RenderJob {
            url: &url,
            allow_private: false,
            rules: &rules,
            max_bytes: 1000,
            timeout: Duration::from_secs(30),
            user_agent: "Pith/1.3.0",
        };
        let cfg = config(&job, "/tmp/x", 4242, None);
        assert_eq!(cfg["timeoutMs"], 29_000);
        assert_eq!(cfg["proxyPort"], 4242);
        assert_eq!(cfg["testOrigin"], serde_json::Value::Null);
        assert_eq!(cfg["documents"].as_array().unwrap().len(), 2);
        assert_eq!(
            parse(br#"{"url":"https://a.example/","html":"<p>x</p>","partial":true}"#).unwrap(),
            RenderedPage {
                url: "https://a.example/".into(),
                html: "<p>x</p>".into(),
                truncated: true
            }
        );
        assert_eq!(
            parse(r#"{"error":"WebKit 没在限时内加载完。"}"#.as_bytes()),
            Err(Error::RenderFailed {
                why: "WebKit 没在限时内加载完。".into()
            })
        );
        assert!(matches!(parse(b"nope"), Err(Error::RenderFailed { .. })));
    }

    /// 本机起的夹具网站：照路径回写好的页，记下每个请求的路径。
    #[cfg(target_os = "macos")]
    fn serve(
        routes: Vec<(&'static str, &'static str, String)>,
    ) -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let hits: Arc<Mutex<Vec<String>>> = Arc::default();
        let seen = hits.clone();
        std::thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                let mut buf = [0u8; 8192];
                let n = s.read(&mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                seen.lock().unwrap().push(path.clone());
                let (status, ct, body) = routes
                    .iter()
                    .find(|(p, _, _)| *p == path.split('?').next().unwrap_or(""))
                    .map(|(_, ct, b)| ("200 OK", *ct, b.clone()))
                    .unwrap_or(("404 Not Found", "text/plain", "missing".into()));
                let _ = write!(
                    s,
                    "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (addr, hits)
    }

    #[cfg(target_os = "macos")]
    fn job_for<'a>(url: &'a url::Url, rules: &'a UrlRules) -> RenderJob<'a> {
        RenderJob {
            url,
            allow_private: false,
            rules,
            max_bytes: 10 * 1024 * 1024,
            timeout: Duration::from_secs(20),
            user_agent: "engine-web-test/0.5.0",
        }
    }

    /// 脚本加上去的字读得到；页面里指到另一个本机服务的图、fetch 都到不了（内容规则、代理拦）；网页的 JSON 数据块留着。
    #[cfg(target_os = "macos")]
    #[test]
    fn webkit_reads_what_scripts_add_and_cannot_reach_other_local_services() {
        let (private, private_hits) = serve(vec![("/probe", "text/plain", "private".into())]);
        let story = format!(
            "<article><h1>Rendered article</h1><p>{}</p><p>End of the rendered article.</p></article>",
            "This paragraph came from JavaScript. ".repeat(40)
        );
        let shell = format!(
            r#"<html><head><title>Shell</title><script type="application/ld+json">{{"@type":"Article"}}</script></head><body><img src="http://{private}/probe?img"><main></main><script>
            fetch('http://{private}/probe?fetch').catch(() => {{}});
            fetch('/story').then(r => r.text()).then(story => {{
                setTimeout(() => {{ document.querySelector('main').innerHTML = story; }}, 200);
            }});
            </script></body></html>"#
        );
        let (base, hits) = serve(vec![
            ("/", "text/html", shell),
            ("/story", "text/plain", story),
        ]);
        let url = url::Url::parse(&format!("http://{base}/")).unwrap();
        let rules = UrlRules::default();
        let page = WebKit::for_fixture(base)
            .render(&job_for(&url, &rules), &Cancel::new())
            .unwrap();
        assert!(
            page.html.contains("End of the rendered article."),
            "{}",
            page.html
        );
        assert!(page.html.contains("application/ld+json"), "JSON 数据块留着");
        assert!(!page.html.contains("document.querySelector"), "脚本去掉");
        assert!(
            private_hits.lock().unwrap().is_empty(),
            "另一个本机服务不该被请求到"
        );
        assert!(hits.lock().unwrap().contains(&"/story".to_string()));
    }

    /// WebRTC 不走代理，关掉了；User-Agent 末尾是 App 的名字。
    #[cfg(target_os = "macos")]
    #[test]
    fn webkit_has_no_webrtc_and_names_the_app() {
        let html = "<html><body><main></main><script>document.querySelector('main').innerHTML = '<article><h1>RTC ' + typeof RTCPeerConnection + '</h1><p>' + navigator.userAgent + '</p></article>';</script></body></html>".to_string();
        let (base, _) = serve(vec![("/", "text/html", html)]);
        let url = url::Url::parse(&format!("http://{base}/")).unwrap();
        let rules = UrlRules::default();
        let page = WebKit::for_fixture(base)
            .render(&job_for(&url, &rules), &Cancel::new())
            .unwrap();
        assert!(page.html.contains("RTC undefined"), "{}", page.html);
        assert!(page.html.contains("engine-web-test/0.5.0"), "{}", page.html);
    }

    /// 页面用脚本跳到别的网站（这里是本机的另一个名字）：拦下，渲染没成，那边收不到请求。
    #[cfg(target_os = "macos")]
    #[test]
    fn webkit_stays_on_the_site() {
        let (other, other_hits) = serve(vec![("/", "text/html", "<p>Other site</p>".into())]);
        let to = format!("http://localhost:{}/", other.port());
        let html = format!(
            "<html><body><p>Original</p><script>location.href = '{to}';</script></body></html>"
        );
        let (base, _) = serve(vec![("/", "text/html", html)]);
        let url = url::Url::parse(&format!("http://{base}/")).unwrap();
        let rules = UrlRules::default();
        let got = WebKit::for_fixture(base).render(&job_for(&url, &rules), &Cancel::new());
        // 跳转被拦下：要么报渲染没成，要么停在原页
        if let Ok(page) = &got {
            assert!(
                page.url.starts_with(&format!("http://{base}")),
                "{}",
                page.url
            );
        }
        assert!(
            other_hits.lock().unwrap().is_empty(),
            "别的网站不该收到请求"
        );
    }

    /// App 的禁止名单（网址前缀）拦渲染里的子资源。
    #[cfg(target_os = "macos")]
    #[test]
    fn webkit_obeys_the_deny_list() {
        let html = "<html><body><main><p>Base text that is long enough.</p></main><script>fetch('/blocked/x').catch(() => {}); fetch('/open/x').catch(() => {});</script></body></html>".to_string();
        let (base, hits) = serve(vec![
            ("/", "text/html", html),
            ("/open/x", "text/plain", "ok".into()),
        ]);
        let url = url::Url::parse(&format!("http://{base}/")).unwrap();
        let rules = UrlRules {
            allow: Vec::new(),
            deny: vec![format!("http://{base}/blocked/")],
        };
        WebKit::for_fixture(base)
            .render(&job_for(&url, &rules), &Cancel::new())
            .unwrap();
        let hits = hits.lock().unwrap();
        assert!(hits.iter().any(|h| h == "/open/x"), "{hits:?}");
        assert!(!hits.iter().any(|h| h.starts_with("/blocked/")), "{hits:?}");
    }

    /// 取消就杀子进程：WebKit 连着的连接跟着断。
    #[cfg(target_os = "macos")]
    #[test]
    fn webkit_stops_when_cancelled() {
        use std::io::Read;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (reached, loading) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut webkit, _) = listener.accept().unwrap();
            webkit
                .set_read_timeout(Some(Duration::from_secs(8)))
                .unwrap();
            let mut buf = [0u8; 4096];
            assert!(webkit.read(&mut buf).unwrap() > 0);
            reached.send(()).unwrap();
            // 不回，等 WebKit 断开
            let gone = webkit.read(&mut buf);
            assert!(
                matches!(gone, Ok(0) | Err(_)),
                "取消后连接应当断开：{gone:?}"
            );
        });
        let cancel = Cancel::new();
        let stopper = cancel.clone();
        std::thread::spawn(move || {
            loading.recv_timeout(Duration::from_secs(10)).unwrap();
            stopper.cancel();
        });
        let url = url::Url::parse(&format!("http://{addr}/hold")).unwrap();
        let rules = UrlRules::default();
        let started = std::time::Instant::now();
        let got = WebKit::for_fixture(addr).render(&job_for(&url, &rules), &cancel);
        assert_eq!(got, Err(Error::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(12));
        server.join().unwrap();
    }

    /// 解析到本机的域名（`localtest.me` → 127.0.0.1）：图、fetch、WebSocket 都到不了本机的服务。WebKit 只对网址里写明的
    /// 回环地址不走代理（由内容规则拦），名字都交给代理，这条能证明代理在路上。
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "要联网（解析 localtest.me）"]
    fn live_webkit_cannot_reach_local_services_by_name() {
        let (private, private_hits) = serve(vec![("/probe", "text/plain", "private".into())]);
        let port = private.port();
        let html = format!(
            r#"<html><body><img src="http://localtest.me:{port}/probe?img"><main></main><script>
            fetch('http://localtest.me:{port}/probe?fetch').catch(() => {{}});
            try {{ new WebSocket('ws://localtest.me:{port}/probe?ws'); }} catch (e) {{}}
            setTimeout(() => {{ document.querySelector('main').innerHTML = '<article><h1>Done</h1><p>' + 'Text from script. '.repeat(40) + '</p></article>'; }}, 300);
            </script></body></html>"#
        );
        let (base, _) = serve(vec![("/", "text/html", html)]);
        let url = url::Url::parse(&format!("http://{base}/")).unwrap();
        let rules = UrlRules::default();
        let page = WebKit::for_fixture(base)
            .render(&job_for(&url, &rules), &Cancel::new())
            .unwrap();
        assert!(page.html.contains("Done"), "{}", page.html);
        assert!(
            private_hits.lock().unwrap().is_empty(),
            "解析到本机的域名不该连上"
        );
    }
}
