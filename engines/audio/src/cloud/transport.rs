//! 云端转写传输层：同步发送请求、限制端点与鉴权去向、流式上传文件、区分未发送与结果不明。

use std::{
    fmt,
    fs::File,
    io::{self, Read},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use engine_core::{Cancel, call::Zeroizing};
use ureq::http::{
    self, Uri,
    header::{AUTHORIZATION, CONTENT_LENGTH, HeaderValue, RETRY_AFTER},
};

const _: () = assert!(
    !matches!(log::STATIC_MAX_LEVEL, log::LevelFilter::Trace),
    "云端 HTTP 客户端要求禁用 log 的 TRACE 级别",
);

/// 响应体上限（64 MB）。
pub const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;
const CONNECT_TIMEOUT_CAP: Duration = Duration::from_secs(15);

/// 同步 HTTP 传输抽象，便于接入真实客户端与模拟服务。
pub trait Transport: Send + Sync {
    fn send(&self, request: Request<'_>) -> Result<Response, SendError>;

    #[cfg(any(test, feature = "samples"))]
    fn fake_m4a(&self, _frames: crate::time::Frame) -> Option<Vec<u8>> {
        None
    }

    /// 完全模拟、不该记账的返回 true。
    fn is_simulated(&self) -> bool {
        false
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Method {
    Get,
    Post,
}

pub struct Request<'a> {
    pub method: Method,
    pub url: &'a str,
    /// Bearer；不带就是不发 Authorization。
    pub key: Option<&'a Zeroizing<String>>,
    pub headers: &'a [(&'a str, &'a str)],
    pub body: Body<'a>,
    pub timeout: Duration,
    /// 只有不花钱的请求给：读文件、等响应之间查。
    pub cancel: Option<&'a Cancel>,
}

impl fmt::Debug for Request<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let header_names: Vec<&str> = self.headers.iter().map(|(n, _)| *n).collect();
        f.debug_struct("Request")
            .field("method", &self.method)
            .field("has_key", &self.key.is_some())
            .field("headers", &header_names)
            .field("body", &self.body)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

pub enum Body<'a> {
    Empty,
    Bytes(&'a [u8]),
    /// 头 + 整份文件 + 尾，Content-Length 写准，不整份进内存。
    File {
        head: &'a [u8],
        file: &'a Path,
        tail: &'a [u8],
    },
}

impl fmt::Debug for Body<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("Empty"),
            Self::Bytes(b) => f.debug_tuple("Bytes").field(&b.len()).finish(),
            Self::File { head, tail, .. } => f
                .debug_struct("File")
                .field("head_len", &head.len())
                .field("tail_len", &tail.len())
                .finish_non_exhaustive(),
        }
    }
}

pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
    pub retry_after: Option<Duration>,
}

impl fmt::Debug for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Response")
            .field("status", &self.status)
            .field("body_len", &self.body.len())
            .field("retry_after", &self.retry_after)
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendError {
    NotSent(Fault),
    Unknown(Fault),
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Network,
    Timeout,
    TooLarge,
    Invalid,
}

/// 基于 `ureq` 的默认传输层：禁用重定向、禁用代理、不复用连接。
// ureq 3.5.2 源码（src/run.rs、src/pool.rs）：无内置重试，max_redirects(0) 不循环、max_idle_connections(0) 不复用连接，不会自动重发。
#[derive(Clone)]
pub struct UreqTransport {
    agent: ureq::Agent,
}

impl fmt::Debug for UreqTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("UreqTransport")
    }
}

impl Default for UreqTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl UreqTransport {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .tls_config(tls_config())
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .max_idle_connections(0)
            .max_idle_connections_per_host(0)
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EndpointKind {
    Api,
    Oss,
    #[cfg(any(test, feature = "samples"))]
    Loopback,
}

pub(crate) fn is_valid_oss_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    let Some(prefix) = host.strip_suffix(".aliyuncs.com") else {
        return false;
    };
    if prefix.is_empty() || prefix.starts_with('.') || prefix.ends_with('.') {
        return false;
    }
    prefix.split('.').all(|label| {
        !label.is_empty()
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    })
}

