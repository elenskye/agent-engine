//! 渲染时给 WebKit 的代理（从 Peck 的 `tools/socks.rs` 搬，改成同步的线程）：只听 127.0.0.1 的 SOCKS5，渲染完就关。
//!
//! - WebKit 的每条连接（页面、图片、脚本、fetch、WebSocket）都经过这里：引擎自己解析主机名，解析出来有一个本机、内网地址
//!   就拒（和抓取走同一个 `resolve_public`，代理软件的假地址也在那里核实），连的是查过的那个 IP（DNS 重绑换不了）。只认 CONNECT，UDP 不转。
//! - App 给了代理（[`Upstream`]）时，查过名字和 IP 就交给它连，不在本机解析（和抓取走代理时一样）。
//! - App 的禁止名单按主机名查（网址前缀的规则由 WebKit 的内容规则管）。
//! - 线程只活这一次渲染：一个收连接的，每条连接两个（两个方向各一个）；最多同时 [`MAX_CONNS`] 条。丢掉 [`Proxy`] 就全关。

use crate::fetch::{is_public, local_name, resolve_public};
use crate::transport::{Transport, Ureq};
use crate::{Error, UrlRules};
use engine_core::Cancel;
use engine_core::call::Zeroizing;
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{
    IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs,
};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use url::Url;

/// 同时最多几条连接（一个网页的子资源一般几十条）。
pub(crate) const MAX_CONNS: usize = 96;
const HANDSHAKE: Duration = Duration::from_secs(10);
const CONNECT: Duration = Duration::from_secs(15);
/// 线程的栈（只转发字节，用不了多少）。
const STACK: usize = 128 * 1024;

/// SOCKS5 的回复码。
const NOT_ALLOWED: u8 = 2;
const UNREACHABLE: u8 = 4;
const COMMAND_NOT_SUPPORTED: u8 = 7;
const ADDRESS_NOT_SUPPORTED: u8 = 8;

/// 代理照什么规矩放行。
#[derive(Clone)]
pub(crate) struct Guard {
    /// App 放开了内网。
    pub allow_private: bool,
    /// App 的禁止名单（按主机名查）。
    pub rules: UrlRules,
    /// 另外放行的那一个地址（只有测试用：本机起的夹具）。
    pub test_allow: Option<SocketAddr>,
    /// App 给的代理：连接都转给它。
    pub upstream: Option<Upstream>,
    /// 解析主机名、核实假地址用的（测试换成模拟的；连接总是直接连）。
    pub transport: Arc<dyn Transport>,
}

impl Default for Guard {
    fn default() -> Self {
        Self {
            allow_private: false,
            rules: UrlRules::default(),
            test_allow: None,
            upstream: None,
            transport: Arc::new(Ureq),
        }
    }
}

/// App 给的代理：`http://`（用 CONNECT）、`socks5://`，都可以带 `用户名:密码@`。
#[derive(Clone)]
pub(crate) struct Upstream {
    socks: bool,
    host: String,
    port: u16,
    auth: Option<(Zeroizing<String>, Zeroizing<String>)>,
}

/// 查过、可以连的目标。
enum Target {
    /// 本机解析好的地址。
    Addrs(Vec<SocketAddr>),
    /// 交给 App 的代理去连的。
    Remote(Host, u16),
}

type Host = Result<String, IpAddr>;

/// 逐次重设剩余时间，防止慢速回复无限延长握手。
fn read_until(mut stream: &TcpStream, deadline: Instant, mut bytes: &mut [u8]) -> io::Result<()> {
    while !bytes.is_empty() {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or(io::ErrorKind::TimedOut)?;
        stream.set_read_timeout(Some(remaining))?;
        let n = stream.read(bytes)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        bytes = &mut bytes[n..];
    }
    Ok(())
}

