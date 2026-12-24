//! 测试用的假 Excel（feature `samples`）：让清单的例子和测试不开真的 Excel 也能把「重算、出页图」走通。
//! 只会算同一张表里的数字、格子、`+ - * /`、括号和 `SUM(区域)`，除以 0 得 `#DIV/0!`，写着 `#REF!` 的得 `#REF!`；
//! 别的公式（跨表、别的函数、共享公式的从属格）留着文件里存的值。格子有值的表各排一页，页上只画一个框和表的序号。
//! 真 Excel 的验收在 `tests/office.rs`（`#[ignore]`）。

use crate::addr::parse_cell;
use crate::pkg::{Package, Repack, repack};
use crate::{Book, Open, Result, SheetKind};
use std::collections::HashMap;

/// 一格算出来的：数，或错误值。
#[derive(Clone, Debug, PartialEq)]
enum Got {
    Num(f64),
    Err(&'static str),
}

/// 交回「Excel 存过」的样子：能算的公式格写上新值，工作簿不再要求打开时重算。
pub(super) fn recalc(copy: &[u8], open: &Open<'_>) -> Result<Vec<u8>> {
    let pkg = Package::open(copy, open.limits.max_part)?;
    let mut job = Repack::default();
    for sheet in pkg.sheets(open.cancel)? {
        let Some(part) = sheet.part else { continue };
        let Some(xml) = pkg.read(&part)? else {
            continue;
        };
        job.replaced.insert(part, sheet_xml(&xml));
    }
    let wb = pkg.workbook_path()?;
    let workbook = pkg.read(&wb)?.ok_or_else(crate::pkg::damaged)?;
    job.replaced.insert(
        wb,
        workbook.replace("fullCalcOnLoad=\"1\"", "fullCalcOnLoad=\"0\""),
    );
    let out = repack(copy, job, open.cancel)?;
    refresh_pivots(&out, open)
}

/// 透视表：只刷新最简单的（打开时刷新的缓存、数据源是表加范围或表格对象，一个行字段，没有列字段、筛选、
/// 分组，一个求和或计数的值字段），照紧凑布局写「行标签 | 显示名」、每个值一行（按数据源里出现的先后）、
/// 「总计」，改 `location`。别的留着不刷新（测「没刷新出来」那条路）。引擎本身从不汇总。
fn refresh_pivots(bytes: &[u8], open: &Open<'_>) -> Result<Vec<u8>> {
    use crate::edit::ooxml::{Put, put_cells};
    use crate::xml::patch::parse;
    let pkg = Package::open(bytes, open.limits.max_part)?;
    let book = crate::Book::open(bytes, open)?;
    let mut cells: Vec<(String, u32, u32, Put)> = vec![];
    let mut job = Repack::default();
    for sheet in pkg.sheets(open.cancel)? {
        let Some(part) = &sheet.part else { continue };
        for rel in pkg.rels(part)? {
            if rel.external || rel.kind != "pivotTable" {
                continue;
            }
            let Some(xml) = pkg.read(&rel.target)? else {
                continue;
            };
            let Some(cache) = pkg
                .rels(&rel.target)?
                .into_iter()
                .find(|r| r.kind == "pivotCacheDefinition")
            else {
                continue;
            };
            let Some(cxml) = pkg.read(&cache.target)? else {
                continue;
            };
            let (Some(pt), Some(c)) = (parse(&xml), parse(&cxml)) else {
                continue;
            };
            let count = |list: &str| pt.child(list).map_or(0, |l| l.children.len());
            if c.attr("refreshOnLoad") != Some("1")
                || count("rowFields") != 1
                || count("colFields") != 0
                || count("pageFields") != 0
                || count("dataFields") != 1
                || cxml.contains("fieldGroup")
            {
                continue;
            }
            let field = |list: &str, key: &str| -> Option<usize> {
                pt.child(list)?.children.first()?.attr(key)?.parse().ok()
            };
            let (Some(row_f), Some(data_f)) = (field("rowFields", "x"), field("dataFields", "fld"))
            else {
                continue;
            };
            let data = pt.child("dataFields").and_then(|d| d.children.first());
            let shown = data
                .and_then(|d| d.attr("name"))
                .unwrap_or_default()
                .to_string();
            let counting = data.and_then(|d| d.attr("subtotal")) == Some("count");
            if data
                .and_then(|d| d.attr("subtotal"))
                .is_some_and(|s| s != "count")
            {
                continue;
            }
            // 数据源：表加范围，或表格对象（按名字找）
            let Some(ws) = c.path(&["cacheSource", "worksheetSource"]) else {
                continue;
            };
            let found = match (ws.attr("sheet"), ws.attr("ref"), ws.attr("name")) {
                (Some(s), Some(r), None) => crate::addr::Area::parse(r).map(|a| (s.to_string(), a)),
                (None, None, Some(n)) => book.tables().into_iter().find_map(|t| {
                    t.name.eq_ignore_ascii_case(n).then(|| {
                        let mut a = t.area;
                        a.last_row -= t.totals_row as u32;
                        (t.sheet.clone(), a)
                    })
                }),
                _ => None,
            };
            let Some((src_sheet, area)) = found else {
                continue;
            };
            let Ok(src) = book.sheet(&src_sheet) else {
                continue;
            };
            let mut keys: Vec<(String, f64)> = vec![];
            for r in area.first_row + 1..=area.last_row {
                let key = src
                    .cell(area.first_col + row_f as u32, r)
                    .map(|x| x.display())
                    .unwrap_or_default();
                let v = src.cell(area.first_col + data_f as u32, r);
                let add = match v.map(|x| &x.value) {
                    _ if counting => v.is_some_and(|x| !x.display().is_empty()) as u8 as f64,
                    Some(crate::Value::Number(x)) => *x,
                    _ => 0.0,
                };
                match keys.iter_mut().find(|(k, _)| *k == key) {
                    Some(k) => k.1 += add,
                    None => keys.push((key, add)),
                }
            }
            let Some(loc) = pt.child("location") else {
                continue;
            };
            let Some((c0, r0)) = loc
                .attr("ref")
                .and_then(|r| r.split(':').next())
                .and_then(parse_cell)
            else {
                continue;
            };
            let name = sheet.name.clone();
            cells.push((name.clone(), c0, r0, Put::Text("行标签".into())));
            cells.push((name.clone(), c0 + 1, r0, Put::Text(shown)));
            let mut total = 0.0;
            for (i, (k, v)) in keys.iter().enumerate() {
                let r = r0 + 1 + i as u32;
                cells.push((name.clone(), c0, r, Put::Text(k.clone())));
                cells.push((name.clone(), c0 + 1, r, Put::Number(*v)));
                total += v;
            }
            let last = r0 + 1 + keys.len() as u32;
            cells.push((name.clone(), c0, last, Put::Text("总计".into())));
            cells.push((name, c0 + 1, last, Put::Number(total)));
            let old = loc.tag(&xml);
            let new_ref = format!(
                "{}:{}",
                crate::addr::cell_name(c0, r0),
                crate::addr::cell_name(c0 + 1, last)
            );
            let tag = old.replacen(
                &format!("ref=\"{}\"", loc.attr("ref").unwrap_or_default()),
                &format!("ref=\"{new_ref}\""),
                1,
            );
            job.replaced
                .insert(rel.target.clone(), xml.replacen(old, &tag, 1));
        }
    }
    if cells.is_empty() {
        return Ok(bytes.to_vec());
    }
    job.replaced
        .extend(put_cells(bytes, open.limits.max_part, open.cancel, cells)?);
    repack(bytes, job, open.cancel)
}

/// 一格在原文里的位置和要用的东西。
struct Raw {
    span: (usize, usize),
    at: (u32, u32),
    /// `<f …>…</f>` 原样；共享公式的从属格（没有公式文字）是 `None`。
    f: Option<(String, String)>,
    value: Option<f64>,
}

fn sheet_xml(xml: &str) -> String {
    let cells = scan(xml);
    let mut values: HashMap<(u32, u32), Got> = cells
        .iter()
        .filter_map(|c| c.value.map(|v| (c.at, Got::Num(v))))
        .collect();
    // 几遍：按先后算不全的（引用后面的格子）下一遍补上
    let mut got: HashMap<(u32, u32), Got> = HashMap::new();
    for _ in 0..4 {
        for c in &cells {
            let Some((_, text)) = &c.f else { continue };
            if let Some(v) = eval(text, &values) {
                values.insert(c.at, v.clone());
                got.insert(c.at, v);
            }
        }
    }
    let mut out = String::with_capacity(xml.len());
    let mut last = 0;
    for c in &cells {
        let (Some((ftag, _)), Some(v)) = (&c.f, got.get(&c.at)) else {
            continue;
        };
        let open_tag = &xml[c.span.0..];
        let head_end = open_tag.find('>').unwrap_or(0) + c.span.0;
        let mut head = xml[c.span.0..head_end].trim_end_matches('/').to_string();
        head = drop_attr(&head, "t");
        let (t, v) = match v {
            Got::Num(x) => (String::new(), crate::value::number_text(*x)),
            Got::Err(e) => (" t=\"e\"".to_string(), (*e).to_string()),
        };
        out.push_str(&xml[last..c.span.0]);
        out.push_str(&format!("{head}{t}>{ftag}<v>{v}</v></c>"));
        last = c.span.1;
    }
    out.push_str(&xml[last..]);
    out
}

fn drop_attr(head: &str, name: &str) -> String {
    let key = format!(" {name}=\"");
    match head.find(&key) {
        Some(at) => {
            let rest = &head[at + key.len()..];
            let end = rest
                .find('"')
                .map_or(head.len(), |e| at + key.len() + e + 1);
            format!("{}{}", &head[..at], &head[end..])
        }
        None => head.to_string(),
    }
}

/// 找出每个 `<c …>…</c>`、`<c …/>`：地址、公式、数值。
fn scan(xml: &str) -> Vec<Raw> {
    let mut out = vec![];
    let mut from = 0;
    while let Some(i) = xml[from..].find("<c ") {
        let start = from + i;
        let Some(gt) = xml[start..].find('>').map(|g| start + g) else {
            break;
        };
        let head = &xml[start..gt];
        let (end, body) = if head.ends_with('/') {
            (gt + 1, "")
        } else {
            match xml[gt..].find("</c>") {
                Some(e) => (gt + e + 4, &xml[gt + 1..gt + e]),
                None => break,
            }
        };
        from = end;
        let Some(r) = attr(head, "r") else { continue };
        let Some(at) = parse_cell(&r) else { continue };
        let numeric = matches!(attr(head, "t").as_deref(), None | Some("n"));
        let value = numeric
            .then(|| between(body, "<v>", "</v>").and_then(|v| v.trim().parse().ok()))
            .flatten();
        let f = body.find("<f").and_then(|fs| {
            let rest = &body[fs..];
            if let Some(close) = rest.find("</f>") {
                let tag = &rest[..close + 4];
                let text = &tag[tag.find('>')? + 1..close];
                (!text.trim().is_empty()).then(|| (tag.to_string(), unescape(text)))
            } else {
                None
            }
        });
        out.push(Raw {
            span: (start, end),
            at,
            f,
            value,
        });
    }
    out
}

fn attr(head: &str, name: &str) -> Option<String> {
    let key = format!(" {name}=\"");
    let at = head.find(&key)? + key.len();
    Some(head[at..at + head[at..].find('"')?].to_string())
}

fn between<'a>(s: &'a str, a: &str, b: &str) -> Option<&'a str> {
    let i = s.find(a)? + a.len();
    Some(&s[i..i + s[i..].find(b)?])
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// 算一条公式；有不会的（跨表、别的函数）交 `None`。
fn eval(text: &str, values: &HashMap<(u32, u32), Got>) -> Option<Got> {
    let tokens: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut p = Parser {
        s: &tokens,
        i: 0,
        values,
    };
    let v = p.expr()?;
    (p.i == tokens.len()).then_some(v)
}

