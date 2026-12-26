//! 按语言选搜索服务，统一交回结果和实际用量。

use super::{DATA_NOTE, Web, search, tool_error};
use crate::search_service::{Client, Reply, Search};
use crate::{deepseek, parallel, qianfan};
use engine_core::call::{Ctx, Output, Quote, ToolError, Units, Usage, fallback_hold};
use engine_core::tool::ToolSpec;
use regex::Regex;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::LazyLock;

pub(super) const MANIFEST: &str = include_str!("../../tools/web_search.json");

static SPEC: LazyLock<ToolSpec> =
    LazyLock::new(|| serde_json::from_str(MANIFEST).expect("web_search.json 是合法的清单"));

fn is_chinese(query: &str) -> bool {
    static HAN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Unified_Ideograph}").unwrap());
    static KANA: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[\p{Hiragana}\p{Katakana}]").unwrap());
    !KANA.is_match(query) && HAN.find_iter(query).nth(1).is_some()
}

pub(super) fn route(_: &Web, args: &Value, ctx: &Ctx<'_>) -> Result<Units, ToolError> {
    let query = args["query"].as_str().unwrap_or_default().trim();
    if query.is_empty() || query.chars().count() > 200 {
        return Err(ToolError::new(
            "bad_args",
            "query 要有 1–200 字。",
            "写要搜的关键词，或把长问题拆成几次搜。",
            false,
        ));
    }
    if args["objective"]
        .as_str()
        .is_some_and(|s| s.chars().count() > 500)
    {
        return Err(ToolError::new(
            "bad_args",
            "objective 最多 500 字。",
            "用一句话说清要找什么。",
            false,
        ));
    }
    let source = match args["source"].as_str().unwrap_or("auto") {
        "auto" if is_chinese(query) => ["deepseek", "qianfan", "parallel"]
            .into_iter()
            .find(|name| ctx.keys.contains(name))
            .ok_or_else(|| {
                ToolError::new(
                    "auth",
                    "没有可用的搜索密钥（中文查询依次需要 deepseek、qianfan 或 parallel）。",
                    "请按搜索来源配置 keys.deepseek、keys.qianfan 或 keys.parallel。",
                    false,
                )
            })?,
        "auto" => "parallel",
        source => source,
    };
    let depth = args["depth"].as_str().unwrap_or("fast");
    let extra = args["max_results"]
        .as_u64()
        .unwrap_or(10)
        .saturating_sub(10) as f64;
    let (unit, units) = match (source, depth) {
        ("parallel", "fast") => ("search_fast", 1.0 + extra),
        ("parallel", _) => ("search", 1.0 + extra * 0.2),
        _ => ("request", 1.0),
    };
    Ok(Units {
        service: source.into(),
        unit: unit.into(),
        units,
    })
}

