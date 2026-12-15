//! DeepSeek 的独立网页搜索。

use crate::Error;
use crate::search_service::{Client, Hit, Reply, Search, published, text};
use engine_core::Cancel;
use serde_json::json;

pub(crate) const BASE: &str = "https://api.deepseek.com";

pub(crate) fn search(
    client: &Client<'_>,
    search: &Search<'_>,
    cancel: &Cancel,
) -> Result<(Reply, bool), Error> {
    const LIMIT: usize = 128;
    let mut suffix = String::new();
    if let Some(date) = search.after_date() {
        suffix += &format!(" after:{date}");
    }
    if !search.domains.is_empty() {
        suffix += &format!(" (site:{})", search.domains.join(" OR site:"));
    }
    for domain in &search.exclude_domains {
        suffix += &format!(" -site:{domain}");
    }
    let available = LIMIT.saturating_sub(suffix.chars().count());
    if available == 0 {
        return Err(Error::SearchFiltersTooLong);
    }
    let mut query: String = search.query.chars().take(available).collect();
    let truncated = query.len() != search.query.len();
    query.push_str(&suffix);
    let mut body = json!({"query": query, "count": search.max_results});
    if let Some(objective) = search.objective {
        body["ori_question"] = json!(objective.chars().take(LIMIT).collect::<String>());
    }
    let response = client.post(
        "/v1/tools/search",
        ("Authorization", format!("Bearer {}", client.key)),
        body,
        cancel,
        |_| None,
        false,
    )?;
    let results = response["results"].as_array().ok_or(Error::Service)?;
    let hits = results
        .iter()
        .filter_map(|r| {
            Some(Hit {
                title: text(&r["title"]).unwrap_or_default().into(),
                url: text(&r["url"])?.into(),
                content: text(&r["summary"])
                    .or_else(|| text(&r["snippet"]))
                    .unwrap_or_default()
                    .into(),
                published: published(&r["date"]),
                site: text(&r["site_name"]).map(str::to_owned),
                score: r["rerank_score"].as_f64(),
            })
        })
        .collect();
    let mut reply = Reply::new(hits, None);
    if truncated {
        reply.truncation = Some("DeepSeek 查询已截短，含筛选条件最多 128 字。");
    }
    Ok((reply, !results.is_empty()))
}
