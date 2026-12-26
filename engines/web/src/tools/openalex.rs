//! 把 OpenAlex 的 Rust 接口接成四个工具，统一结果和账本。

use super::{DATA_NOTE, Web};
use crate::error::size;
use crate::openalex::{self, Call, Client, Direction, Id, Lookup, Page, Search, Sort, Spent, Work};
use engine_core::call::{
    Attachment, AttachmentContent, Ctx, Output, Quote, ToolError, Units, Usage,
};
use serde_json::{Value, json};

fn ids(args: &Value) -> Vec<&str> {
    args["ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

pub(super) fn quote_paper(_: &Web, args: &Value, ctx: &Ctx<'_>) -> Result<Units, ToolError> {
    let ids = Id::parse_list(&ids(args)).map_err(super::tool_error)?;
    let groups = Id::lookups(&ids)
        .iter()
        .filter(|query| matches!(query, Lookup::List(..)))
        .count();
    usd_quote(ctx, groups as f64 * openalex::LIST_USD)
}

pub(super) fn quote_search(_: &Web, args: &Value, ctx: &Ctx<'_>) -> Result<Units, ToolError> {
    let query = args["query"].as_str().unwrap_or_default().trim();
    if query.is_empty() || query.chars().count() > 500 {
        return Err(ToolError::new(
            "bad_args",
            "query 要有 1–500 字。",
            "写要搜的关键词后再试。",
            false,
        ));
    }
    let year_from = args["year_from"].as_u64();
    let year_to = args["year_to"].as_u64();
    if year_from.is_some_and(|y| !(1000..=2100).contains(&y))
        || year_to.is_some_and(|y| !(1000..=2100).contains(&y))
        || matches!((year_from, year_to), (Some(from), Some(to)) if from > to)
    {
        return Err(ToolError::new(
            "bad_args",
            "year_from 不能大于 year_to，且须在 1000–2100 之间。",
            "检查年份范围后再试。",
            false,
        ));
    }
    usd_quote(ctx, openalex::SEARCH_USD)
}

pub(super) fn quote_citations(_: &Web, args: &Value, ctx: &Ctx<'_>) -> Result<Units, ToolError> {
    Id::parse(args["id"].as_str().unwrap_or_default()).map_err(super::tool_error)?;
    usd_quote(ctx, openalex::LIST_USD)
}

pub(super) fn quote_pdf(_: &Web, args: &Value, ctx: &Ctx<'_>) -> Result<Units, ToolError> {
    Id::parse(args["id"].as_str().unwrap_or_default()).map_err(super::tool_error)?;
    usd_quote(ctx, openalex::PDF_USD)
}

fn usd_quote(ctx: &Ctx<'_>, units: f64) -> Result<Units, ToolError> {
    if ctx
        .prices
        .get("openalex", "usd")
        .is_some_and(|price| price != 1.0)
    {
        return Err(ToolError::new(
            "bad_args",
            "OpenAlex 的美元单价必须是 1。",
            "请把 prices.openalex.usd 设为 1，或去掉这项覆盖。",
            false,
        ));
    }
    Ok(Units {
        service: "openalex".into(),
        unit: "usd".into(),
        units,
    })
}

fn client<'a>(web: &'a Web, ctx: &Ctx<'_>) -> Result<Client<'a>, ToolError> {
    let key = ctx
        .keys
        .get("openalex")
        .filter(|key| !key.trim().is_empty())
        .ok_or_else(|| {
            ToolError::new(
                "auth",
                "没有 OpenAlex 密钥。",
                "请检查 keys.openalex。",
                false,
            )
        })?;
    Ok(Client::new(key.as_str(), web.transport.as_ref()))
}

fn recorded<T>(web: &Web, call: Call<T>) -> Result<(T, Usage), ToolError> {
    let spent = match &call {
        Ok((_, spent)) => *spent,
        Err(failed) => failed.spent,
    };
    let Spent { usd, estimated } = spent;
    let usage = Usage {
        service: "openalex".into(),
        unit: "usd".into(),
        units: usd,
        usd,
        estimated,
    };
    if !web.transport.simulated() {
        let _ = web.book_for("openalex").record_usage(&web.app, &usage);
    }
    call.map(|(value, _)| (value, usage.clone()))
        .map_err(|failed| {
            let kind = failed.error.kind();
            let error = if failed.error == crate::Error::OpenAlexDailyBudget {
                ToolError::new(
                    kind,
                    failed.error.to_string(),
                    "等 UTC 零点重置后再试。",
                    false,
                )
            } else if matches!(failed.error, crate::Error::OriginalTooLarge { .. }) {
                // 多大、上限多少写在说明里，下一步照清单
                ToolError::new(kind, failed.error.to_string(), "", false)
            } else {
                ToolError::of(kind)
            };
            error.with_usage(Some(usage))
        })
}

pub(super) fn web_paper(
    web: &Web,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let ids = ids(args);
    let (works, used) = recorded(web, client(web, ctx)?.works(&ids, ctx.cancel))?;
    let missing: Vec<_> = ids
        .iter()
        .filter(|raw| Id::parse(raw).is_ok_and(|id| !works.iter().any(|w| id.matches(w))))
        .collect();
    let mut text = format!("取到 {} 篇论文（OpenAlex）。\n{DATA_NOTE}", works.len());
    append_works(web, &mut text, &works);
    if !missing.is_empty() {
        text += &format!(
            "\n\n没找到：{}",
            missing.iter().map(|id| **id).collect::<Vec<_>>().join("、")
        );
    }
    Ok(Output {
        text,
        data: json!({"works": works, "missing": missing}),
        usage: Some(used),
        ..Output::default()
    })
}

pub(super) fn web_papers(
    web: &Web,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let request = Search {
        query: args["query"].as_str().unwrap_or_default().trim(),
        year_from: args["year_from"].as_u64(),
        year_to: args["year_to"].as_u64(),
        open_access: args["open_access"] == true,
        work_type: args["type"].as_str(),
        sort: sort(args),
        per_page: args["max_results"].as_u64().unwrap_or(10),
        page: args["page"].as_u64().unwrap_or(1),
    };
    let (page, used) = recorded(web, client(web, ctx)?.search(&request, ctx.cancel))?;
    let text = format!(
        "搜到 {} 篇（OpenAlex，共 {} 篇，第 {} 页）。",
        page.works.len(),
        page.total,
        page.page
    );
    Ok(page_output(
        web,
        args,
        "web_papers",
        page,
        Output {
            text,
            data: json!({"query": request.query}),
            usage: Some(used),
            ..Output::default()
        },
    ))
}

pub(super) fn web_citations(
    web: &Web,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let id = args["id"].as_str().unwrap_or_default();
    let direction = if args["direction"] == "references" {
        Direction::References
    } else {
        Direction::CitedBy
    };
    let (page, used) = recorded(
        web,
        client(web, ctx)?.citations_sorted(
            id,
            direction,
            sort(args),
            args["max_results"].as_u64().unwrap_or(25),
            args["page"].as_u64().unwrap_or(1),
            ctx.cancel,
        ),
    )?;
    let Some(work) = &page.work else {
        return Err(ToolError::of("not_found").with_usage(Some(used)));
    };
    remember_work(web, work);
    let relation = match direction {
        Direction::References => format!("引了 {} 篇", page.total),
        Direction::CitedBy => format!("被 {} 篇引用", page.total),
    };
    let text = format!(
        "《{}》{relation}（OpenAlex {}，第 {} 页）。",
        work.title, work.id, page.page
    );
    let data = json!({"work": work, "direction": args["direction"]});
    Ok(page_output(
        web,
        args,
        "web_citations",
        page,
        Output {
            text,
            data,
            usage: Some(used),
            ..Output::default()
        },
    ))
}

pub(super) fn web_paper_pdf(
    web: &Web,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let id = args["id"].as_str().unwrap_or_default();
    let ((work, pdf), used) = recorded(web, client(web, ctx)?.paper_pdf(id, ctx.cancel))?;
    let Some(work) = work else {
        return Err(ToolError::of("not_found").with_usage(Some(used)));
    };
    remember_work(web, &work);
    let Some(bytes) = pdf else {
        let hint = match work.oa_url.as_deref() {
            Some(url) => format!("可用 web_fetch 取开放获取网址：{url}"),
            None => "这条记录没有开放获取网址，可以向用户说明。".into(),
        };
        return Err(
            ToolError::new("no_pdf", "OpenAlex 没有存这一篇的 PDF。", hint, false)
                .with_usage(Some(used)),
        );
    };
    let filename = format!("{}.pdf", work.id);
    Ok(Output {
        text: format!(
            "取到《{}》的 PDF（OpenAlex {}，{}）。用 pdf_* 工具（例如 pdf_read）读附件。\n{DATA_NOTE}",
            work.title,
            work.id,
            size(bytes.len() as u64)
        ),
        data: json!({"work": work, "filename": filename, "bytes": bytes.len()}),
        attachments: vec![Attachment {
            filename,
            mime_type: "application/pdf".into(),
            content: AttachmentContent::Bytes(bytes),
        }],
        usage: Some(used),
        ..Output::default()
    })
}

fn sort(args: &Value) -> Sort {
    match args["sort"].as_str() {
        Some("cited") => Sort::Cited,
        Some("newest") => Sort::Newest,
        _ => Sort::Relevance,
    }
}

fn page_output(web: &Web, args: &Value, tool: &str, page: Page, mut out: Output) -> Output {
    out.text += &format!("\n{DATA_NOTE}");
    append_works(web, &mut out.text, &page.works);
    out.next = page.next_page().map(|n| {
        out.text += &format!("\n\n下一页用 {tool}，保留其他参数，把 page 改为 {n}。");
        out.data["next_page"] = json!(n);
        let mut next = args.clone();
        next["page"] = json!(n);
        next
    });
    if out.next.is_none() && page.page.saturating_mul(page.per_page) < page.total {
        out.text += "\n\n已到分页上限，还有未列出的论文。";
    }
    out.data["total"] = json!(page.total);
    out.data["page"] = json!(page.page);
    out.data["per_page"] = json!(page.per_page);
    out.data["works"] = json!(page.works);
    out
}

/// 只登记 OpenAlex 交回的 DOI 和开放获取网址，包括 no_pdf 提示用到的网址。
fn remember_work(web: &Web, work: &Work) {
    if let Some(seen) = &web.seen {
        if let Some(doi) = &work.doi {
            seen.add(&format!("https://doi.org/{doi}"));
        }
        if let Some(url) = &work.oa_url {
            seen.add(url);
        }
    }
}

fn append_works(web: &Web, text: &mut String, works: &[Work]) {
    for work in works {
        remember_work(web, work);
        let mut lines = vec![format!("《{}》 · OpenAlex {}", work.title, work.id)];
        if let Some(doi) = &work.doi {
            lines.push(format!("https://doi.org/{doi}"));
        }
        if !work.authors.is_empty() {
            let mut names = work
                .authors
                .iter()
                .take(10)
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join("、");
            if work.authors.len() > 10 {
                names += &format!("等 {} 人", work.authors.len());
            }
            lines.push(names);
        }
        lines.extend(work.year.map(|year| year.to_string()));
        lines.extend(work.venue.clone());
        lines.extend(work.volume.as_ref().map(|v| format!("卷 {v}")));
        lines.extend(work.issue.as_ref().map(|v| format!("期 {v}")));
        lines.extend(work.pages.as_ref().map(|v| format!("页 {v}")));
        lines.push(format!("被引 {} 次", work.cited_by));
        if let Some(url) = &work.oa_url {
            lines.push(format!("开放获取 {url}"));
        }
        if let Some(abstract_text) = &work.abstract_text {
            let mut chars = abstract_text.chars();
            let mut excerpt: String = chars.by_ref().take(600).collect();
            if chars.next().is_some() {
                excerpt.push('…');
            }
            lines.push(format!("摘要：{excerpt}"));
        }
        *text += &format!("\n\n{}", lines.join(" · "));
    }
}
