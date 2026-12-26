//! 以一份源包为底写新包：没动的部件原样拷压缩字节。[`Package::finish`] 只带从根关系够得着的（新建），
//! [`Package::finish_kept`] 把没点名的都留下（改已有的）。不带 PPT 专属的类型。
use super::{
    esc,
    patch::{Patch, inside, kids, patch, qualify, set_attr},
};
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
const TYPES_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const RELS_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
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
            target: "../".repeat(from.len() - 1 - same) + &to[same..].join("/").replace(' ', "%20"),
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
    /// 改过几处的部件：类型、关系照旧。
    patched: BTreeMap<String, Vec<u8>>,
    /// 重写过的关系，按所属的部件。
    rels: BTreeMap<String, Vec<Rel>>,
    /// 源包的内容类型，用到才读。
    types: Option<crate::xml::El>,
}

impl Package {
    pub fn open(bytes: Arc<[u8]>, limits: Limits) -> Result<Self> {
        Ok(Self {
            source: pkg::Package::new(bytes, limits)?,
            limits,
            written: BTreeMap::new(),
            patched: BTreeMap::new(),
            rels: BTreeMap::new(),
            types: None,
        })
    }

    pub fn xml(&mut self, part: &str) -> Result<crate::xml::El> {
        self.source.xml(part)
    }

    /// 源包里的字节。
    pub fn bytes(&mut self, part: &str) -> Result<Vec<u8>> {
        self.source.part(part)
    }

    /// 源包里一张图的字节（上限比 XML 部件的大）。
    pub fn media(&mut self, part: &str) -> Result<Vec<u8>> {
        self.source.media(part)
    }

    pub fn put(&mut self, part: &str, ty: &str, bytes: Vec<u8>) {
        self.written.insert(part.into(), (ty.into(), bytes));
    }

    /// 源包里一个部件的内容类型。
    pub fn content_type(&mut self, part: &str) -> Result<String> {
        if self.types.is_none() {
            self.types = Some(self.source.xml(TYPES)?);
        }
        let types = self.types.as_ref();
        types
            .and_then(|types| pkg::content_type(types, part))
            .map(str::to_owned)
            .ok_or_else(|| Error::Damaged("部件没有内容类型".into()))
    }

    /// 源包里的一个部件另存一份，交回新名字；`bytes` 是改过的内容。关系不带，由调用方写。
    pub fn duplicate(&mut self, part: &str, bytes: Option<Vec<u8>>) -> Result<String> {
        let ty = self.content_type(part)?;
        let bytes = match bytes {
            Some(bytes) => bytes,
            None => self.source.media(part)?,
        };
        let (dir, file) = part.rsplit_once('/').unwrap_or(("ppt", part));
        let (stem, ext) = file.rsplit_once('.').unwrap_or((file, "bin"));
        let stem = stem.trim_end_matches(|c: char| c.is_ascii_digit());
        // 名字里有空格、中文的，关系里要转义：换个简单的。
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
        let stem = if !stem.is_empty() && stem.chars().all(plain) {
            stem
        } else {
            "part"
        };
        let name = self.free(&format!("{dir}/{stem}"), ext);
        self.put(&name, &ty, bytes);
        Ok(name)
    }

    /// 源包里的部件改了几处；类型和关系照旧。
    pub fn rewrite(&mut self, part: &str, bytes: Vec<u8>) {
        self.patched.insert(part.into(), bytes);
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
        // 换掉的部件不沿用原来的关系：调用方没写就是没有。
        if self.wrote(owner) {
            return Ok(vec![]);
        }
        self.source_rels(owner)
    }

