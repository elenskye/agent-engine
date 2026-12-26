//! .docx（OPC zip 包）读写。未改动的部件按原压缩字节原样复制，保证图片、数据部件等逐字节不变。
//!
//! 从 Pith docx-engine 搬来，行为不变；错误改用本引擎的 `Error`。

use std::collections::BTreeMap;
use std::io::Cursor;

use engine_core::opc;
use zip::ZipArchive;

use crate::{Error, Result};

/// 解压后的上限，防压缩炸弹：单个部件（Excel 是 500 MB），整个包（这里全部读进内存）。
const MAX_PART: u64 = 500 << 20;
const MAX_TOTAL: u64 = 1 << 30;

#[derive(Clone)]
pub struct Entry {
    pub name: String,
    pub data: Vec<u8>,
    pub changed: bool,
}

#[derive(Clone)]
pub struct Package {
    pub entries: Vec<Entry>,
    source: Option<Vec<u8>>,
    pub(crate) strict_error: Option<String>,
    pub(crate) via_word: bool,
}

impl Package {
    pub fn new() -> Self {
        Package {
            entries: Vec::new(),
            source: None,
            strict_error: None,
            via_word: false,
        }
    }

    /// 核对自己读出来的部件（`verify::pkg`）
    pub(crate) fn from_entries(entries: Vec<Entry>) -> Self {
        Package {
            entries,
            ..Self::new()
        }
    }

    /// 读出全部部件。解压后超过上限的报 `Damaged`。
    pub fn read(bytes: &[u8]) -> Result<Self> {
        Self::read_within(bytes, MAX_PART, MAX_TOTAL)
    }

    fn read_within(bytes: &[u8], max_part: u64, max_total: u64) -> Result<Self> {
        let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(Error::damaged)?;
        let mut entries = Vec::with_capacity(zip.len());
        let mut left = max_total;
        for i in 0..zip.len() {
            let f = zip.by_index_raw(i).map_err(Error::damaged)?;
            if f.is_dir() {
                continue;
            }
            let name = f.name().map_err(Error::damaged)?.into_owned();
            drop(f);
            let data = opc::read(&mut zip, i, max_part.min(left)).map_err(|e| match e {
                opc::Error::Zip(e) => Error::damaged(e),
                opc::Error::Io(e) => Error::damaged(e).in_part(&name),
                e @ opc::Error::TooLarge => Error::damaged(e).in_part(&name),
            })?;
            left -= data.len() as u64;
            entries.push(Entry {
                name,
                data,
                changed: false,
            });
        }
        Ok(Package {
            entries,
            source: Some(bytes.to_vec()),
            strict_error: None,
            via_word: false,
        })
    }

    pub(crate) fn is_strict(&self) -> bool {
        self.strict_error.is_some() || self.via_word
    }

