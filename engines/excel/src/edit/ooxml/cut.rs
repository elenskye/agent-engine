//! 大表只改几格（`docs/decisions.md`「大表」）：用不着的行不解析、不进模型，原来的字节留在 [`Cut`] 里，写出时原样
//! 放回去。留下来照旧解析的只有要改的行、表格对象的表头行和汇总行、透视表数据源的表头行、带数组公式和模拟运算表
//! 的行，和要用到的共享公式主格那一行。行的边界自己扫一遍，有一处认不出（注释、没写行号、次序乱）就整张照旧读。
use super::*;
use memchr::{memchr, memmem};

/// 一行在表 XML 里的位置，和它第一格、最后一格的列号（没有格子是 0）。
#[derive(Debug, Clone, Copy, PartialEq)]
struct Line {
    r: u32,
    start: usize,
    end: usize,
    first: u32,
    last: u32,
}

/// 一张表没解析的行。
#[derive(Debug, Clone)]
pub(super) struct Cut {
    xml: String,
    rows: Vec<Line>,
    /// 解析进模型的行：第几个 → 解析出来几格。
    taken: HashMap<usize, usize>,
    /// 共享公式的组 → 主格在第几个。
    masters: HashMap<u32, usize>,
}

/// 扫出来的行：`<sheetData>` 里面的起止、每一行、一定要解析的（数组公式、模拟运算表）、共享公式的主格。
#[derive(Debug, PartialEq)]
struct Index {
    body: (usize, usize),
    rows: Vec<Line>,
    needed: Vec<usize>,
    masters: HashMap<u32, usize>,
}

/// 从 `at` 起的开始标签（到 `>` 为止，含）。
fn tag_at(xml: &str, at: usize) -> Option<&str> {
    let end = at + memchr(b'>', &xml.as_bytes()[at..])?;
    Some(&xml[at..=end])
}

fn value<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
    value_span(tag, key).map(|(a, b)| &tag[a..b])
}

/// 工作表的主命名空间。
const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

