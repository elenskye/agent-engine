//! `web_fetch` 的 `via: auto` 在真接口上走一遍（联网、花钱，约 $0.03）：标 `#[ignore]`，验收时手动跑，做法见 `README.md`。
//!
//! ```text
//! ENGINE_WEB_TAVILY_KEY_FILE=<文件> ENGINE_WEB_PARALLEL_KEY_FILE=<文件> ENGINE_WEB_DEEPSEEK_KEY_FILE=<文件> \
//!   ENGINE_LEDGER_DIR=<账本的底> cargo test --release --test live_auto -- --ignored --nocapture --test-threads=1
//! ```
//!
//! 密钥放 600 权限的文件，不打印；没给的那家跳过。账本照 `ENGINE_LEDGER_DIR`，不设就是共用的那份。
//! 本机那一步用「假装被挡」让它稳定地走到后备，付费服务的请求都是真的；每一步选了谁、回了什么、花了多少都打印。

use engine_web::engine_core::Cancel;
use engine_web::engine_core::call::{Ctx, Keys, LocalHost, Output, ToolError, Zeroizing};
use engine_web::tools::{Web, toolkit_with};
use engine_web::transport::{Method, Request, Response};
use engine_web::{Error, Fallback, Fallen, FetchOptions, Transport, Ureq, fetch};
use serde_json::{Value, json};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Instant;

const PAGE: &str = "https://www.rust-lang.org/";
const OTHER: &str = "https://blog.rust-lang.org/2015/05/15/Rust-1.0/";
const MISSING: &str = "https://www.rust-lang.org/engine-web-no-such-page";
/// 程序去取真的会被挡（回 cookie 验证页）。
const BLOCKED: &str = "https://pubmed.ncbi.nlm.nih.gov/34265844/";
/// 整套最多花这么多，报价超了就不跑。
const MAX_USD: f64 = 0.5;

/// 真的 `Ureq`；`blocked` 时网页（robots.txt 除外）一律当本机被挡（403），服务的请求照发、记下来。
struct Live {
    blocked: bool,
    steps: Mutex<Vec<String>>,
}

impl Transport for Live {
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, Error> {
        Ureq.resolve(host, port)
    }

    fn send(&self, req: &Request, cancel: &Cancel) -> Result<Response, Error> {
        self.send_checked(req, cancel, &mut |_| Ok(()))
    }

    fn send_checked(
        &self,
        req: &Request,
        cancel: &Cancel,
        check: &mut dyn FnMut(&Response) -> Result<(), Error>,
    ) -> Result<Response, Error> {
        if self.blocked && req.method == Method::Get && !req.url.ends_with("/robots.txt") {
            self.steps
                .lock()
                .unwrap()
                .push(format!("本机 {} → 当作 403", req.url));
            return Ok(Response::new(403));
        }
        let start = Instant::now();
        let result = Ureq.send_checked(req, cancel, check);
        let said = match &result {
            Ok(r) => format!("HTTP {}，{} 字节", r.status, r.body.len()),
            Err(e) => e.to_string(),
        };
        self.steps.lock().unwrap().push(format!(
            "{:?} {} → {said}（{} ms）",
            req.method,
            req.url,
            start.elapsed().as_millis()
        ));
        result
    }
}

/// 环境变量指的文件里的密钥；`wrong` 里的那几家交一把错的。
struct LiveKeys {
    given: &'static [&'static str],
    wrong: &'static [&'static str],
}

fn key(name: &str) -> Option<Zeroizing<String>> {
    let var = format!("ENGINE_WEB_{}_KEY_FILE", name.to_uppercase());
    let text = Zeroizing::new(std::fs::read_to_string(std::env::var(var).ok()?).ok()?);
    // 文件里可能带说明，只取第一段
    text.split_whitespace()
        .next()
        .map(|k| Zeroizing::new(k.to_owned()))
}

impl Keys for LiveKeys {
    fn get(&self, name: &str) -> Option<Zeroizing<String>> {
        if self.wrong.contains(&name) {
            return Some(Zeroizing::new("not-a-real-key".into()));
        }
        self.given.contains(&name).then(|| key(name)).flatten()
    }
}

struct App;

impl Fallback for App {
    fn name(&self) -> &str {
        "验收用的 App"
    }

    fn fetch(&self, url: &str, _: &Cancel) -> Result<Fallen, Error> {
        Ok(Fallen {
            url: url.into(),
            content_type: Some("text/markdown".into()),
            body: b"# App\n\nFrom the app.".to_vec(),
        })
    }
}

struct Case {
    name: &'static str,
    args: Value,
    blocked: bool,
    given: &'static [&'static str],
    wrong: &'static [&'static str],
    app: bool,
    /// 应当由谁取到；`None` 是都没取到、报本机的错。
    via: Option<&'static str>,
}