impl Upstream {
    /// 认不出、或渲染走不了的（`https://`、`socks4://`）交 `None`。没写协议的当 `http://`（和抓取一样）。
    pub(crate) fn parse(proxy: &str) -> Option<Self> {
        let proxy = proxy.trim();
        let url = if proxy.contains("://") {
            Url::parse(proxy)
        } else {
            Url::parse(&format!("http://{proxy}"))
        }
        .ok()?;
        let socks = match url.scheme() {
            "http" => false,
            "socks" | "socks5" | "socks5h" => true,
            _ => return None,
        };
        let name = Zeroizing::new(unescape(url.username())?);
        let password = Zeroizing::new(unescape(url.password().unwrap_or(""))?);
        if socks && (name.len() > 255 || password.len() > 255) {
            return None;
        }
        Some(Self {
            socks,
            host: url
                .host_str()?
                .trim_matches(|c| matches!(c, '[' | ']'))
                .to_string(),
            port: url.port().unwrap_or(if socks { 1080 } else { 80 }),
            auth: (!name.is_empty() || !password.is_empty()).then_some((name, password)),
        })
    }

    /// 经代理连到目标。
    fn negotiate(
        &self,
        stream: &mut TcpStream,
        host: &Host,
        port: u16,
        deadline: Instant,
    ) -> io::Result<()> {
        stream.set_write_timeout(Some(deadline.saturating_duration_since(Instant::now())))?;
        if self.socks {
            self.socks5(stream, host, port, deadline)?;
        } else {
            self.tunnel(stream, host, port, deadline)?;
        }
        stream.set_read_timeout(None)?;
        stream.set_write_timeout(None)
    }

    fn tunnel(
        &self,
        stream: &mut TcpStream,
        host: &Host,
        port: u16,
        deadline: Instant,
    ) -> io::Result<()> {
        let host = shown(host);
        let mut head = Zeroizing::new(format!(
            "CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n"
        ));
        if let Some((name, password)) = &self.auth {
            let pair = Zeroizing::new(format!("{}:{}", name.as_str(), password.as_str()));
            let coded = Zeroizing::new(base64(pair.as_bytes()));
            head.push_str("Proxy-Authorization: Basic ");
            head.push_str(&coded);
            head.push_str("\r\n");
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes())?;
        // 一个字节一个字节读到头结束：后面就是目标网站的字节，不能多读
        let mut answer = Vec::new();
        while !answer.ends_with(b"\r\n\r\n") {
            if answer.len() >= 16 * 1024 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut byte = [0u8; 1];
            read_until(stream, deadline, &mut byte)?;
            answer.push(byte[0]);
        }
        let ok = answer.starts_with(b"HTTP/1.")
            && answer
                .split(|b| *b == b' ')
                .nth(1)
                .is_some_and(|status| status.starts_with(b"2"));
        ok.then_some(())
            .ok_or_else(|| io::ErrorKind::ConnectionRefused.into())
    }

    fn socks5(
        &self,
        stream: &mut TcpStream,
        host: &Host,
        port: u16,
        deadline: Instant,
    ) -> io::Result<()> {
        let refused = || io::Error::from(io::ErrorKind::ConnectionRefused);
        stream.write_all(match self.auth {
            Some(_) => &[5, 2, 0, 2],
            None => &[5, 1, 0],
        })?;
        let mut method = [0u8; 2];
        read_until(stream, deadline, &mut method)?;
        match (method, &self.auth) {
            ([5, 0], _) => {}
            ([5, 2], Some((name, password))) => {
                let mut login = Zeroizing::new(vec![1, name.len() as u8]);
                login.extend_from_slice(name.as_bytes());
                login.push(password.len() as u8);
                login.extend_from_slice(password.as_bytes());
                stream.write_all(&login)?;
                let mut answer = [0u8; 2];
                read_until(stream, deadline, &mut answer)?;
                if answer[1] != 0 {
                    return Err(refused());
                }
            }
            _ => return Err(refused()),
        }
        let mut req = vec![5, 1, 0];
        match host {
            Ok(name) => {
                req.extend([3, u8::try_from(name.len()).map_err(|_| refused())?]);
                req.extend_from_slice(name.as_bytes());
            }
            Err(IpAddr::V4(ip)) => {
                req.push(1);
                req.extend(ip.octets());
            }
            Err(IpAddr::V6(ip)) => {
                req.push(4);
                req.extend(ip.octets());
            }
        }
        req.extend(port.to_be_bytes());
        stream.write_all(&req)?;
        let mut answer = [0u8; 4];
        read_until(stream, deadline, &mut answer)?;
        if answer[..2] != [5, 0] {
            return Err(refused());
        }
        // 代理那头用的地址，读掉不用
        let rest = match answer[3] {
            1 => 4,
            4 => 16,
            3 => {
                let mut len = [0u8; 1];
                read_until(stream, deadline, &mut len)?;
                len[0] as usize
            }
            _ => return Err(refused()),
        };
        read_until(stream, deadline, &mut vec![0u8; rest + 2])
    }
}