fn index(xml: &str) -> Option<Index> {
    const OPEN: &str = "<sheetData>";
    let b = xml.as_bytes();
    let body = memmem::find(b, OPEN.as_bytes())? + OPEN.len();
    // 主命名空间另有带前缀的声明：格子可能写成 `<x:c>`，这里认不出
    if xml[..body].matches(MAIN).count() != 1 {
        return None;
    }
    let mut out = Index {
        body: (body, body),
        rows: vec![],
        needed: vec![],
        masters: HashMap::new(),
    };
    let mut i = body;
    loop {
        while b.get(i)?.is_ascii_whitespace() {
            i += 1;
        }
        if b[i..].starts_with(b"</sheetData>") {
            out.body.1 = i;
            return Some(out);
        }
        if !b[i..].starts_with(b"<row ") {
            return None;
        }
        let start = i;
        let tag = tag_at(xml, i)?;
        let r: u32 = value(tag, "r")?.parse().ok()?;
        if r == 0 || r > MAX_ROW || out.rows.last().is_some_and(|l| l.r >= r) {
            return None;
        }
        i += tag.len();
        let (mut first, mut last) = (None, None);
        if !tag.ends_with("/>") {
            loop {
                i += memchr(b'<', &b[i..])?;
                match (b.get(i + 1)?, b.get(i + 2)?) {
                    (b'/', _) if b[i..].starts_with(b"</row>") => {
                        i += "</row>".len();
                        break;
                    }
                    (b'!' | b'?', _) | (b'c' | b'f', b'\t' | b'\r' | b'\n') => return None,
                    (b'c', b'>' | b'/') => return None,
                    (b'c', b' ') => {
                        first = first.or(Some(i));
                        last = Some(i);
                    }
                    (b'f', b' ') => {
                        let tag = tag_at(xml, i)?;
                        match value(tag, "t") {
                            None | Some("normal") => {}
                            Some("shared") if value(tag, "ref").is_some() => {
                                let si = value(tag, "si")?.parse().ok()?;
                                out.masters.insert(si, out.rows.len());
                            }
                            Some("shared") => {}
                            Some(_) => out.needed.push(out.rows.len()),
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
        }
        let col = |at: Option<usize>| -> Option<u32> {
            let Some(at) = at else { return Some(0) };
            let (col, row) = parse_addr(value(tag_at(xml, at)?, "r")?)?;
            (row == r).then_some(col)
        };
        out.rows.push(Line {
            r,
            start,
            end: i,
            first: col(first)?,
            last: col(last)?,
        });
    }
}

/// 照 `cells`（要改的格）读一张表。不够大、认不出行、要改共享公式的主格（它的子格要
/// 展开）时整张读。
pub(super) fn parse_some(
    name: String,
    part: String,
    xml: String,
    rels: Option<&str>,
    cells: &[(u32, u32)],
    cancel: Option<&Cancel>,
) -> Result<Sheet, String> {
    let index = (xml.len() >= crate::edit::big_sheet())
        .then(|| index(&xml))
        .flatten();
    let Some(index) = index else {
        return parse_sheet(name, part, &xml, rels, cancel);
    };
    let bare = format!("{}{}", &xml[..index.body.0], &xml[index.body.1..]);
    let mut sheet = parse_sheet(name, part, &bare, rels, cancel)?;
    sheet.cut = Some(Cut {
        xml,
        rows: index.rows,
        taken: HashMap::new(),
        masters: index.masters,
    });
    for k in index.needed {
        sheet.take_line(k)?;
    }
    for (_, r) in cells {
        sheet.take_row(*r)?;
    }
    for &(col, row) in cells {
        let shared = sheet
            .rows
            .binary_search_by_key(&row, |r| r.r)
            .ok()
            .and_then(|k| sheet.rows[k].cells.iter().find(|c| c.col == col))
            .and_then(|c| c.f.as_ref())
            .filter(|f| f.kind == FKind::Shared);
        let Some(f) = shared else { continue };
        if !f.text.is_empty() {
            let xml = sheet.cut.take().map(|c| c.xml).unwrap_or_default();
            return parse_sheet(sheet.name, sheet.part, &xml, rels, cancel);
        }
        // 预览要写出原来的公式：主格那一行也读进来
        let master = f.si.and_then(|si| sheet.cut.as_ref()?.masters.get(&si));
        if let Some(&k) = master {
            sheet.take_line(k)?;
        }
    }
    Ok(sheet)
}

/// 这一批不碰的大表：不读，只占着位置（名字、部件）。
pub(super) fn unread(name: String, part: String) -> Sheet {
    Sheet {
        name,
        part,
        protected: false,
        pfx: String::new(),
        head: String::new(),
        rows: vec![],
        tail: String::new(),
        merged: vec![],
        fixed: vec![],
        cols: vec![],
        ext_formulas: vec![],
        legacy: None,
        notes: vec![],
        note_parts: NoteParts::default(),
        changed: false,
        cut: None,
    }
}

impl Sheet {
    /// 第 `r` 行要用到：还没解析的解析进来。
    pub(super) fn take_row(&mut self, r: u32) -> Result<(), String> {
        let at = self
            .cut
            .as_ref()
            .and_then(|c| c.rows.binary_search_by_key(&r, |l| l.r).ok());
        at.map_or(Ok(()), |k| self.take_line(k))
    }

    fn take_line(&mut self, k: usize) -> Result<(), String> {
        let Some(cut) = self.cut.as_mut().filter(|c| !c.taken.contains_key(&k)) else {
            return Ok(());
        };
        let line = cut.rows[k];
        let xml = &cut.xml[line.start..line.end];
        let mut reader = Reader::from_str(xml);
        let row = match reader.read_event().map_err(|_| bad())? {
            Event::Start(e) => {
                let mut row = row_of(&e, line.r - 1)?;
                read_cells(&mut reader, xml, &mut row)?;
                row
            }
            Event::Empty(e) => row_of(&e, line.r - 1)?,
            _ => return Err(bad()),
        };
        cut.taken.insert(k, row.cells.len());
        let at = self.rows.partition_point(|r| r.r < line.r);
        self.rows.insert(at, row);
        Ok(())
    }
}

impl Cut {
    /// 写回表的行：没解析的、解析了没改的原样（连着的一段一段抄），别的用 `write` 写。
    pub(super) fn write(&self, rows: &[Row], out: &mut String, write: &dyn Fn(&Row, &mut String)) {
        // 换成新写法的行：(行号, 原来在第几个, 行)
        let mut fresh = rows.iter().filter(|r| match self.at(r.r) {
            Some(k) => {
                r.cells.iter().any(|c| c.raw.is_none())
                    || self.taken.get(&k) != Some(&r.cells.len())
            }
            None => true,
        });
        let mut next = fresh.next();
        let mut from = 0;
        while let Some(row) = next {
            let to = self.rows.partition_point(|l| l.r < row.r);
            self.copy(from..to, out);
            write(row, out);
            from = to + usize::from(self.at(row.r).is_some());
            next = fresh.next();
        }
        self.copy(from..self.rows.len(), out);
    }

    fn at(&self, r: u32) -> Option<usize> {
        self.rows.binary_search_by_key(&r, |l| l.r).ok()
    }

    fn copy(&self, lines: std::ops::Range<usize>, out: &mut String) {
        if let (Some(a), Some(b)) = (self.rows.get(lines.start), lines.end.checked_sub(1))
            && lines.start <= b
        {
            out.push_str(&self.xml[a.start..self.rows[b].end]);
        }
    }

    /// 没解析的行有多少字节（预留输出的地方）。
    pub(super) fn len(&self) -> usize {
        self.xml.len()
    }

    /// 没解析的行里用到的范围：(首列, 首行, 末列, 末行)。
    pub(super) fn used(&self) -> Option<(u32, u32, u32, u32)> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(k, l)| l.first > 0 && !self.taken.contains_key(k))
            .map(|(_, l)| (l.first, l.r, l.last, l.r))
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
    }
}

#[cfg(all(test, feature = "samples"))]
mod tests {
    use super::*;

    const HEAD: &str = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><dimension ref=\"A1:B9\"/><sheetData>";
    const TAIL: &str = "</sheetData><pageMargins left=\"1\"/></worksheet>";

    fn sheet(rows: &str) -> String {
        format!("{HEAD}{rows}{TAIL}")
    }

    fn read(xml: &str, cells: &[(u32, u32)]) -> Sheet {
        crate::edit::with_big_sheet(0, || {
            parse_some("表".into(), "p".into(), xml.into(), None, cells, None).unwrap()
        })
    }

    const FIVE: &str = "<row r=\"1\" spans=\"1:2\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"B1\"><v>1</v></c></row>\n<row r=\"3\" spans=\"1:2\"/><row r=\"5\" spans=\"1:2\"><c r=\"B5\"><f t=\"array\" ref=\"B5:B6\">A1:A2</f><v>2</v></c></row><row r=\"6\" spans=\"1:2\"><c r=\"C6\"/></row><row r=\"9\"><c r=\"A9\"><v>1</v></c></row>";

    #[test]
    fn only_the_wanted_rows_are_read() {
        let xml = sheet(FIVE);
        let s = read(&xml, &[(1, 6), (1, 1)]);
        // 第 5 行有数组公式，也要
        assert_eq!(s.rows.iter().map(|r| r.r).collect::<Vec<_>>(), [1, 5, 6]);
        assert_eq!(s.cut.as_ref().unwrap().used(), Some((1, 9, 1, 9)));
        // 没改：只有已使用范围照实写，行一字不差
        assert_eq!(s.xml(), xml.replace("A1:B9", "A1:C9"));
    }

    #[test]
    fn a_changed_row_goes_back_in_its_place() {
        let mut s = read(&sheet(FIVE), &[(1, 6), (1, 7), (1, 12)]);
        for (at, x) in [((1, 6), 7.0), ((1, 7), 8.0), ((1, 12), 9.0)] {
            s.put(&mut Styles::default(), false, at, Typed::Num(x));
        }
        let xml = s.xml();
        let row = |r: u32, x: u32| format!("<row r=\"{r}\"><c r=\"A{r}\"><v>{x}</v></c></row>");
        assert_eq!(
            xml,
            sheet(&FIVE.replace(
                "<row r=\"6\" spans=\"1:2\"><c r=\"C6\"/></row>",
                &format!(
                    "<row r=\"6\"><c r=\"A6\"><v>7</v></c><c r=\"C6\"/></row>{}",
                    row(7, 8)
                )
            ))
            .replace("A1:B9", "A1:C12")
            .replace("</sheetData>", &format!("{}</sheetData>", row(12, 9)))
        );
    }

    #[test]
    fn shared_masters_and_odd_sheets_are_read_whole() {
        let shared = "<row r=\"1\"><c r=\"A1\"><f t=\"shared\" ref=\"A1:A3\" si=\"0\">B1</f></c></row><row r=\"2\"><c r=\"A2\"><f t=\"shared\" si=\"0\"/></c></row><row r=\"3\"><c r=\"A3\"><f t=\"shared\" si=\"0\"/></c></row>";
        assert!(read(&sheet(shared), &[(1, 1)]).cut.is_none());
        // 改子格：主格那一行一起读
        let s = read(&sheet(shared), &[(1, 3)]);
        assert_eq!(s.rows.iter().map(|r| r.r).collect::<Vec<_>>(), [1, 3]);
        for odd in [
            "<!-- 注释 --><row r=\"1\"/>",
            "<row r=\"1\"><!-- </row> --><c r=\"A1\"/></row>",
            "<row><c r=\"A1\"/></row>",
            "<row r=\"2\"/><row r=\"1\"/>",
            "<row r=\"1\"><c><v>1</v></c></row>",
            "<row r=\"1\"><c r=\"A2\"/></row>",
            "<x/><row r=\"1\"/>",
        ] {
            assert_eq!(index(&sheet(odd)), None, "{odd}");
        }
    }
}
