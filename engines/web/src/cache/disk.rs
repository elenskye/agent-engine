//! 磁盘上的缓存（`docs/design.md` §8，为什么见 `docs/decisions.md`「缓存」）：几次调用、几个进程共用。
//!
//! ```text
//! <目录>/
//! ├── lock                 锁（store::Dir）
//! ├── pages.json           页的索引：键 → 编号，编号 → 网址、状态、类型、取的时间……
//! ├── pages/<编号>         每页的字节
//! └── robots/<网站>.json   robots.txt（原文或「全都允许」「暂时取不到」）、取的时间、能存多久
//! ```
//!
//! - 读拿共享锁、不改索引；写拿独占锁。正文在锁外先写成临时文件，锁里改名。
//! - 满了按存进来的先后扔（内存版按最久没用）：读不改索引，几个进程读不互相挡。
//! - 拿不到锁、读不懂、写不进：当没有缓存，不报错；索引读不懂的在下一次写时清掉重建。

use super::{How, Want, fits, is_for};
use crate::Fetched;
use crate::robots::Source;
use crate::store::{Dir, Guard, now_ms};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 索引格式的版本；对不上就清掉重建。
const VERSION: u32 = 2;
const INDEX: &str = "pages.json";
/// robots.txt 最多存几个网站、合计多少字节。
const ROBOTS_SITES: usize = 1000;
const ROBOTS_BYTES: u64 = 8 * 1024 * 1024;

pub(super) struct Disk {
    dir: Dir,
    ttl: Duration,
    max_pages: usize,
    max_bytes: u64,
}

#[derive(Serialize, Deserialize)]
struct Index {
    version: u32,
    /// 上一个发出去的编号（不重用）。
    next: u64,
    keys: BTreeMap<String, u64>,
    pages: BTreeMap<u64, Entry>,
}

impl Index {
    fn new() -> Self {
        Self {
            version: VERSION,
            next: 0,
            keys: BTreeMap::new(),
            pages: BTreeMap::new(),
        }
    }

    /// 扔掉一页（连同指它的键），编号记进 `gone`（锁里删文件）。
    fn remove(&mut self, id: u64, gone: &mut Vec<u64>) {
        if self.pages.remove(&id).is_some() {
            gone.push(id);
        }
        self.keys.retain(|_, v| *v != id);
    }

    fn bytes(&self) -> u64 {
        self.pages.values().map(|e| e.size).sum()
    }
}

#[derive(Serialize, Deserialize)]
struct Entry {
    url: String,
    status: u16,
    content_type: Option<String>,
    truncated: bool,
    redirects: Vec<String>,
    /// 存进来的时候（Unix 毫秒）。
    at: u64,
    size: u64,
    checked: bool,
    left_site: bool,
    limit: u64,
}

#[derive(Serialize, Deserialize)]
struct RobotsFile {
    origin: String,
    at: u64,
    ttl_ms: u64,
    source: Source,
}

/// 读索引时的三种情况。
enum Read {
    Missing,
    Broken,
    Got(Index),
}

impl Disk {
    pub(super) fn new(dir: PathBuf, ttl: Duration, max_pages: usize, max_bytes: u64) -> Self {
        Self {
            dir: Dir::new(dir),
            ttl,
            max_pages,
            max_bytes,
        }
    }

    pub(super) fn dir(&self) -> &Path {
        &self.dir.path
    }

    fn lock(&self, shared: bool) -> Option<Guard> {
        self.dir.lock(shared, &|| false)
    }

    fn read_index(&self) -> Read {
        let Some(bytes) = self.dir.read(INDEX) else {
            return Read::Missing;
        };
        match serde_json::from_slice::<Index>(&bytes) {
            Ok(i) if i.version == VERSION => Read::Got(i),
            _ => Read::Broken,
        }
    }

