//! 包：按真解压的字节卡上限读部件、读关系、找每张表的 drawing 和上面的图。
use crate::xlsx::{Limited, is_too_large};
use crate::xml::patch::{El, parse};
use crate::{Cancel, Error, Result};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Cursor, Read};

pub(crate) const REL_NS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(crate) const XDR_NS: &str =
    "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";
pub(crate) const A_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub(crate) const C_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
pub(crate) const PKG_REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub(crate) const CHART_CT: &str =
    "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";
pub(crate) const DRAWING_CT: &str = "application/vnd.openxmlformats-officedocument.drawing+xml";
pub(crate) const CONTENT_TYPES: &str = "[Content_Types].xml";

pub(crate) fn damaged() -> Error {
    Error::Damaged { part: "工作簿" }
}

/// 部件所在的目录（带结尾的 `/`）。
pub(crate) fn dir_of(part: &str) -> &str {
    part.rfind('/').map_or("", |i| &part[..=i])
}

/// 部件的关系文件。
pub(crate) fn rels_of(part: &str) -> String {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    if dir.is_empty() {
        format!("_rels/{file}.rels")
    } else {
        format!("{dir}/_rels/{file}.rels")
    }
}

/// 关系里的目标 → 包里的路径。
pub(crate) fn resolve(base_dir: &str, target: &str) -> String {
    let joined = match target.strip_prefix('/') {
        Some(abs) => abs.to_string(),
        None => format!("{base_dir}{target}"),
    };
    let mut parts: Vec<&str> = vec![];
    for p in joined.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// 从部件 `from` 指向 `to` 的相对路径。
pub(crate) fn relative(from: &str, to: &str) -> String {
    let from: Vec<&str> = dir_of(from).split('/').filter(|s| !s.is_empty()).collect();
    let to_parts: Vec<&str> = to.split('/').collect();
    let common = from
        .iter()
        .zip(&to_parts)
        .take_while(|(a, b)| a == b)
        .count();
    let mut out: Vec<&str> = vec![".."; from.len() - common];
    out.extend(&to_parts[common..]);
    out.join("/")
}

/// 一条关系：`target` 是包里的路径（外部的照原样）。
#[derive(Debug, Clone)]
pub(crate) struct Rel {
    pub id: String,
    pub ty: String,
    pub target: String,
    pub external: bool,
}

impl Rel {
    pub fn is(&self, kind: &str) -> bool {
        self.ty.rsplit('/').next() == Some(kind)
    }
}

pub(crate) fn parse_rels(xml: &str, base_dir: &str) -> Vec<Rel> {
    let Some(root) = parse(xml) else {
        return vec![];
    };
    root.kids("Relationship")
        .filter_map(|e| {
            let external = e.attr("TargetMode") == Some("External");
            let target = e.attr("Target")?;
            Some(Rel {
                id: e.attr("Id")?.to_string(),
                ty: e.attr("Type")?.to_string(),
                target: if external {
                    target.to_string()
                } else {
                    resolve(base_dir, target)
                },
                external,
            })
        })
        .collect()
}

pub(crate) struct Pkg<'a> {
    zip: RefCell<zip::ZipArchive<Cursor<&'a [u8]>>>,
    /// 包里的名字，照原来的先后。
    pub names: Vec<String>,
    lower: HashMap<String, String>,
    max: u64,
    cache: RefCell<HashMap<String, Option<String>>>,
}

