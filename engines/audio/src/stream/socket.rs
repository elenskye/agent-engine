//! 一条 WebSocket：解析、连接、TLS、握手共用一个截止时间，之后不阻塞。两家的协议在 `bailian.rs`、`openai.rs`。

use std::{
    io::{self, ErrorKind, Read, Write},
    net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use engine_core::call::Zeroizing;
use tungstenite::{
    HandshakeError, Message, WebSocket,
    client::IntoClientRequest,
    http::{HeaderValue, Uri, header::AUTHORIZATION},
    protocol::WebSocketConfig,
};

use super::live::Fault;
use crate::{
    Error,
    cloud::{
        CloudError, Kind,
        classify::{
            Provider, classify_http_free, classify_send_error_free, is_quota_code, sanitize_code,
            with_code,
        },
        transport::{self, SendError},
    },
};

/// 单条消息上限。
const MAX_MESSAGE: usize = 1 << 20;

pub(super) trait Socket {
    /// 先续写，再看收不收得下一帧：积着的到了上限就不收。
    fn ready(&mut self) -> bool;

    /// 只在 [`Socket::ready`] 之后调。帧收下了，没写完的以后续写，绝不能再交一次。
    fn send(&mut self, frame: Message);

    /// 先续写，再读一条文字；Ping 自动回。写不出去了也先把已经到的读完，才报断开。
    fn poll(&mut self) -> Result<Option<String>, Fault>;

    fn close(&mut self);
}

pub(super) struct Net {
    ws: WebSocket<Stream>,
    /// 收下的字节和已经写给系统的字节，差是积着的。
    queued: u64,
    limit: u64,
}

impl Net {
    /// `limit` 是积到多少字节就不再收。
    pub fn connect(
        provider: Provider,
        url: &str,
        key: &Zeroizing<String>,
        limit: u64,
        deadline: Instant,
    ) -> Result<Self, Error> {
        let uri = allowed(url).ok_or_else(|| service("云端地址不对"))?;
        let host = uri.host().unwrap_or_default();
        let secure = uri.scheme_str() == Some("wss");
        let port = uri.port_u16().unwrap_or(443);
        let mut request = uri
            .clone()
            .into_client_request()
            .map_err(|_| service("云端地址不对"))?;
        let bearer = Zeroizing::new(format!("Bearer {}", key.as_str()));
        let mut value = HeaderValue::from_str(&bearer)
            .map_err(|_| Error::Cloud(CloudError::new(Kind::Auth, "云端密钥的格式不对")))?;
        value.set_sensitive(true);
        request.headers_mut().insert(AUTHORIZATION, value);

        let wire = Wire {
            tcp: dial(&resolve(host, port, deadline)?, deadline)?,
            deadline: Some(deadline),
            broken: false,
            written: 0,
        };
        // 不用它的写上限：比上限还大的一帧会永远交不进去。自己在 `ready` 里数
        let config = WebSocketConfig::default()
            .write_buffer_size(0)
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        let mut ws = handshake(request, wire, host, secure, config).map_err(|e| match e {
            tungstenite::Error::Http(response) => Error::Cloud(classify_http_free(
                provider,
                &transport::Response {
                    status: response.status().as_u16(),
                    body: response.into_body().unwrap_or_default(),
                    retry_after: None,
                },
                key,
            )),
            _ if Instant::now() >= deadline => timed_out(),
            _ => unreachable_host(),
        })?;
        let wire = ws.get_mut().wire();
        wire.deadline = None;
        wire.tcp
            .set_nonblocking(true)
            .map_err(|_| unreachable_host())?;
        let queued = wire.written;
        Ok(Self { ws, queued, limit })
    }
}

impl Socket for Net {
    fn ready(&mut self) -> bool {
        if !self.ws.can_write() {
            return false;
        }
        let _ = self.ws.flush();
        let wire = self.ws.get_mut().wire();
        // 写出去的还有 TLS 的开销和 Pong，会比收下的多
        self.queued = self.queued.max(wire.written);
        !wire.broken && self.queued - wire.written < self.limit
    }

    fn send(&mut self, frame: Message) {
        let len = frame.len() as u64;
        self.queued += len
            + match len {
                0..126 => 6,
                126..65_536 => 8,
                _ => 14,
            };
        // 没有写上限，帧总是先进缓冲；报 `WouldBlock` 是没写完，别的错由 `poll` 报
        let _ = self.ws.write(frame);
        let _ = self.ws.flush();
    }

    fn poll(&mut self) -> Result<Option<String>, Fault> {
        use tungstenite::Error as E;
        let _ = self.ws.flush();
        // 一直来 Ping 也要交回去
        for _ in 0..64 {
            match self.ws.read() {
                Ok(Message::Text(text)) => return Ok(Some(text.as_str().to_owned())),
                Ok(Message::Close(_)) => return Err(Fault::Disconnected),
                Ok(_) => {}
                Err(E::Io(e)) if e.kind() == ErrorKind::WouldBlock => {
                    return if self.ws.get_mut().wire().broken {
                        Err(Fault::Disconnected)
                    } else {
                        Ok(None)
                    };
                }
                Err(E::Capacity(_)) => {
                    return Err(Fault::Failed(Error::Cloud(classify_send_error_free(
                        SendError::Unknown(transport::Fault::TooLarge),
                    ))));
                }
                // 写进 `Protocol` 的多半是没打招呼就断
                Err(_) => return Err(Fault::Disconnected),
            }
        }
        Ok(None)
    }

    fn close(&mut self) {
        let _ = self.ws.close(None);
        let _ = self.ws.get_mut().wire().tcp.shutdown(Shutdown::Both);
    }
}

/// 只连写死的主机；测试另放行本机的明文假服务。
fn allowed(url: &str) -> Option<Uri> {
    let uri: Uri = url.parse().ok()?;
    let authority = uri.authority()?.as_str();
    let known = uri.scheme_str() == Some("wss")
        && matches!(
            authority,
            "api.openai.com" | "dashscope.aliyuncs.com" | "dashscope-intl.aliyuncs.com"
        );
    let local = cfg!(test)
        && uri.scheme_str() == Some("ws")
        && uri
            .port_u16()
            .is_some_and(|port| authority == format!("127.0.0.1:{port}"));
    (known || local).then_some(uri)
}

/// 系统的解析没有时限，放进一个用完就没的线程里等；到时限了就不等它。
fn resolve(host: &str, port: u16, deadline: Instant) -> Result<Vec<SocketAddr>, Error> {
    let (tx, rx) = mpsc::channel();
    let host = host.to_owned();
    thread::Builder::new()
        .spawn(move || {
            let found = (host.as_str(), port).to_socket_addrs();
            let _ = tx.send(found.map(Vec::from_iter).unwrap_or_default());
        })
        .map_err(|_| unreachable_host())?;
    match rx.recv_timeout(left(deadline)) {
        Ok(found) if !found.is_empty() => Ok(found),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(timed_out()),
        _ => Err(unreachable_host()),
    }
}

/// 逐个地址试，余下的时间平分：前面的地址不通时，后面的还有机会。
fn dial(addresses: &[SocketAddr], deadline: Instant) -> Result<TcpStream, Error> {
    for (i, address) in addresses.iter().enumerate() {
        let share = left(deadline) / (addresses.len() - i) as u32;
        if share.is_zero() {
            break;
        }
        if let Ok(tcp) = TcpStream::connect_timeout(address, share) {
            let _ = tcp.set_nodelay(true);
            return Ok(tcp);
        }
    }
    Err(if left(deadline).is_zero() {
        timed_out()
    } else {
        unreachable_host()
    })
}

fn left(deadline: Instant) -> Duration {
    deadline.saturating_duration_since(Instant::now())
}

fn service(text: &str) -> Error {
    Error::Cloud(CloudError::new(Kind::Service, text))
}

fn timed_out() -> Error {
    Error::Cloud(classify_send_error_free(SendError::NotSent(
        transport::Fault::Timeout,
    )))
}

fn unreachable_host() -> Error {
    Error::Cloud(classify_send_error_free(SendError::NotSent(
        transport::Fault::Network,
    )))
}

/// 服务回的不是约好的样子。
pub(super) fn garbled() -> Fault {
    Fault::Failed(service("云端响应异常"))
}

/// 握手以后服务用错误码说的错。
pub(super) fn refused(provider: Provider, code: &str) -> Error {
    // 只有错误码会进文字，带数字的都不放行，真的 Key 过不去：不必为了比对把 Key 留到会话结束
    let code = sanitize_code(code, "");
    let known = code.as_deref().unwrap_or_default();
    let (kind, text) = match (provider, known) {
        _ if is_quota_code(provider, known) => (Kind::Quota, "云端额度已用完"),
        (Provider::OpenAi, "invalid_api_key") | (Provider::Bailian, "InvalidApiKey") => {
            (Kind::Auth, "云端密钥无效或无权限")
        }
        (Provider::Bailian, c) if c.contains("AccessDenied") => {
            (Kind::Auth, "云端密钥无效或无权限")
        }
        (Provider::OpenAi, "rate_limit_exceeded") => (Kind::RateLimited, "云端请求限流"),
        (Provider::Bailian, c) if c.starts_with("Throttling") => {
            (Kind::RateLimited, "云端请求限流")
        }
        (Provider::OpenAi, "session_expired") => (Kind::Timeout, "云端会话到时限了"),
        _ => (Kind::Service, "云端拒绝请求"),
    };
    Error::Cloud(CloudError::new(kind, with_code(text, code.as_deref())))
}

/// 等服务准备好：`step` 交出 `true` 为止，到截止时间报超时。
pub(super) fn wait(
    deadline: Instant,
    mut step: impl FnMut() -> Result<bool, Fault>,
) -> Result<(), Error> {
    loop {
        match step() {
            Ok(true) => return Ok(()),
            Ok(false) if left(deadline).is_zero() => return Err(timed_out()),
            Ok(false) => thread::sleep(Duration::from_millis(5)),
            Err(Fault::Failed(e)) => return Err(e),
            Err(Fault::Disconnected) => return Err(unreachable_host()),
        }
    }
}

/// 系统的 TCP，在 TLS 底下。
struct Wire {
    tcp: TcpStream,
    /// 握手期间有，每次读写只等到这时；之后不阻塞。
    deadline: Option<Instant>,
    /// 写不出去了：以后写的都扔掉、不报错，好把服务已经发来的读完。
    broken: bool,
    written: u64,
}

impl Wire {
    fn arm(&self) -> io::Result<()> {
        if let Some(deadline) = self.deadline {
            let left = left(deadline);
            if left.is_zero() {
                return Err(ErrorKind::TimedOut.into());
            }
            self.tcp.set_read_timeout(Some(left))?;
            self.tcp.set_write_timeout(Some(left))?;
        }
        Ok(())
    }

    /// 阻塞时到了时限，系统报的也是 `WouldBlock`；TLS 和握手会当成「再试」。
    fn explain(&self, e: io::Error) -> io::Error {
        match e.kind() {
            ErrorKind::WouldBlock if self.deadline.is_some() => ErrorKind::TimedOut.into(),
            _ => e,
        }
    }
}

impl Read for Wire {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.arm()?;
        self.tcp.read(buf).map_err(|e| self.explain(e))
    }
}

impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.broken {
            return Ok(buf.len());
        }
        self.arm()?;
        match self.tcp.write(buf) {
            Ok(n) => {
                self.written += n as u64;
                Ok(n)
            }
            Err(e) if self.deadline.is_none() && e.kind() != ErrorKind::WouldBlock => {
                self.broken = true;
                Ok(buf.len())
            }
            Err(e) => Err(self.explain(e)),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 明文（只有测试）和 TLS，底下都是 [`Wire`]。
trait Duplex: Read + Write + Send {
    fn wire(&mut self) -> &mut Wire;
}

impl Duplex for Wire {
    fn wire(&mut self) -> &mut Wire {
        self
    }
}

// Mac 的系统 TLS 收下的可能没写出去，`flush` 也不管；它每次读之前会先续写，所以要一直 `poll`
#[cfg(target_os = "macos")]
impl Duplex for native_tls::TlsStream<Wire> {
    fn wire(&mut self) -> &mut Wire {
        self.get_mut()
    }
}

#[cfg(target_os = "macos")]
type Stream = Box<dyn Duplex>;

#[cfg(target_os = "macos")]
fn handshake(
    request: tungstenite::handshake::client::Request,
    wire: Wire,
    host: &str,
    secure: bool,
    config: WebSocketConfig,
) -> Result<WebSocket<Stream>, tungstenite::Error> {
    let stream: Stream = if secure {
        let tls = native_tls::TlsConnector::new()
            .ok()
            .and_then(|tls| tls.connect(host, wire).ok())
            .ok_or_else(|| io::Error::from(ErrorKind::ConnectionAborted))?;
        Box::new(tls)
    } else {
        Box::new(wire)
    };
    done(tungstenite::client::client_with_config(
        request,
        stream,
        Some(config),
    ))
}

#[cfg(not(target_os = "macos"))]
type Stream = tungstenite::stream::MaybeTlsStream<Wire>;

#[cfg(not(target_os = "macos"))]
impl Duplex for Stream {
    fn wire(&mut self) -> &mut Wire {
        match self {
            Self::Plain(wire) => wire,
            Self::Rustls(tls) => &mut tls.sock,
            _ => unreachable!("只开了 rustls"),
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn handshake(
    request: tungstenite::handshake::client::Request,
    wire: Wire,
    _host: &str,
    _secure: bool,
    config: WebSocketConfig,
) -> Result<WebSocket<Stream>, tungstenite::Error> {
    done(tungstenite::client_tls_with_config(
        request,
        wire,
        Some(config),
        None,
    ))
}

fn done<S: Read + Write>(
    result: Result<
        (WebSocket<S>, tungstenite::handshake::client::Response),
        HandshakeError<tungstenite::ClientHandshake<S>>,
    >,
) -> Result<WebSocket<S>, tungstenite::Error> {
    match result {
        Ok((ws, _)) => Ok(ws),
        Err(HandshakeError::Failure(e)) => Err(e),
        Err(HandshakeError::Interrupted(_)) => Err(io::Error::from(ErrorKind::TimedOut).into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::fake::{Peer, Server, next};

    fn open(url: &str, limit: u64) -> Result<Net, Error> {
        dial_in(url, limit, Duration::from_secs(5))
    }

    fn dial_in(url: &str, limit: u64, timeout: Duration) -> Result<Net, Error> {
        let key = Zeroizing::new("sk-very-secret".to_owned());
        Net::connect(Provider::OpenAi, url, &key, limit, Instant::now() + timeout)
    }

    /// 读到有东西为止。
    fn read(net: &mut Net) -> Result<String, Fault> {
        let start = Instant::now();
        loop {
            if let Some(text) = net.poll()? {
                return Ok(text);
            }
            assert!(start.elapsed() < Duration::from_secs(10), "一直没有消息");
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn a_blocked_write_still_reads_answers_pings_and_sends_once() {
        let (go, wait) = mpsc::channel::<()>();
        let server = Server::start(move |peer: &mut Peer| {
            peer.send(Message::Ping(b"hi"[..].into())).unwrap();
            peer.send(Message::text("还在读")).unwrap();
            wait.recv().unwrap();
            let (mut got, mut pongs) = (Vec::new(), 0);
            loop {
                match peer.read().unwrap() {
                    Message::Binary(b) => got.push(b),
                    Message::Pong(p) => pongs += i32::from(p == b"hi"[..]),
                    Message::Text(_) => return (got, pongs),
                    _ => {}
                }
            }
        });
        let limit = 64_000;
        let mut net = open(&server.url, limit).unwrap();
        let frame = |i: u32| {
            let mut bytes = vec![0; 3_200];
            bytes[..4].copy_from_slice(&i.to_le_bytes());
            bytes
        };
        // 服务不读，写到收不下
        let mut sent = 0;
        while net.ready() {
            net.send(Message::binary(frame(sent)));
            sent += 1;
            assert!(sent < 20_000, "一直写得进去");
        }
        let held = net.queued - net.ws.get_mut().wire().written;
        assert!((limit..limit + 3_300).contains(&held), "{held}");
        assert_eq!(read(&mut net), Ok("还在读".into()));
        assert!(!net.ready());
        go.send(()).unwrap();
        while !net.ready() {
            assert_eq!(net.poll(), Ok(None));
            thread::sleep(Duration::from_millis(1));
        }
        net.send(Message::text("完"));
        while net.queued > net.ws.get_mut().wire().written {
            assert_eq!(net.poll(), Ok(None));
        }
        let (got, pongs) = server.join();
        assert_eq!(got.len(), sent as usize);
        assert!(
            got.iter()
                .enumerate()
                .all(|(i, b)| b[..] == frame(i as u32))
        );
        assert_eq!(pongs, 1);
    }

    #[test]
    fn a_frame_larger_than_the_limit_goes_through_and_counting_never_drifts() {
        let server = Server::start(|peer: &mut Peer| {
            let mut sizes = Vec::new();
            while let Some(message) = next(peer) {
                sizes.push(message.len());
            }
            sizes
        });
        let mut net = open(&server.url, 1_000).unwrap();
        let sizes = [0, 1, 125, 126, 999, 65_535, 65_536, 300_000];
        for _ in 0..3 {
            for size in sizes {
                while !net.ready() {
                    net.poll().unwrap();
                }
                net.send(Message::binary(vec![0; size]));
            }
        }
        while net.queued > net.ws.get_mut().wire().written {
            net.poll().unwrap();
        }
        assert_eq!(net.queued, net.ws.get_mut().wire().written);
        net.close();
        net.close();
        assert_eq!(server.join(), sizes.repeat(3));
    }

    #[test]
    fn what_arrived_before_the_drop_is_still_read() {
        let server = Server::start(|peer: &mut Peer| {
            next(peer).unwrap();
            for i in 0..3 {
                peer.send(Message::text(format!("第 {i} 句"))).unwrap();
            }
            // 不打招呼就断
        });
        let mut net = open(&server.url, 64_000).unwrap();
        net.send(Message::text("开始"));
        let url = server.url.clone();
        server.join();
        // 对面没了还在写，直到系统报错
        while net.ready() {
            net.send(Message::binary(vec![0; 3_200]));
            thread::sleep(Duration::from_millis(1));
        }
        for i in 0..3 {
            assert_eq!(read(&mut net), Ok(format!("第 {i} 句")));
        }
        assert_eq!(read(&mut net), Err(Fault::Disconnected));
        assert_eq!(read(&mut net), Err(Fault::Disconnected));
        // 没人听的端口
        let error = open(&url, 1).err().unwrap();
        assert_eq!(error.kind(), "network");
    }

    #[test]
    fn close_frame_and_oversized_message_end_the_connection() {
        let server = Server::start(|peer: &mut Peer| {
            peer.send(Message::text("最后一句")).unwrap();
            peer.close(None).unwrap();
        });
        let mut net = open(&server.url, 1).unwrap();
        assert_eq!(read(&mut net), Ok("最后一句".into()));
        assert_eq!(read(&mut net), Err(Fault::Disconnected));
        assert!(!net.ready());

        let server = Server::start(|peer: &mut Peer| {
            let _ = peer.send(Message::text("x".repeat(MAX_MESSAGE + 1)));
        });
        let mut net = open(&server.url, 1).unwrap();
        let Err(Fault::Failed(error)) = read(&mut net) else {
            panic!("应当报错");
        };
        assert_eq!(error.kind(), "too_large");
    }

    #[test]
    fn refused_handshake_says_why_without_the_key() {
        let server = Server::refuse(
            "401 Unauthorized",
            r#"{"error":{"code":"invalid_api_key","message":"sk-very-secret"}}"#,
        );
        let error = open(&server.url, 1).err().unwrap();
        assert_eq!(error.kind(), "auth");
        assert!(!format!("{error} {error:?}").contains("secret"));
        server.join();

        let key = Zeroizing::new("sk-very\nsecret".to_owned());
        let soon = Instant::now() + Duration::from_secs(1);
        let error = Net::connect(Provider::OpenAi, "ws://127.0.0.1:1/", &key, 1, soon)
            .err()
            .unwrap();
        assert_eq!(error.kind(), "auth");
        assert!(!format!("{error} {error:?}").contains("secret"));
    }

    #[test]
    fn one_deadline_covers_the_whole_handshake() {
        // 一个字节都不回；和一直一点一点回
        for trickle in [false, true] {
            let server = Server::raw(move |mut tcp| {
                let _ = tcp.read(&mut [0; 4096]);
                let _ = tcp.write_all(b"HTTP/1.1 101 Switching Protocols\r\nx: ");
                for _ in 0..200 {
                    thread::sleep(Duration::from_millis(20));
                    if trickle && tcp.write_all(b"x").is_err() {
                        break;
                    }
                    if !trickle && !matches!(tcp.read(&mut [0; 8]), Ok(1..)) {
                        break;
                    }
                }
            });
            let start = Instant::now();
            let error = dial_in(&server.url, 1, Duration::from_millis(300))
                .err()
                .unwrap();
            assert_eq!(error.kind(), "timeout");
            assert!(start.elapsed() < Duration::from_millis(1_500));
            server.join();
        }
    }

    #[test]
    fn only_known_hosts() {
        for url in [
            "wss://api.openai.com/v1/realtime?intent=transcription",
            "wss://dashscope.aliyuncs.com/api-ws/v1/inference",
            "wss://dashscope-intl.aliyuncs.com/api-ws/v1/inference",
            "ws://127.0.0.1:8080/",
        ] {
            assert!(allowed(url).is_some(), "{url}");
        }
        for url in [
            "ws://api.openai.com/",
            "https://api.openai.com/",
            "wss://api.openai.com:444/",
            "wss://user@api.openai.com/",
            "wss://api.openai.com.example.com/",
            "wss://127.0.0.1:8080/",
            "ws://127.0.0.1/",
            "ws://localhost:8080/",
        ] {
            assert!(allowed(url).is_none(), "{url}");
        }
    }

    #[test]
    fn error_codes_map_to_kinds() {
        use Provider::{Bailian, OpenAi};
        for (provider, code, kind) in [
            (OpenAi, "invalid_api_key", "auth"),
            (OpenAi, "insufficient_quota", "quota"),
            (OpenAi, "rate_limit_exceeded", "rate_limited"),
            (OpenAi, "session_expired", "timeout"),
            (OpenAi, "model_not_found", "service"),
            (Bailian, "InvalidApiKey", "auth"),
            (Bailian, "Model.AccessDenied", "auth"),
            (Bailian, "Arrearage", "quota"),
            (Bailian, "Throttling.RateQuota", "rate_limited"),
            (Bailian, "InvalidParameter", "service"),
            (Bailian, "看 https://x", "service"),
        ] {
            let error = refused(provider, code);
            assert_eq!(error.kind(), kind, "{code}");
            assert!(!error.to_string().contains("https"));
        }
    }
}
