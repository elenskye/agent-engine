//! 增删行列后表尾跟着行列走的东西：条件格式、数据验证的范围（`sqref`），超链接的格子（`ref`）和位置
//! （`location`）。calamine 读不出这些，这里自己解压、自己读新旧两份工作表 XML，按整批的行列去向（`Rows`）
//! 算出每条该变成什么，逐条比。整段落空的那几段去掉，一段不剩的整条去掉（照 Excel）。不调用写入器的函数。

use super::{At, Plan, Rows, Where, moved};
use crate::addr::{Area, MAX_COL, MAX_ROW};
use crate::error::{Error, Result};
use crate::xlsx::attr;
use quick_xml::Reader;
use quick_xml::events::Event;
use std::io::{Cursor, Read};

/// 一条：哪一种、范围的每一段（列, 行, 列, 行）、超链接的位置。
type Rule = (String, Vec<(u32, u32, u32, u32)>, Option<String>);

struct Package {
    zip: zip::ZipArchive<Cursor<Vec<u8>>>,
    max: u64,
}

impl Package {
    fn open(bytes: &[u8], max: u64) -> Result<Package> {
        let zip =
            zip::ZipArchive::new(Cursor::new(bytes.to_vec())).map_err(|_| Error::VerifyFailed)?;
        Ok(Package { zip, max })
    }

    fn text(&mut self, name: &str) -> Result<Option<String>> {
        let Ok(f) = self.zip.by_name(name) else {
            return Ok(None);
        };
        let mut data = vec![];
        f.take(self.max.saturating_add(1))
            .read_to_end(&mut data)
            .map_err(|_| Error::VerifyFailed)?;
        if data.len() as u64 > self.max {
            return Err(Error::TooLarge {
                limit_mb: self.max / (1024 * 1024),
            });
        }
        String::from_utf8(data)
            .map(Some)
            .map_err(|_| Error::VerifyFailed)
    }

    /// 每张表的名字和工作表部件（图表页这类没有）。
    fn sheets(&mut self) -> Result<Vec<(String, Option<String>)>> {
        let root = self.text("_rels/.rels")?.ok_or(Error::VerifyFailed)?;
        let wb = relations(&root)
            .into_iter()
            .find(|(_, kind, _)| kind.ends_with("/officeDocument"))
            .map(|(_, _, target)| join("", &target))
            .unwrap_or_else(|| "xl/workbook.xml".into());
        let (dir, file) = wb.rsplit_once('/').unwrap_or(("", &wb));
        let base = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let rels = relations(
            &self
                .text(&format!("{base}_rels/{file}.rels"))?
                .unwrap_or_default(),
        );
        let xml = self.text(&wb)?.ok_or(Error::VerifyFailed)?;
        let mut out = vec![];
        let mut r = Reader::from_str(&xml);
        loop {
            match r.read_event() {
                Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "sheet" => {
                    let id = attr(&e, "id");
                    let part = rels
                        .iter()
                        .find(|(rid, kind, _)| {
                            Some(rid) == id.as_ref() && kind.ends_with("/worksheet")
                        })
                        .map(|(_, _, t)| join(&base, t));
                    out.push((attr(&e, "name").unwrap_or_default(), part));
                }
                Ok(Event::Eof) => return Ok(out),
                Err(_) => return Err(Error::VerifyFailed),
                _ => {}
            }
        }
    }
}

/// 关系：(Id, Type, Target)，外部的不要。
fn relations(xml: &str) -> Vec<(String, String, String)> {
    let mut out = vec![];
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "Relationship" => {
                if attr(&e, "TargetMode").as_deref() == Some("External") {
                    continue;
                }
                if let (Some(id), Some(kind), Some(target)) =
                    (attr(&e, "Id"), attr(&e, "Type"), attr(&e, "Target"))
                {
                    out.push((id, kind, target));
                }
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

fn join(base: &str, target: &str) -> String {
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

/// 一张表上的条件格式、数据验证、超链接，按文件里的先后。
fn rules(xml: &str) -> Result<Vec<Rule>> {
    let mut out = vec![];
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) => {
                let name = e.local_name().as_ref().to_string();
                let key = match name.as_str() {
                    "conditionalFormatting" | "dataValidation" => "sqref",
                    "hyperlink" => "ref",
                    _ => continue,
                };
                let Some(range) = attr(&e, key) else { continue };
                let pieces = range
                    .split_whitespace()
                    .map(|p| Area::parse(p).map(|a| a.bounds()))
                    .collect::<Option<Vec<_>>>()
                    .ok_or(Error::VerifyFailed)?;
                let location = (key == "ref").then(|| attr(&e, "location")).flatten();
                out.push((name, pieces, location));
            }
            Ok(Event::Eof) => return Ok(out),
            Err(_) => return Err(Error::VerifyFailed),
            _ => {}
        }
    }
}

/// 一个方向上 `a..=b` 这一段的去向；整段删光交 `None`。停在最后一行（列）的末端不动。
fn ends(lines: Option<&Rows>, a: u32, b: u32) -> Option<(u32, u32)> {
    let Some(lines) = lines else {
        return Some((a, b));
    };
    let first = lines.place(lines.alive_from(At::Old(a))?)?;
    let last = if b == lines.max {
        lines.max
    } else {
        lines.place(lines.alive_until(At::Old(b))?)?
    };
    (first <= last).then_some((first, last))
}

/// 比每张表的条件格式、数据验证、超链接。`plan` 没有任何增删时不用比。
pub(super) fn compare_tails(
    before: &[u8],
    after: &[u8],
    plan: &Plan<'_>,
    max: u64,
    cancel: Option<&crate::Cancel>,
) -> Result<()> {
    if plan.sheets.is_empty() && plan.cols.is_empty() {
        return Ok(());
    }
    let mut old = Package::open(before, max)?;
    let mut new = Package::open(after, max)?;
    let (old_sheets, new_sheets) = (old.sheets()?, new.sheets()?);
    if old_sheets.len() != new_sheets.len() {
        return Err(Error::VerifyFailed);
    }
    for ((name, a), (_, b)) in old_sheets.iter().zip(&new_sheets) {
        if let Some(c) = cancel {
            c.check()?;
        }
        let (Some(a), Some(b)) = (a, b) else { continue };
        let was = rules(&old.text(a)?.ok_or(Error::VerifyFailed)?)?;
        let got = rules(&new.text(b)?.ok_or(Error::VerifyFailed)?)?;
        let (rows, cols) = (plan.rows(name), plan.cols(name));
        let here = Where {
            here: Some(name),
            at: None,
            at_col: None,
            own: None,
            own_col: None,
            grow: false,
        };
        let want: Vec<Rule> = was
            .into_iter()
            .filter_map(|(kind, pieces, location)| {
                let pieces: Vec<_> = pieces
                    .into_iter()
                    .filter_map(|(c1, r1, c2, r2)| {
                        let (r1, r2) = ends(rows, r1, r2)?;
                        let (c1, c2) = ends(cols, c1, c2)?;
                        Some((c1, r1, c2, r2))
                    })
                    .collect();
                let location = location.map(|l| moved(&l, plan, &here));
                (!pieces.is_empty()).then_some((kind, pieces, location))
            })
            .collect();
        if want != got
            || got
                .iter()
                .flat_map(|r| &r.1)
                .any(|p| p.2 > MAX_COL || p.3 > MAX_ROW)
        {
            return Err(Error::VerifyFailed);
        }
    }
    Ok(())
}
