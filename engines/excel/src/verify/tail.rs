//! 增删行列后表尾跟着行列走的东西：条件格式、数据验证的范围（`sqref`），超链接的格子（`ref`）和位置
//! （`location`）。calamine 读不出这些，这里自己解压、自己读新旧两份工作表 XML，按整批的行列去向（`Rows`）
//! 算出每条该变成什么，逐条比。整段落空的那几段去掉，一段不剩的整条去掉（照 Excel）。不调用写入器的函数。

use super::pkg::Zip;
use super::{At, Plan, Rows, Where, moved};
use crate::addr::{Area, MAX_COL, MAX_ROW};
use crate::error::{Error, Result};
use crate::xml::attr;
use quick_xml::Reader;
use quick_xml::events::Event;

/// 一条：哪一种、范围的每一段（列, 行, 列, 行）、超链接的位置。
type Rule = (String, Vec<(u32, u32, u32, u32)>, Option<String>);

/// 每张表的名字和工作表部件（图表页这类没有）。
fn sheets(z: &Zip<'_>) -> Result<Vec<(String, Option<String>)>> {
    Ok(z.sheets()?
        .into_iter()
        .map(|(name, rel)| {
            let part = rel.filter(|r| r.kind == "worksheet").map(|r| r.target);
            (name, part)
        })
        .collect())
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
    let old = Zip::open(before, max)?;
    let new = Zip::open(after, max)?;
    let (old_sheets, new_sheets) = (sheets(&old)?, sheets(&new)?);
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