    pub(crate) fn strict_notice(&self) -> &'static str {
        if self.via_word {
            "原文件是 Strict Open XML，借本机 Word 另存为常规 .docx 后修改。"
        } else {
            crate::document::STRICT_NOTICE
        }
    }

    /// 按属性迁移单位，不全局替换网址。正文、链接目标等原样保留。
    pub(crate) fn normalize_strict(&mut self, main: &str) -> Result<()> {
        const STRICT: &str = "http://purl.oclc.org/ooxml/";
        const COMMON: &str = "http://schemas.openxmlformats.org/";
        let mut reason = String::new();
        for part in &mut self.entries {
            let rels = part.name.ends_with(".rels");
            if !rels && !part.name.ends_with(".xml") && part.name != main {
                continue;
            }
            let Ok(src) = std::str::from_utf8(&part.data) else {
                continue;
            };
            if !src.contains(STRICT) {
                continue;
            }
            let mut tree = crate::xml::parse(src).map_err(|e| e.in_part(&part.name))?;
            // 图形命名空间常常只在本次 drawing 内声明，子树继承当时的前缀表。
            let mut pending = vec![(
                &mut tree.root,
                std::rc::Rc::new(BTreeMap::new()),
                false,
                None,
            )];
            let mut changed = false;
            while let Some((el, mut spaces, sides, up)) = pending.pop() {
                for (key, value) in &el.attrs {
                    let name = match key.strip_prefix("xmlns") {
                        Some("") => "",
                        Some(k) if k.starts_with(':') => &k[1..],
                        _ => continue,
                    };
                    let kind = value
                        .strip_prefix(STRICT)
                        .and_then(crate::strict::Space::of);
                    if spaces.get(name).copied() != kind {
                        let spaces = std::rc::Rc::make_mut(&mut spaces);
                        match kind {
                            Some(kind) => spaces.insert(name.to_owned(), kind),
                            None => spaces.remove(name),
                        };
                    }
                }
                let space = spaces.get(el.prefix()).copied();
                if let Some((key, _)) = el.attrs.iter().find(|(key, v)| {
                    (key == "xmlns" || key.starts_with("xmlns:") || (rels && key == "Type"))
                        && v.strip_prefix(STRICT).is_some_and(|tail| {
                            !matches!(
                                tail.split('/').next(),
                                Some(
                                    "wordprocessingml"
                                        | "drawingml"
                                        | "officeDocument"
                                        | "spreadsheetml"
                                        | "presentationml"
                                )
                            )
                        })
                }) {
                    reason = format!("{} 的 {}@{key}", part.name, el.local());
                }
                if let Some(space) = space {
                    match crate::strict::convert(el, space, sides) {
                        Ok(any) => changed |= any,
                        Err(attr) => reason = format!("{} 的 {}@{attr}", part.name, el.local()),
                    }
                }
                let mapped: Vec<_> = el
                    .attrs
                    .iter()
                    .filter_map(|(key, value)| {
                        let value = value.strip_prefix(STRICT)?;
                        let (group, suffix) = value.split_once('/')?;
                        if key == "xmlns"
                            || key.starts_with("xmlns:")
                            || (el.local() == "graphicData" && key == "uri")
                            || (rels
                                && el.local() == "Relationship"
                                && key == "Type"
                                && group == "officeDocument")
                        {
                            let version = match group {
                                "wordprocessingml" | "drawingml" | "officeDocument"
                                | "spreadsheetml" | "presentationml" => "/2006/",
                                _ => return None,
                            };
                            return Some((
                                key.clone(),
                                format!("{COMMON}{group}{version}{suffix}"),
                            ));
                        }
                        None
                    })
                    .collect();
                for (key, value) in mapped {
                    el.set_attr(&key, &value);
                    changed = true;
                }
                let sides = space == Some(crate::strict::Space::Word)
                    && matches!(
                        el.local(),
                        "pBdr" | "tblBorders" | "tcBorders" | "tblCellMar" | "tcMar" | "pgBorders"
                    );
                // Word 把形状的几种命名空间并进 `wp:`，框里的字写成 `wne:txbxContent`
                let mut shape = None;
                if space == Some(crate::strict::Space::Placed) {
                    shape = crate::strict::Shape::of(el, up);
                    if let Some(kind) = shape {
                        kind.rename(el);
                        changed = true;
                    }
                } else if up == Some(crate::strict::Shape::Single)
                    && space.is_none()
                    && el.local() == "txbxContent"
                    && let Some((prefix, _)) = spaces
                        .iter()
                        .find(|(_, s)| **s == crate::strict::Space::Word)
                {
                    el.name = match prefix.as_str() {
                        "" => "txbxContent".into(),
                        p => format!("{p}:txbxContent"),
                    };
                    el.rebuild_start();
                    changed = true;
                }
                pending.extend(el.children.iter_mut().filter_map(|child| match child {
                    crate::xml::Node::El(child) => Some((child, spaces.clone(), sides, shape)),
                    crate::xml::Node::Raw(_) => None,
                }));
            }
            if changed {
                part.data = tree.to_xml().into_bytes();
                part.changed = true;
            }
        }
        self.strict_error = Some(reason);
        Ok(())
    }

    pub fn names(&self) -> Vec<&str> {
        self.entries.iter().map(|e| e.name.as_str()).collect()
    }

    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.entries
            .iter()
            .find(|e| e.name == name)
            .map(|e| e.data.as_slice())
    }

    pub fn get_str(&self, name: &str) -> Result<String> {
        let b = self
            .get(name)
            .ok_or_else(|| Error::Missing(name.to_string()))?;
        String::from_utf8(b.to_vec()).map_err(|_| Error::damaged("不是 UTF-8").in_part(name))
    }

    /// 设置部件内容；内容没变就不标记改动（保持原字节复制）。
    pub fn set(&mut self, name: &str, data: Vec<u8>) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.name == name) {
            if e.data != data {
                e.data = data;
                e.changed = true;
            }
        } else {
            self.entries.push(Entry {
                name: name.to_string(),
                data,
                changed: true,
            });
        }
    }

    /// 删一个部件（删没人用的图片部件）；有没有删到
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.name != name);
        self.entries.len() != before
    }

    pub fn changed_parts(&self) -> Vec<&str> {
        self.entries
            .iter()
            .filter(|e| e.changed)
            .map(|e| e.name.as_str())
            .collect()
    }

    pub fn write(&self) -> Result<Vec<u8>> {
        if let Some(reason) = &self.strict_error
            && !reason.is_empty()
        {
            return Err(Error::Unsupported(format!(
                "Strict 无法转换{reason}，请在 Word 里另存为普通 .docx 再改。"
            )));
        }

        let zerr = |e: zip::result::ZipError| Error::Internal(e.to_string());
        let mut src = match &self.source {
            Some(b) => Some(ZipArchive::new(Cursor::new(b.as_slice())).map_err(zerr)?),
            None => None,
        };
        let index: BTreeMap<String, usize> = match &src {
            Some(z) => z
                .file_names()
                .enumerate()
                .filter_map(|(i, n)| n.ok().map(|n| (n.into_owned(), i)))
                .collect(),
            None => BTreeMap::new(),
        };
        let mut out = opc::Writer::new();
        for e in &self.entries {
            match (&mut src, index.get(&e.name)) {
                (Some(z), Some(&i)) if !e.changed => {
                    out.copy(z.by_index_raw(i).map_err(zerr)?).map_err(zerr)?;
                }
                _ => out.put(&e.name, &e.data, None).map_err(zerr)?,
            }
        }
        out.finish().map_err(zerr)
    }
}