    /// 独占锁里读：读不懂就清掉页（重建）。
    fn index_for_write(&self) -> Index {
        match self.read_index() {
            Read::Got(i) => i,
            Read::Missing => Index::new(),
            Read::Broken => {
                // 别的进程正在写的临时文件留着
                if let Ok(list) = fs::read_dir(self.dir.path.join("pages")) {
                    for e in list.flatten() {
                        if !e.file_name().to_string_lossy().ends_with(".tmp") {
                            let _ = fs::remove_file(e.path());
                        }
                    }
                }
                Index::new()
            }
        }
    }

    /// 独占锁里写回索引、删掉扔掉的页。
    fn save(&self, index: &Index, gone: &[u64]) {
        if let Ok(json) = serde_json::to_vec(index) {
            let _ = self.dir.replace(INDEX, &json);
        }
        for id in gone {
            let _ = fs::remove_file(self.dir.path.join(format!("pages/{id}")));
        }
    }

    fn expired(&self, at: u64, now: u64) -> bool {
        now < at || u128::from(now - at) >= self.ttl.as_millis()
    }

    pub(super) fn get(&self, key: &str, want: &Want) -> Option<Fetched> {
        let _guard = self.lock(true)?;
        let Read::Got(index) = self.read_index() else {
            return None;
        };
        let id = *index.keys.get(key)?;
        let e = index.pages.get(&id)?;
        if self.expired(e.at, now_ms())
            || !fits(want, e.checked, e.left_site, e.size, e.truncated, e.limit)
        {
            return None;
        }
        let bytes = self.dir.read(&format!("pages/{id}"))?;
        if bytes.len() as u64 != e.size {
            return None;
        }
        Some(Fetched {
            url: e.url.clone(),
            status: e.status,
            content_type: e.content_type.clone(),
            bytes,
            truncated: e.truncated,
            redirects: e.redirects.clone(),
            cached_at: Some(UNIX_EPOCH + Duration::from_millis(e.at)),
        })
    }

    pub(super) fn put(&self, keys: Vec<String>, fetched: &Fetched, how: How) {
        let size = fetched.bytes.len() as u64;
        // 比总上限还大的不存（只扔掉这几个网址原来的）
        let tmp = if size <= self.max_bytes {
            match self.dir.write_temp("pages", &fetched.bytes) {
                Ok(p) => Some(p),
                Err(_) => return,
            }
        } else {
            None
        };
        let Some(_guard) = self.lock(false) else {
            if let Some(p) = tmp {
                let _ = fs::remove_file(p);
            }
            return;
        };
        let mut index = self.index_for_write();
        let mut gone = Vec::new();
        for k in &keys {
            if let Some(id) = index.keys.get(k).copied() {
                index.remove(id, &mut gone);
            }
        }
        if let Some(tmp) = tmp {
            let now = now_ms();
            let expired: Vec<u64> = index
                .pages
                .iter()
                .filter(|(_, e)| self.expired(e.at, now))
                .map(|(id, _)| *id)
                .collect();
            for id in expired {
                index.remove(id, &mut gone);
            }
            while index.pages.len() >= self.max_pages || index.bytes() + size > self.max_bytes {
                let Some(oldest) = index
                    .pages
                    .iter()
                    .min_by_key(|(id, e)| (e.at, **id))
                    .map(|(id, _)| *id)
                else {
                    break;
                };
                index.remove(oldest, &mut gone);
            }
            index.next += 1;
            let id = index.next;
            if fs::rename(&tmp, self.dir.path.join(format!("pages/{id}"))).is_ok() {
                for k in &keys {
                    index.keys.insert(k.clone(), id);
                }
                index.pages.insert(
                    id,
                    Entry {
                        url: fetched.url.clone(),
                        status: fetched.status,
                        content_type: fetched.content_type.clone(),
                        truncated: fetched.truncated,
                        redirects: fetched.redirects.clone(),
                        at: now,
                        size,
                        checked: how.checked,
                        left_site: how.left_site,
                        limit: how.limit,
                    },
                );
            } else {
                let _ = fs::remove_file(&tmp);
            }
        }
        self.save(&index, &gone);
        self.dir.sweep_temps("pages");
    }

