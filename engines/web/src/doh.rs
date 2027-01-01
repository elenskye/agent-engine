//! 核实假地址背后的真实地址（`docs/design.md` §2、`docs/decisions.md`「抓取」）。
//!
//! 本机的代理软件（Clash 这类）配成 fake-ip 时，系统 DNS 把每个域名都解析成 198.18.0.0/15 里的假地址，真正的解析由代理做。
//! 只有这时才来这里：经 DNS over HTTPS 查真实的 A、AAAA，全是公网才放行，连接仍钉在假地址上。
//!
//! - 服务按 [`SERVICES`] 的顺序，用 IP 直连（证书里有这几个 IP），一家没答全就换下一家；只发主机名，不记日志。
//! - 同一个主机几分钟内只查一次（进程内，[`MAX_HOSTS`] 个）；几条连接同时要，只有一条去查，别的等它的结果。
//! - 两种记录各用一个自己的线程查：更快，也不吃渲染代理那些小栈线程的栈。

use crate::Error;
use crate::fetch::is_public;
use crate::transport::{Request, Transport};
use engine_core::Cancel;
use serde::Deserialize;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use url::Url;

/// 公共 DoH 的 JSON 接口：阿里和 Cloudflare 交替，一家整个不通时第二次就换到另一家。
pub(crate) const SERVICES: [&str; 4] = [
    "https://223.5.5.5/resolve",
    "https://1.1.1.1/dns-query",
    "https://223.6.6.6/resolve",
    "https://1.0.0.1/dns-query",
];
/// 问一家最多等多久：几家都等满也轮得到最后一家。
const EACH: Duration = Duration::from_millis(1500);
/// 一次核实合计最多多久。
const TOTAL: Duration = Duration::from_secs(6);
/// 回复最多多大（正常几百字节）。
const MAX_REPLY: u64 = 64 * 1024;
/// 查到的存多久。
const KEEP: Duration = Duration::from_secs(5 * 60);
/// 没查到的存多久：够一起来的几十个请求共用，又不挡模型马上再试。
const KEEP_FAILED: Duration = Duration::from_secs(3);
/// 最多存几个主机。
const MAX_HOSTS: usize = 512;
const STACK: usize = 1024 * 1024;

/// A、AAAA 的记录类型编号。
pub(crate) const TYPES: [u16; 2] = [1, 28];

/// 核实的结论。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Public,
    Private,
    NoSuchHost,
    Unknown,
}

impl Verdict {
    fn result(self) -> Result<(), Error> {
        match self {
            Self::Public => Ok(()),
            Self::Private => Err(Error::PrivateAddress),
            Self::NoSuchHost => Err(Error::UnknownHost),
            Self::Unknown => Err(Error::ProxyAddress),
        }
    }
}

/// 一家对一种记录的回答。
enum Answer {
    Addrs(Vec<IpAddr>),
    NoSuchHost,
}

enum Slot {
    /// 有人在查。
    Busy,
    Done(Verdict, Instant),
}

/// 主机名，和是不是模拟服务查的（模拟的结论不能拿去放行真的连接）。
type Key = (bool, String);

static SLOTS: LazyLock<Mutex<HashMap<Key, Slot>>> = LazyLock::new(Mutex::default);
static CHANGED: Condvar = Condvar::new();

fn slots() -> MutexGuard<'static, HashMap<Key, Slot>> {
    SLOTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// 系统给的是不是代理的假地址：全部落在 198.18.0.0/15。
pub(crate) fn all_fake(addrs: &[IpAddr]) -> bool {
    !addrs.is_empty()
        && addrs.iter().all(|ip| match ip {
            IpAddr::V4(ip) => ip.octets()[0] == 198 && matches!(ip.octets()[1], 18 | 19),
            IpAddr::V6(_) => false,
        })
}

