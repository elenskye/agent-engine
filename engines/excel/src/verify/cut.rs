//! 大表只改几格的核对（`docs/design.md` §9「没点名的行」）：请求只有改格子时，先证明表里没点名的行新旧一个字节不差，
//! 再把这些行从新旧两份里一起拿掉，剩下的照常整套核对。不比整张核对松：拿掉的行字节一样，读它们用到的共享字符串、
//! 样式、日期系统和共享公式的主格也没变，读出来一定一样；差一个字节的行不拿掉，照旧逐格比。认不出行、证明不了的
//! 交 `None`，整张核对。写入器怎么分行（`edit/ooxml/cut.rs`）这里不看，自己按行尾切。

use super::pkg::{Kept, Zip};
use super::tables::Tables;
use crate::addr::parse_cell;
use crate::edit::Edit;
use crate::error::{Error, Result};
use crate::xml::attr;
use memchr::memmem;
use quick_xml::events::BytesStart;
use std::collections::{BTreeSet, HashMap};
use std::io::{Cursor, Write};

/// 一张表切开：`<sheetData>` 为止、每一行（行号, 原文）、`</sheetData>` 起。
type Split<'x> = (&'x str, Vec<(u32, &'x str)>, &'x str);

fn split(xml: &str) -> Option<Split<'_>> {
    let open = memmem::find(xml.as_bytes(), b"<sheetData>")? + "<sheetData>".len();
    let close = memmem::rfind(xml.as_bytes(), b"</sheetData>").filter(|c| *c >= open)?;
    let mut body = &xml[open..close];
    // 注释、CDATA、处理指令里可能写着像行尾的字
    if memmem::find(body.as_bytes(), b"<!").is_some()
        || memmem::find(body.as_bytes(), b"<?").is_some()
    {
        return None;
    }
    let row_end = memmem::Finder::new(b"</row>");
    let mut rows: Vec<(u32, &str)> = vec![];
    loop {
        body = body.trim_ascii_start();
        if body.is_empty() {
            return Some((&xml[..open], rows, &xml[close..]));
        }
        if !body.starts_with("<row") {
            return None;
        }
        let tag = &body[..=body.find('>')?];
        let len = if tag.ends_with("/>") {
            tag.len()
        } else {
            row_end.find(body.as_bytes())? + "</row>".len()
        };
        let r = value(tag, "r")?.parse().ok()?;
        if rows.last().is_some_and(|(last, _)| *last >= r) {
            return None;
        }
        rows.push((r, &body[..len]));
        body = &body[len..];
    }
}

/// 开始标签 `tag`（`<…>`，含尖括号）的属性。
fn value(tag: &str, key: &str) -> Option<String> {
    let inner = tag.strip_prefix('<')?.strip_suffix('>')?;
    let inner = inner.strip_suffix('/').unwrap_or(inner);
    let name = inner.find(|c: char| c.is_ascii_whitespace())?;
    attr(&BytesStart::from_content(inner, name), key)
}

/// 一行里的一处共享公式：主格吗、组、所在的格和公式的原文。
#[derive(Debug, PartialEq)]
struct Shared<'x> {
    master: bool,
    group: String,
    cell: Option<String>,
    text: &'x str,
}

/// 一行里的共享公式。元素带前缀的认不出，交 `None`。
fn shared(row: &str) -> Option<Vec<Shared<'_>>> {
    let mut out = vec![];
    let mut cell = None;
    for (at, _) in row.match_indices('<') {
        let tag = &row[at..=at + row[at..].find('>')?];
        let name = tag[1..]
            .split(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'))
            .next()?;
        match name {
            "c" => cell = value(tag, "r"),
            "f" if value(tag, "t").as_deref() == Some("shared") => {
                let len = match tag.ends_with("/>") {
                    true => tag.len(),
                    false => row[at..].find("</f>")?,
                };
                out.push(Shared {
                    master: len > tag.len(),
                    group: value(tag, "si")?,
                    cell: cell.clone(),
                    text: &row[at..at + len],
                });
            }
            n if n.contains(':') => return None,
            _ => {}
        }
    }
    Some(out)
}

