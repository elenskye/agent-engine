//! `web_fetch`：本机抓网页，取不到时可用付费服务或 App 后备。PDF、图片这类原件作附件交回。

use super::extract::{
    Shape, article_json, article_of, fetched_article, follow_pages, mode_of, page_lines, render_as,
    render_line, stopped_json, wanted,
};
use super::{DATA_NOTE, Web, cache_line, fetch_opts, seen_check, tool_error};
use crate::error::size;
use crate::search_service::{Client, Page};
use crate::tavily::{self, Depth};
use crate::{Article, Error, Fallback, FetchOptions, Mode, check_url, fetch, sniff};
use crate::{deepseek, parallel};
use engine_core::call::{
    Attachment, AttachmentContent, Ctx, Output, Quote, ToolError, Units, Usage, fallback_hold,
};
use engine_core::tool::ToolSpec;
use serde_json::{Value, json};
use std::sync::LazyLock;

/// 一次最多读几个网址（`urls`）。
const MAX_URLS: usize = 10;
/// 几个网址分 `max_chars` 时，每页至少给这么多字（页多、`max_chars` 小时总数会略超）。
const MIN_SECTION: usize = 300;

pub(super) const MANIFEST: &str = include_str!("../../tools/web_fetch.json");

static SPEC: LazyLock<ToolSpec> =
    LazyLock::new(|| serde_json::from_str(MANIFEST).expect("web_fetch 清单合法"));

fn services<'a>(via: &'a str, ctx: &Ctx<'_>) -> Vec<&'a str> {
    match via {
        "local" => vec![],
        "auto" if ctx.keys.contains("tavily") => vec!["tavily"],
        "auto" => ["parallel", "deepseek"]
            .into_iter()
            .filter(|service| ctx.keys.contains(service))
            .collect(),
        service => vec![service],
    }
}

fn paid_units(service: &str, n: usize, args: &Value) -> (&'static str, f64) {
    match service {
        "parallel" => ("url", n as f64),
        "deepseek" => ("request", n as f64),
        _ => ("credit", tavily::quote::extract(n, depth(args))),
    }
}

pub(super) fn route(_: &Web, args: &Value, ctx: &Ctx<'_>) -> Result<Units, ToolError> {
    let n = match targets(args)? {
        Targets::One(_) => 1,
        Targets::Many(list) => list.len(),
    };
    let providers = services(args["via"].as_str().unwrap_or("local"), ctx);
    let (service, unit, units) = match providers.first() {
        Some(&service) => {
            let (unit, units) = paid_units(service, n, args);
            (service, unit, units)
        }
        None => ("tavily", "credit", 0.0),
    };
    Ok(Units {
        service: service.into(),
        unit: unit.into(),
        units,
    })
}

fn depth(args: &Value) -> Depth {
    Depth::parse(args["depth"].as_str().unwrap_or("basic"))
}

pub(super) fn web_fetch(
    web: &Web,
    args: &Value,
    ctx: &Ctx<'_>,
    quote: Option<&Quote>,
) -> Result<Output, ToolError> {
    let (list, batch) = match targets(args)? {
        Targets::One(raw) => (vec![raw.into()], false),
        Targets::Many(list) => (list, true),
    };
    let shape = Shape::of(args)?;
    let mode = mode_of(args);
    let mut extra_usage: Vec<Usage> = Vec::new();
    let result =
        read_pages(web, &list, args, ctx, quote, &mut extra_usage).and_then(|mut pages| {
            if batch {
                many(&list, pages, args, &shape)
            } else {
                pages
                    .pop()
                    .expect("一个网址一项")?
                    .output(web.app_article, mode, &shape, args)
            }
        });
    let used = extra_usage
        .iter()
        .position(|u| u.units > 0.0)
        .or_else(|| extra_usage.len().checked_sub(1))
        .map(|index| extra_usage.remove(index));
    extra_usage.retain(|u| u.units > 0.0 || u.usd > 0.0);
    match result {
        Ok(mut out) => {
            out.usage = used;
            out.extra_usage = extra_usage;
            Ok(out)
        }
        Err(e) => {
            let mut error = e.with_usage(used);
            error.extra_usage = extra_usage;
            Err(error)
        }
    }
}