impl Default for Package {
    fn default() -> Self {
        Self::new()
    }
}

/// 解析 .rels：返回 (Id, Type, Target, TargetMode)。
pub fn relationships(pkg: &Package, rels_path: &str) -> Vec<(String, String, String, String)> {
    let Ok(s) = pkg.get_str(rels_path) else {
        return Vec::new();
    };
    let Ok(doc) = roxmltree::Document::parse(&s) else {
        return Vec::new();
    };
    doc.descendants()
        .filter(|n| n.has_tag_name("Relationship"))
        .map(|n| {
            (
                n.attribute("Id").unwrap_or("").to_string(),
                n.attribute("Type").unwrap_or("").to_string(),
                n.attribute("Target").unwrap_or("").to_string(),
                n.attribute("TargetMode").unwrap_or("").to_string(),
            )
        })
        .collect()
}

/// 主文档引用的「故事」部件（正文、脚注、尾注、批注、页眉页脚），返回包内路径。
pub fn story_parts(pkg: &Package) -> Vec<String> {
    let mut parts = vec!["word/document.xml".to_string()];
    for (_, ty, target, mode) in relationships(pkg, "word/_rels/document.xml.rels") {
        if mode == "External" {
            continue;
        }
        let kind = ty.rsplit('/').next().unwrap_or("");
        if matches!(
            kind,
            "footnotes" | "endnotes" | "comments" | "header" | "footer"
        ) {
            let path = if let Some(p) = target.strip_prefix('/') {
                p.to_string()
            } else {
                format!("word/{target}")
            };
            if pkg.get(&path).is_some() {
                parts.push(path);
            }
        }
    }
    parts.sort();
    parts.dedup();
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patch::{relative_target, rels_path, resolve_target, source_of_rels};

    /// 和迁到 `engine_core::opc` 之前一样：多余的 `..` 停在包根，不解百分号；关系文件反查收不标准的名字。
    #[test]
    fn odd_targets() {
        for (source, target, want) in [
            ("", "xl/a.xml", "xl/a.xml"),
            ("a/b.xml", "/x/./y", "x/y"),
            ("a/b.xml", "../x", "x"),
            ("a/b.xml", "../../x", "x"),
            ("a/b.xml", "c//d", "a/c/d"),
            ("a/b.xml", "c%20d", "a/c%20d"),
            ("a/b.xml", "x#p", "a/x#p"),
            ("a/b.xml", "#p", "a/#p"),
        ] {
            assert_eq!(resolve_target(source, target), want, "{source} {target}");
        }
        assert_eq!(rels_path(""), "_rels/.rels");
        assert_eq!(rels_path("a"), "_rels/a.rels");
        assert_eq!(rels_path("d/a"), "d/_rels/a.rels");
        assert_eq!(source_of_rels("_rels/.rels").as_deref(), Some(""));
        assert_eq!(source_of_rels("d/_rels/a.rels").as_deref(), Some("d/a"));
        assert_eq!(source_of_rels("x_rels/a.rels").as_deref(), Some("xa"));
        assert_eq!(source_of_rels("d/a.rels"), None);
        assert_eq!(relative_target("a.xml", "b.xml"), "b.xml");
        assert_eq!(relative_target("a/b/c.xml", "a/d.xml"), "../d.xml");
        assert_eq!(relative_target("A/b.xml", "a/c.xml"), "../a/c.xml");
    }

    /// 单个部件、整个包各有上限；正好到上限的读得了，报的是损坏、带部件名。
    #[test]
    fn oversized_packages_are_refused() {
        let mut pkg = Package::new();
        pkg.set("a.xml", vec![b'a'; 600]);
        pkg.set("b.xml", vec![b'b'; 500]);
        let bytes = pkg.write().unwrap();
        assert_eq!(
            Package::read_within(&bytes, 600, 1100).unwrap().names(),
            ["a.xml", "b.xml"]
        );
        for (part, total, at) in [(599, 5000, "a.xml"), (600, 1099, "b.xml")] {
            let error = Package::read_within(&bytes, part, total).err().unwrap();
            assert_eq!(error.kind(), "damaged");
            assert_eq!(error.detail(), Some("部件解压后超过上限"));
            assert!(error.to_string().contains(at), "{error}");
        }
    }
}
