//! 缓存（`docs/design.md` §8，为什么见 `docs/decisions.md`「缓存」）：App 持有的 [`PageCache`]，按网址存抓到的 2xx 回复。
//!
//! - App 建一份 `Arc<PageCache>` 放进 `FetchOptions::cache`；`fetch` 先查它，命中就不联网（不解析、不等 `HostPacer`）。
//! - 按网址（去掉 `#…`）存；跳转过的另用最后的网址存一份，指同一份字节。出错的不存。
//! - 过期的不用；满了先扔过期的，再扔最久没用的；比总上限还大的一页不存。
//! - 命中也照这次的规矩：当初放开内网抓的、跳到过别的网站的、比这次的大小上限大的，这次不放开就不用（去重抓）。
//! - 换了请求头（User-Agent、Cookie、Accept-Language……）各存各的，键里只有它们的摘要（[`Sender`]）；渲染只分 User-Agent。
//! - 存法两种：内存里的（`new`、`with_limits`，App 持有，Pith 用）；磁盘上的（`on_disk`、`shared`，
//!   几次调用、几个进程共用，`engine` 命令用，见 [`disk`]）。

mod disk;

use crate::robots::Source;
use crate::{FetchOptions, Fetched};
use std::collections::HashMap;
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use url::Url;

/// 网页缓存。几个抓取、几个线程共用一份（里面有锁）；磁盘上的另外几个进程共用。
pub struct PageCache {
    store: Store,
}

enum Store {
    Memory(Memory),
    Disk(disk::Disk),
}

/// 内存里的。
struct Memory {
    ttl: Duration,
    max_pages: usize,
    max_bytes: u64,
    /// 存不存网页（工具包没拿到 App 的缓存时，自己建一份只存 robots.txt 的，这一次调用里用）。
    pages: bool,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    /// 网址 → 哪一格。
    keys: HashMap<String, u64>,
    slots: HashMap<u64, Slot>,
    next: u64,
    bytes: u64,
    /// 用的先后（扔最久没用的）。
    clock: u64,
    /// 各网站的 robots.txt：网站（`https://host:port`）→ 规矩、存进来的时候、能存多久。
    robots: HashMap<String, (Source, Instant, Duration)>,
}

struct Slot {
    /// 抓到的原样（`cached_at` 是空的）。
    fetched: Fetched,
    at: SystemTime,
    born: Instant,
    used: u64,
    /// 指这一格的网址。
    keys: Vec<String>,
    /// 抓的时候查过内网（没放开 `allow_private`）。
    checked: bool,
    /// 跳转里跳到过别的网站（放开 `follow_other_sites` 抓的）。
    left_site: bool,
    /// 抓的时候的大小上限（`truncated` 时，这次上限更大就重抓）。
    limit: u64,
}

/// 这次抓取的规矩：缓存里的要合得上才用。
pub(crate) struct Want {
    pub allow_private: bool,
    pub follow_other_sites: bool,
    pub max_bytes: u64,
    /// 要的是哪一格（网页、Markdown 版、渲染过的，分开存）。
    pub variant: Variant,
    pub sender: Sender,
}

/// 存进去的那一次抓取是怎么抓的。
pub(crate) struct How {
    pub checked: bool,
    pub left_site: bool,
    pub limit: u64,
    pub variant: Variant,
    pub sender: Sender,
}

/// 用哪一套请求头抓的：默认的那套是 `None`，别的是 User-Agent 和各请求头的摘要（值不留）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Sender(Option<u64>);

impl Sender {
    pub(crate) fn rendered(agent: &str) -> Self {
        let mut hash = DefaultHasher::new();
        agent.hash(&mut hash);
        Self(Some(hash.finish()))
    }

    pub(crate) fn of(opts: &FetchOptions) -> Self {
        if opts.headers.is_empty() && opts.user_agent == FetchOptions::default().user_agent {
            return Self(None);
        }
        // 固定的种子：几个进程算出来一样
        let mut hash = DefaultHasher::new();
        opts.user_agent.hash(&mut hash);
        for (name, value) in &opts.headers {
            name.to_ascii_lowercase().hash(&mut hash);
            value.as_str().hash(&mut hash);
        }
        Self(Some(hash.finish()))
    }
}