enum Targets<'a> {
    One(&'a str),
    Many(Vec<String>),
}

/// `url` 和 `urls` 二选一；`urls` 去掉重复的，最多 10 个，不能和 `offset` 一起用。
fn targets(args: &Value) -> Result<Targets<'_>, ToolError> {
    let url = args["url"].as_str().filter(|u| !u.trim().is_empty());
    let urls = args["urls"].as_array().filter(|u| !u.is_empty());
    match (url, urls) {
        (Some(u), None) => Ok(Targets::One(u)),
        (Some(_), Some(_)) => Err(bad_args(
            "url 和 urls 只能给一个。",
            "读一个网址给 url；一次读几个给 urls。",
        )),
        (None, Some(list)) => {
            if args["offset"].as_u64().is_some_and(|o| o > 0) {
                return Err(bad_args(
                    "urls 不能和 offset 一起用。",
                    "要接着读某一页，就照那一节末尾写的，用 url 和 offset 单独取。",
                ));
            }
            let mut seen = Vec::new();
            for u in list {
                let Some(u) = u.as_str().map(str::trim).filter(|u| !u.is_empty()) else {
                    return Err(bad_args(
                        "urls 里每一项都要是网址。",
                        "给完整的 http(s) 网址，去掉空的。",
                    ));
                };
                if !seen.iter().any(|s: &String| s == u) {
                    seen.push(u.to_string());
                }
            }
            if seen.len() > MAX_URLS {
                return Err(bad_args(
                    "urls 最多 10 个。",
                    "分几次读，每次最多 10 个网址。",
                ));
            }
            Ok(Targets::Many(seen))
        }
        (None, None) => Err(bad_args(
            "要给 url 或 urls。",
            "给要读的网址（完整的 http(s) 网址）。",
        )),
    }
}

fn bad_args(message: &str, hint: &str) -> ToolError {
    ToolError::new("bad_args", message, hint, false)
}

/// 交给 App 的后备取一页（`via: auto` 最后一步）：交回的照同一条路取正文；`from` 是前面为什么没成。
fn by_app(
    fallback: &dyn Fallback,
    url: &str,
    requested: &str,
    from: &str,
    mode: Mode,
    ctx: &Ctx<'_>,
) -> Result<Got, ToolError> {
    let name = fallback.name().to_string();
    let fallen = fallback.fetch(url, ctx.cancel).map_err(|e| match e {
        Error::Cancelled => ToolError::of("cancelled"),
        Error::FallbackFailed { .. } => tool_error(e),
        other => tool_error(Error::FallbackFailed {
            name: name.clone(),
            why: other.to_string(),
        }),
    })?;
    ctx.cancel.check()?;
    let page_url = if fallen.url.trim().is_empty() || same_url(&fallen.url, url) {
        requested.to_string()
    } else {
        fallen.url.clone()
    };
    let article = article_of(
        &fallen.body,
        fallen.content_type.as_deref(),
        &page_url,
        mode,
    )
    .map_err(|e| {
        tool_error(Error::FallbackFailed {
            name: name.clone(),
            why: e.message,
        })
    })?;
    let head = vec![
        format!("网址：{requested}"),
        format!("来自：App 的后备（{name}；本机没有直接抓到）"),
        format!("本机抓没成：{from}"),
    ];
    let more = json!({"via": "app", "fallback": name, "fallback_from": from});
    Ok(Got::Page {
        article: Box::new(article),
        url: page_url,
        head,
        more,
        original: (fallen.body, fallen.content_type),
    })
}

/// 读到的一页：正文（还没分段交回），或不是网页的原件（已经写好的结果）。
enum Got {
    Page {
        article: Box<Article>,
        /// 最后的网址。
        url: String,
        /// 标题下面的几行（跳转、缓存、合了几页、来自 Tavily……）。
        head: Vec<String>,
        /// `data` 里另加的字段（`via`、`status`……）。
        more: Value,
        /// 原件和类型（`Web::app_article` 时作附件交回）。
        original: (Vec<u8>, Option<String>),
    },
    File(Output),
}

