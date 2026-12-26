//! ZIP 部件、类型和按所属部件解析的关系。
use crate::{
    Error, Limits, Result,
    xml::{self, El},
};
use std::{
    collections::HashMap,
    io::{Cursor, Read},
    sync::Arc,
};
use zip::{ZipArchive, read::ZipFile, result::ZipError};

#[derive(Debug)]
pub(crate) struct Package {
    zip: ZipArchive<Cursor<Arc<[u8]>>>,
    names: HashMap<String, usize>,
    limits: Limits,
    total: u64,
    nodes_left: usize,
    xml_left: usize,
    chart_left: usize,
}
#[derive(Debug, Clone)]
pub(crate) struct Rel {
    pub id: String,
    pub kind: String,
    pub target: String,
    pub external: bool,
}

fn zip_error(e: ZipError) -> Error {
    match e {
        ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) => Error::Locked,
        ZipError::UnsupportedArchive(_) | ZipError::CompressionMethodNotSupported(_) => {
            Error::UnsupportedCompression
        }
        ZipError::InvalidPassword => Error::Locked,
        _ => Error::Damaged("压缩包无法读取".into()),
    }
}
impl Package {
    pub fn new(bytes: Arc<[u8]>, limits: Limits) -> Result<Self> {
        let zip = ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
        if zip.len() > limits.entries {
            return Err(Error::TooLarge);
        }
        let mut names = HashMap::new();
        for (i, name) in zip.file_names().flatten().enumerate() {
            if names.insert(name.to_ascii_lowercase(), i).is_some() {
                return Err(Error::Damaged("压缩包有重名条目".into()));
            }
        }
        // ZIP 的索引可能已折叠同名条目；以中央目录计数交叉核对。
        if zip.has_duplicate_names() || names.len() != zip.len() {
            return Err(Error::Damaged("压缩包有重名条目".into()));
        }
        Ok(Self {
            zip,
            names,
            limits,
            total: 0,
            nodes_left: 10_000_000,
            xml_left: 512 * 1024 * 1024,
            chart_left: 32 * 1024 * 1024,
        })
    }
    pub fn has(&self, name: &str) -> bool {
        self.names.contains_key(&name.to_ascii_lowercase())
    }
    /// 关系里的目标可能带百分号转义，包里的条目名可能没转义：先照原样找，找不到再解开找。
    fn part_name(&self, name: String) -> String {
        if !self.has(&name)
            && let Some(plain) = unescape(&name)
            && self.has(&plain)
        {
            return plain;
        }
        name
    }
    /// 包里实际的条目名：不分大小写，也认百分号转义。
    pub fn actual(&self, name: &str) -> Option<String> {
        let index = |name: &str| self.names.get(&name.to_ascii_lowercase()).copied();
        let index = index(name).or_else(|| index(&unescape(name)?))?;
        Some(self.zip.name_for_index(index)?.ok()?.into())
    }
    /// 全部条目的名字，照包里的先后。
    pub fn entries(&self) -> impl Iterator<Item = String> {
        (0..self.zip.len()).filter_map(|i| Some(self.zip.name_for_index(i)?.ok()?.into()))
    }
    /// 压缩着的条目，给原样拷用。
    pub fn raw(&mut self, name: &str) -> Result<ZipFile<'_, Cursor<Arc<[u8]>>>> {
        let index = *self
            .names
            .get(&name.to_ascii_lowercase())
            .ok_or_else(|| Error::Damaged("缺少部件".into()))?;
        let file = self.zip.by_index_raw(index).map_err(zip_error)?;
        if file.encrypted() {
            return Err(Error::Locked);
        }
        if !matches!(
            file.compression(),
            zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated
        ) {
            return Err(Error::UnsupportedCompression);
        }
        Ok(file)
    }
    /// 一个 XML 部件原来的字节。
    pub fn part(&mut self, name: &str) -> Result<Vec<u8>> {
        self.read(name, self.limits.part)
    }
    fn read(&mut self, name: &str, limit: u64) -> Result<Vec<u8>> {
        self.raw(name)?;
        let index = self.names[&name.to_ascii_lowercase()];
        let file = self.zip.by_index(index).map_err(zip_error)?;
        if file.size() > limit {
            return Err(Error::TooLarge);
        }
        let mut bytes = Vec::new();
        file.take(limit.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|_| Error::Damaged("部件解压失败".into()))?;
        if bytes.len() as u64 > limit {
            return Err(Error::TooLarge);
        }
        Ok(bytes)
    }
    pub fn media(&mut self, name: &str) -> Result<Vec<u8>> {
        self.read(name, self.limits.media)
    }
    pub fn xml(&mut self, name: &str) -> Result<El> {
        let bytes = self.read(
            name,
            self.limits
                .part
                .min(self.limits.total.saturating_sub(self.total)),
        )?;
        self.total += bytes.len() as u64;
        let tree = xml::parse_budget(&bytes, &mut self.nodes_left, &mut self.xml_left)?;
        Ok(tree)
    }
    /// 缓存中的稀疏点与多级分类会扩大原 XML，单独限制展开量。
    pub fn chart_budget(&mut self, bytes: usize) -> Result<()> {
        self.chart_left = self.chart_left.checked_sub(bytes).ok_or(Error::TooLarge)?;
        Ok(())
    }
    pub fn rels(&mut self, owner: &str) -> Result<Vec<Rel>> {
        let part = rels_part(owner);
        if !self.has(&part) {
            return Ok(vec![]);
        }
        let root = self.xml(&part)?;
        if root.name != "rel:Relationships" {
            return Err(Error::Damaged("关系部件无效".into()));
        }
        Ok(root
            .kids("rel:Relationship")
            .filter_map(|r| {
                let external = r.attr("TargetMode") == Some("External");
                let target = r.attr("Target")?;
                Some(Rel {
                    id: r.attr("Id")?.into(),
                    kind: r.attr("Type")?.rsplit('/').next()?.into(),
                    target: if external {
                        target.into()
                    } else {
                        self.part_name(resolve(owner, target)?)
                    },
                    external,
                })
            })
            .collect())
    }
}
/// 部件的关系写在哪个部件里；空串是整个包的。
pub(crate) fn rels_part(owner: &str) -> String {
    match owner.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{owner}.rels"),
    }
}
/// 解开百分号转义；写法不对、不是 UTF-8 的照原样。
fn unescape(name: &str) -> Option<String> {
    let mut out = Vec::with_capacity(name.len());
    let mut bytes = name.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = |b: Option<u8>| char::from(b?).to_digit(16);
            out.push((hex(bytes.next())? * 16 + hex(bytes.next())?) as u8);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}
