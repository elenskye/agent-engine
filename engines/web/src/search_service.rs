//! 三家搜索服务共用的请求、结果和重试。

use crate::transport::{Request, Response, Transport};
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
        body_error: impl Fn(u16, &Value) -> Option<Error>,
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
        retry(
            cancel,
            || crate::transport::send_paid(self.transport, &request, cancel),
            |response| {
                if response.status == 200 && response.truncated {
                    return Err((Error::BadReply, false));
                }
                let body = serde_json::from_slice(&response.body).ok();
                if let Some(error) =
                    body_error(response.status, body.as_ref().unwrap_or(&Value::Null))
                {
                    let retry = matches!(error, Error::RateLimited | Error::Service);
                    return Err((error, retry));
                }
                Err(match response.status {
                    200 => return body.ok_or((Error::BadReply, false)),
                    401 => (Error::Auth, false),
                    402 => (Error::Quota, false),
                    403 if forbidden_is_quota => (Error::Quota, false),
                    400 | 422 => (Error::BadRequest, false),
                    429 => (Error::RateLimited, true),
                    408 | 500..=599 => (Error::Service, true),
                    _ => (Error::Service, false),
                })
            },
        )
    }
}

/// 状态码由各服务解释；重试次数、Retry-After 和等待时的取消共用。
pub(crate) fn retry<T>(
    cancel: &Cancel,
    mut send: impl FnMut() -> Result<Response, Error>,
    mut read: impl FnMut(Response) -> Result<T, (Error, bool)>,
) -> Result<T, Error> {
    let mut waits = tavily::WAITS.into_iter();
    loop {
        cancel.check().map_err(|_| Error::Cancelled)?;
        let response = send()?;
        let retry_after = response
            .header_value("retry-after")
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(|s| Duration::from_secs(s).min(tavily::MAX_WAIT));
        match read(response) {
            Ok(value) => return Ok(value),
            Err((error, retry)) => {
                let Some(wait) = waits.next().filter(|_| retry) else {
                    return Err(error);
                };
                tavily::sleep(retry_after.unwrap_or(wait), cancel)?;
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct Page {
    pub url: String,
    pub title: Option<String>,
    pub content: String,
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

#[test]
fn broken_success() {
    struct Broken;
    impl Transport for Broken {
        fn resolve(&self, _: &str, _: u16) -> Result<Vec<std::net::IpAddr>, Error> {
            unreachable!()
        }
        fn send(&self, _: &Request, _: &Cancel) -> Result<Response, Error> {
            Err(Error::Network)
        }
        fn send_with_head(
            &self,
            _: &Request,
            _: &Cancel,
            head: &mut dyn FnMut(&Response),
        ) -> Result<Response, Error> {
            head(&Response::new(200));
            Err(Error::Network)
        }
    }
    let client = Client {
        key: "x",
        base: "https://example.invalid",
        transport: &Broken,
    };
    assert_eq!(
        client.post(
            "/",
            ("x", "x".into()),
            Value::Null,
            &Cancel::new(),
            |_, _| None,
            false
        ),
        Err(Error::BadReply)
    );
}