pub(super) fn web_search(
    web: &Web,
    args: &Value,
    ctx: &Ctx<'_>,
    quote: Option<&Quote>,
) -> Result<Output, ToolError> {
    let quote = quote.expect("web_search 总有报价");
    let request = Search {
        query: args["query"].as_str().unwrap_or_default().trim(),
        objective: args["objective"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        max_results: args["max_results"].as_u64().unwrap_or(10),
        depth: args["depth"].as_str().unwrap_or("fast"),
        recency: args["recency"].as_str(),
        domains: search::strings(&args["domains"]),
        exclude_domains: search::strings(&args["exclude_domains"]),
    };
    let initial = search_once(web, &request, ctx, quote);
    if quote.service != "deepseek" || args["source"] != "auto" {
        let (reply, usage) = initial?;
        return Ok(render(&request, &quote.service, reply, usage, None));
    }
    let why = match &initial {
        Ok((reply, None)) if reply.hits.is_empty() => {
            format!(
                "{}DeepSeek 没有搜到结果。",
                reply.truncation.unwrap_or_default()
            )
        }
        Err(error) if !matches!(error.kind.as_str(), "bad_args" | "cancelled") => {
            format!("DeepSeek 未完成搜索。{}", error.message)
        }
        _ => {
            let (reply, usage) = initial?;
            return Ok(render(&request, "deepseek", reply, usage, None));
        }
    };

    ctx.cancel.check()?;
    let rate = SPEC
        .rates
        .iter()
        .find(|r| r.service == "qianfan" && r.unit == "request")
        .expect("web_search 清单有千帆档");
    let fallback_quote = Quote {
        service: rate.service.clone(),
        unit: rate.unit.clone(),
        units: 1.0,
        usd: ctx
            .prices
            .get(&rate.service, &rate.unit)
            .unwrap_or(rate.usd_per_unit),
    };
    let spent = match &initial {
        Ok((_, usage)) => usage.as_ref().map_or(0.0, |usage| usage.usd),
        // 出了错、又不知道收没收费的按报价算
        Err(error) => error.usage.as_ref().map_or(quote.usd, |usage| usage.usd),
    };
    let mut fallback_usage = None;
    let reason = if !ctx.keys.contains("qianfan") {
        "缺少千帆密钥。".into()
    } else {
        match fallback_hold(&web.book_for("qianfan"), spent, fallback_quote.usd) {
            Err(reason) => format!(
                "改用千帆需先确认费用（每次预计 ${}）。{reason}",
                fallback_quote.usd
            ),
            // 占到这次搜索记完账
            Ok(_hold) => match search_once(web, &request, ctx, &fallback_quote) {
                Ok((reply, usage)) if !reply.hits.is_empty() => {
                    let mut out = render(&request, "qianfan", reply, usage, Some(&why));
                    // DeepSeek 没成但收了费的也报
                    out.extra_usage
                        .extend(initial.err().and_then(|error| error.usage).map(|u| *u));
                    return Ok(out);
                }
                Ok((reply, usage)) => {
                    fallback_usage = usage;
                    format!(
                        "{}千帆也没有搜到结果。",
                        reply.truncation.unwrap_or_default()
                    )
                }
                Err(error) if error.kind == "cancelled" => return Err(error),
                Err(error) => {
                    if let Some(usage) = error.usage {
                        fallback_usage = Some(*usage);
                    }
                    format!("千帆未完成搜索。{}", error.message)
                }
            },
        }
    };

    match initial {
        Ok((reply, _)) => Ok(render(
            &request,
            "deepseek",
            reply,
            fallback_usage,
            Some(&reason),
        )),
        Err(mut error) => {
            error.hint = format!("{} {reason}", error.hint);
            match error.usage {
                Some(_) => error.extra_usage.extend(fallback_usage),
                None => error.usage = fallback_usage.map(Box::new),
            }
            Err(error)
        }
    }
}

fn search_once(
    web: &Web,
    request: &Search<'_>,
    ctx: &Ctx<'_>,
    quote: &Quote,
) -> Result<(Reply, Option<Usage>), ToolError> {
    let base = match quote.service.as_str() {
        "parallel" => &web.parallel_base,
        "deepseek" => &web.deepseek_base,
        "qianfan" => &web.qianfan_base,
        _ => return Err(ToolError::of("internal")),
    };
    let key = ctx.keys.get(&quote.service).filter(|key| !key.trim().is_empty()).ok_or_else(|| {
        ToolError::new(
            "auth",
            format!("缺少 {} 搜索密钥。", quote.service),
            "请按搜索来源配置 keys.parallel、keys.deepseek 或 keys.qianfan。英文等查询默认要 Parallel 密钥。",
            false,
        )
    })?;
    let client = Client {
        key: key.trim(),
        base,
        transport: web.transport.as_ref(),
    };
    let to_error = |error: crate::Error| {
        if error == crate::Error::SearchFiltersTooLong {
            ToolError::new(
                "bad_args",
                error.to_string(),
                "减少 domains 或 exclude_domains 中的站点再试。",
                false,
            )
        } else if error == crate::Error::Auth {
            ToolError::new(
                "auth",
                format!("{} 搜索密钥无效或没有权限。", quote.service),
                format!("请检查 keys.{}。", quote.service),
                false,
            )
        } else {
            // 换服务时要保留中文原因和重试建议。
            let mut err = tool_error(error.clone());
            if err.message.is_empty() {
                err = ToolError::new(
                    error.kind(),
                    error.to_string(),
                    match error.kind() {
                        "bad_args" => "请检查参数后再试。",
                        "quota" => "请检查服务额度或余额。",
                        _ => "可以稍后再试。",
                    },
                    matches!(
                        error.kind(),
                        "network" | "timeout" | "rate_limited" | "service" | "cancelled"
                    ),
                );
            }
            err
        }
    };
    let mut recorded_usage: Option<Usage> = None;
    let mut record = |units: f64, estimated: bool| {
        let usage = Usage {
            service: quote.service.clone(),
            unit: quote.unit.clone(),
            units,
            usd: quote.usd / quote.units * units,
            estimated,
        };
        if !web.transport.simulated() {
            let _ = web.book_for(&usage.service).record_usage(&web.app, &usage);
        }
        recorded_usage = Some(usage);
    };
    let reply = match quote.service.as_str() {
        "parallel" => parallel::search(&client, request, ctx.cancel, |usage| {
            let mut total = 0.0;
            // 只认实测有的 SKU。其他项或没有 usage 时用报价估算整次。
            let skus = usage
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let mut estimated = skus.is_empty();
            for sku in skus {
                match (sku["name"].as_str(), sku["count"].as_u64()) {
                    (Some("sku_search"), Some(units)) => total += units as f64,
                    _ => estimated = true,
                }
            }
            if estimated {
                total = total.max(quote.units);
            }
            record(total, estimated);
        })
        .map_err(|error| to_error(error).with_usage(recorded_usage.clone()))?,
        "deepseek" => {
            let result = deepseek::search(&client, request, ctx.cancel);
            match &result {
                Ok((_, true)) => record(1.0, false),
                Err(crate::Error::BadReply | crate::Error::PaidCancelled) => record(1.0, true),
                _ => {}
            }
            result
                .map_err(|error| to_error(error).with_usage(recorded_usage.clone()))?
                .0
        }
        "qianfan" => qianfan::search(&client, request, ctx.cancel, || record(1.0, true))
            .map_err(|error| to_error(error).with_usage(recorded_usage.clone()))?,
        _ => unreachable!(),
    };
    Ok((reply, recorded_usage))
}

fn render(
    request: &Search<'_>,
    source: &str,
    mut reply: Reply,
    usage: Option<Usage>,
    fallback: Option<&str>,
) -> Output {
    let name = match source {
        "parallel" => "Parallel",
        "deepseek" => "DeepSeek",
        "qianfan" => "千帆",
        _ => unreachable!(),
    };
    let mut urls = HashSet::new();
    for hit in &mut reply.hits {
        hit.url.truncate(hit.url.find('#').unwrap_or(hit.url.len()));
        hit.title = hit
            .title
            .trim()
            .lines()
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(" ");
    }
    reply
        .hits
        .retain(|hit| !hit.url.is_empty() && urls.insert(hit.url.clone()));
    reply.hits.truncate(request.max_results as usize);
    let mut text = String::new();
    if let Some(message) = reply.truncation {
        text += message;
        text += "\n\n";
    }
    if let Some(message) = fallback {
        text += message;
        text += "\n\n";
    }
    text += &format!("搜到 {} 条（{name}）。", reply.hits.len());
    for (i, hit) in reply.hits.iter().enumerate() {
        let date = hit
            .published
            .as_ref()
            .map(|date| format!(" · {date}"))
            .unwrap_or_default();
        let title = if hit.title.is_empty() {
            "（没有标题）"
        } else {
            &hit.title
        };
        text += &format!(
            "\n\n{}. {title}\n   {}{date}\n   {}",
            i + 1,
            hit.url,
            search::clip(&hit.content.replace('\n', " "), 300)
        );
    }
    if reply.hits.is_empty() {
        text += "换个说法、少几个词，或去掉 domains、recency 再试。";
    } else {
        text += &format!("\n\n摘录是搜索服务给的，要读全文用 web_fetch。{DATA_NOTE}");
    }
    let mut data = json!({"query": request.query, "source": source, "results": reply.hits});
    if let Some(id) = reply.request_id {
        data["request_id"] = json!(id);
    }
    if source == "qianfan"
        && let Some(why) = fallback
    {
        data["fallback_from"] = json!(why);
    }
    Output {
        text,
        data,
        usage,
        ..Output::default()
    }
}