impl Got {
    /// 写成工具的结果；`app`：App 要整篇正文和原件（`Web::app_article`）。
    fn output(
        self,
        app: bool,
        mode: Mode,
        shape: &Shape<'_>,
        args: &Value,
    ) -> Result<Output, ToolError> {
        match self {
            Got::File(out) => Ok(out),
            Got::Page {
                article,
                url,
                head,
                more,
                original,
            } => {
                let mut out = render_as(&article, Some(&url), head, mode, shape, args, more)?;
                if app {
                    out.data["article"] = article_json(&article);
                    let (bytes, content_type) = original;
                    let mime = content_type.unwrap_or_else(|| "text/html".into());
                    let kind = if mime.contains("markdown") {
                        "markdown"
                    } else {
                        "html"
                    };
                    out.attachments.push(Attachment {
                        filename: file_name(&url, kind),
                        mime_type: mime,
                        content: AttachmentContent::Bytes(bytes),
                    });
                }
                Ok(out)
            }
        }
    }
}

/// 本机抓没成：错误、能不能使用后备、给人看的原因。
struct Miss {
    error: Box<ToolError>,
    fallback: bool,
    why: String,
}

impl Miss {
    /// 能使用后备的：取不到正文、被网站挡了（401、403、429）、连不上、超时、robots.txt 暂时取不到。
    /// 内网、没能核实的假地址、网址不对、跳到别的网站、名单、robots.txt 不让的不换（不换办法绕过）。
    fn of(e: Error) -> Self {
        let fallback = matches!(
            e,
            Error::Network
                | Error::Timeout
                | Error::NoArticle
                | Error::RobotsUnreachable { .. }
                | Error::HttpStatus {
                    status: 401 | 403 | 429
                }
        );
        Self {
            why: e.to_string(),
            error: Box::new(tool_error(e)),
            fallback,
        }
    }

    fn tool(error: ToolError) -> Self {
        let why = if matches!(error.kind.as_str(), "bot_check" | "render_failed") {
            error.message.clone()
        } else {
            "这个网页里没读到正文。".into()
        };
        Self {
            fallback: matches!(
                error.kind.as_str(),
                "no_article" | "bot_check" | "render_failed"
            ),
            why,
            error: Box::new(error),
        }
    }
}