fn classify_url(url: &str) -> Option<EndpointKind> {
    let uri: Uri = url.parse().ok()?;
    let authority = uri.authority()?;
    if authority.as_str().contains('@') {
        return None;
    }
    let host = uri.host()?.to_ascii_lowercase();
    match uri.scheme_str()? {
        "https" => {
            if uri.port_u16().is_some() || authority.as_str().contains(':') {
                return None;
            }
            match host.as_str() {
                "api.openai.com" | "dashscope.aliyuncs.com" | "dashscope-intl.aliyuncs.com" => {
                    Some(EndpointKind::Api)
                }
                _ if is_valid_oss_host(&host) => Some(EndpointKind::Oss),
                _ => None,
            }
        }
        #[cfg(any(test, feature = "samples"))]
        "http" => {
            let port = uri.port_u16()?;
            if host == "127.0.0.1" && port > 0 && authority.as_str() == format!("127.0.0.1:{port}")
            {
                Some(EndpointKind::Loopback)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn validate_request(request: &Request<'_>) -> Result<(), SendError> {
    if request.timeout.is_zero() {
        return Err(SendError::NotSent(Fault::Invalid));
    }
    let kind = classify_url(request.url).ok_or(SendError::NotSent(Fault::Invalid))?;
    let manual_auth = request
        .headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("authorization"));
    if kind == EndpointKind::Oss && (request.key.is_some() || manual_auth) {
        return Err(SendError::NotSent(Fault::Invalid));
    }
    if request.key.is_some() && manual_auth {
        return Err(SendError::NotSent(Fault::Invalid));
    }
    Ok(())
}

impl Transport for UreqTransport {
    fn send(&self, request: Request<'_>) -> Result<Response, SendError> {
        if let Some(cancel) = request.cancel {
            cancel.check().map_err(|_| SendError::Cancelled)?;
        }
        validate_request(&request)?;

        let method = match request.method {
            Method::Get => http::Method::GET,
            Method::Post => http::Method::POST,
        };
        let mut builder = http::Request::builder().method(method).uri(request.url);
        if let Some(key) = request.key {
            let bearer = Zeroizing::new(format!("Bearer {}", key.as_str()));
            let mut value =
                HeaderValue::from_str(&bearer).map_err(|_| SendError::NotSent(Fault::Invalid))?;
            value.set_sensitive(true);
            builder = builder.header(AUTHORIZATION, value);
        }
        for &(name, val) in request.headers {
            let mut value =
                HeaderValue::from_str(val).map_err(|_| SendError::NotSent(Fault::Invalid))?;
            if name.eq_ignore_ascii_case("authorization") {
                value.set_sensitive(true);
            }
            builder = builder.header(name, value);
        }

        let connect_timeout = request.timeout.min(CONNECT_TIMEOUT_CAP);
        let cancelled = Arc::new(AtomicBool::new(false));

        let reply = match request.body {
            Body::Empty => {
                let outgoing = builder
                    .body(())
                    .map_err(|_| SendError::NotSent(Fault::Invalid))?;
                let outgoing = self
                    .agent
                    .configure_request(outgoing)
                    .timeout_global(Some(request.timeout))
                    .timeout_resolve(Some(connect_timeout))
                    .timeout_connect(Some(connect_timeout))
                    .build();
                self.agent.run(outgoing)
            }
            Body::Bytes(bytes) => {
                let outgoing = builder
                    .body(())
                    .map_err(|_| SendError::NotSent(Fault::Invalid))?;
                let outgoing = self
                    .agent
                    .configure_request(outgoing)
                    .timeout_global(Some(request.timeout))
                    .timeout_resolve(Some(connect_timeout))
                    .timeout_connect(Some(connect_timeout))
                    .build();
                self.agent.run(outgoing.map(|()| bytes))
            }
            Body::File { head, file, tail } => {
                let opened = File::open(file).map_err(|_| SendError::NotSent(Fault::Invalid))?;
                let file_len = opened
                    .metadata()
                    .map_err(|_| SendError::NotSent(Fault::Invalid))?
                    .len();
                let total_len = (head.len() as u64)
                    .checked_add(file_len)
                    .and_then(|n| n.checked_add(tail.len() as u64))
                    .ok_or(SendError::NotSent(Fault::Invalid))?;
                let outgoing = builder
                    .header(CONTENT_LENGTH, total_len)
                    .body(())
                    .map_err(|_| SendError::NotSent(Fault::Invalid))?;
                let outgoing = self
                    .agent
                    .configure_request(outgoing)
                    .timeout_global(Some(request.timeout))
                    .timeout_resolve(Some(connect_timeout))
                    .timeout_connect(Some(connect_timeout))
                    .build();
                let mut reader = FileBodyReader {
                    head,
                    head_pos: 0,
                    file: opened,
                    file_remaining: file_len,
                    tail,
                    tail_pos: 0,
                    cancel: request.cancel,
                    cancelled: Arc::clone(&cancelled),
                };
                self.agent
                    .run(outgoing.map(|()| ureq::SendBody::from_reader(&mut reader)))
            }
        };

        let mut response = match reply {
            Ok(resp) => resp,
            Err(err) => {
                if cancelled.load(Ordering::Acquire) {
                    return Err(SendError::Cancelled);
                }
                return Err(map_ureq_error(err));
            }
        };

        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_retry_after);

        let mut reader = response.body_mut().with_config().limit(u64::MAX).reader();
        let body = read_limited(&mut reader, MAX_RESPONSE_BYTES, request.cancel)?;
        Ok(Response {
            status,
            body,
            retry_after,
        })
    }
}

struct FileBodyReader<'a> {
    head: &'a [u8],
    head_pos: usize,
    file: File,
    file_remaining: u64,
    tail: &'a [u8],
    tail_pos: usize,
    cancel: Option<&'a Cancel>,
    cancelled: Arc<AtomicBool>,
}

impl Read for FileBodyReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Some(cancel) = self.cancel
            && cancel.is_cancelled()
        {
            self.cancelled.store(true, Ordering::Release);
            return Err(io::Error::other("cancelled"));
        }
        if self.head_pos < self.head.len() {
            let n = buf.len().min(self.head.len() - self.head_pos);
            buf[..n].copy_from_slice(&self.head[self.head_pos..self.head_pos + n]);
            self.head_pos += n;
            return Ok(n);
        }
        if self.file_remaining > 0 {
            let cap = (buf.len() as u64).min(self.file_remaining) as usize;
            let n = self.file.read(&mut buf[..cap])?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "file shrank during upload",
                ));
            }
            self.file_remaining -= n as u64;
            return Ok(n);
        }
        if self.tail_pos < self.tail.len() {
            let n = buf.len().min(self.tail.len() - self.tail_pos);
            buf[..n].copy_from_slice(&self.tail[self.tail_pos..self.tail_pos + n]);
            self.tail_pos += n;
            return Ok(n);
        }
        Ok(0)
    }
}