struct Parser<'a> {
    s: &'a [char],
    i: usize,
    values: &'a HashMap<(u32, u32), Got>,
}

fn op(a: Got, b: Got, f: impl Fn(f64, f64) -> Got) -> Got {
    match (a, b) {
        (Got::Err(e), _) | (_, Got::Err(e)) => Got::Err(e),
        (Got::Num(x), Got::Num(y)) => f(x, y),
    }
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    fn expr(&mut self) -> Option<Got> {
        let mut v = self.term()?;
        while let Some(c @ ('+' | '-')) = self.peek() {
            self.i += 1;
            let r = self.term()?;
            v = op(v, r, |x, y| Got::Num(if c == '+' { x + y } else { x - y }));
        }
        Some(v)
    }

    fn term(&mut self) -> Option<Got> {
        let mut v = self.factor()?;
        while let Some(c @ ('*' | '/')) = self.peek() {
            self.i += 1;
            let r = self.factor()?;
            v = op(v, r, |x, y| match c {
                '*' => Got::Num(x * y),
                _ if y == 0.0 => Got::Err("#DIV/0!"),
                _ => Got::Num(x / y),
            });
        }
        Some(v)
    }

    fn factor(&mut self) -> Option<Got> {
        match self.peek()? {
            '-' => {
                self.i += 1;
                Some(match self.factor()? {
                    Got::Num(x) => Got::Num(-x),
                    e => e,
                })
            }
            '(' => {
                self.i += 1;
                let v = self.expr()?;
                (self.peek()? == ')').then(|| self.i += 1)?;
                Some(v)
            }
            '#' => {
                let word: String = self.s[self.i..].iter().take(5).collect();
                (word == "#REF!").then(|| {
                    self.i += 5;
                    Got::Err("#REF!")
                })
            }
            c if c.is_ascii_digit() || c == '.' => {
                let start = self.i;
                while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
                    self.i += 1;
                }
                let n: String = self.s[start..self.i].iter().collect();
                n.parse().ok().map(Got::Num)
            }
            c if c.is_ascii_alphabetic() || c == '$' => {
                let word = self.word();
                if word.eq_ignore_ascii_case("SUM") && self.peek() == Some('(') {
                    self.i += 1;
                    let (a, b) = (self.cell()?, {
                        (self.peek()? == ':').then(|| self.i += 1)?;
                        self.cell()?
                    });
                    (self.peek()? == ')').then(|| self.i += 1)?;
                    return Some(self.sum(a, b));
                }
                let at = parse_cell(&word.replace('$', ""))?;
                Some(self.value(at))
            }
            _ => None,
        }
    }

    fn word(&mut self) -> String {
        let start = self.i;
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '$')
        {
            self.i += 1;
        }
        self.s[start..self.i].iter().collect()
    }

    fn cell(&mut self) -> Option<(u32, u32)> {
        parse_cell(&self.word().replace('$', ""))
    }

    fn value(&self, at: (u32, u32)) -> Got {
        self.values.get(&at).cloned().unwrap_or(Got::Num(0.0))
    }

    fn sum(&self, a: (u32, u32), b: (u32, u32)) -> Got {
        let mut total = 0.0;
        for col in a.0.min(b.0)..=a.0.max(b.0) {
            for row in a.1.min(b.1)..=a.1.max(b.1) {
                match self.values.get(&(col, row)) {
                    Some(Got::Num(x)) => total += x,
                    Some(Got::Err(e)) => return Got::Err(e),
                    None => {}
                }
            }
        }
        Got::Num(total)
    }
}