/// 这个域名的真实地址是不是全在公网。是内网交 [`Error::PrivateAddress`]，没有这个域名交 [`Error::UnknownHost`]，
/// 查不到交 [`Error::ProxyAddress`]。
pub(crate) fn verify(host: &str, transport: &dyn Transport, cancel: &Cancel) -> Result<(), Error> {
    let key = (transport.simulated(), host.to_ascii_lowercase());
    let mut map = slots();
    loop {
        cancel.check().map_err(|_| Error::Cancelled)?;
        match map.get(&key) {
            Some(Slot::Done(verdict, until)) if Instant::now() < *until => {
                return verdict.result();
            }
            // 隔一会儿醒一次看取消
            Some(Slot::Busy) => {
                map = CHANGED
                    .wait_timeout(map, Duration::from_millis(50))
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
            _ => break,
        }
    }
    make_room(&mut map);
    map.insert(key.clone(), Slot::Busy);
    drop(map);
    let turn = Turn { key, done: false };
    let verdict = ask_all(&turn.key.1, transport, cancel)?;
    turn.done(verdict);
    verdict.result()
}

/// 满了先丢过期的，还满就丢最早过期的；在查的不动。
fn make_room(map: &mut HashMap<Key, Slot>) {
    if map.len() < MAX_HOSTS {
        return;
    }
    let now = Instant::now();
    map.retain(|_, slot| !matches!(slot, Slot::Done(_, until) if *until <= now));
    while map.len() >= MAX_HOSTS {
        let oldest = map
            .iter()
            .filter_map(|(key, slot)| match slot {
                Slot::Done(_, until) => Some((*until, key)),
                Slot::Busy => None,
            })
            .min_by_key(|(until, _)| *until)
            .map(|(_, key)| key.clone());
        match oldest {
            Some(key) => map.remove(&key),
            None => break,
        };
    }
}

/// 轮到自己查的那一格：没查完就走（取消、panic）时让出来，等着的接着查。
struct Turn {
    key: Key,
    /// 结论已经放进去了：那一格不再归自己管。
    done: bool,
}

impl Turn {
    fn done(mut self, verdict: Verdict) {
        let keep = match verdict {
            Verdict::Unknown => KEEP_FAILED,
            _ => KEEP,
        };
        slots().insert(self.key.clone(), Slot::Done(verdict, Instant::now() + keep));
        self.done = true;
        CHANGED.notify_all();
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if !self.done {
            slots().remove(&self.key);
            CHANGED.notify_all();
        }
    }
}

/// 一家一家问，直到有一家答全。只有取消算错。
fn ask_all(host: &str, transport: &dyn Transport, cancel: &Cancel) -> Result<Verdict, Error> {
    let deadline = Instant::now() + TOTAL;
    for service in SERVICES {
        cancel.check().map_err(|_| Error::Cancelled)?;
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let answers = ask_both(service, host, left.min(EACH), transport, cancel);
        cancel.check().map_err(|_| Error::Cancelled)?;
        if let Some(verdict) = judge(answers) {
            return Ok(verdict);
        }
    }
    Ok(Verdict::Unknown)
}

/// A、AAAA 同时问一家。
fn ask_both(
    service: &str,
    host: &str,
    timeout: Duration,
    transport: &dyn Transport,
    cancel: &Cancel,
) -> [Option<Answer>; 2] {
    std::thread::scope(|scope| {
        TYPES
            .map(|kind| {
                std::thread::Builder::new()
                    .name("engine-web-doh".into())
                    .stack_size(STACK)
                    .spawn_scoped(scope, move || {
                        ask(service, host, kind, timeout, transport, cancel)
                    })
                    .ok()
            })
            .map(|t| t.and_then(|t| t.join().ok()).flatten())
    })
}

/// 两种记录的回答合起来怎么看；说不准（有一种没答、一个地址都没有）是 `None`，换下一家。
fn judge(answers: [Option<Answer>; 2]) -> Option<Verdict> {
    let addrs = || {
        answers
            .iter()
            .flatten()
            .filter_map(|a| match a {
                Answer::Addrs(ips) => Some(ips),
                Answer::NoSuchHost => None,
            })
            .flatten()
    };
    if addrs().any(|ip| !is_public(*ip)) {
        return Some(Verdict::Private);
    }
    if answers.iter().any(Option::is_none) {
        return None;
    }
    // 有的域名服务器对没有的记录类型也回 NXDOMAIN：另一种查到了地址就照地址算
    if addrs().next().is_some() {
        return Some(Verdict::Public);
    }
    answers
        .iter()
        .any(|a| matches!(a, Some(Answer::NoSuchHost)))
        .then_some(Verdict::NoSuchHost)
}

/// 查询的网址。
pub(crate) fn query_url(service: &str, host: &str, kind: u16) -> String {
    let mut url = Url::parse(service).expect("写死的网址");
    url.query_pairs_mut()
        .append_pair("name", host)
        .append_pair("type", &kind.to_string());
    url.into()
}

/// 问一家一种记录。连不上、回复不对都是 `None`。
fn ask(
    service: &str,
    host: &str,
    kind: u16,
    timeout: Duration,
    transport: &dyn Transport,
    cancel: &Cancel,
) -> Option<Answer> {
    let url = query_url(service, host, kind);
    let ip: IpAddr = Url::parse(&url).ok()?.host_str()?.parse().ok()?;
    let mut req = Request::get(url).header("Accept", "application/dns-json");
    req.pinned = vec![SocketAddr::new(ip, 443)];
    req.timeout = timeout;
    req.connect_timeout = timeout;
    req.max_bytes = MAX_REPLY;
    let reply = transport.send(&req, cancel).ok()?;
    (reply.status == 200 && !reply.truncated)
        .then(|| parse(&reply.body))
        .flatten()
}

#[derive(Deserialize)]
struct Reply {
    #[serde(rename = "Status")]
    status: u16,
    #[serde(rename = "TC", default)]
    cut: bool,
    #[serde(rename = "Answer", default)]
    answer: Option<Vec<Record>>,
}

#[derive(Deserialize)]
struct Record {
    #[serde(rename = "type")]
    kind: u16,
    #[serde(default)]
    data: String,
}

/// 读回复：`Status` 是 DNS 的回复码（0 正常，3 没有这个域名），别的都当没答。CNAME 这类不是地址的记录跳过。
fn parse(body: &[u8]) -> Option<Answer> {
    let reply: Reply = serde_json::from_slice(body).ok()?;
    match reply.status {
        _ if reply.cut => None,
        0 => reply
            .answer
            .unwrap_or_default()
            .iter()
            .filter(|r| TYPES.contains(&r.kind))
            .map(|r| r.data.trim().parse().ok())
            .collect::<Option<_>>()
            .map(Answer::Addrs),
        3 => Some(Answer::NoSuchHost),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ips(list: &[&str]) -> Vec<IpAddr> {
        list.iter().map(|ip| ip.parse().unwrap()).collect()
    }

    #[test]
    fn only_the_fake_range_counts_as_fake() {
        assert!(all_fake(&ips(&["198.18.0.7"])));
        assert!(all_fake(&ips(&["198.18.0.7", "198.19.255.254"])));
        for other in [
            &[][..],
            &["198.17.255.255"],
            &["198.20.0.1"],
            &["198.18.0.7", "10.0.0.5"],
            &["198.18.0.7", "93.184.216.34"],
            &["198.18.0.7", "fd00::1"],
            &["::ffff:198.18.0.7"],
        ] {
            assert!(!all_fake(&ips(other)), "{other:?}");
        }
    }

    #[test]
    fn replies_are_read_or_rejected() {
        let read = |s: &str| match parse(s.as_bytes()) {
            Some(Answer::Addrs(a)) => Ok(a),
            Some(Answer::NoSuchHost) => Err("没有这个域名"),
            None => Err("没答"),
        };
        // 阿里的 Question 是一个对象，Cloudflare 的是数组；前面夹着 CNAME
        assert_eq!(
            read(
                r#"{"Status":0,"TC":false,"Question":{"name":"a.example.","type":1},"Answer":[{"name":"a.example.","TTL":1,"type":5,"data":"b.example."},{"name":"b.example.","TTL":1,"type":1,"data":"93.184.216.34"}]}"#
            ),
            Ok(ips(&["93.184.216.34"]))
        );
        assert_eq!(
            read(r#"{"Status":0,"Question":[{"name":"a.example","type":28}]}"#),
            Ok(vec![])
        );
        assert_eq!(read(r#"{"Status":0,"Answer":null}"#), Ok(vec![]));
        assert_eq!(read(r#"{"Status":3}"#), Err("没有这个域名"));
        assert_eq!(read(r#"{"Status":3,"Answer":null}"#), Err("没有这个域名"));
        for bad in [
            r#"{"Status":2}"#,
            r#"{"Status":0,"TC":true,"Answer":[{"type":1,"data":"93.184.216.34"}]}"#,
            r#"{"Status":0,"Answer":[{"type":1,"data":"nope"}]}"#,
            "<html>",
            "",
        ] {
            assert_eq!(read(bad), Err("没答"), "{bad}");
        }
    }

    #[test]
    fn both_record_types_decide_together() {
        let a = |list: &[&str]| Some(Answer::Addrs(ips(list)));
        let none = || Some(Answer::NoSuchHost);
        let public = "93.184.216.34";
        assert_eq!(judge([a(&[public]), a(&[])]), Some(Verdict::Public));
        assert_eq!(judge([a(&[public]), none()]), Some(Verdict::Public));
        assert_eq!(judge([none(), none()]), Some(Verdict::NoSuchHost));
        assert_eq!(judge([a(&[]), a(&[])]), None, "没有地址");
        assert_eq!(judge([a(&[public]), None]), None, "有一种没答");
        assert_eq!(
            judge([a(&["10.0.0.5"]), None]),
            Some(Verdict::Private),
            "一个内网就够拒了"
        );
        assert_eq!(
            judge([a(&[public]), a(&["fd00::1"])]),
            Some(Verdict::Private)
        );
        assert_eq!(
            judge([a(&[public]), a(&["::ffff:10.0.0.1"])]),
            Some(Verdict::Private)
        );
    }

    #[test]
    fn the_last_service_gets_its_turn_even_when_the_others_time_out() {
        assert!(EACH * SERVICES.len() as u32 <= TOTAL);
    }

    #[test]
    fn names_are_escaped_in_the_query() {
        assert_eq!(
            query_url(SERVICES[0], "www.example.com", 28),
            "https://223.5.5.5/resolve?name=www.example.com&type=28"
        );
        assert!(query_url(SERVICES[1], "a&type=1#", 1).ends_with("?name=a%26type%3D1%23&type=1"));
    }

    #[test]
    fn the_cache_stays_within_its_limit_and_keeps_running_lookups() {
        let now = Instant::now();
        let key = |n: usize| (true, format!("h{n}"));
        let mut map: HashMap<Key, Slot> = (1..MAX_HOSTS)
            .map(|n| {
                let until = now + Duration::from_secs(60 + n as u64);
                (key(n), Slot::Done(Verdict::Public, until))
            })
            .collect();
        map.insert(key(0), Slot::Busy);
        make_room(&mut map);
        assert_eq!(map.len(), MAX_HOSTS - 1);
        assert!(!map.contains_key(&key(1)), "最早过期的先走");
        assert!(map.contains_key(&key(0)) && map.contains_key(&key(2)));
    }

    /// 真问一次四家（只查 example.com）：`cargo test -p engine-web -- --ignored live_doh`。
    #[test]
    #[ignore = "要联网"]
    fn live_doh_services_answer() {
        for service in SERVICES {
            let answers = ask_both(
                service,
                "example.com",
                Duration::from_secs(5),
                &crate::Ureq,
                &Cancel::new(),
            );
            assert_eq!(judge(answers), Some(Verdict::Public), "{service}");
        }
        // 小栈的线程（渲染的代理）里也能走完
        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(|| verify("example.com", &crate::Ureq, &Cancel::new()))
            .unwrap()
            .join()
            .unwrap()
            .unwrap();
    }
}
