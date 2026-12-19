//! 以一份源包为底写新包：没动的部件原样拷压缩字节，从根关系够不着的不带。不带 PPT 专属的类型。
use super::esc;
use crate::{Error, Limits, Result, pkg};
use engine_core::Cancel;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    io::{Cursor, Write as _},
    sync::Arc,
};

const TYPES: &str = "[Content_Types].xml";
const NS: &str = "http://schemas.openxmlformats.org/package/2006";
pub(crate) const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

#[derive(Debug, Clone)]
pub(crate) struct Rel {
    pub id: String,
    /// 类型的全文；[`Rel::kind`] 是最后一段。
    pub ty: String,
    /// 照文件里的写法。
    pub target: String,
    pub external: bool,
    /// 指到的部件在包里的条目名；外部的、指空了的是 `None`。
    pub part: Option<String>,
}
impl Rel {
    pub fn kind(&self) -> &str {
        self.ty.rsplit('/').next().unwrap_or_default()
    }
    /// 从 `owner` 指到 `part`。
    pub fn to(owner: &str, id: String, ty: String, part: &str) -> Self {
        let from: Vec<_> = owner.split('/').collect();
        let to: Vec<_> = part.split('/').collect();
        let same = from[..from.len() - 1]
            .iter()
            .zip(&to[..to.len() - 1])
            .take_while(|(a, b)| a == b)
            .count();
        Self {
            id,
            ty,
            target: "../".repeat(from.len() - 1 - same) + &to[same..].join("/"),
            external: false,
            part: Some(part.into()),
        }
    }
}

pub(crate) struct Package {
    source: pkg::Package,
    limits: Limits,
    /// 新写的、换掉的部件：内容类型和字节。
    written: BTreeMap<String, (String, Vec<u8>)>,
    /// 重写过的关系，按所属的部件。
    rels: BTreeMap<String, Vec<Rel>>,
}

impl Package {
    pub fn open(bytes: Arc<[u8]>, limits: Limits) -> Result<Self> {
        Ok(Self {
            source: pkg::Package::new(bytes, limits)?,
            limits,
            written: BTreeMap::new(),
            rels: BTreeMap::new(),
        })
    }

    pub fn xml(&mut self, part: &str) -> Result<crate::xml::El> {
        self.source.xml(part)
    }

    /// 源包里的字节。
    pub fn bytes(&mut self, part: &str) -> Result<Vec<u8>> {
        self.source.part(part)
    }

    pub fn put(&mut self, part: &str, ty: &str, bytes: Vec<u8>) {
        self.written.insert(part.into(), (ty.into(), bytes));
    }

    /// 新写的、换掉的部件。
    pub fn written(&self) -> impl Iterator<Item = &str> {
        self.written.keys().map(String::as_str)
    }

    /// 包里实际的条目名；没有就照原样。
    pub fn actual(&self, part: &str) -> String {
        self.source.actual(part).unwrap_or_else(|| part.into())
    }

    fn wrote(&self, part: &str) -> bool {
        self.written.contains_key(part)
    }

    /// 源包和新写的里都没有的名字：`{stem}{数}.{ext}`。
    pub fn free(&self, stem: &str, ext: &str) -> String {
        (1..)
            .map(|n| format!("{stem}{n}.{ext}"))
            .find(|name| self.source.actual(name).is_none() && !self.wrote(name))
            .expect("数用不完")
    }

    pub fn set_rels(&mut self, owner: &str, rels: Vec<Rel>) {
        self.rels.insert(owner.into(), rels);
    }

    pub fn rels(&mut self, owner: &str) -> Result<Vec<Rel>> {
        if let Some(rels) = self.rels.get(owner) {
            return Ok(rels.clone());
        }
        let part = pkg::rels_part(owner);
        // 换掉的部件不沿用原来的关系：调用方没写就是没有。
        if self.wrote(owner) || self.source.actual(&part).is_none() {
            return Ok(vec![]);
        }
        let root = self.source.xml(&part)?;
        Ok(root
            .kids("rel:Relationship")
            .filter_map(|r| {
                let target = r.attr("Target")?.to_owned();
                let external = r.attr("TargetMode") == Some("External");
                let part = if external {
                    None
                } else {
                    let path = target.split('#').next().unwrap_or_default();
                    pkg::resolve(owner, path)
                        .and_then(|p| self.source.actual(&p))
                        .filter(|p| p != TYPES && !p.ends_with(".rels"))
                };
                Some(Rel {
                    id: r.attr("Id")?.into(),
                    ty: r.attr("Type")?.into(),
                    target,
                    external,
                    part,
                })
            })
            .collect())
    }

    /// 从根关系起够得着的部件。
    pub fn reachable(&mut self) -> Result<BTreeSet<String>> {
        let mut found = BTreeSet::new();
        let mut queue = vec![String::new()];
        while let Some(owner) = queue.pop() {
            for part in self.rels(&owner)?.into_iter().filter_map(|r| r.part) {
                if found.insert(part.clone()) {
                    queue.push(part);
                }
            }
        }
        Ok(found)
    }

