//! 三家搜索服务共用的请求、结果和重试。

use crate::transport::{Request, Transport};
use crate::{Error, cache, tavily};
use engine_core::Cancel;
use serde::Serialize;
use serde_json::Value;
use std::time::{Duration, SystemTime};

pub(crate) struct Search<'a> {
    pub query: &'a str,
    pub objective: Option<&'a str>,
    pub max_results: u64,
    pub depth: &'a str,
    pub recency: Option<&'a str>,
    pub domains: Vec<String>,
    pub exclude_domains: Vec<String>,
}

impl Search<'_> {
    pub fn after_date(&self) -> Option<String> {
        let days = match self.recency? {
            "day" => 1,
            "week" => 7,
            "month" => 30,
            "year" => 365,
            _ => return None,
        };
        let since = SystemTime::now() - Duration::from_secs(days * 86_400);
        Some(cache::rfc3339(since)[..10].to_owned())
    }
}

#[derive(Serialize)]
pub(crate) struct Hit {
    pub title: String,
    pub url: String,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
}

pub(crate) struct Reply {
    pub hits: Vec<Hit>,
    pub request_id: Option<String>,
    pub truncation: Option<&'static str>,
}

impl Reply {
    pub fn new(hits: Vec<Hit>, request_id: Option<String>) -> Self {
        Self {
            hits,
            request_id,
            truncation: None,
        }
    }
}

pub(crate) struct Client<'a> {
    pub key: &'a str,
    pub base: &'a str,
    pub transport: &'a dyn Transport,
}

impl Client<'_> {
    pub fn post(
        &self,
        endpoint: &str,
        auth: (&str, String),
        body: Value,
        cancel: &Cancel,
        body_error: impl Fn(&Value) -> Option<Error>,
        forbidden_is_quota: bool,
    ) -> Result<Value, Error> {
        let mut request = Request::post(
            format!("{}{}", self.base.trim_end_matches('/'), endpoint),
            body.to_string().into_bytes(),
        )
        .header("Content-Type", "application/json")
        .header(auth.0, auth.1);
        request.timeout = Duration::from_secs(60);
        request.max_bytes = 20 * 1024 * 1024;
        let mut waits = tavily::WAITS.into_iter();
        loop {
            cancel.check().map_err(|_| Error::Cancelled)?;
            let response = self.transport.send(&request, cancel)?;
            let body = serde_json::from_slice(&response.body).ok();
            let (error, retry) = match body.as_ref().and_then(&body_error) {
                Some(error) => {
                    let retry = matches!(error, Error::RateLimited | Error::Service);
                    (error, retry)
                }
                None => match response.status {
                    200 => return body.filter(|_| !response.truncated).ok_or(Error::Service),
                    401 => (Error::Auth, false),
                    402 => (Error::Quota, false),
                    403 if forbidden_is_quota => (Error::Quota, false),
                    400 | 422 => (Error::BadRequest, false),
                    429 => (Error::RateLimited, true),
                    408 | 500..=599 => (Error::Service, true),
                    _ => (Error::Service, false),
                },
            };
            let Some(default_wait) = waits.next().filter(|_| retry) else {
                return Err(error);
            };
            let wait = response
                .header_value("retry-after")
                .and_then(|s| s.trim().parse::<u64>().ok())
                .map(|s| Duration::from_secs(s).min(tavily::MAX_WAIT))
                .unwrap_or(default_wait);
            tavily::sleep(wait, cancel)?;
        }
    }
}

pub(crate) fn items(value: &Value) -> Result<impl Iterator<Item = &Value>, Error> {
    Ok(value.as_array().ok_or(Error::Service)?.iter())
}

pub(crate) fn text(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

pub(crate) fn published(value: &Value) -> Option<String> {
    let date = text(value)?.get(..10)?;
    date.bytes()
        .enumerate()
        .all(|(i, b)| {
            if matches!(i, 4 | 7) {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
        .then(|| date.to_owned())
}