pub(crate) fn resolve(owner: &str, target: &str) -> Option<String> {
    let mut parts = Vec::new();
    if !target.starts_with('/')
        && let Some((dir, _)) = owner.rsplit_once('/')
    {
        parts.extend(dir.split('/'));
    }
    for p in target.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(p),
        }
    }
    Some(parts.join("/"))
}
pub(crate) fn content_type<'a>(types: &'a El, part: &str) -> Option<&'a str> {
    types
        .kids("ct:Override")
        .find(|e| {
            e.attr("PartName").is_some_and(|n| {
                let name = n.trim_start_matches('/');
                name.eq_ignore_ascii_case(part)
                    || unescape(name).is_some_and(|name| name.eq_ignore_ascii_case(part))
            })
        })
        .or_else(|| {
            let ext = part.rsplit_once('.')?.1;
            types.kids("ct:Default").find(|e| {
                e.attr("Extension")
                    .is_some_and(|n| n.eq_ignore_ascii_case(ext))
            })
        })?
        .attr("ContentType")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 迁到 `engine_core::opc` 之前的行为：越过包根就算指空。
    #[test]
    fn targets_resolve_from_their_owner() {
        for (owner, target, want) in [
            ("", "xl/a.xml", Some("xl/a.xml")),
            ("a/b.xml", "/x/./y", Some("x/y")),
            ("a/b.xml", "../x", Some("x")),
            ("a/b.xml", "../../x", None),
            ("a/b.xml", "/../x", None),
            ("a/b.xml", "c//d", Some("a/c/d")),
            ("a/b.xml", "c%20d", Some("a/c%20d")),
            ("a/b.xml", "x#p", Some("a/x#p")),
            ("a/b.xml", "#p", Some("a/#p")),
        ] {
            assert_eq!(resolve(owner, target).as_deref(), want, "{owner} {target}");
        }
        assert_eq!(rels_part(""), "_rels/.rels");
        assert_eq!(rels_part("a"), "_rels/a.rels");
        assert_eq!(rels_part("d/a"), "d/_rels/a.rels");
    }

    #[test]
    fn entries_are_found_by_name_then_unescaped() {
        let names = ["a/c%20d", "a/c d", "a/e f", "a/中.xml", "a/%20", "a/up/x"];
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for name in names {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
        }
        let bytes = zip.finish().unwrap().into_inner();
        let package = Package::new(bytes.into(), Limits::default()).unwrap();
        for (name, want) in [
            ("a/c%20d", Some("a/c%20d")),
            ("A/E%20F", Some("a/e f")),
            ("a/%E4%B8%AD.xml", Some("a/中.xml")),
            ("a/%2520", Some("a/%20")),
            ("a/%GG", None),
            ("a/%E4", None),
            ("a%2Fup%2Fx", Some("a/up/x")),
        ] {
            assert_eq!(package.actual(name).as_deref(), want, "{name}");
        }
    }
}
