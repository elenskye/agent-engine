//! 百度千帆的网页搜索。

use crate::Error;
use crate::search_service::{Client, Hit, Reply, Search, published, text};
use engine_core::Cancel;
use serde_json::{Value, json};

pub(crate) const BASE: &str = "https://qianfan.baidubce.com";

pub(crate) fn search(
    client: &Client<'_>,
    search: &Search<'_>,
    cancel: &Cancel,
    mut on_billed: impl FnMut(),
) -> Result<Reply, Error> {
    let end = (0..=search.query.len().min(72))
        .rfind(|&i| search.query.is_char_boundary(i))
        .unwrap_or(0);
    let mut body = json!({
        "messages": [{"role": "user", "content": &search.query[..end]}],
        "search_source": "baidu_search_v2",
        "resource_type_filter": [{"type": "web", "top_k": search.max_results}],
    });
    if let Some(recency) = search.recency {
        if recency == "day" {
            body["search_filter"]["range"]["page_time"] =
                json!({"gte": "now-1d/d", "lte": "now/d"});
        } else {
            body["search_recency_filter"] = json!(recency);
        }
    }
    if !search.domains.is_empty() {
        body["search_filter"]["match"]["site"] = json!(search.domains);
    }
    if !search.exclude_domains.is_empty() {
        body["block_websites"] = json!(search.exclude_domains);
    }
    let response = client.post(
        "/v2/ai_search/web_search",
        ("Authorization", format!("Bearer {}", client.key)),
        body,
        cancel,
        |_, body| body_error(body),
        false,
    );
    if matches!(
        response,
        Ok(_) | Err(Error::BadReply | Error::PaidCancelled)
    ) {
        on_billed();
    }
    let response = response?;
    let request_id = text(&response["request_id"]);
    let references = match &response["references"] {
        Value::Array(results) => results.as_slice(),
        Value::Null if request_id.is_some() && response["code"].is_null() => &[],
        _ => return Err(Error::Service),
    };
    let hits = references
        .iter()
        .filter_map(|r| {
            Some(Hit {
                title: text(&r["title"]).unwrap_or_default().into(),
                url: text(&r["url"])?.into(),
                content: text(&r["content"])
                    .or_else(|| text(&r["snippet"]))
                    .unwrap_or_default()
                    .into(),
                published: published(&r["date"]),
                site: text(&r["website"]).map(str::to_owned),
                score: r["rerank_score"].as_f64(),
            })
        })
        .collect();
    let mut reply = Reply::new(hits, request_id.map(str::to_owned));
    if end < search.query.len() {
        reply.truncation = Some("千帆查询已截短，最多 72 字节。");
    }
    Ok(reply)
}

fn body_error(body: &Value) -> Option<Error> {
    let code = &body["code"];
    match code.as_str() {
        Some("QUOTA_USER_DAILY_FREE" | "BILLING_INSUFFICIENT_BALANCE") => Some(Error::Quota),
        Some("RATE_LIMIT_SEARCH_QPS") => Some(Error::RateLimited),
        Some("216003") => Some(Error::Auth),
        Some("InvalidArgument") => Some(Error::BadRequest),
        Some("InternalError") => Some(Error::Service),
        _ if code.as_u64() == Some(216003) => Some(Error::Auth),
        _ => None,
    }
}
