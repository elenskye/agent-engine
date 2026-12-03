//! 渲染时给 WebKit 的代理（从 Peck 的 `tools/socks.rs` 搬，改成同步的线程）：只听 127.0.0.1 的 SOCKS5，渲染完就关。
//!
//! - WebKit 的每条连接（页面、图片、脚本、fetch、WebSocket）都经过这里：引擎自己解析主机名，解析出来有一个本机、内网地址
//!   就拒（和抓取的 `check_host` 同一条规矩），连的是查过的那个 IP（DNS 重绑换不了）。只认 CONNECT，UDP 不转。
//! - App 的禁止名单按主机名查（网址前缀的规则由 WebKit 的内容规则管）。
//! - 线程只活这一次渲染：一个收连接的，每条连接两个（两个方向各一个）；最多同时 [`MAX_CONNS`] 条。丢掉 [`Proxy`] 就全关。

use crate::UrlRules;
use crate::fetch::{is_public, local_name};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{
    IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs,
};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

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
#[derive(Clone, Default)]
pub(crate) struct Guard {
    /// App 放开了内网。
    pub allow_private: bool,
    /// App 的禁止名单（按主机名查）。
    pub rules: UrlRules,
    /// 另外放行的那一个地址（只有测试用：本机起的夹具）。
    pub test_allow: Option<SocketAddr>,
}

/// 在跑的代理；丢掉就关（连着的连接一起断）。
pub(crate) struct Proxy {
    pub port: u16,
    stop: Arc<AtomicBool>,
    live: Arc<Mutex<HashMap<u64, Vec<TcpStream>>>>,
    accept: Option<JoinHandle<()>>,
}

impl Proxy {
    pub(crate) fn start(guard: Guard) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let live: Arc<Mutex<HashMap<u64, Vec<TcpStream>>>> = Arc::default();
        let (stop2, live2) = (stop.clone(), live.clone());
        let guard = Arc::new(guard);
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
                    let (live3, guard) = (live2.clone(), guard.clone());
                    let spawned = std::thread::Builder::new()
                        .stack_size(STACK)
                        .spawn(move || {
                            let _ = serve(stream, &guard, id, &live3);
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
        })
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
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
) -> io::Result<()> {
    client.set_read_timeout(Some(HANDSHAKE))?;
    let Some(addrs) = handshake(&mut client, guard)? else {
        return Ok(());
    };
    let upstream = addrs
        .iter()
        .find_map(|a| TcpStream::connect_timeout(a, CONNECT).ok());
    let Some(upstream) = upstream else {
        return reply(&mut client, UNREACHABLE);
    };
    reply(&mut client, 0)?;
    client.set_read_timeout(None)?;
    if let Some(streams) = live.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&id) {
        streams.push(upstream.try_clone()?);
    } else {
        // 代理已经关了
        return Ok(());
    }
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

/// 握手到 CONNECT：交回查过、能连的地址；拒了（已经回过拒绝）是 `None`。
fn handshake(stream: &mut TcpStream, guard: &Guard) -> io::Result<Option<Vec<SocketAddr>>> {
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
    let name = match &host {
        Ok(name) => name.clone(),
        Err(IpAddr::V6(ip)) => format!("[{ip}]"),
        Err(ip) => ip.to_string(),
    };
    if denied(&guard.rules, &name) {
        reply(stream, NOT_ALLOWED)?;
        return Ok(None);
    }
    let addrs: Vec<SocketAddr> = match host {
        Err(ip) => vec![SocketAddr::new(ip, port)],
        Ok(name) if local_name(&name) && !guard.allow_private => {
            reply(stream, NOT_ALLOWED)?;
            return Ok(None);
        }
        Ok(name) => (name.as_str(), port)
            .to_socket_addrs()
            .map(Iterator::collect)
            .unwrap_or_default(),
    };
    let ok =
        |a: &SocketAddr| guard.allow_private || is_public(a.ip()) || guard.test_allow == Some(*a);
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
    Ok(Some(addrs))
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