    pub fn finish(mut self, cancel: &Cancel) -> Result<Vec<u8>> {
        let parts = self.reachable()?;
        let types = self.types(&parts)?;
        let mut entries: BTreeMap<String, Option<Vec<u8>>> = BTreeMap::new();
        for owner in std::iter::once("").chain(parts.iter().map(String::as_str)) {
            let name = pkg::rels_part(owner);
            if let Some(rels) = self.rels.get(owner) {
                if !rels.is_empty() {
                    entries.insert(name, Some(rels_xml(rels)));
                }
            } else if !self.wrote(owner)
                && let Some(name) = self.source.actual(&name)
            {
                entries.insert(name, None);
            }
        }
        for part in parts {
            let bytes = self.written.remove(&part).map(|(_, bytes)| bytes);
            entries.insert(part, bytes);
        }
        if entries.len() >= self.limits.entries {
            return Err(Error::TooLarge);
        }
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in std::iter::once((TYPES.to_owned(), types)).chain(entries) {
            cancel.check()?;
            let full = |_| Error::TooLarge;
            match bytes {
                Some(bytes) => {
                    let options = zip::write::SimpleFileOptions::default()
                        .last_modified_time(zip::DateTime::default())
                        .compression_method(zip::CompressionMethod::Deflated);
                    zip.start_file(name, options).map_err(full)?;
                    zip.write_all(&bytes).map_err(|_| Error::TooLarge)?;
                }
                None => zip
                    .raw_copy_file(self.source.raw(&name)?)
                    .map_err(|_| Error::Damaged("部件拷不出来".into()))?,
            }
        }
        let bytes = zip.finish().map_err(|_| Error::TooLarge)?.into_inner();
        if bytes.len() as u64 > self.limits.file {
            return Err(Error::TooLarge);
        }
        Ok(bytes)
    }

    /// 内容类型；一条都不用改就是 `None`（原样拷）。
    fn types(&mut self, parts: &BTreeSet<String>) -> Result<Option<Vec<u8>>> {
        let source = self.source.xml(TYPES)?;
        let mut defaults: Vec<(String, &str)> = Vec::new();
        for d in source.kids("ct:Default") {
            if let (Some(ext), Some(ty)) = (d.attr("Extension"), d.attr("ContentType")) {
                let ext = ext.to_ascii_lowercase();
                if !defaults.iter().any(|(e, _)| *e == ext) {
                    defaults.push((ext, ty));
                }
            }
        }
        let default = |part: &str| {
            let ext = part.rsplit_once('.')?.1.to_ascii_lowercase();
            defaults.iter().find(|(e, _)| *e == ext).map(|(_, ty)| *ty)
        };
        let mut old = BTreeMap::new();
        for o in source.kids("ct:Override") {
            if let (Some(name), Some(ty)) = (o.attr("PartName"), o.attr("ContentType")) {
                let name = name.trim_start_matches('/');
                let part = self.source.actual(name).unwrap_or_else(|| name.into());
                old.entry(part).or_insert((name, ty));
            }
        }
        let mut new: BTreeMap<String, (&str, &str)> = BTreeMap::new();
        for part in parts {
            let known = old.get(part).copied();
            match self.written.get(part) {
                Some((ty, _)) if known.is_some() || default(part) != Some(ty) => {
                    new.insert(part.clone(), (known.map_or(part.as_str(), |k| k.0), ty));
                }
                Some(_) => {}
                None => {
                    if let Some(known) = known {
                        new.insert(part.clone(), known);
                    }
                }
            }
        }
        if new == old {
            return Ok(None);
        }
        let mut xml = format!("{DECL}<Types xmlns=\"{NS}/content-types\">");
        if !defaults.iter().any(|(ext, _)| ext == "rels") {
            defaults.push((
                "rels".into(),
                "application/vnd.openxmlformats-package.relationships+xml",
            ));
        }
        for (ext, ty) in &defaults {
            let _ = write!(
                xml,
                r#"<Default Extension="{}" ContentType="{}"/>"#,
                esc(ext),
                esc(ty)
            );
        }
        for (name, ty) in new.values() {
            let _ = write!(
                xml,
                r#"<Override PartName="/{}" ContentType="{}"/>"#,
                esc(name),
                esc(ty)
            );
        }
        xml.push_str("</Types>");
        Ok(Some(xml.into_bytes()))
    }
}

fn rels_xml(rels: &[Rel]) -> Vec<u8> {
    let mut xml = format!("{DECL}<Relationships xmlns=\"{NS}/relationships\">");
    for r in rels {
        let _ = write!(
            xml,
            r#"<Relationship Id="{}" Type="{}" Target="{}"{}/>"#,
            esc(&r.id),
            esc(&r.ty),
            esc(&r.target),
            if r.external {
                r#" TargetMode="External""#
            } else {
                ""
            }
        );
    }
    xml.push_str("</Relationships>");
    xml.into_bytes()
}
