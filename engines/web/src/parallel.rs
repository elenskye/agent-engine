//! Parallel 的网页搜索。

use crate::Error;
use crate::search_service::{Client, Hit, Reply, Search, items, published, text};
use engine_core::Cancel;
use serde_json::{Value, json};

pub(crate) const BASE: &str = "https://api.parallel.ai";

pub(crate) fn search(
    client: &Client<'_>,
    search: &Search<'_>,
    cancel: &Cancel,
) -> Result<(Reply, Option<Value>), Error> {
    let mut policy = json!({});
    if !search.domains.is_empty() {
        policy["include_domains"] = json!(search.domains);
    }
    if !search.exclude_domains.is_empty() {
        policy["exclude_domains"] = json!(search.exclude_domains);
    }
    if let Some(date) = search.after_date() {
        policy["after_date"] = json!(date);
    }
    let mut body = json!({
        "search_queries": [search.query],
        "mode": search.depth,
        "advanced_settings": {"max_results": search.max_results, "source_policy": policy},
    });
    if let Some(objective) = search.objective {
        body["objective"] = json!(objective);
    }
    let mut response = client.post(
        "/v1/search",
        ("x-api-key", client.key.into()),
        body,
        cancel,
        |_| None,
        true,
    )?;
    let hits = items(&response["results"])?
        .filter_map(|r| {
            Some(Hit {
                title: text(&r["title"]).unwrap_or_default().into(),
                url: text(&r["url"])?.into(),
                content: r["excerpts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(text)
                    .collect::<Vec<_>>()
                    .join("\n\n"),
                published: published(&r["publish_date"]),
                site: None,
                score: None,
            })
        })
        .collect();
    let reply = Reply::new(hits, text(&response["search_id"]).map(str::to_owned));
    let usage = response
        .as_object_mut()
        .and_then(|body| body.remove("usage"));
    Ok((reply, usage))
}