/// 网址里的写法：IPv6 带方括号。
fn shown(host: &Host) -> String {
    match host {
        Ok(name) => name.clone(),
        Err(IpAddr::V6(ip)) => format!("[{ip}]"),
        Err(ip) => ip.to_string(),
    }
}

/// `%XX` 还原（代理的用户名、密码；`+` 照原样）。
fn unescape(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' {
            let hex = [bytes.next()?, bytes.next()?];
            u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?
        } else {
            b
        });
    }
    String::from_utf8(out).ok()
}

fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                ABC[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

/// 在跑的代理；丢掉就关（连着的连接一起断）。
pub(crate) struct Proxy {
    pub port: u16,
    stop: Arc<AtomicBool>,
    live: Arc<Mutex<HashMap<u64, Vec<TcpStream>>>>,
    accept: Option<JoinHandle<()>>,
    /// 代理关了，还在核实地址的连接也停。
    cancel: Cancel,
}

impl Proxy {
    pub(crate) fn start(guard: Guard) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let live: Arc<Mutex<HashMap<u64, Vec<TcpStream>>>> = Arc::default();
        let (stop2, live2) = (stop.clone(), live.clone());
        let guard = Arc::new(guard);
        let cancel = Cancel::new();
        let cancel2 = cancel.clone();
        let accept = std::thread::Builder::new()
            .name("engine-web-socks".into())
            .stack_size(STACK)
            .spawn(move || {
                let next = AtomicU64::new(0);
                for stream in listener.incoming() {
                    if stop2.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    let id = next.fetch_add(1, Ordering::SeqCst);
                    {
                        let mut live = live2.lock().unwrap_or_else(|e| e.into_inner());
                        if live.len() >= MAX_CONNS {
                            continue;
                        }
                        let Ok(clone) = stream.try_clone() else {
                            continue;
                        };
                        live.insert(id, vec![clone]);
                    }
                    let (live3, guard, cancel) = (live2.clone(), guard.clone(), cancel2.clone());
                    let spawned = std::thread::Builder::new()
                        .stack_size(STACK)
                        .spawn(move || {
                            let _ = serve(stream, &guard, id, &live3, &cancel);
                            if let Some(streams) =
                                live3.lock().unwrap_or_else(|e| e.into_inner()).remove(&id)
                            {
                                for s in streams {
                                    let _ = s.shutdown(Shutdown::Both);
                                }
                            }
                        });
                    if spawned.is_err() {
                        live2.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
                    }
                }
            })?;
        Ok(Self {
            port,
            stop,
            live,
            accept: Some(accept),
            cancel,
        })
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.cancel.cancel();
        // 叫醒在等连接的线程
        let _ = TcpStream::connect_timeout(
            &SocketAddr::from((Ipv4Addr::LOCALHOST, self.port)),
            Duration::from_millis(200),
        );
        for streams in self
            .live
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain()
            .map(|(_, s)| s)
        {
            for s in streams {
                let _ = s.shutdown(Shutdown::Both);
            }
        }
        if let Some(t) = self.accept.take() {
            let _ = t.join();
        }
    }
}

fn reply(stream: &mut TcpStream, code: u8) -> io::Result<()> {
    stream.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0])
}