/// 同一个网址分开存的几格。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Variant {
    /// 网页原件（默认）。
    Page,
    /// 要 Markdown 版时网站回的。
    Markdown,
    /// 渲染后的 HTML。
    Rendered,
}

impl Variant {
    pub(crate) fn of(markdown: bool) -> Self {
        if markdown { Self::Markdown } else { Self::Page }
    }
}

impl PageCache {
    /// 默认存 15 分钟。
    pub const TTL: Duration = Duration::from_secs(15 * 60);
    /// 默认最多存 200 页。
    pub const PAGES: usize = 200;
    /// 默认最多存 64 MB。
    pub const BYTES: u64 = 64 * 1024 * 1024;

    /// 内存里的，默认的时长和上限（15 分钟、200 页、64 MB）。
    pub fn new() -> Self {
        Self::with_limits(Self::TTL, Self::PAGES, Self::BYTES)
    }

    /// 内存里的，App 定时长、最多几页、最多多少字节。
    pub fn with_limits(ttl: Duration, max_pages: usize, max_bytes: u64) -> Self {
        Self {
            store: Store::Memory(Memory {
                ttl,
                max_pages: max_pages.max(1),
                max_bytes,
                pages: true,
                inner: Mutex::new(Inner::default()),
            }),
        }
    }

    /// 存在磁盘目录 `dir` 里的：几次调用、几个进程共用；默认的时长和上限。
    pub fn on_disk(dir: impl Into<PathBuf>) -> Self {
        Self::on_disk_with_limits(dir, Self::TTL, Self::PAGES, Self::BYTES)
    }

    /// 存在磁盘目录 `dir` 里的，App 定时长、最多几页、最多多少字节。
    pub fn on_disk_with_limits(
        dir: impl Into<PathBuf>,
        ttl: Duration,
        max_pages: usize,
        max_bytes: u64,
    ) -> Self {
        Self {
            store: Store::Disk(disk::Disk::new(
                dir.into(),
                ttl,
                max_pages.max(1),
                max_bytes,
            )),
        }
    }

    /// 存在默认目录（[`crate::cache_dir`]）里的；找不到家目录交 `None`。
    pub fn shared() -> Option<Self> {
        crate::cache_dir().map(Self::on_disk)
    }

    /// 磁盘上的交回它的目录；内存里的交 `None`。
    pub fn on_disk_dir(&self) -> Option<&Path> {
        match &self.store {
            Store::Disk(d) => Some(d.dir()),
            Store::Memory(_) => None,
        }
    }

    /// 只存 robots.txt、不存网页的（工具包一次调用里用）。
    pub(crate) fn robots_only() -> Self {
        let mut cache = Self::new();
        if let Store::Memory(m) = &mut cache.store {
            m.pages = false;
        }
        cache
    }

    /// 存着的这个网站的 robots.txt（没过期的）。
    pub(crate) fn robots(&self, origin: &str) -> Option<Source> {
        match &self.store {
            Store::Memory(m) => m.robots(origin),
            Store::Disk(d) => d.robots(origin),
        }
    }

    /// 存这个网站的 robots.txt，存 `ttl` 久。
    pub(crate) fn put_robots(&self, origin: &str, robots: &Source, ttl: Duration) {
        match &self.store {
            Store::Memory(m) => m.put_robots(origin, robots, ttl),
            Store::Disk(d) => d.put_robots(origin, robots, ttl),
        }
    }