/// 本机抓（`opts` 是这次调用的抓取设置，几个网址共用一份：robots.txt 只取一次）。
fn local(
    web: &Web,
    opts: &FetchOptions,
    url: &str,
    mode: Mode,
    args: &Value,
    ctx: &Ctx<'_>,
) -> Result<Got, Miss> {
    let got = fetch(url, opts, web.transport.as_ref(), ctx.cancel).map_err(Miss::of)?;
    ctx.cancel.check().map_err(|e| Miss::tool(e.into()))?;
    // PDF、图片这类：不读，原件作附件交回，说明交给哪个工具
    if let Err(what) = sniff(&got.bytes, got.content_type.as_deref(), &got.url) {
        // 原件截断了就打不开：报错，不交半截（`docs/decisions.md`「抓取」）
        if got.truncated {
            let message = format!(
                "这份文件（{}）超过 {} 的上限，没有交回半截。",
                what.label(),
                size(web.fetch.max_bytes.min(crate::LIMITS.max_bytes))
            );
            return Err(Miss {
                why: message.clone(),
                error: Box::new(ToolError::new(
                    "file_too_large",
                    message,
                    super::FILE_TOO_LARGE_HINT,
                    false,
                )),
                fallback: false,
            });
        }
        let e = tool_error(Error::NotWeb(what));
        let name = file_name(&got.url, what.key());
        let text = format!(
            "{}原件（{}）附在结果里：{}\n网址：{}",
            e.message,
            size(got.bytes.len() as u64),
            e.hint,
            got.url
        );
        let mut data = json!({
            "url": got.url, "via": "local", "status": got.status, "not_web": what.key(),
            "bytes": got.bytes.len(), "body_truncated": got.truncated, "redirects": got.redirects,
            "attachment": name,
        });
        if let Some(at) = got.cached_at {
            data["cached_at"] = json!(crate::cache::rfc3339(at));
        }
        return Ok(Got::File(Output {
            text,
            data,
            attachments: vec![Attachment {
                filename: name,
                mime_type: got
                    .content_type
                    .clone()
                    .unwrap_or_else(|| "application/octet-stream".into()),
                content: AttachmentContent::Bytes(got.bytes),
            }],
            ..Output::default()
        }));
    }
    let (article, rendering) =
        fetched_article(web, opts, &got, mode, ctx).map_err(|e| Miss::tool(fill_no_article(e)))?;
    // 有下一页就接着抓、合成一篇（只有取消算错）
    let pages = follow_pages(web, opts, article, &got.url, mode, args, ctx).map_err(Miss::tool)?;
    let article = pages.article;
    let mut head = vec![format!("网址：{}", got.url)];
    if let Some(at) = got.cached_at {
        head.push(cache_line(at));
    }
    if !got.redirects.is_empty() {
        head.push(format!("跳转：{} → {}", got.redirects.join(" → "), got.url));
    }
    if got.truncated {
        head.push(format!(
            "网页超过 {}，只读了前面一部分。",
            size(web.fetch.max_bytes.min(crate::LIMITS.max_bytes))
        ));
    }
    let rendered = rendering.as_ref().map(render_line);
    if let Some((line, _)) = &rendered {
        head.push(line.clone());
    }
    head.extend(page_lines(&article, pages.stopped.as_ref()));
    let mut more = json!({
        "via": "local", "status": got.status, "redirects": got.redirects, "body_truncated": got.truncated,
    });
    if let Some((_, fields)) = rendered {
        for (k, v) in fields.as_object().into_iter().flatten() {
            more[k] = v.clone();
        }
    }
    if let Some(at) = got.cached_at {
        more["cached_at"] = json!(crate::cache::rfc3339(at));
    }
    let stopped = stopped_json(pages.stopped.as_ref());
    if !stopped.is_null() {
        more["stopped"] = stopped;
    }
    Ok(Got::Page {
        article: Box::new(article),
        url: got.url,
        head,
        more,
        original: (got.bytes, got.content_type),
    })
}

/// 本机抓到了但正文是空的：说明里提示可用的后备。
fn fill_no_article(e: ToolError) -> ToolError {
    if e.kind != "no_article" {
        return e;
    }
    ToolError::new(
        "no_article",
        "这个网页里没读到正文。",
        "多半要开 JavaScript 才有正文：可以加 render: true 在本机渲染，或有对应密钥时换 via: tavily / parallel / deepseek（付费）再试，不行就告诉用户。",
        false,
    )
}

struct Pending {
    index: usize,
    url: url::Url,
    miss: Option<Miss>,
    reasons: Vec<String>,
}

