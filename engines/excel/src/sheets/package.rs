//! 包：按真解压的字节卡上限读部件、读关系、算「从哪儿能走到哪个部件」（删表时找它独有的部件）。

use crate::pkg::{Limited, is_too_large, owner_of, parse_rels};
pub(super) use crate::pkg::{Rel, dir_of, relative, rels_of};
use crate::{Error, Result};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

pub(super) type Zip<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

pub(super) struct Package<'a> {
    zip: RefCell<Zip<'a>>,
    /// 包里的名字，照原来的先后。
    pub names: Vec<String>,
    exact: HashSet<String>,
    lower: HashMap<String, String>,
    max: u64,
}

fn damaged() -> Error {
    Error::Damaged { part: "工作簿" }
}

fn too_large(max: u64) -> Error {
    Error::TooLarge {
        limit_mb: max / (1024 * 1024),
    }
}

impl<'a> Package<'a> {
    pub(super) fn open(data: &'a [u8], max: u64) -> Result<Package<'a>> {
        let zip = Zip::new(Cursor::new(data)).map_err(|_| damaged())?;
        let mut names = Vec::with_capacity(zip.len());
        for i in 0..zip.len() {
            let name = zip
                .name_for_index(i)
                .ok_or_else(damaged)?
                .map_err(|_| damaged())?;
            names.push(name.to_string());
        }
        let lower = names
            .iter()
            .map(|n| (n.to_lowercase(), n.clone()))
            .collect();
        let exact = names.iter().cloned().collect();
        Ok(Package {
            zip: RefCell::new(zip),
            names,
            exact,
            lower,
            max,
        })
    }

    /// 包里的实际名字：先精确，再不分大小写。
    pub(super) fn actual(&self, name: &str) -> Option<String> {
        let name = name.trim_start_matches('/');
        if self.exact.contains(name) {
            return Some(name.to_string());
        }
        self.lower.get(&name.to_lowercase()).cloned()
    }

    pub(super) fn has(&self, name: &str) -> bool {
        self.actual(name).is_some()
    }

    /// 解压一个部件的字节，按真解压的字节数卡上限；`stop` 给了就读到出现它为止。
    fn bytes_until(&self, name: &str, stop: Option<&[u8]>) -> Result<Option<Vec<u8>>> {
        let Some(name) = self.actual(name) else {
            return Ok(None);
        };
        let mut zip = self.zip.borrow_mut();
        let f = zip.by_name(&name).map_err(|_| damaged())?;
        let mut r = Limited {
            inner: f,
            left: self.max,
        };
        let map = |e: std::io::Error| {
            if is_too_large(&e) {
                too_large(self.max)
            } else {
                damaged()
            }
        };
        let mut out = Vec::new();
        match stop {
            None => {
                r.read_to_end(&mut out).map_err(map)?;
            }
            Some(stop) => {
                let mut buf = [0u8; 16 * 1024];
                loop {
                    let n = r.read(&mut buf).map_err(map)?;
                    if n == 0 {
                        break;
                    }
                    let from = out.len().saturating_sub(stop.len());
                    out.extend_from_slice(&buf[..n]);
                    if memchr::memmem::find(&out[from..], stop).is_some() {
                        break;
                    }
                }
            }
        }
        Ok(Some(out))
    }

    pub(super) fn read(&self, name: &str) -> Result<Option<String>> {
        match self.bytes_until(name, None)? {
            Some(b) => String::from_utf8(b).map(Some).map_err(|_| damaged()),
            None => Ok(None),
        }
    }

    /// 读到 `stop` 出现为止（看工作表开头的 `sheetView`，不解压整张表）。截断处可能在一个字的中间。
    pub(super) fn head(&self, name: &str, stop: &str) -> Result<Option<String>> {
        Ok(self
            .bytes_until(name, Some(stop.as_bytes()))?
            .map(|b| String::from_utf8_lossy(&b).into_owned()))
    }

    /// 一个部件的关系（`""` 是包的根）。
    pub(super) fn rels(&self, part: &str) -> Result<Vec<Rel>> {
        let xml = self.read(&rels_of(part))?.unwrap_or_default();
        Ok(self.parse_rels(&xml, dir_of(part)))
    }

    /// 解析关系，包里的目标换成包里的真名字（大小写不同也认）。
    fn parse_rels(&self, xml: &str, base: &str) -> Vec<Rel> {
        let mut rels = parse_rels(xml, base);
        for r in rels.iter_mut().filter(|r| !r.external) {
            if let Some(actual) = self.actual(&r.target) {
                r.target = actual;
            }
        }
        rels
    }

    /// 包里所有部件的关系：部件（根是 `""`）→ 它的关系。
    pub(super) fn graph(&self) -> Result<Graph> {
        let mut rels = HashMap::new();
        for name in &self.names {
            if let Some(owner) = owner_of(name) {
                let owner = if owner.is_empty() {
                    owner
                } else {
                    self.actual(&owner).unwrap_or(owner)
                };
                let xml = self.read(name)?.unwrap_or_default();
                rels.insert(owner.clone(), self.parse_rels(&xml, dir_of(&owner)));
            }
        }
        Ok(Graph { rels })
    }
}

pub(super) struct Graph {
    pub rels: HashMap<String, Vec<Rel>>,
}

impl Graph {
    /// 从 `from` 顺着关系能走到的部件（不含 `from` 自己，除非绕回来）。`skip(源, 关系)` 为真的边不走。
    pub(super) fn reach(
        &self,
        from: &[&str],
        skip: &dyn Fn(&str, &Rel) -> bool,
    ) -> HashSet<String> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut todo: Vec<String> = from.iter().map(|s| s.to_string()).collect();
        while let Some(part) = todo.pop() {
            for rel in self.rels.get(&part).into_iter().flatten() {
                if rel.external || skip(&part, rel) {
                    continue;
                }
                if seen.insert(rel.target.clone()) {
                    todo.push(rel.target.clone());
                }
            }
        }
        seen
    }

    /// 每个部件被哪种关系指着（第一种）：`chart`、`table`、`pivotCacheDefinition`…
    pub(super) fn kinds(&self) -> HashMap<String, String> {
        let mut out = HashMap::new();
        for rels in self.rels.values() {
            for rel in rels.iter().filter(|r| !r.external) {
                out.entry(rel.target.clone())
                    .or_insert_with(|| rel.kind.clone());
            }
        }
        out
    }
}