fn serve(
    mut client: TcpStream,
    guard: &Guard,
    id: u64,
    live: &Mutex<HashMap<u64, Vec<TcpStream>>>,
    cancel: &Cancel,
) -> io::Result<()> {
    client.set_read_timeout(Some(HANDSHAKE))?;
    let Some(target) = handshake(&mut client, guard, cancel)? else {
        return Ok(());
    };
    let addrs = match (&target, &guard.upstream) {
        (Target::Remote(..), Some(proxy)) => (proxy.host.as_str(), proxy.port)
            .to_socket_addrs()
            .map(|a| a.collect())
            .unwrap_or_default(),
        (Target::Remote(..), None) => vec![],
        (Target::Addrs(addrs), _) => addrs.clone(),
    };
    let deadline = Instant::now() + CONNECT;
    let Some(mut upstream) = addrs.into_iter().find_map(|a| {
        TcpStream::connect_timeout(&a, deadline.checked_duration_since(Instant::now())?).ok()
    }) else {
        return reply(&mut client, UNREACHABLE);
    };
    if let Some(streams) = live.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&id) {
        streams.push(upstream.try_clone()?);
    } else {
        // 代理已经关了
        return Ok(());
    }
    if let (Target::Remote(host, port), Some(proxy)) = (&target, &guard.upstream)
        && proxy
            .negotiate(&mut upstream, host, *port, deadline)
            .is_err()
    {
        return reply(&mut client, UNREACHABLE);
    }
    reply(&mut client, 0)?;
    client.set_read_timeout(None)?;
    let (mut c_read, mut u_write) = (client.try_clone()?, upstream.try_clone()?);
    let up = std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || {
            let _ = io::copy(&mut c_read, &mut u_write);
            let _ = u_write.shutdown(Shutdown::Write);
        })?;
    let (mut u_read, mut c_write) = (upstream, client);
    let _ = io::copy(&mut u_read, &mut c_write);
    let _ = c_write.shutdown(Shutdown::Write);
    let _ = up.join();
    Ok(())
}

/// 握手到 CONNECT：交回查过、能连的目标；拒了（已经回过拒绝）是 `None`。
fn handshake(stream: &mut TcpStream, guard: &Guard, cancel: &Cancel) -> io::Result<Option<Target>> {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head)?;
    let mut methods = vec![0u8; head[1] as usize];
    stream.read_exact(&mut methods)?;
    if head[0] != 5 || !methods.contains(&0) {
        stream.write_all(&[5, 0xff])?;
        return Ok(None);
    }
    stream.write_all(&[5, 0])?;
    let mut req = [0u8; 4];
    stream.read_exact(&mut req)?;
    let host = match req[3] {
        1 => {
            let mut ip = [0u8; 4];
            stream.read_exact(&mut ip)?;
            Err(IpAddr::from(ip))
        }
        4 => {
            let mut ip = [0u8; 16];
            stream.read_exact(&mut ip)?;
            Err(IpAddr::V6(Ipv6Addr::from(ip)))
        }
        3 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len)?;
            let mut name = vec![0u8; len[0] as usize];
            stream.read_exact(&mut name)?;
            Ok(String::from_utf8_lossy(&name)
                .trim_end_matches('.')
                .to_ascii_lowercase())
        }
        _ => {
            reply(stream, ADDRESS_NOT_SUPPORTED)?;
            return Ok(None);
        }
    };
    let mut port = [0u8; 2];
    stream.read_exact(&mut port)?;
    let port = u16::from_be_bytes(port);
    if req[1] != 1 {
        reply(stream, COMMAND_NOT_SUPPORTED)?;
        return Ok(None);
    }
    if denied(&guard.rules, &shown(&host)) {
        reply(stream, NOT_ALLOWED)?;
        return Ok(None);
    }
    let ok =
        |a: &SocketAddr| guard.allow_private || is_public(a.ip()) || guard.test_allow == Some(*a);
    let remote = guard.upstream.is_some();
    let addrs: Vec<SocketAddr> = match host {
        Err(ip) if remote && ok(&SocketAddr::new(ip, port)) => {
            return Ok(Some(Target::Remote(host, port)));
        }
        Err(ip) => vec![SocketAddr::new(ip, port)],
        Ok(name) if local_name(&name) && !guard.allow_private => {
            reply(stream, NOT_ALLOWED)?;
            return Ok(None);
        }
        // 写成名字的 IP（`2130706433`、`0x7f.1`）代理那头会当地址连：照网址的写法还原了再查
        Ok(name) if remote => {
            // 名字要原样写进给代理的请求
            if !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._[]:".contains(&b))
            {
                reply(stream, NOT_ALLOWED)?;
                return Ok(None);
            }
            let host = match as_ip(&name) {
                Some(ip) if !ok(&SocketAddr::new(ip, port)) => {
                    reply(stream, NOT_ALLOWED)?;
                    return Ok(None);
                }
                Some(ip) => Err(ip),
                None => Ok(name),
            };
            return Ok(Some(Target::Remote(host, port)));
        }
        // 写成名字的 IP 照地址查，不当域名解析、核实
        Ok(name) => match as_ip(&name) {
            Some(ip) => vec![SocketAddr::new(ip, port)],
            None if guard.allow_private => guard
                .transport
                .resolve(&name, port)
                .unwrap_or_default()
                .into_iter()
                .map(|ip| SocketAddr::new(ip, port))
                .collect(),
            None => match resolve_public(&name, port, guard.transport.as_ref(), cancel) {
                Ok(addrs) => return Ok(Some(Target::Addrs(addrs))),
                Err(e) => {
                    let code = match e {
                        Error::PrivateAddress => NOT_ALLOWED,
                        _ => UNREACHABLE,
                    };
                    reply(stream, code)?;
                    return Ok(None);
                }
            },
        },
    };
    if addrs.is_empty() || !addrs.iter().all(ok) {
        reply(
            stream,
            if addrs.is_empty() {
                UNREACHABLE
            } else {
                NOT_ALLOWED
            },
        )?;
        return Ok(None);
    }
    Ok(Some(Target::Addrs(addrs)))
}