fn read_pages(
    web: &Web,
    list: &[String],
    args: &Value,
    ctx: &Ctx<'_>,
    quote: Option<&Quote>,
    used: &mut Vec<Usage>,
) -> Result<Vec<Result<Got, ToolError>>, ToolError> {
    let via = args["via"].as_str().unwrap_or("local");
    let opts = fetch_opts(web, args);
    let mode = mode_of(args);
    let mut slots: Vec<_> = (0..list.len()).map(|_| None).collect();
    let mut pending = Vec::new();
    for (index, raw) in list.iter().enumerate() {
        ctx.cancel.check()?;
        let mut url = match check_url(raw).map_err(tool_error).and_then(|url| {
            seen_check(web, url.as_str())?;
            Ok(url)
        }) {
            Ok(url) => url,
            Err(e) => {
                slots[index] = Some(Err(e));
                continue;
            }
        };
        let miss = if matches!(via, "local" | "auto") {
            match local(web, &opts, url.as_str(), mode, args, ctx) {
                Ok(got) => {
                    slots[index] = Some(Ok(got));
                    continue;
                }
                Err(miss) if miss.error.kind == "cancelled" => return Err(*miss.error),
                Err(miss) if via == "auto" && miss.fallback => Some(miss),
                Err(miss) => {
                    slots[index] = Some(Err(*miss.error));
                    continue;
                }
            }
        } else {
            match super::remote_check(web, &url, &opts, ctx) {
                Ok(()) => None,
                Err(e) if e.kind == "cancelled" => return Err(e),
                Err(e) => {
                    slots[index] = Some(Err(e));
                    continue;
                }
            }
        };
        url.set_fragment(None);
        pending.push(Pending {
            index,
            url,
            miss,
            reasons: Vec::new(),
        });
    }

    // 出了错、又没说收没收费的，比上限时按报价算
    let mut unsure = 0.0;
    for service in services(via, ctx) {
        ctx.cancel.check()?;
        if via == "auto" {
            let mut allowed = Vec::new();
            for ask in pending {
                match super::remote_host_check(web, &ask.url, &opts, ctx) {
                    Ok(()) => allowed.push(ask),
                    Err(e) if e.kind == "cancelled" => return Err(e),
                    Err(e) => slots[ask.index] = Some(Err(e)),
                }
            }
            pending = allowed;
        }
        if pending.is_empty() {
            break;
        }
        let (unit, units) = paid_units(service, pending.len(), args);
        let price = match service {
            "tavily" => tavily::USD_PER_CREDIT,
            _ => {
                SPEC.rates
                    .iter()
                    .find(|r| r.service == service && r.unit == unit)
                    .expect("清单有付费取页档")
                    .usd_per_unit
            }
        };
        let price = ctx.prices.get(service, unit).unwrap_or(price);
        let usd = units * price;
        let spent = unsure + used.iter().map(|usage| usage.usd).sum::<f64>();
        // 首选那家的报价 Toolkit 已经占着；换过去的占到这一轮记完账
        let _hold = if quote.is_none_or(|q| q.service != service || q.usd < usd) {
            match fallback_hold(&web.book_for(service), spent, usd) {
                Ok(hold) => Some(hold),
                Err(reason) => {
                    for ask in &mut pending {
                        ask.reasons.push(format!(
                            "改用 {} 需先确认费用：{reason}",
                            service_label(service)
                        ));
                    }
                    continue;
                }
            }
        } else {
            None
        };
        let replies = paid_pages(web, service, &pending, args, ctx, price, used);
        let replies = match replies {
            Ok(replies) => replies,
            Err(e) if e.kind == "cancelled" => return Err(e),
            Err(e) => pending.iter().map(|_| Err(e.clone())).collect(),
        };
        let charged = used.iter().find(|u| u.service == service);
        if replies.iter().any(Result::is_err) && charged.is_none_or(|u| u.estimated) {
            unsure += (usd - charged.map_or(0.0, |u| u.usd)).max(0.0);
        }
        let mut failed = Vec::new();
        for (mut ask, reply) in pending.into_iter().zip(replies) {
            let got = reply
                .and_then(|page| {
                    paid_page(service, page, &list[ask.index], ask.miss.as_ref(), mode)
                })
                .map_err(|e| e.with_defaults(&SPEC));
            match got {
                Err(e) if ask.miss.is_some() => {
                    let detail = &e.message;
                    ask.reasons
                        .push(format!("{} 也没取到：{detail}", service_label(service)));
                    failed.push(ask);
                }
                result => slots[ask.index] = Some(result),
            }
        }
        pending = failed;
    }

    for ask in pending {
        ctx.cancel.check()?;
        let Some(mut miss) = ask.miss else {
            slots[ask.index] = Some(Err(ToolError::of("auth")));
            continue;
        };
        let mut why = miss.why.clone();
        for reason in ask.reasons {
            why.push('；');
            why.push_str(&reason);
        }
        if let Some(fallback) = &web.fallback {
            if let Err(e) = super::remote_host_check(web, &ask.url, &opts, ctx) {
                slots[ask.index] = Some(Err(e));
                continue;
            }
            match by_app(
                fallback.as_ref(),
                ask.url.as_str(),
                &list[ask.index],
                &why,
                mode,
                ctx,
            ) {
                Ok(got) => {
                    slots[ask.index] = Some(Ok(got));
                    continue;
                }
                Err(e) if e.kind == "cancelled" => return Err(e),
                Err(e) => {
                    why.push('；');
                    why.push_str(&e.message);
                }
            }
        }
        if why != miss.why {
            miss.error.message = why;
        }
        slots[ask.index] = Some(Err(*miss.error));
    }
    ctx.cancel.check()?;
    Ok(slots
        .into_iter()
        .map(|slot| slot.expect("每个网址都有结果"))
        .collect())
}