/// 一行里共享公式的主格。
fn masters(row: &str) -> Option<Vec<Shared<'_>>> {
    Some(shared(row)?.into_iter().filter(|f| f.master).collect())
}

/// 新旧两张表各去掉没变、也用不着的行。`wanted` 是点名的行和另外要看的行。认不出、证明不了的交 `None`。
fn thinned(old: &str, new: &str, wanted: &BTreeSet<u32>) -> Option<(String, String)> {
    let (a, b) = (split(old)?, split(new)?);
    let mut keep = wanted.clone();
    let (mut i, mut j) = (0, 0);
    while i < a.1.len() || j < b.1.len() {
        let (x, y) = (a.1.get(i), b.1.get(j));
        let r = match (x, y) {
            (Some(x), Some(y)) => x.0.min(y.0),
            (Some(x), None) | (None, Some(x)) => x.0,
            (None, None) => break,
        };
        let (x, y) = (x.filter(|x| x.0 == r), y.filter(|y| y.0 == r));
        if x != y {
            keep.insert(r);
            // 主格变了，拿掉的子格读出来就跟着变：整张核对
            if masters(x.map_or("", |x| x.1))? != masters(y.map_or("", |y| y.1))? {
                return None;
            }
        }
        i += usize::from(x.is_some());
        j += usize::from(y.is_some());
    }
    // 留下的行里有共享公式的子格：主格那一行也留
    let mut groups: BTreeSet<String> = BTreeSet::new();
    for (_, row) in a.1.iter().chain(&b.1).filter(|(r, _)| keep.contains(r)) {
        groups.extend(shared(row)?.into_iter().map(|f| f.group));
    }
    if !groups.is_empty() {
        for (r, row) in &a.1 {
            if row.contains("shared") && masters(row)?.iter().any(|f| groups.contains(&f.group)) {
                keep.insert(*r);
            }
        }
    }
    let join = |(head, rows, tail): Split<'_>| {
        let mut out = String::with_capacity(head.len() + tail.len() + keep.len() * 512);
        out.push_str(head);
        for (_, row) in rows.iter().filter(|(r, _)| keep.contains(r)) {
            out.push_str(row);
        }
        out.push_str(tail);
        out
    };
    Some((join(a), join(b)))
}

/// 换掉几个部件（名字照包里精确的写法），别的照原压缩字节复制。
fn replaced(bytes: &[u8], parts: &HashMap<String, String>) -> Result<Vec<u8>> {
    let bad = |_| Error::VerifyFailed;
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(bad)?;
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for i in 0..zip.len() {
        let f = zip.by_index_raw(i).map_err(bad)?;
        let name = f.name().map_err(bad)?.to_string();
        match parts.get(&name) {
            Some(text) => {
                drop(f);
                out.start_file(name, stored).map_err(bad)?;
                out.write_all(text.as_bytes())
                    .map_err(|_| Error::VerifyFailed)?;
            }
            None => out.raw_copy_file(f).map_err(bad)?,
        }
    }
    Ok(out.finish().map_err(bad)?.into_inner())
}