/// 名字其实是 IP 的几种写法（十进制、十六进制、少几段）。
fn as_ip(name: &str) -> Option<IpAddr> {
    let bare = name.trim_matches(|c| matches!(c, '[' | ']'));
    if let Ok(ip) = bare.parse() {
        return Some(ip);
    }
    match Url::parse(&format!("http://{name}/")).ok()?.host()? {
        url::Host::Ipv4(ip) => Some(ip.into()),
        url::Host::Ipv6(ip) => Some(ip.into()),
        url::Host::Domain(_) => None,
    }
}

/// 禁止名单里按主机名能定的：域名规则、只写到网站为止的前缀（`https://example.com`、`example.com/`）。
fn denied(rules: &UrlRules, host: &str) -> bool {
    if rules.deny.is_empty() {
        return false;
    }
    let only_deny = UrlRules {
        allow: Vec::new(),
        deny: rules.deny.clone(),
    };
    ["https", "http"].iter().any(|scheme| {
        url::Url::parse(&format!("{scheme}://{host}/")).is_ok_and(|u| only_deny.check(&u).is_err())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 经代理连一个地址：交回 SOCKS5 的回复码。
    fn connect(proxy: u16, target: &[u8], port: u16) -> u8 {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, proxy)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(&[5, 1, 0]).unwrap();
        let mut hello = [0u8; 2];
        s.read_exact(&mut hello).unwrap();
        assert_eq!(hello, [5, 0]);
        let mut req = vec![5, 1, 0];
        req.extend_from_slice(target);
        req.extend_from_slice(&port.to_be_bytes());
        s.write_all(&req).unwrap();
        let mut answer = [0u8; 10];
        s.read_exact(&mut answer).unwrap();
        if answer[1] == 0 {
            let mut hi = [0u8; 2];
            s.read_exact(&mut hi).unwrap();
            assert_eq!(&hi, b"hi");
        }
        answer[1]
    }

    #[test]
    fn local_targets_are_refused_and_the_allowed_one_goes_through() {
        let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let fixture = server.local_addr().unwrap();
        std::thread::spawn(move || {
            for mut s in server.incoming().flatten() {
                let _ = s.write_all(b"hi");
            }
        });
        let guard = Guard {
            test_allow: Some(fixture),
            rules: UrlRules {
                allow: Vec::new(),
                deny: vec!["blocked.example".into()],
            },
            ..Guard::default()
        };
        let proxy = Proxy::start(guard).unwrap();
        let ip = |a: [u8; 4]| [&[1u8][..], &a[..]].concat();
        let name = |n: &str| [&[3u8, n.len() as u8][..], n.as_bytes()].concat();
        assert_eq!(
            connect(proxy.port, &ip([127, 0, 0, 1]), fixture.port()),
            0,
            "夹具放行"
        );
        assert_eq!(
            connect(proxy.port, &ip([127, 0, 0, 1]), 9),
            NOT_ALLOWED,
            "别的本机端口拒"
        );
        assert_eq!(connect(proxy.port, &ip([10, 0, 0, 1]), 80), NOT_ALLOWED);
        assert_eq!(
            connect(proxy.port, &name("localhost"), fixture.port()),
            NOT_ALLOWED,
            "本机的名字拒"
        );
        assert_eq!(connect(proxy.port, &name("printer.local"), 80), NOT_ALLOWED);
        assert_eq!(
            connect(proxy.port, &name("cdn.blocked.example"), 443),
            NOT_ALLOWED,
            "禁止名单"
        );
        let v6 = [&[4u8][..], &Ipv6Addr::LOCALHOST.octets()[..]].concat();
        assert_eq!(connect(proxy.port, &v6, 80), NOT_ALLOWED);
        // 关掉以后不再放行。这个端口可能马上被同时在跑的别的测试拿去用，所以不看连不连得上，
        // 看还有没有谁照这个代理的规矩放行夹具（只有它放行）
        let port = proxy.port;
        drop(proxy);
        assert!(!still_lets_through(
            port,
            &ip([127, 0, 0, 1]),
            fixture.port()
        ));
    }

    #[test]
    fn upstream_proxies_are_parsed() {
        let p = Upstream::parse("socks5://me%40x:p%3Ass+@127.0.0.1").unwrap();
        assert!(p.socks);
        assert_eq!((p.host.as_str(), p.port), ("127.0.0.1", 1080));
        let (name, password) = p.auth.unwrap();
        assert_eq!((name.as_str(), password.as_str()), ("me@x", "p:ss+"));
        let p = Upstream::parse("proxy.example:8080").unwrap();
        assert_eq!(
            (p.socks, p.host.as_str(), p.port),
            (false, "proxy.example", 8080)
        );
        assert!(p.auth.is_none());
        assert_eq!(Upstream::parse("http://[::1]:3128").unwrap().host, "::1");
        for bad in [
            "https://proxy.example",
            "socks4://proxy.example",
            "",
            "http://%zz@h",
        ] {
            assert!(Upstream::parse(bad).is_none(), "{bad}");
        }
        for (plain, coded) in [
            ("", ""),
            ("a", "YQ=="),
            ("ab", "YWI="),
            ("a:b", "YTpi"),
            ("me@x:p", "bWVAeDpw"),
        ] {
            assert_eq!(base64(plain.as_bytes()), coded);
        }
    }

    /// 握手一次，交回放行的地址或拒绝的回复码（不真去连）。
    #[cfg(feature = "fake")]
    fn shake(guard: &Guard, target: &[u8]) -> Result<Vec<SocketAddr>, u8> {
        let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut client = TcpStream::connect(server.local_addr().unwrap()).unwrap();
        let (mut peer, _) = server.accept().unwrap();
        let hello = [&[5, 1, 0, 5, 1, 0][..], target, &443u16.to_be_bytes()].concat();
        client.write_all(&hello).unwrap();
        match handshake(&mut peer, guard, &Cancel::new()).unwrap() {
            Some(Target::Addrs(addrs)) => Ok(addrs),
            Some(Target::Remote(..)) => panic!("没有上游代理"),
            None => {
                let mut answer = [0u8; 12];
                client.read_exact(&mut answer).unwrap();
                Err(answer[3])
            }
        }
    }

    /// 渲染完（或取消）关掉代理：正在核实地址的连接马上停，不在后台把几家问完。
    #[test]
    fn closing_the_proxy_stops_a_running_lookup() {
        use crate::transport::{Request, Response};
        use std::sync::mpsc::{Sender, channel};

        /// DoH 一直不答，等到取消为止；报告开始了、是不是被取消的。
        struct Stuck(Mutex<Sender<&'static str>>);
        impl Transport for Stuck {
            fn resolve(&self, _: &str, _: u16) -> Result<Vec<IpAddr>, Error> {
                Ok(vec![IpAddr::from([198, 18, 0, 7])])
            }
            fn send(&self, _: &Request, cancel: &Cancel) -> Result<Response, Error> {
                let tell = |what| self.0.lock().unwrap().send(what).unwrap();
                tell("开始");
                let start = Instant::now();
                while start.elapsed() < Duration::from_secs(5) {
                    if cancel.is_cancelled() {
                        tell("取消");
                        return Err(Error::Cancelled);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                tell("超时");
                Err(Error::Timeout)
            }
            fn simulated(&self) -> bool {
                true
            }
        }

        let (tell, told) = channel();
        let proxy = Proxy::start(Guard {
            transport: Arc::new(Stuck(Mutex::new(tell))),
            ..Guard::default()
        })
        .unwrap();
        let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, proxy.port)).unwrap();
        client
            .write_all(b"\x05\x01\x00\x05\x01\x00\x03\x12stuck.socks.example\x01\xbb")
            .unwrap();
        let next = || told.recv_timeout(Duration::from_secs(4)).unwrap();
        assert_eq!([next(), next()], ["开始"; 2], "A、AAAA 都在问");
        drop(proxy);
        assert_eq!([next(), next()], ["取消"; 2]);
        // 代理的线程收手，发送端跟着没了：没有再去问下一家
        assert!(told.recv_timeout(Duration::from_secs(4)).is_err());
    }

    /// 代理软件的假地址：渲染的连接和抓取一样核实，放行的仍连假地址，同一个主机只问一次。
    #[cfg(feature = "fake")]
    #[test]
    fn fake_addresses_are_verified_for_every_connection() {
        let transport = Arc::new(
            crate::Fake::new()
                .behind_proxy("cdn.socks.example", &["93.184.216.34"])
                .behind_proxy("lan.socks.example", &["10.0.0.5"])
                .host("dead.socks.example", "198.18.0.8")
                .addrs("mixed.socks.example", &["198.18.0.7", "10.0.0.5"]),
        );
        let guard = Guard {
            transport: transport.clone(),
            ..Guard::default()
        };
        let name = |n: &str| [&[3u8, n.len() as u8][..], n.as_bytes()].concat();
        std::thread::scope(|s| {
            for _ in 0..20 {
                s.spawn(|| {
                    assert_eq!(
                        shake(&guard, &name("cdn.socks.example")),
                        Ok(vec!["198.18.0.7:443".parse().unwrap()])
                    );
                });
            }
        });
        assert_eq!(transport.requests().len(), 2, "A、AAAA 各问一次");
        assert_eq!(shake(&guard, &name("lan.socks.example")), Err(NOT_ALLOWED));
        assert_eq!(shake(&guard, &name("dead.socks.example")), Err(UNREACHABLE));
        let before = transport.requests().len();
        for refused in [
            name("mixed.socks.example"),
            name("198.18.0.7"),
            name("3323068423"),
            vec![1, 198, 18, 0, 7],
        ] {
            assert_eq!(shake(&guard, &refused), Err(NOT_ALLOWED), "{refused:?}");
        }
        assert_eq!(
            shake(&guard, &name("plain.socks.example")),
            Ok(vec!["93.184.216.34:443".parse().unwrap()])
        );
        assert_eq!(transport.requests().len(), before, "别的情形不问");
    }

    /// 模拟的上游代理：记下要它连哪里、给了什么密码，都答「通了」并接着写 `hi`。
    fn fake_upstream(socks: bool) -> (u16, std::sync::mpsc::Receiver<String>) {
        let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        let (tell, asked) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for mut s in server.incoming().flatten() {
                let mut buf = [0u8; 1024];
                if socks {
                    let n = s.read(&mut buf).unwrap();
                    assert_eq!(buf[..n], [5, 2, 0, 2]);
                    s.write_all(&[5, 2]).unwrap();
                    let n = s.read(&mut buf).unwrap();
                    assert_eq!(&buf[..n], b"\x01\x02me\x02pw");
                    s.write_all(&[1, 0]).unwrap();
                    let n = s.read(&mut buf).unwrap();
                    assert_eq!(buf[..4], [5, 1, 0, 3]);
                    let name = String::from_utf8_lossy(&buf[5..n - 2]).to_string();
                    let port = u16::from_be_bytes([buf[n - 2], buf[n - 1]]);
                    tell.send(format!("{name}:{port}")).unwrap();
                    s.write_all(&[5, 0, 0, 3, 1, b'x', 0, 1, b'h', b'i'])
                        .unwrap();
                } else {
                    let n = s.read(&mut buf).unwrap();
                    tell.send(String::from_utf8_lossy(&buf[..n]).to_string())
                        .unwrap();
                    s.write_all(b"HTTP/1.1 200 OK\r\nVia: x\r\n\r\nhi").unwrap();
                }
            }
        });
        (port, asked)
    }

    #[test]
    fn cancelled_tunnel() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let proxy = Proxy::start(Guard {
            upstream: Upstream::parse(&format!("http://127.0.0.1:{port}")),
            ..Guard::default()
        })
        .unwrap();
        let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, proxy.port)).unwrap();
        client
            .write_all(b"\x05\x01\x00\x05\x01\x00\x03\x0cpage.invalid\x01\xbb")
            .unwrap();
        listener.set_nonblocking(true).unwrap();
        let start = Instant::now();
        let mut peer = loop {
            if let Ok((s, _)) = listener.accept() {
                break s;
            }
            assert!(start.elapsed() < Duration::from_secs(3));
            std::thread::sleep(Duration::from_millis(10));
        };
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut headers = Vec::new();
        while !headers.ends_with(b"\r\n\r\n") {
            let mut one = [0; 1];
            peer.read_exact(&mut one).unwrap();
            headers.push(one[0]);
        }
        let mut buf = [0; 1];
        drop(proxy);
        assert_eq!(peer.read(&mut buf).unwrap(), 0);
    }

    #[test]
    fn the_app_proxy_gets_checked_names_and_never_local_ones() {
        let name = |n: &str| [&[3u8, n.len() as u8][..], n.as_bytes()].concat();
        for socks in [false, true] {
            let (upstream, asked) = fake_upstream(socks);
            let scheme = if socks { "socks5" } else { "http" };
            let proxy = Proxy::start(Guard {
                rules: UrlRules {
                    allow: Vec::new(),
                    deny: vec!["blocked.example".into()],
                },
                upstream: Upstream::parse(&format!("{scheme}://me:pw@127.0.0.1:{upstream}")),
                ..Guard::default()
            })
            .unwrap();
            // 本机解析不出的名字也交得过去：不在本机解析
            assert_eq!(connect(proxy.port, &name("page.invalid"), 443), 0);
            let got = asked.recv_timeout(Duration::from_secs(5)).unwrap();
            if socks {
                assert_eq!(got, "page.invalid:443");
            } else {
                assert_eq!(
                    got,
                    "CONNECT page.invalid:443 HTTP/1.1\r\nHost: page.invalid:443\r\nProxy-Authorization: Basic bWU6cHc=\r\n\r\n"
                );
            }
            for bad in [
                name("localhost"),
                name("printer.local"),
                name("127.0.0.1"),
                name("2130706433"),
                name("0x7f.1"),
                name("[::1]"),
                name("a.example\r\nx"),
                name("cdn.blocked.example"),
                vec![1, 10, 0, 0, 1],
            ] {
                assert_eq!(connect(proxy.port, &bad, 443), NOT_ALLOWED, "{bad:?}");
            }
            assert!(asked.try_recv().is_err(), "拒了的没有交给代理");
        }
        // 上游连不上：报连不上，不改成直连
        let gone = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = gone.local_addr().unwrap().port();
        drop(gone);
        let proxy = Proxy::start(Guard {
            upstream: Upstream::parse(&format!("127.0.0.1:{port}")),
            ..Guard::default()
        })
        .unwrap();
        assert_eq!(connect(proxy.port, &[1, 1, 1, 1, 1], 443), UNREACHABLE);
    }

    /// 这个端口上还有没有代理放行这个地址（连不上、不是代理、不放行都算没有）。
    fn still_lets_through(proxy: u16, target: &[u8], port: u16) -> bool {
        let ask = || -> std::io::Result<bool> {
            let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, proxy))?;
            s.set_read_timeout(Some(Duration::from_secs(2)))?;
            s.write_all(&[5, 1, 0])?;
            let mut hello = [0u8; 2];
            s.read_exact(&mut hello)?;
            if hello != [5, 0] {
                return Ok(false);
            }
            let mut req = vec![5, 1, 0];
            req.extend_from_slice(target);
            req.extend_from_slice(&port.to_be_bytes());
            s.write_all(&req)?;
            let mut answer = [0u8; 10];
            s.read_exact(&mut answer)?;
            Ok(answer[1] == 0)
        };
        ask().unwrap_or(false)
    }

    #[test]
    fn deny_rules_by_host() {
        let rules = UrlRules {
            allow: vec!["only.example".into()],
            deny: vec![
                "ads.example.com".into(),
                "https://tracker.example.net".into(),
                "example.org/private/".into(),
            ],
        };
        assert!(denied(&rules, "x.ads.example.com"));
        assert!(denied(&rules, "tracker.example.net"));
        assert!(!denied(&rules, "example.org"), "前缀规则交给内容规则");
        assert!(!denied(&rules, "cdn.other.example"), "允许名单不管子资源");
    }
}