fn service_label(service: &str) -> &'static str {
    match service {
        "parallel" => "Parallel",
        "deepseek" => "DeepSeek",
        _ => "Tavily",
    }
}

fn paid_pages(
    web: &Web,
    service: &str,
    asks: &[Pending],
    args: &Value,
    ctx: &Ctx<'_>,
    price: f64,
    used: &mut Vec<Usage>,
) -> Result<Vec<Result<Page, ToolError>>, ToolError> {
    let label = service_label(service);
    let key = if service == "tavily" {
        super::tavily_key(ctx)?
    } else {
        ctx.keys
            .get(service)
            .filter(|key| !key.trim().is_empty())
            .ok_or_else(|| {
                ToolError::new(
                    "auth",
                    format!("没有 {label} 密钥。"),
                    format!("请检查 keys.{service}，或用 via: local。"),
                    false,
                )
            })?
    };
    let to_error = |e: Error| match e {
        Error::Cancelled => ToolError::of("cancelled"),
        Error::HttpStatus { status: 403 } if service == "deepseek" => ToolError::new(
            "fetch_denied",
            "DeepSeek 的安全策略拒绝了这个网址。",
            "核对网址，或告诉用户这一页读不到。",
            false,
        ),
        _ => ToolError::new(
            e.kind(),
            format!("{label} 取页失败。{}", e),
            "",
            matches!(
                e,
                Error::RateLimited | Error::Service | Error::Network | Error::Timeout
            ),
        ),
    };
    let mut record = |units: f64, estimated: bool| {
        let (unit, _) = paid_units(service, asks.len(), args);
        let usage = Usage {
            service: service.into(),
            unit: unit.into(),
            units,
            usd: units * price,
            estimated,
        };
        if !web.transport.simulated() {
            let _ = web.book_for(service).record_usage(&web.app, &usage);
        }
        match used.last_mut() {
            Some(total) if total.service == service => {
                total.units += usage.units;
                total.usd += usage.usd;
                total.estimated |= usage.estimated;
            }
            _ => used.push(usage),
        }
    };
    let urls: Vec<_> = asks.iter().map(|ask| ask.url.as_str()).collect();
    let none = || {
        ToolError::new(
            "no_article",
            format!("{label} 没取到这个网页的正文。"),
            "网页可能要登录、有验证码，或正文是图片：告诉用户这一页读不到。",
            false,
        )
    };
    let (pages, errors) = match service {
        "tavily" => {
            let client = tavily::Client {
                key: key.as_str(),
                base: &web.tavily_base,
                transport: web.transport.as_ref(),
            };
            let urls: Vec<_> = urls.iter().map(|url| (*url).to_owned()).collect();
            let quoted = paid_units(service, urls.len(), args).1;
            let reply = client
                .extract(&urls, depth(args), ctx.cancel)
                .inspect_err(|e| {
                    if matches!(e, Error::BadReply | Error::PaidCancelled) {
                        record(quoted, true);
                    }
                })
                .map_err(to_error)?;
            record(reply.credits.unwrap_or(quoted), reply.credits.is_none());
            let pages = reply
                .value
                .pages
                .into_iter()
                .filter(|p| !p.content.trim().is_empty())
                .map(|p| Page {
                    url: p.url,
                    title: None,
                    content: p.content,
                })
                .collect::<Vec<_>>();
            (pages, Vec::new())
        }
        "parallel" => {
            let client = Client {
                key: key.trim(),
                base: &web.parallel_base,
                transport: web.transport.as_ref(),
            };
            let reply = parallel::extract(&client, &urls, ctx.cancel, record).map_err(to_error)?;
            (reply.pages, reply.errors)
        }
        _ => {
            let client = Client {
                key: key.trim(),
                base: &web.deepseek_base,
                transport: web.transport.as_ref(),
            };
            let mut replies = Vec::with_capacity(urls.len());
            for url in urls {
                ctx.cancel.check()?;
                match deepseek::fetch(&client, url, ctx.cancel) {
                    Ok(page) => {
                        record(1.0, false);
                        replies.push(Ok(page));
                    }
                    Err(e @ (Error::Cancelled | Error::PaidCancelled)) => {
                        if e == Error::PaidCancelled {
                            record(1.0, true);
                        }
                        return Err(ToolError::of("cancelled"));
                    }
                    Err(Error::NoArticle) => replies.push(Err(none())),
                    Err(e) => {
                        if e == Error::BadReply {
                            record(1.0, true);
                        }
                        replies.push(Err(to_error(e)));
                    }
                }
            }
            return Ok(replies);
        }
    };
    Ok(urls
        .into_iter()
        .map(|url| {
            if let Some(error) = errors.iter().find(|e| same_url(&e.url, url)) {
                let mut e = none();
                let status = error
                    .status
                    .map(|status| format!("，HTTP {status}"))
                    .unwrap_or_default();
                e.message = format!("{label} 没取到这个网页的正文（{}{status}）。", error.kind);
                return Err(e);
            }
            // Tavily、Parallel 单页可能交回跳转后的网址。
            let only =
                matches!(service, "tavily" | "parallel") && asks.len() == 1 && pages.len() == 1;
            pages
                .iter()
                .find(|p| only || same_url(&p.url, url))
                .cloned()
                .ok_or_else(none)
        })
        .collect())
}

