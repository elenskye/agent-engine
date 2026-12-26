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
    mut on_usage: impl FnMut(Option<&Value>),
) -> Result<Reply, Error> {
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
    let response = client
        .post(
            "/v1/search",
            ("x-api-key", client.key.into()),
            body,
            cancel,
            |_, _| None,
            true,
        )
        .inspect_err(|e| {
            if matches!(e, Error::BadReply | Error::PaidCancelled) {
                on_usage(None);
            }
        })?;
    on_usage(response.get("usage"));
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
    Ok(Reply::new(
        hits,
        text(&response["search_id"]).map(str::to_owned),
    ))
}

pub(crate) struct Extract {
    pub pages: Vec<crate::search_service::Page>,
    pub errors: Vec<PageError>,
}

pub(crate) struct PageError {
    pub url: String,
    pub kind: &'static str,
    pub status: Option<u64>,
}

pub(crate) fn extract(
    client: &Client<'_>,
    urls: &[&str],
    cancel: &Cancel,
    mut record: impl FnMut(f64, bool),
) -> Result<Extract, Error> {
    let response = client
        .post(
            "/v1/extract",
            ("x-api-key", client.key.into()),
            json!({"urls": urls, "advanced_settings": {"full_content": true}}),
            cancel,
            |_, _| None,
            true,
        )
        .inspect_err(|e| {
            if matches!(e, Error::BadReply | Error::PaidCancelled) {
                record(urls.len() as f64, true);
            }
        })?;
    let units: Option<f64> = response["usage"].as_array().and_then(|usage| {
        usage
            .iter()
            .map(|u| u["count"].as_u64().map(|n| n as f64))
            .sum()
    });
    if let Some(units) = units {
        record(units, false);
    }
    let results = items(&response["results"]).inspect_err(|_| {
        if units.is_none() {
            // 数不出取到几页：按请求的页数估
            record(urls.len() as f64, true);
        }
    })?;
    let pages: Vec<_> = results
        .filter_map(|page| {
            Some(crate::search_service::Page {
                url: text(&page["url"])?.into(),
                title: text(&page["title"])
                    .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")),
                content: text(&page["full_content"])?.into(),
            })
        })
        .collect();
    if units.is_none() {
        record(pages.len() as f64, true);
    }
    let errors = response["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|error| {
            Some(PageError {
                url: text(&error["url"])?.into(),
                kind: match error["error_type"].as_str() {
                    Some("connect_error") => "connect_error",
                    Some("timeout" | "timeout_error") => "超时",
                    Some("http_error") => "http_error",
                    Some("access_denied" | "blocked" | "forbidden") => "被拒",
                    _ => "unknown",
                },
                status: error["http_status_code"].as_u64(),
            })
        })
        .collect();
    Ok(Extract { pages, errors })
}