/// 每张表一页的 PDF。工作表里没有一格有值的导不出来：空表就这样，只有图、只有没结果的公式的借它试导出失败。
pub(super) fn print(
    copy: &[u8],
    open: &Open<'_>,
    sheets: &[String],
) -> Result<Vec<Option<Vec<u8>>>> {
    let book = Book::open(copy, open)?;
    let one = |(k, name): (usize, &String)| {
        let i = book.index(name)?;
        let shown = book.sheets[i].kind != SheetKind::Worksheet
            || (book.sheet_at(i)?.rows.iter()).any(|r| r.cells.iter().any(|c| !c.value.is_empty()));
        Ok(shown.then(|| pdf(k + 1)))
    };
    sheets.iter().enumerate().map(one).collect()
}

/// 一页 A4：一个框，框里写表的序号（只用 ASCII，免得要字体）。
fn pdf(n: usize) -> Vec<u8> {
    let content = format!("0.5 w 72 700 451 70 re S BT /F1 24 Tf 90 725 Td (Sheet {n}) Tj ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![];
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn got(text: &str, cells: &[((u32, u32), f64)]) -> Option<Got> {
        let values = cells.iter().map(|(a, v)| (*a, Got::Num(*v))).collect();
        eval(text, &values)
    }

    #[test]
    fn sums_arithmetic_and_errors() {
        assert_eq!(
            got("SUM(B2:B3)", &[((2, 2), 3200.0), ((2, 3), 120.5)]),
            Some(Got::Num(3320.5))
        );
        assert_eq!(got("$B$2*2+1", &[((2, 2), 3.0)]), Some(Got::Num(7.0)));
        assert_eq!(got("B2/C2", &[((2, 2), 3.0)]), Some(Got::Err("#DIV/0!")));
        assert_eq!(got("#REF!+1", &[]), Some(Got::Err("#REF!")));
        assert_eq!(got("'预算 表'!B6*2", &[]), None);
        assert_eq!(got("AVERAGE(B2:B3)", &[]), None);
    }

    #[test]
    fn writes_values_and_error_types_into_the_cells() {
        let xml = r#"<sheetData><row r="1"><c r="A1"><v>2</v></c><c r="B1" t="str"><f>A1*3</f><v>old</v></c><c r="C1"><f>A1/0</f></c></row></sheetData>"#;
        let out = sheet_xml(xml);
        assert!(
            out.contains(r#"<c r="B1"><f>A1*3</f><v>6</v></c>"#),
            "{out}"
        );
        assert!(
            out.contains(r#"<c r="C1" t="e"><f>A1/0</f><v>#DIV/0!</v></c>"#),
            "{out}"
        );
    }
}