fn same_url(a: &str, b: &str) -> bool {
    a == b || matches!((crate::seen::key(a), crate::seen::key(b)), (Some(a), Some(b)) if a == b)
}

fn paid_page(
    service: &str,
    page: Page,
    requested: &str,
    miss: Option<&Miss>,
    mode: Mode,
) -> Result<Got, ToolError> {
    let mut article = article_of(
        page.content.as_bytes(),
        Some("text/markdown"),
        &page.url,
        mode,
    )?;
    if service != "tavily" {
        article.byline = None;
        article.published = None;
    }
    if page.title.is_some() {
        article.title = page.title;
    }
    let mut head = vec![
        format!("网址：{requested}"),
        format!("来自：{} 取页（本机没有直接抓）", service_label(service)),
    ];
    let mut more = json!({"via": service});
    if let Some(miss) = miss {
        head.push(format!("本机抓没成：{}", miss.why));
        more["fallback_from"] = json!(miss.why);
    }
    Ok(Got::Page {
        article: Box::new(article),
        url: if same_url(&page.url, requested) {
            requested.into()
        } else {
            page.url
        },
        head,
        more,
        original: (page.content.into_bytes(), Some("text/markdown".into())),
    })
}

/// 多个网址照顺序一页一节；全都没取到时交回第一个错误。
fn many(
    list: &[String],
    slots: Vec<Result<Got, ToolError>>,
    args: &Value,
    base: &Shape<'_>,
) -> Result<Output, ToolError> {
    let mode = mode_of(args);
    let ok = slots.iter().filter(|s| s.is_ok()).count();
    if ok == 0 {
        let first = slots
            .into_iter()
            .find_map(Result::err)
            .expect("至少一个网址");
        return Err(first);
    }

    // 分字数：每页要多少（挑段时是挑出的几段），平分，用不完的匀给别的页
    let wants: Vec<usize> = slots
        .iter()
        .map(|s| match s {
            Ok(Got::Page { article, .. }) => wanted(article, base.focus),
            _ => 0,
        })
        .collect();
    let budgets = share(base.max_chars, &wants);
    let failed = slots.len() - ok;
    let mut text = format!(
        "一次读了 {} 个网址：{ok} 个读到{}。max_chars {} 字按页分（用不完的匀给别的页）；每节末尾写了怎么单独接着读。\n{DATA_NOTE}",
        slots.len(),
        if failed > 0 {
            format!("，{failed} 个没取到（写在那一节）")
        } else {
            String::new()
        },
        base.max_chars,
    );
    let mut results = Vec::with_capacity(slots.len());
    let mut attachments = Vec::new();
    let mut via_first: Option<Value> = None;
    for (i, (slot, budget)) in slots.into_iter().zip(budgets).enumerate() {
        let requested = &list[i];
        text += &format!("\n\n## 第 {} 个网址：{requested}\n", i + 1);
        let shape = Shape {
            offset: 0,
            max_chars: budget.max(MIN_SECTION),
            focus: base.focus,
            section: true,
            stamp: None,
        };
        let out = slot.and_then(|got| got.output(false, mode, &shape, args));
        match out {
            Ok(out) => {
                text += &out.text;
                let mut r = out.data;
                if r["url"].as_str().is_some_and(|u| u != requested) {
                    r["final_url"] = r["url"].clone();
                }
                r["url"] = json!(requested);
                r["ok"] = json!(true);
                via_first.get_or_insert_with(|| r["via"].clone());
                results.push(r);
                attachments.extend(out.attachments);
            }
            Err(e) => {
                let e = e.with_defaults(&SPEC);
                text += &format!("没取到（{}）：{}{}", e.kind, e.message, e.hint);
                results.push(
                    json!({"url": requested, "ok": false, "error": e.kind, "message": e.message, "hint": e.hint, "retry": e.retry}),
                );
            }
        }
    }
    Ok(Output {
        text,
        data: json!({
            "via": via_first.unwrap_or(json!("local")),
            "urls": results.len(),
            "ok": ok,
            "results": results,
        }),
        attachments,
        ..Output::default()
    })
}