    fn source_rels(&mut self, owner: &str) -> Result<Vec<Rel>> {
        let part = pkg::rels_part(owner);
        if self.source.actual(&part).is_none() {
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
        self.walk(Self::rels)
    }

    fn walk(&mut self, rels: fn(&mut Self, &str) -> Result<Vec<Rel>>) -> Result<BTreeSet<String>> {
        let mut found = BTreeSet::new();
        let mut queue = vec![String::new()];
        while let Some(owner) = queue.pop() {
            for part in rels(self, &owner)?.into_iter().filter_map(|r| r.part) {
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
        let entries = std::iter::once((TYPES.to_owned(), types)).chain(entries);
        self.zip(entries.collect(), cancel)
    }

    /// 没点名的都留（原来就够不着的也留），只去掉因为这一批才够不着的。
    /// 交回字节，和动过的条目：新写的、改过的、去掉的。
    pub fn finish_kept(mut self, cancel: &Cancel) -> Result<(Vec<u8>, BTreeSet<String>)> {
        let before = self.walk(Self::source_rels)?;
        let after = self.reachable()?;
        let gone: BTreeSet<String> = before
            .difference(&after)
            .filter(|part| !self.wrote(part))
            .cloned()
            .collect();
        let mut edited: BTreeMap<String, Vec<u8>> = std::mem::take(&mut self.patched);
        edited.retain(|part, _| !gone.contains(part));
        for (owner, new) in std::mem::take(&mut self.rels) {
            if !gone.contains(&owner)
                && let Some(bytes) = self.kept_rels(&owner, &new)?
            {
                let name = pkg::rels_part(&owner);
                edited.insert(self.source.actual(&name).unwrap_or(name), bytes);
            }
        }
        let gone: BTreeSet<String> = gone
            .iter()
            .flat_map(|part| {
                [
                    self.source.actual(&pkg::rels_part(part)),
                    Some(part.clone()),
                ]
            })
            .flatten()
            .collect();
        let types = self.kept_types(&gone)?;
        edited.extend(types.map(|t| (self.actual(TYPES), t)));
        edited.extend(
            std::mem::take(&mut self.written)
                .into_iter()
                .map(|(part, (_, bytes))| (part, bytes)),
        );
        let mut changed: BTreeSet<String> = gone.clone();
        changed.extend(edited.keys().cloned());
        // 留下的照原来的先后，新加的放后面。
        let mut entries: Vec<_> = self
            .source
            .entries()
            .filter(|name| !gone.contains(name))
            .map(|name| {
                let bytes = edited.remove(&name);
                (name, bytes)
            })
            .collect();
        entries.extend(edited.into_iter().map(|(name, bytes)| (name, Some(bytes))));
        Ok((self.zip(entries, cancel)?, changed))
    }

    /// 源包里一个部件的原文；不是 UTF-8 的是 `None`。
    fn text(&mut self, part: &str) -> Result<Option<String>> {
        Ok(String::from_utf8(self.source.part(part)?).ok())
    }

    /// 关系部件只改增减的那几条；没变是 `None`。
    fn kept_rels(&mut self, owner: &str, new: &[Rel]) -> Result<Option<Vec<u8>>> {
        let old = if self.wrote(owner) {
            vec![]
        } else {
            self.source_rels(owner)?
        };
        let key = |r: &Rel| (r.id.clone(), r.ty.clone(), r.target.clone(), r.external);
        let (was, now): (Vec<_>, Vec<_>) =
            (old.iter().map(key).collect(), new.iter().map(key).collect());
        if was == now {
            return Ok(None);
        }
        let name = pkg::rels_part(owner);
        let text = match self.source.actual(&name).filter(|_| !self.wrote(owner)) {
            Some(name) => self.text(&name)?,
            None => None,
        };
        let Some(text) = text else {
            return Ok(Some(rels_xml(new)));
        };
        let doc =
            roxmltree::Document::parse(&text).map_err(|_| Error::Damaged("关系部件无效".into()))?;
        let root = doc.root_element();
        let mut patches: Vec<Patch> = kids(root, RELS_NS, "Relationship")
            .filter(|n| {
                let get = |name| n.attribute(name).unwrap_or_default().to_owned();
                let this = (
                    get("Id"),
                    get("Type"),
                    get("Target"),
                    n.attribute("TargetMode") == Some("External"),
                );
                was.contains(&this) && !now.contains(&this)
            })
            .map(|n| (n.range(), String::new()))
            .collect();
        let (prefix, decl) = qualify(root, RELS_NS, "r");
        let added: String = new
            .iter()
            .filter(|r| !was.contains(&key(r)))
            .map(|r| rel_xml(r, &prefix, &decl))
            .collect();
        append(&text, root, added, &mut patches);
        Ok(Some(patch(&text, patches).into_bytes()))
    }

    /// 内容类型只改增减的那几条；没变是 `None`。
    fn kept_types(&mut self, gone: &BTreeSet<String>) -> Result<Option<Vec<u8>>> {
        let Some(text) = self.text(TYPES)? else {
            let parts = self
                .source
                .entries()
                .chain(self.written.keys().cloned())
                .filter(|p| p != TYPES && !p.ends_with(".rels") && !gone.contains(p))
                .collect();
            return self.types(&parts);
        };
        let doc = roxmltree::Document::parse(&text)
            .map_err(|_| Error::Damaged("内容类型部件无效".into()))?;
        let root = doc.root_element();
        let mut patches = Vec::new();
        let mut known = BTreeSet::new();
        for n in kids(root, TYPES_NS, "Override") {
            let name = n.attribute("PartName").unwrap_or_default();
            let name = self.actual(name.trim_start_matches('/'));
            if let Some((ty, _)) = self.written.get(&name) {
                patches.extend(set_attr(&text, n, "ContentType", Some(ty)));
                known.insert(name);
            } else if gone.contains(&name) {
                patches.push((n.range(), String::new()));
            }
        }
        let (prefix, decl) = qualify(root, TYPES_NS, "ct");
        let mut added = String::new();
        for (part, (ty, _)) in &self.written {
            let ext = part.rsplit_once('.').map_or("", |(_, ext)| ext);
            let default = kids(root, TYPES_NS, "Default")
                .find(|n| {
                    n.attribute("Extension")
                        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
                })
                .and_then(|n| n.attribute("ContentType"));
            if !known.contains(part) && default != Some(ty) {
                let _ = write!(
                    added,
                    r#"<{prefix}Override{decl} PartName="/{}" ContentType="{}"/>"#,
                    esc(&part.replace(' ', "%20")),
                    esc(ty)
                );
            }
        }
        append(&text, root, added, &mut patches);
        Ok((!patches.is_empty()).then(|| patch(&text, patches).into_bytes()))
    }

    /// 照先后写进新的 ZIP；没有字节的从源包原样拷。
    fn zip(&mut self, entries: Vec<(String, Option<Vec<u8>>)>, cancel: &Cancel) -> Result<Vec<u8>> {
        if entries.len() > self.limits.entries {
            return Err(Error::TooLarge);
        }
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in entries {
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

/// 没用过的关系编号。
pub(crate) struct Ids {
    used: BTreeSet<String>,
    last: usize,
}
impl Ids {
    pub fn new(rels: &[Rel]) -> Self {
        Self {
            used: rels.iter().map(|r| r.id.clone()).collect(),
            last: 0,
        }
    }
    pub fn next(&mut self) -> String {
        loop {
            self.last += 1;
            let id = format!("rId{}", self.last);
            if !self.used.contains(&id) {
                return id;
            }
        }
    }
}

fn append(text: &str, root: roxmltree::Node<'_, '_>, added: String, patches: &mut Vec<Patch>) {
    if !added.is_empty() {
        patches.push(inside(text, root, false, added));
    }
}

fn rel_xml(r: &Rel, prefix: &str, decl: &str) -> String {
    format!(
        r#"<{prefix}Relationship{decl} Id="{}" Type="{}" Target="{}"{}/>"#,
        esc(&r.id),
        esc(&r.ty),
        esc(&r.target),
        if r.external {
            r#" TargetMode="External""#
        } else {
            ""
        }
    )
}

fn rels_xml(rels: &[Rel]) -> Vec<u8> {
    let rels: String = rels.iter().map(|r| rel_xml(r, "", "")).collect();
    format!("{DECL}<Relationships xmlns=\"{NS}/relationships\">{rels}</Relationships>").into_bytes()
}

#[cfg(test)]
mod tests;