    /// 存着的页数（含还没清掉的过期的）。
    pub fn len(&self) -> usize {
        match &self.store {
            Store::Memory(m) => m.len(),
            Store::Disk(d) => d.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 全部扔掉（App 换了 Cookie、登录前后）。磁盘上的连 robots.txt 一起清，站点间隔不清。
    pub fn clear(&self) {
        match &self.store {
            Store::Memory(m) => m.clear(),
            Store::Disk(d) => d.clear(),
        }
    }

    /// 扔掉这个网址那一页（连同指它的别的网址，和它的 Markdown 版、渲染过的、别的请求头抓的）。
    pub fn forget(&self, url: &str) {
        let Some(key) = key_of_str(url) else {
            return;
        };
        match &self.store {
            Store::Memory(m) => m.forget(&key),
            Store::Disk(d) => d.forget(&key),
        }
    }

    /// 查这个网址：没过期、合得上这次的规矩才交回（`cached_at` 填上取的时间）。
    pub(crate) fn get(&self, url: &Url, want: &Want) -> Option<Fetched> {
        let plain = key_of(url);
        let key = slot_key(&plain, want.variant, want.sender);
        let mut hit = match &self.store {
            Store::Memory(m) => m.get(&key, want)?,
            Store::Disk(d) => d.get(&key, want)?,
        };
        // 直接问的是最后的网址：没有跳转
        if key_of_str(&hit.url).as_deref() == Some(plain.as_str()) {
            hit.redirects.clear();
        }
        Some(hit)
    }

    /// 存一次抓到的（换掉这几个网址原来的）。`requested` 是一开始要的网址。
    pub(crate) fn put(&self, requested: &Url, fetched: &Fetched, how: How) {
        let mut keys = vec![slot_key(&key_of(requested), how.variant, how.sender)];
        if let Some(last) = key_of_str(&fetched.url)
            .map(|k| slot_key(&k, how.variant, how.sender))
            .filter(|k| !keys.contains(k))
        {
            keys.push(last);
        }
        match &self.store {
            Store::Memory(m) => m.put(keys, fetched, how),
            Store::Disk(d) => d.put(keys, fetched, how),
        }
    }
}

/// 合不合得上这次的规矩（两种存法共用）。
fn fits(
    want: &Want,
    checked: bool,
    left_site: bool,
    len: u64,
    truncated: bool,
    limit: u64,
) -> bool {
    !((!want.allow_private && !checked)
        || (!want.follow_other_sites && left_site)
        || len > want.max_bytes
        || (truncated && want.max_bytes > limit))
}

impl Memory {
    fn robots(&self, origin: &str) -> Option<Source> {
        let mut inner = self.lock();
        match inner.robots.get(origin) {
            Some((r, born, ttl)) if born.elapsed() < *ttl => Some(r.clone()),
            Some(_) => {
                inner.robots.remove(origin);
                None
            }
            None => None,
        }
    }

    /// 最多存 1000 个网站，满了扔最早存的。
    fn put_robots(&self, origin: &str, robots: &Source, ttl: Duration) {
        let mut inner = self.lock();
        if inner.robots.len() >= 1000
            && !inner.robots.contains_key(origin)
            && let Some(oldest) = inner
                .robots
                .iter()
                .min_by_key(|(_, (_, born, _))| *born)
                .map(|(k, _)| k.clone())
        {
            inner.robots.remove(&oldest);
        }
        inner
            .robots
            .insert(origin.to_string(), (robots.clone(), Instant::now(), ttl));
    }

    fn len(&self) -> usize {
        self.lock().slots.len()
    }

    fn clear(&self) {
        *self.lock() = Inner::default();
    }

    fn forget(&self, key: &str) {
        let mut inner = self.lock();
        let ids: Vec<u64> = inner
            .keys
            .iter()
            .filter(|(k, _)| is_for(k, key))
            .map(|(_, id)| *id)
            .collect();
        for id in ids {
            inner.remove(id);
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn get(&self, key: &str, want: &Want) -> Option<Fetched> {
        if !self.pages {
            return None;
        }
        let mut inner = self.lock();
        let id = *inner.keys.get(key)?;
        let slot = inner.slots.get(&id)?;
        if slot.born.elapsed() >= self.ttl {
            inner.remove(id);
            return None;
        }
        let len = slot.fetched.bytes.len() as u64;
        if !fits(
            want,
            slot.checked,
            slot.left_site,
            len,
            slot.fetched.truncated,
            slot.limit,
        ) {
            return None;
        }
        inner.clock += 1;
        let clock = inner.clock;
        let slot = inner.slots.get_mut(&id)?;
        slot.used = clock;
        let mut hit = slot.fetched.clone();
        hit.cached_at = Some(slot.at);
        Some(hit)
    }

    fn put(&self, keys: Vec<String>, fetched: &Fetched, how: How) {
        if !self.pages {
            return;
        }
        let mut inner = self.lock();
        for k in &keys {
            if let Some(id) = inner.keys.get(k).copied() {
                inner.remove(id);
            }
        }
        let size = fetched.bytes.len() as u64;
        if size > self.max_bytes {
            return;
        }
        let ttl = self.ttl;
        let expired: Vec<u64> = inner
            .slots
            .iter()
            .filter(|(_, s)| s.born.elapsed() >= ttl)
            .map(|(id, _)| *id)
            .collect();
        for id in expired {
            inner.remove(id);
        }
        while inner.slots.len() >= self.max_pages || inner.bytes + size > self.max_bytes {
            let Some(oldest) = inner
                .slots
                .iter()
                .min_by_key(|(_, s)| s.used)
                .map(|(id, _)| *id)
            else {
                break;
            };
            inner.remove(oldest);
        }
        inner.next += 1;
        inner.clock += 1;
        let (id, clock) = (inner.next, inner.clock);
        let mut stored = fetched.clone();
        stored.cached_at = None;
        for k in &keys {
            inner.keys.insert(k.clone(), id);
        }
        inner.bytes += size;
        inner.slots.insert(
            id,
            Slot {
                fetched: stored,
                at: SystemTime::now(),
                born: Instant::now(),
                used: clock,
                keys,
                checked: how.checked,
                left_site: how.left_site,
                limit: how.limit,
            },
        );
    }
}

impl Default for PageCache {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for PageCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut d = f.debug_struct("PageCache");
        match &self.store {
            Store::Memory(m) => d
                .field("ttl", &m.ttl)
                .field("max_pages", &m.max_pages)
                .field("max_bytes", &m.max_bytes),
            Store::Disk(disk) => d.field("dir", &disk.dir()),
        };
        d.field("pages", &self.len()).finish()
    }
}

impl Inner {
    fn remove(&mut self, id: u64) {
        if let Some(slot) = self.slots.remove(&id) {
            self.bytes -= slot.fetched.bytes.len() as u64;
            for k in slot.keys {
                if self.keys.get(&k) == Some(&id) {
                    self.keys.remove(&k);
                }
            }
        }
    }
}

/// 缓存的键：去掉 `#…` 的网址。
fn key_of(url: &Url) -> String {
    let mut u = url.clone();
    u.set_fragment(None);
    u.into()
}

/// 哪一格：Markdown 版、渲染过的、别的请求头抓的另存，键前面加「markdown 」「rendered 」「摘要 」（网址里不会有空格）。
fn slot_key(key: &str, variant: Variant, sender: Sender) -> String {
    let kind = match variant {
        Variant::Page => "",
        Variant::Markdown => "markdown ",
        Variant::Rendered => "rendered ",
    };
    match sender.0 {
        None => format!("{kind}{key}"),
        Some(id) => format!("{kind}{id:016x} {key}"),
    }
}

/// 这一格存的是不是这个网址（不管哪一种、哪套请求头）。
fn is_for(slot: &str, key: &str) -> bool {
    slot.strip_suffix(key)
        .is_some_and(|kind| kind.is_empty() || kind.ends_with(' '))
}

fn key_of_str(url: &str) -> Option<String> {
    Url::parse(url.trim()).ok().map(|u| key_of(&u))
}

/// 多久以前，给人看的：「刚才（不到 1 分钟前）」「3 分钟前」「1 小时 5 分钟前」。
pub(crate) fn ago(at: SystemTime) -> String {
    let secs = SystemTime::now()
        .duration_since(at)
        .unwrap_or_default()
        .as_secs();
    match secs / 60 {
        0 => "刚才（不到 1 分钟前）".to_string(),
        m if m < 60 => format!("{m} 分钟前"),
        m if m % 60 == 0 => format!("{} 小时前", m / 60),
        m => format!("{} 小时 {} 分钟前", m / 60, m % 60),
    }
}

/// RFC 3339 的 UTC 时间，到秒（`2026-11-29T08:30:05Z`）。
pub(crate) fn rfc3339(at: SystemTime) -> String {
    let secs = at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // Howard Hinnant 的 civil_from_days
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(url: &str, body: &str) -> Fetched {
        Fetched {
            url: url.into(),
            status: 200,
            content_type: Some("text/html".into()),
            bytes: body.as_bytes().to_vec(),
            truncated: false,
            redirects: Vec::new(),
            cached_at: None,
        }
    }

    fn how() -> How {
        How {
            checked: true,
            left_site: false,
            limit: 1 << 20,
            variant: Variant::Page,
            sender: Sender(None),
        }
    }

    const WANT: Want = Want {
        allow_private: false,
        follow_other_sites: false,
        max_bytes: 1 << 20,
        variant: Variant::Page,
        sender: Sender(None),
    };

    #[test]
    fn markdown_versions_and_robots_are_kept_apart() {
        let cache = PageCache::new();
        let url = u("https://docs.example.org/a");
        cache.put(
            &url,
            &page("https://docs.example.org/a", "<p>html</p>"),
            how(),
        );
        let md = How {
            variant: Variant::Markdown,
            ..how()
        };
        cache.put(&url, &page("https://docs.example.org/a", "# md"), md);
        assert_eq!(cache.get(&url, &WANT).unwrap().bytes, b"<p>html</p>");
        let want_md = Want {
            variant: Variant::Markdown,
            ..WANT
        };
        assert_eq!(cache.get(&url, &want_md).unwrap().bytes, b"# md");
        let rendered = How {
            variant: Variant::Rendered,
            ..how()
        };
        cache.put(
            &url,
            &page("https://docs.example.org/a", "<p>rendered</p>"),
            rendered,
        );
        let want_rendered = Want {
            variant: Variant::Rendered,
            ..WANT
        };
        assert_eq!(
            cache.get(&url, &want_rendered).unwrap().bytes,
            b"<p>rendered</p>"
        );
        assert_eq!(cache.get(&url, &WANT).unwrap().bytes, b"<p>html</p>");
        cache.forget("https://docs.example.org/a");
        assert!(
            cache.get(&url, &want_md).is_none() && cache.get(&url, &want_rendered).is_none(),
            "forget 连 Markdown 版、渲染过的一起扔"
        );
        cache.put_robots(
            "https://docs.example.org",
            &Source::AllowAll,
            Duration::from_secs(60),
        );
        assert_eq!(
            cache.robots("https://docs.example.org"),
            Some(Source::AllowAll)
        );
        cache.put_robots("https://x.example", &Source::AllowAll, Duration::ZERO);
        assert_eq!(cache.robots("https://x.example"), None, "过期的不用");
        assert_eq!(cache.len(), 0, "robots.txt 不算页数");
        let only = PageCache::robots_only();
        only.put(&url, &page("https://docs.example.org/a", "x"), how());
        assert!(
            only.get(&url, &WANT).is_none(),
            "只存 robots.txt 的不存网页"
        );
    }

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn hits_carry_the_time_and_ignore_fragments() {
        let cache = PageCache::new();
        let a = u("https://x.example/a");
        assert!(cache.get(&a, &WANT).is_none());
        cache.put(&a, &page("https://x.example/a", "甲"), how());
        let hit = cache.get(&u("https://x.example/a#part-2"), &WANT).unwrap();
        assert_eq!(hit.bytes, "甲".as_bytes());
        assert!(hit.cached_at.is_some());
        assert_eq!(cache.len(), 1);
        cache.forget("https://x.example/a");
        assert!(cache.is_empty());
    }

    #[test]
    fn redirected_pages_are_stored_under_both_urls() {
        let cache = PageCache::new();
        let mut got = page("https://x.example/new", "新");
        got.redirects = vec!["https://x.example/old".into()];
        cache.put(&u("https://x.example/old"), &got, how());
        assert_eq!(cache.len(), 1, "两个网址指同一份");
        let old = cache.get(&u("https://x.example/old"), &WANT).unwrap();
        assert_eq!(old.redirects, ["https://x.example/old"]);
        let new = cache.get(&u("https://x.example/new"), &WANT).unwrap();
        assert!(new.redirects.is_empty());
        // 重抓旧网址换掉整份
        cache.put(
            &u("https://x.example/new"),
            &page("https://x.example/new", "又新"),
            how(),
        );
        assert_eq!(cache.len(), 1);
        assert!(cache.get(&u("https://x.example/old"), &WANT).is_none());
    }

    #[test]
    fn expired_and_rule_breaking_entries_are_not_used() {
        let cache = PageCache::with_limits(Duration::from_millis(40), 10, 1 << 20);
        let a = u("https://x.example/a");
        cache.put(&a, &page("https://x.example/a", "甲"), how());
        std::thread::sleep(Duration::from_millis(60));
        assert!(cache.get(&a, &WANT).is_none(), "过期");
        assert!(cache.is_empty());

        let cache = PageCache::new();
        cache.put(
            &a,
            &page("https://x.example/a", "甲"),
            How {
                checked: false,
                ..how()
            },
        );
        assert!(cache.get(&a, &WANT).is_none(), "当初放开内网抓的");
        assert!(
            cache
                .get(
                    &a,
                    &Want {
                        allow_private: true,
                        ..WANT
                    }
                )
                .is_some()
        );

        cache.put(
            &a,
            &page("https://y.example/b", "乙"),
            How {
                left_site: true,
                ..how()
            },
        );
        assert!(cache.get(&a, &WANT).is_none(), "当初跳到了别的网站");
        assert!(
            cache
                .get(
                    &a,
                    &Want {
                        follow_other_sites: true,
                        ..WANT
                    }
                )
                .is_some()
        );

        cache.put(&a, &page("https://x.example/a", "甲乙丙"), how());
        assert!(
            cache
                .get(
                    &a,
                    &Want {
                        max_bytes: 3,
                        ..WANT
                    }
                )
                .is_none(),
            "比这次的上限大"
        );

        let mut cut = page("https://x.example/a", "甲");
        cut.truncated = true;
        cache.put(&a, &cut, How { limit: 3, ..how() });
        assert!(
            cache
                .get(
                    &a,
                    &Want {
                        max_bytes: 3,
                        ..WANT
                    }
                )
                .is_some()
        );
        assert!(cache.get(&a, &WANT).is_none(), "当初截断了，这次上限更大");
    }

    #[test]
    fn full_caches_drop_the_least_recently_used() {
        let cache = PageCache::with_limits(PageCache::TTL, 2, 10);
        let (a, b, c) = (
            u("https://x.example/a"),
            u("https://x.example/b"),
            u("https://x.example/c"),
        );
        cache.put(&a, &page(a.as_str(), "aaa"), how());
        cache.put(&b, &page(b.as_str(), "bbb"), how());
        cache.get(&a, &WANT).unwrap();
        cache.put(&c, &page(c.as_str(), "ccc"), how());
        assert!(cache.get(&b, &WANT).is_none(), "b 最久没用");
        assert!(cache.get(&a, &WANT).is_some() && cache.get(&c, &WANT).is_some());
        // 页数和字节都满了：再放 6 个字节扔掉最久没用的 a（c 刚用过）
        cache.get(&c, &WANT).unwrap();
        cache.put(&b, &page(b.as_str(), "bbbbbb"), how());
        assert_eq!(cache.len(), 2);
        assert!(cache.get(&a, &WANT).is_none() && cache.get(&b, &WANT).is_some());
        // 比总上限还大的不存
        cache.put(&a, &page(a.as_str(), "aaaaaaaaaaaa"), how());
        assert!(cache.get(&a, &WANT).is_none());
    }

    #[test]
    fn times_read_like_people_write_them() {
        assert_eq!(rfc3339(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        assert_eq!(
            rfc3339(UNIX_EPOCH + Duration::from_secs(1_795_948_205)),
            "2026-11-29T10:30:05Z"
        );
        assert_eq!(
            rfc3339(UNIX_EPOCH + Duration::from_secs(951_782_400)),
            "2000-02-29T00:00:00Z"
        );
        let now = SystemTime::now();
        assert_eq!(ago(now), "刚才（不到 1 分钟前）");
        assert_eq!(ago(now - Duration::from_secs(185)), "3 分钟前");
        assert_eq!(ago(now - Duration::from_secs(3900)), "1 小时 5 分钟前");
        assert_eq!(ago(now - Duration::from_secs(7200)), "2 小时前");
    }
}
