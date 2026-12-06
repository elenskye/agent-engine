//! 核对自己的一份包读法：按真解压的字节卡上限读部件（名字不分大小写）、读关系、找工作簿和每张表的部件。
//! 写入器用 `crate::pkg`；核对不用它（`tests/rules.rs` 守着），路径换算错了不会两边一起错。

use crate::error::{Error, Result};
use crate::xml::attr;
use quick_xml::Reader;
use quick_xml::events::Event;
use std::cell::RefCell;
use std::io::{Cursor, Read};

/// 解压时数着字节，超过上限交 `TooLarge`（ZIP 头里写的大小可能是假的）。
fn read_limited(r: impl Read, max: u64) -> Result<Vec<u8>> {
    let mut out = vec![];
    r.take(max.saturating_add(1))
        .read_to_end(&mut out)
        .map_err(|_| Error::VerifyFailed)?;
    if out.len() as u64 > max {
        return Err(Error::TooLarge {
            limit_mb: max / (1024 * 1024),
        });
    }
    Ok(out)
}

/// 一条包里的关系（外部的不要）：编号、类型的最后一段（`worksheet`、`table`…）、包里的路径。
#[derive(Debug, Clone)]
pub(super) struct Rel {
    pub id: String,
    pub kind: String,
    pub target: String,
}

/// 关系部件里的关系，目标相对 `base`（关系所属部件的目录，带不带结尾的 `/` 都行）解开。
pub(super) fn relations(xml: &str, base: &str) -> Vec<Rel> {
    let mut out = vec![];
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "Relationship" => {
                if attr(&e, "TargetMode").as_deref() == Some("External") {
                    continue;
                }
                if let (Some(id), Some(ty), Some(target)) =
                    (attr(&e, "Id"), attr(&e, "Type"), attr(&e, "Target"))
                {
                    out.push(Rel {
                        id,
                        kind: ty.rsplit('/').next().unwrap_or("").to_string(),
                        target: join(base, &target),
                    });
                }
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

/// 目标 → 包里的路径：`/` 开头从根算，别的接在 `base` 后面，`..` 往上。
pub(super) fn join(base: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for p in target.split('/') {
        match p {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// 部件 → 它的关系部件（根的关系 `""` 是 `_rels/.rels`）。
pub(super) fn rels_name(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

/// 部件所在的目录（不带结尾的 `/`）。
fn dir(part: &str) -> &str {
    part.rsplit_once('/').map_or("", |(d, _)| d)
}

/// 打开的包。
pub(super) struct Zip<'a> {
    zip: RefCell<zip::ZipArchive<Cursor<&'a [u8]>>>,
    /// 包里的名字，照原来的先后。
    pub names: Vec<String>,
    max: u64,
}

impl<'a> Zip<'a> {
    pub(super) fn open(data: &'a [u8], max: u64) -> Result<Zip<'a>> {
        let zip = zip::ZipArchive::new(Cursor::new(data)).map_err(|_| Error::VerifyFailed)?;
        let names = zip
            .file_names()
            .filter_map(|n| n.ok().map(|n| n.into_owned()))
            .collect();
        Ok(Zip {
            zip: RefCell::new(zip),
            names,
            max,
        })
    }

    /// 包里的真名字：先精确，再不分大小写（OPC 的部件名不分大小写）。
    pub(super) fn name(&self, want: &str) -> Option<&str> {
        let want = want.trim_start_matches('/');
        self.names
            .iter()
            .find(|n| *n == want)
            .or_else(|| self.names.iter().find(|n| n.eq_ignore_ascii_case(want)))
            .map(String::as_str)
    }

    pub(super) fn bytes(&self, want: &str) -> Result<Option<Vec<u8>>> {
        let Some(name) = self.name(want).map(String::from) else {
            return Ok(None);
        };
        let mut zip = self.zip.borrow_mut();
        let f = zip.by_name(&name).map_err(|_| Error::VerifyFailed)?;
        read_limited(f, self.max).map(Some)
    }

    /// 部件的文字；不是 UTF-8 算核对不过。
    pub(super) fn text(&self, name: &str) -> Result<Option<String>> {
        match self.bytes(name)? {
            Some(b) => String::from_utf8(b)
                .map(Some)
                .map_err(|_| Error::VerifyFailed),
            None => Ok(None),
        }
    }

    /// 部件的关系（外部的不要）。
    pub(super) fn rels(&self, part: &str) -> Result<Vec<Rel>> {
        Ok(self
            .text(&rels_name(part))?
            .map(|xml| relations(&xml, dir(part)))
            .unwrap_or_default())
    }

    /// 工作簿的路径：根关系里的 `officeDocument`，没有就是 `xl/workbook.xml`。
    pub(super) fn workbook(&self) -> Result<String> {
        Ok(self
            .rels("")?
            .into_iter()
            .find(|r| r.kind == "officeDocument")
            .map_or_else(|| "xl/workbook.xml".into(), |r| r.target))
    }

    /// 工作簿里的每张表，照先后：(名字, 指着它的关系)。
    pub(super) fn sheets(&self) -> Result<Vec<(String, Option<Rel>)>> {
        let wb = self.workbook()?;
        let rels = self.rels(&wb)?;
        let xml = self.text(&wb)?.ok_or(Error::VerifyFailed)?;
        let mut out = vec![];
        let mut r = Reader::from_str(&xml);
        loop {
            match r.read_event() {
                Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "sheet" => {
                    let id = attr(&e, "id");
                    let rel = rels.iter().find(|r| Some(&r.id) == id.as_ref()).cloned();
                    out.push((attr(&e, "name").unwrap_or_default(), rel));
                }
                Ok(Event::Eof) => return Ok(out),
                Err(_) => return Err(Error::VerifyFailed),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(
            join("xl", "worksheets/sheet1.xml"),
            "xl/worksheets/sheet1.xml"
        );
        assert_eq!(join("xl/worksheets/", "../tables/t.xml"), "xl/tables/t.xml");
        assert_eq!(join("xl", "/book/main.xml"), "book/main.xml");
        assert_eq!(rels_name("xl/workbook.xml"), "xl/_rels/workbook.xml.rels");
        assert_eq!(rels_name(""), "_rels/.rels");
    }
}