fn read_limited(
    reader: &mut impl Read,
    max: u64,
    cancel: Option<&Cancel>,
) -> Result<Vec<u8>, SendError> {
    let mut body = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        if let Some(cancel) = cancel {
            cancel.check().map_err(|_| SendError::Cancelled)?;
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => return Ok(body),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(map_body_error(e)),
        };
        if (body.len() as u64).saturating_add(n as u64) > max {
            return Err(SendError::Unknown(Fault::TooLarge));
        }
        body.extend_from_slice(&buf[..n]);
    }
}

fn map_body_error(err: io::Error) -> SendError {
    if err.kind() == io::ErrorKind::TimedOut {
        return SendError::Unknown(Fault::Timeout);
    }
    match ureq::Error::from(err) {
        ureq::Error::Timeout(_) => SendError::Unknown(Fault::Timeout),
        ureq::Error::BodyExceedsLimit(_) => SendError::Unknown(Fault::TooLarge),
        _ => SendError::Unknown(Fault::Network),
    }
}

fn map_ureq_error(err: ureq::Error) -> SendError {
    match err {
        ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        | ureq::Error::Tls(_)
        | ureq::Error::TlsRequired
        | ureq::Error::Pem(_) => SendError::NotSent(Fault::Network),
        #[cfg(target_os = "macos")]
        ureq::Error::NativeTls(_) | ureq::Error::Der(_) => SendError::NotSent(Fault::Network),
        #[cfg(not(target_os = "macos"))]
        ureq::Error::Rustls(_) => SendError::NotSent(Fault::Network),
        ureq::Error::Timeout(ureq::Timeout::Resolve | ureq::Timeout::Connect) => {
            SendError::NotSent(Fault::Timeout)
        }
        ureq::Error::Timeout(_) => SendError::Unknown(Fault::Timeout),
        ureq::Error::BadUri(_)
        | ureq::Error::Http(_)
        | ureq::Error::RequireHttpsOnly(_)
        | ureq::Error::InvalidProxyUrl => SendError::NotSent(Fault::Invalid),
        ureq::Error::BodyExceedsLimit(_) => SendError::Unknown(Fault::TooLarge),
        ureq::Error::Io(io_err) => match io_err.kind() {
            io::ErrorKind::ConnectionRefused
            | io::ErrorKind::NetworkUnreachable
            | io::ErrorKind::HostUnreachable
            | io::ErrorKind::AddrNotAvailable => SendError::NotSent(Fault::Network),
            io::ErrorKind::TimedOut => SendError::Unknown(Fault::Timeout),
            _ => SendError::Unknown(Fault::Network),
        },
        _ => SendError::Unknown(Fault::Network),
    }
}