impl<'a> Pkg<'a> {
    pub fn open(data: &'a [u8], max: u64) -> Result<Pkg<'a>> {
        let zip = zip::ZipArchive::new(Cursor::new(data)).map_err(|_| damaged())?;
        let names: Vec<String> = (0..zip.len())
            .filter_map(|i| zip.name_for_index(i)?.ok().map(|n| n.to_string()))
            .collect();
        let lower = names
            .iter()
            .map(|n| (n.to_lowercase(), n.clone()))
            .collect();
        Ok(Pkg {
            zip: RefCell::new(zip),
            names,
            lower,
            max,
            cache: RefCell::default(),
        })
    }

    /// 包里的真名字（大小写不同也认）。
    pub fn actual(&self, name: &str) -> Option<String> {
        if self.names.iter().any(|n| n == name) {
            return Some(name.to_string());
        }
        self.lower.get(&name.to_lowercase()).cloned()
    }

    pub fn has(&self, name: &str) -> bool {
        self.actual(name).is_some()
    }

    /// 解压一个部件的字节，按真解压出来的字节数卡上限。
    pub fn bytes(&self, name: &str) -> Result<Option<Vec<u8>>> {
        let Some(name) = self.actual(name) else {
            return Ok(None);
        };
        let mut zip = self.zip.borrow_mut();
        let f = zip.by_name(&name).map_err(|_| damaged())?;
        let too_large = || Error::TooLarge {
            limit_mb: self.max / (1024 * 1024),
        };
        if f.size() > self.max {
            return Err(too_large());
        }
        let mut out = vec![];
        Limited {
            inner: f,
            left: self.max,
        }
        .read_to_end(&mut out)
        .map_err(|e| {
            if is_too_large(&e) {
                too_large()
            } else {
                damaged()
            }
        })?;
        Ok(Some(out))
    }

    pub fn read(&self, name: &str) -> Result<Option<String>> {
        if let Some(hit) = self.cache.borrow().get(name) {
            return Ok(hit.clone());
        }
        let text = match self.bytes(name)? {
            Some(b) => Some(String::from_utf8(b).map_err(|_| damaged())?),
            None => None,
        };
        self.cache.borrow_mut().insert(name.into(), text.clone());
        Ok(text)
    }

    pub fn rels(&self, part: &str) -> Result<Vec<Rel>> {
        Ok(self
            .read(&rels_of(part))?
            .map(|x| parse_rels(&x, dir_of(part)))
            .unwrap_or_default())
    }

    /// 工作簿的路径。
    pub fn workbook_path(&self) -> Result<String> {
        Ok(self
            .rels("")?
            .into_iter()
            .find(|r| r.is("officeDocument") && !r.external)
            .map_or_else(|| "xl/workbook.xml".into(), |r| r.target))
    }

    /// 工作簿里的每张表：名字、部件、种类。
    pub fn sheets(&self, cancel: Option<&Cancel>) -> Result<Vec<SheetPart>> {
        let wb = self.workbook_path()?;
        let xml = self.read(&wb)?.ok_or_else(damaged)?;
        let root = parse(&xml).ok_or_else(damaged)?;
        let rels = self.rels(&wb)?;
        let mut out = vec![];
        let mut all = vec![];
        root.all("sheet", &mut all);
        for e in all {
            if let Some(c) = cancel {
                c.check()?;
            }
            let (Some(name), Some(id)) = (e.attr("name"), e.attr("id")) else {
                continue;
            };
            let rel = rels.iter().find(|r| r.id == id && !r.external);
            let kind = match rel {
                Some(r) if r.is("worksheet") => SheetKind::Work,
                Some(r) if r.is("chartsheet") => SheetKind::Chart,
                _ => SheetKind::Other,
            };
            out.push(SheetPart {
                name: name.to_string(),
                part: rel.map(|r| r.target.clone()).filter(|p| self.has(p)),
                kind,
            });
        }
        if out.is_empty() {
            return Err(damaged());
        }
        Ok(out)
    }

    /// 内容类型里这个部件有没有 Override。
    pub fn content_types(&self) -> Result<String> {
        self.read(CONTENT_TYPES)?.ok_or_else(damaged)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SheetKind {
    Work,
    Chart,
    Other,
}

#[derive(Debug, Clone)]
pub(crate) struct SheetPart {
    pub name: String,
    pub part: Option<String>,
    pub kind: SheetKind,
}

/// 根元素（解析不了算坏了）。
pub(crate) fn root_of(xml: &str) -> Result<El> {
    parse(xml).ok_or_else(damaged)
}

/// 表名在公式里的写法：要引号的加引号。
pub(crate) fn quote_sheet(name: &str) -> String {
    let plain = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        && crate::addr::parse_cell(name).is_none()
        && !looks_r1c1(name);
    if plain {
        name.to_string()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

fn looks_r1c1(name: &str) -> bool {
    let up = name.to_ascii_uppercase();
    let rest = up
        .strip_prefix('R')
        .map(|r| r.trim_start_matches(|c: char| c.is_ascii_digit()))
        .unwrap_or(&up);
    let rest = rest
        .strip_prefix('C')
        .map(|r| r.trim_start_matches(|c: char| c.is_ascii_digit()))
        .unwrap_or(rest);
    rest.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_quotes() {
        assert_eq!(
            resolve("xl/worksheets/", "../drawings/drawing1.xml"),
            "xl/drawings/drawing1.xml"
        );
        assert_eq!(
            resolve("xl/", "/xl/charts/chart1.xml"),
            "xl/charts/chart1.xml"
        );
        assert_eq!(
            relative("xl/worksheets/sheet1.xml", "xl/drawings/drawing1.xml"),
            "../drawings/drawing1.xml"
        );
        assert_eq!(
            relative("xl/drawings/drawing1.xml", "xl/charts/chart2.xml"),
            "../charts/chart2.xml"
        );
        assert_eq!(quote_sheet("Sheet1"), "Sheet1");
        assert_eq!(quote_sheet("销售"), "'销售'");
        assert_eq!(quote_sheet("Bob's 表"), "'Bob''s 表'");
        assert_eq!(quote_sheet("A1"), "'A1'");
        assert_eq!(quote_sheet("R2C3"), "'R2C3'");
        assert_eq!(quote_sheet("1月"), "'1月'");
    }
}