/// 新旧两份去掉没点名、一个字节不差的行。没有够大的表、用不上时交 `None`。
pub(super) fn reduced(
    before: &[u8],
    after: &[u8],
    request: &Edit,
    max: u64,
) -> Result<Option<(Vec<u8>, Vec<u8>)>> {
    if !crate::edit::only_cells(request) {
        return Ok(None);
    }
    let (old, new) = (Zip::open(before, max)?, Zip::open(after, max)?);
    if !Kept::of(&old, &new)?.stable() {
        return Ok(None);
    }
    let sheets = old.sheets()?;
    let edges = (
        Tables::read(before, max)?.edge_rows(),
        Tables::read(after, max)?.edge_rows(),
    );
    let (mut a, mut b) = (HashMap::new(), HashMap::new());
    for (name, rel) in &sheets {
        let Some(part) = rel.as_ref().and_then(|r| old.name(&r.target)) else {
            continue;
        };
        if new.same_raw(&old, part) {
            continue;
        }
        let (Some(x), Some(y)) = (old.text(part)?, new.text(part)?) else {
            return Ok(None);
        };
        if x.len() < crate::edit::big_sheet() {
            continue;
        }
        let key = name.to_lowercase();
        let mut wanted: BTreeSet<u32> = BTreeSet::new();
        for c in &request.changes {
            let sheet = c.sheet.trim().to_lowercase();
            if sheet == key || (sheet.is_empty() && sheets.len() == 1) {
                let (_, row) = parse_cell(&c.cell).ok_or(Error::VerifyFailed)?;
                wanted.insert(row);
            }
        }
        for rows in [edges.0.get(&key), edges.1.get(&key)].into_iter().flatten() {
            wanted.extend(rows);
        }
        let Some((x, y)) = thinned(&x, &y, &wanted) else {
            return Ok(None);
        };
        a.insert(part.to_string(), x);
        b.insert(part.to_string(), y);
    }
    if a.is_empty() {
        return Ok(None);
    }
    Ok(Some((replaced(before, &a)?, replaced(after, &b)?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(rows: &str) -> String {
        format!("<worksheet><sheetData>{rows}</sheetData><x/></worksheet>")
    }

    #[test]
    fn only_rows_that_are_byte_for_byte_the_same_are_dropped() {
        let row = |r: u32, v: &str| format!("<row r=\"{r}\"><c r=\"A{r}\"><v>{v}</v></c></row>");
        let old = sheet(&format!("{}{}{}", row(1, "1"), row(2, "2"), row(3, "3")));
        let want = BTreeSet::from([2]);
        // 点了第 2 行，第 3 行悄悄变了、多出第 4 行：都留下来逐格比
        let new = sheet(&format!(
            "{}{}{}{}",
            row(1, "1"),
            row(2, "9"),
            row(3, "4"),
            row(4, "5")
        ));
        let (a, b) = thinned(&old, &new, &want).unwrap();
        assert_eq!(a, sheet(&format!("{}{}", row(2, "2"), row(3, "3"))));
        assert_eq!(
            b,
            sheet(&format!("{}{}{}", row(2, "9"), row(3, "4"), row(4, "5")))
        );
        // 少了一行也留
        let (a, b) = thinned(&old, &sheet(&row(2, "2")), &want).unwrap();
        assert_eq!((a, b), (old.clone(), sheet(&row(2, "2"))));
        for odd in ["<!-- </row> -->", "<row><c/></row>", "x"] {
            assert_eq!(thinned(&sheet(odd), &sheet(odd), &want), None, "{odd}");
        }
    }

    #[test]
    fn a_changed_shared_master_is_checked_whole() {
        let rows = |master: &str| {
            sheet(&format!(
                "<row r=\"1\"><c r=\"A1\">{master}</c><c r=\"B1\"/></row><row r=\"2\"><c r=\"A2\"><f t=\"shared\" si=\"0\"/></c></row><row r=\"3\"><c r=\"A3\"/></row>"
            ))
        };
        let old = rows("<f t=\"shared\" ref=\"A1:A2\" si=\"0\">C1</f>");
        assert_eq!(thinned(&old, &rows("<v>1</v>"), &BTreeSet::from([1])), None);
        // 点名的行里有子格：主格那一行也留着
        let (a, _) = thinned(&old, &old, &BTreeSet::from([2])).unwrap();
        assert!(a.contains("r=\"A1\"") && a.contains("r=\"A2\"") && !a.contains("r=\"A3\""));
    }
}