/// 把 `total` 个字分给几页（`wants` 是每页要多少）：先平分，要得少的照它要的给，省下的再平分给别的页。
fn share(total: usize, wants: &[usize]) -> Vec<usize> {
    let mut out = vec![0; wants.len()];
    let mut left = total;
    let mut open: Vec<usize> = (0..wants.len()).filter(|&i| wants[i] > 0).collect();
    while !open.is_empty() {
        let each = left / open.len();
        let (small, big): (Vec<usize>, Vec<usize>) = open.iter().partition(|&&i| wants[i] <= each);
        if small.is_empty() {
            for i in big {
                out[i] = each;
            }
            break;
        }
        for i in small {
            out[i] = wants[i];
            left -= wants[i];
        }
        open = big;
    }
    out
}

/// 附件的文件名：网址最后一段，没有就用类型。
fn file_name(url: &str, kind: &str) -> String {
    let last = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim();
    let safe: String = last
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':' | '\0'))
        .take(120)
        .collect();
    if safe.is_empty() || safe.starts_with('.') {
        format!("download.{kind}")
    } else {
        safe
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_names_come_from_the_url() {
        assert_eq!(
            file_name("https://x.example/papers/a.pdf?dl=1", "pdf"),
            "a.pdf"
        );
        assert_eq!(file_name("https://x.example/", "pdf"), "download.pdf");
        assert_eq!(file_name("https://x.example/..", "image"), "download.image");
    }

    #[test]
    fn chars_are_shared_and_leftovers_go_to_the_others() {
        assert_eq!(share(9000, &[1000, 9000, 9000]), [1000, 4000, 4000]);
        assert_eq!(share(9000, &[1000, 2000, 3000]), [1000, 2000, 3000]);
        assert_eq!(
            share(9000, &[0, 9000, 9000]),
            [0, 4500, 4500],
            "没取到的不分"
        );
        assert_eq!(share(100, &[5000, 5000, 5000]), [33, 33, 33]);
    }
}