#[test]
#[ignore]
fn live_auto_walks_the_whole_chain() {
    let one = |url: &str| json!({"url": url, "via": "auto", "max_chars": 1000});
    let cases = [
        Case {
            name: "本机就取得到：不花钱",
            args: one(PAGE),
            blocked: false,
            given: &["tavily", "parallel", "deepseek"],
            wrong: &[],
            app: false,
            via: Some("local"),
        },
        Case {
            name: "真被挡的页（验证页）→ Tavily",
            args: one(BLOCKED),
            blocked: false,
            given: &["tavily"],
            wrong: &[],
            app: false,
            via: Some("tavily"),
        },
        Case {
            name: "没有 Tavily → Parallel",
            args: one(PAGE),
            blocked: true,
            given: &["parallel", "deepseek"],
            wrong: &[],
            app: false,
            via: Some("parallel"),
        },
        Case {
            name: "Parallel 密钥不对（真 401）→ DeepSeek",
            args: one(PAGE),
            blocked: true,
            given: &["deepseek"],
            wrong: &["parallel"],
            app: false,
            via: Some("deepseek"),
        },
        Case {
            name: "一次几页，有一页不存在",
            args: json!({"urls": [PAGE, OTHER, MISSING], "via": "auto", "max_chars": 3000}),
            blocked: true,
            given: &["parallel", "deepseek"],
            wrong: &[],
            app: false,
            via: Some("parallel"),
        },
        Case {
            name: "只有一页、谁也取不到：报本机的错",
            args: one(MISSING),
            blocked: true,
            given: &["parallel", "deepseek"],
            wrong: &[],
            app: false,
            via: None,
        },
        Case {
            name: "Tavily 密钥不对：不换别家，交给 App",
            args: one(PAGE),
            blocked: true,
            given: &["parallel", "deepseek"],
            wrong: &["tavily"],
            app: true,
            via: Some("app"),
        },
        Case {
            name: "Parallel、DeepSeek 密钥都不对 → App",
            args: one(PAGE),
            blocked: true,
            given: &[],
            wrong: &["parallel", "deepseek"],
            app: true,
            via: Some("app"),
        },
    ];

    let cancel = Cancel::new();
    let host = LocalHost::default();
    let (mut quoted, mut spent, mut wrong) = (0.0, 0.0, Vec::new());
    for case in &cases {
        println!("\n== {}", case.name);
        if let Some(missing) = case.given.iter().find(|name| key(name).is_none()) {
            println!("   跳过：没给 {missing} 的密钥文件");
            continue;
        }
        let live = Arc::new(Live {
            blocked: case.blocked,
            steps: Mutex::default(),
        });
        let web = Web {
            app: "验收".into(),
            fallback: case.app.then(|| Arc::new(App) as Arc<dyn Fallback>),
            ..Web::new(live.clone())
        };
        let keys = LiveKeys {
            given: case.given,
            wrong: case.wrong,
        };
        let ctx = Ctx {
            keys: &keys,
            ..host.ctx(&cancel)
        };
        let kit = toolkit_with(web);
        let prepared = kit.prepare("web_fetch", &case.args, &ctx).unwrap();
        let quote = prepared.quote().unwrap();
        println!("   报价：{} ${:.5}", quote.service, quote.usd);
        assert!(!prepared.needs_confirm(), "过了花钱的门槛，先别跑");
        // 换过去的那家也算进来：每页最多再花这么多
        quoted += quote.usd + 3.0 * 0.001;
        assert!(quoted <= MAX_USD, "整套报价 ${quoted:.4}，超过 ${MAX_USD}");

        let result = kit.run(prepared, &ctx);
        for step in live.steps.lock().unwrap().iter() {
            println!("   {step}");
        }
        let (via, usd) = report(&result);
        spent += usd;
        if via.as_deref() != case.via {
            wrong.push(format!(
                "{}：应当是 {:?}，实际 {via:?}",
                case.name, case.via
            ));
        }
    }
    println!("\n合计花了 ${spent:.5}");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// 打印结果，交回由谁取到、花了多少。
fn report(result: &Result<Output, ToolError>) -> (Option<String>, f64) {
    let used: Vec<_> = match result {
        Ok(out) => out.usage.iter().chain(&out.extra_usage).collect(),
        Err(e) => e
            .usage
            .as_deref()
            .into_iter()
            .chain(&e.extra_usage)
            .collect(),
    };
    for u in &used {
        println!(
            "   用量：{} {} {} = ${:.5}{}",
            u.service,
            u.units,
            u.unit,
            u.usd,
            if u.estimated { "（估算）" } else { "" }
        );
    }
    let via = match result {
        Ok(out) => {
            let rows = out.data["results"].as_array();
            for page in rows.map_or(std::slice::from_ref(&out.data), Vec::as_slice) {
                println!(
                    "   结果：{} via {}，本机：{} {}",
                    page["url"], page["via"], page["fallback_from"], page["message"]
                );
            }
            out.data["via"].as_str().map(str::to_owned)
        }
        Err(e) => {
            println!("   没取到：{} {}", e.kind, e.message);
            None
        }
    };
    (via, used.iter().map(|u| u.usd).sum())
}

/// 大文件看回复头就停（不花钱、不要密钥）：Python 源码包约 20 MB，超过默认的 10 MB。
#[test]
#[ignore]
fn live_large_original_stops_at_the_header() {
    let start = Instant::now();
    let error = fetch(
        "https://www.python.org/ftp/python/3.12.0/Python-3.12.0.tar.xz",
        &FetchOptions::default(),
        &Ureq,
        &Cancel::new(),
    )
    .unwrap_err();
    println!("{error}（{} ms）", start.elapsed().as_millis());
    assert!(matches!(error, Error::OriginalTooLarge { bytes, .. } if bytes > 15 << 20));
}