fn parse_retry_after(value: &str) -> Option<Duration> {
    value.trim().parse::<u64>().ok().map(Duration::from_secs)
}

#[cfg(target_os = "macos")]
fn tls_config() -> ureq::tls::TlsConfig {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build()
}

#[cfg(not(target_os = "macos"))]
fn tls_config() -> ureq::tls::TlsConfig {
    ureq::tls::TlsConfig::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_allowlist_and_oss_key_guard() {
        let key = Zeroizing::new("sk-secret-key".into());
        let ok = |url: &'static str, with_key: bool| {
            validate_request(&Request {
                method: Method::Get,
                url,
                key: with_key.then_some(&key),
                headers: &[],
                body: Body::Empty,
                timeout: Duration::from_secs(5),
                cancel: None,
            })
            .is_ok()
        };

        assert!(ok("https://api.openai.com/v1/audio/transcriptions", true));
        assert!(ok("https://dashscope.aliyuncs.com/api/v1/uploads", true));
        assert!(ok(
            "https://dashscope-intl.aliyuncs.com/api/v1/tasks/abc",
            true
        ));
        assert!(ok(
            "https://dashscope-file-mgr.oss-cn-beijing.aliyuncs.com",
            false
        ));
        assert!(ok("http://127.0.0.1:18080/test", true));

        // Key 不许发往 OSS 主机
        assert!(!ok(
            "https://dashscope-file-mgr.oss-cn-beijing.aliyuncs.com",
            true
        ));
        // 坏主机、非 HTTPS、带端口、带用户名都拒绝
        for bad in [
            "https://evil.example/v1/audio/transcriptions",
            "http://api.openai.com/v1/audio/transcriptions",
            "https://api.openai.com:443/v1/audio/transcriptions",
            "https://user:pass@api.openai.com/v1/audio/transcriptions",
            "https://user@dashscope.aliyuncs.com/api/v1/uploads",
            "https://dashscope-file-mgr.oss-cn-beijing.aliyuncs.com:8443/a",
            "https://.aliyuncs.com/a",
            "https://aliyuncs.com/a",
            "https://evil.aliyuncs.com.attacker.test/a",
            "http://127.0.0.1/test",
            "http://127.0.0.1:0/test",
            "http://user@127.0.0.1:8080/test",
        ] {
            assert!(!ok(bad, false), "should reject {bad}");
        }
    }

    #[test]
    fn request_and_response_debug_hide_secrets() {
        let key = Zeroizing::new("sk-top-secret-999".into());
        let req = Request {
            method: Method::Post,
            url: "https://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/a.json?Signature=supersecret",
            key: Some(&key),
            headers: &[("X-Test", "secret-val")],
            body: Body::Bytes(b"raw-body-secret"),
            timeout: Duration::from_secs(5),
            cancel: None,
        };
        let debug_req = format!("{req:?}");
        assert!(!debug_req.contains("sk-top-secret-999"));
        assert!(!debug_req.contains("supersecret"));
        assert!(!debug_req.contains("secret-val"));
        assert!(!debug_req.contains("raw-body-secret"));

        let resp = Response {
            status: 200,
            body: b"response-secret-payload".to_vec(),
            retry_after: Some(Duration::from_secs(3)),
        };
        let debug_resp = format!("{resp:?}");
        assert!(!debug_resp.contains("response-secret-payload"));
        assert!(debug_resp.contains("200"));
        assert!(debug_resp.contains("23"));
    }
}