    pub(super) fn len(&self) -> usize {
        let Some(_guard) = self.lock(true) else {
            return 0;
        };
        match self.read_index() {
            Read::Got(i) => i.pages.len(),
            _ => 0,
        }
    }

    pub(super) fn clear(&self) {
        let Some(_guard) = self.lock(false) else {
            return;
        };
        let _ = fs::remove_dir_all(self.dir.path.join("pages"));
        let _ = fs::remove_dir_all(self.dir.path.join("robots"));
        let _ = fs::remove_file(self.dir.path.join(INDEX));
    }

    pub(super) fn forget(&self, key: &str) {
        let Some(_guard) = self.lock(false) else {
            return;
        };
        let mut index = self.index_for_write();
        let mut gone = Vec::new();
        let ids: Vec<u64> = index
            .keys
            .iter()
            .filter(|(k, _)| is_for(k, key))
            .map(|(_, id)| *id)
            .collect();
        for id in ids {
            index.remove(id, &mut gone);
        }
        self.save(&index, &gone);
    }

    pub(super) fn robots(&self, origin: &str) -> Option<Source> {
        let _guard = self.lock(true)?;
        let bytes = self.dir.read(&robots_file(origin))?;
        let file: RobotsFile = serde_json::from_slice(&bytes).ok()?;
        let now = now_ms();
        (file.origin == origin && now >= file.at && now - file.at < file.ttl_ms)
            .then_some(file.source)
    }

    pub(super) fn put_robots(&self, origin: &str, source: &Source, ttl: Duration) {
        let file = RobotsFile {
            origin: origin.to_string(),
            at: now_ms(),
            ttl_ms: ttl.as_millis() as u64,
            source: source.clone(),
        };
        let Ok(json) = serde_json::to_vec(&file) else {
            return;
        };
        let Ok(tmp) = self.dir.write_temp("robots", &json) else {
            return;
        };
        let Some(_guard) = self.lock(false) else {
            let _ = fs::remove_file(tmp);
            return;
        };
        if fs::rename(&tmp, self.dir.path.join(robots_file(origin))).is_err() {
            let _ = fs::remove_file(&tmp);
            return;
        }
        self.trim_robots();
        self.dir.sweep_temps("robots");
    }

    /// 超过 1000 个网站或合计 8 MB：按修改时间扔最早的。
    fn trim_robots(&self) {
        let Ok(list) = fs::read_dir(self.dir.path.join("robots")) else {
            return;
        };
        let mut files: Vec<(SystemTime, u64, PathBuf)> = list
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".json"))
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                Some((m.modified().ok()?, m.len(), e.path()))
            })
            .collect();
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        if files.len() <= ROBOTS_SITES && total <= ROBOTS_BYTES {
            return;
        }
        files.sort();
        let mut left = files.len();
        for (_, len, path) in files {
            if left <= ROBOTS_SITES && total <= ROBOTS_BYTES {
                break;
            }
            let _ = fs::remove_file(path);
            left -= 1;
            total -= len;
        }
    }
}

/// robots.txt 的文件名：网站里字母、数字、`.`、`-` 以外的都换成 `_`（文件里另存原样的网站）。
fn robots_file(origin: &str) -> String {
    let safe: String = origin
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("robots/{safe}.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn robots_files_are_named_safely() {
        assert_eq!(
            robots_file("https://docs.example.org"),
            "robots/https___docs.example.org.json"
        );
        assert_eq!(
            robots_file("http://example.com:8080"),
            "robots/http___example.com_8080.json"
        );
    }

    #[test]
    fn legacy_headers() {
        let dir = tempfile::tempdir().unwrap();
        let disk = Disk::new(dir.path().to_owned(), Duration::from_secs(60), 10, 1024);
        let mut old = Index::new();
        old.version = 1;
        std::fs::write(dir.path().join(INDEX), serde_json::to_vec(&old).unwrap()).unwrap();
        assert!(matches!(disk.read_index(), Read::Broken));
    }
}
