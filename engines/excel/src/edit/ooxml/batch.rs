//! 规划查找替换、填充、排序、备注、超链接：每一项换成待执行的操作、它点到的格子（一批里两项点到同一格拒绝）、
//! 预览和提醒；写不了的在这里拒绝。位置都按改之前读到的。
use super::*;
use crate::edit::{Direction, Fill, Kind, LinkEdit, NoteEdit, Replace, ReplaceIn, Report, Sort};
use crate::format::Target;

/// 一处查找替换最多改几格；一处填充最多填几格。
pub(crate) const MAX_REPLACED: usize = 10_000;
pub(super) const MAX_FILLED: u64 = 100_000;
/// 一处排序最多动几格（收到有内容的最后一行、最后一列以后算）；一批里查找替换、填充、排序一共最多动几格。
pub(super) const MAX_SORTED: u64 = 1_000_000;
pub(crate) const MAX_BATCH_CELLS: u64 = 1_000_000;

/// 一块格子：(首列, 首行, 末列, 末行)。
pub(super) type Rect = (u32, u32, u32, u32);
/// 预览列几格。
const SHOWN: usize = 50;

/// 规划好的一项。
#[derive(Default)]
pub(super) struct Item {
    pub(super) ops: Vec<Op>,
    /// 点到的格子：(表序号, 一块)。填充、排序记成一块，不逐格记。
    pub(super) cells: Vec<(usize, Rect)>,
    /// 动到几格（算进一批的总数）。
    pub(super) size: u64,
    /// 这一项的 items、预览和提醒（`op`、`index` 由 `edit_book` 填）。
    pub(super) report: Report,
}

/// 这一项里的一处（`op`、`index` 由 `edit_book` 填）。
fn piece(kind: Kind, sheet: &str, at: impl Into<String>) -> crate::edit::Item {
    crate::edit::Item::new("", 0, kind, sheet, at)
}

/// 查找替换：`hay` 里的 `find` 都换成 `with`；`whole` 时整格等于才换。没找到交 `None`。
pub(crate) fn replaced_text(
    hay: &str,
    find: &str,
    with: &str,
    match_case: bool,
    whole: bool,
) -> Option<String> {
    let same = |a: char, b: char| a == b || (!match_case && a.to_lowercase().eq(b.to_lowercase()));
    let h: Vec<char> = hay.chars().collect();
    let f: Vec<char> = find.chars().collect();
    if f.is_empty() {
        return None;
    }
    if whole {
        return (h.len() == f.len() && h.iter().zip(&f).all(|(a, b)| same(*a, *b)))
            .then(|| with.to_string());
    }
    let mut out = String::with_capacity(hay.len());
    let (mut i, mut hit) = (0, false);
    while i < h.len() {
        if i + f.len() <= h.len() && h[i..i + f.len()].iter().zip(&f).all(|(a, b)| same(*a, *b)) {
            out.push_str(with);
            i += f.len();
            hit = true;
        } else {
            out.push(h[i]);
            i += 1;
        }
    }
    hit.then_some(out)
}

/// 排序时一格的值。比较照 Excel：数 < 文字 < 逻辑值 < 错误值，空格子总在最后。
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Key {
    Num(f64),
    Text((Vec<u8>, Vec<u8>)),
    Bool(bool),
    Error,
    Blank,
}

/// 文字的排序键：(先比的, 都一样再比的)。先比的不分大小写、重音、全角半角，没有连字符和撇号；ASCII 照
/// `SORT_ORDER`，汉字照 GBK 编码（繁体先换成简体；GB2312 一级字就是拼音序），GBK 写不出的排在后面。再比的是原来的
/// 写法，和先比的没有差别时为空，所以「coop」在「co-op」前面。
pub(super) fn text_key(text: &str) -> (Vec<u8>, Vec<u8>) {
    let mut first = Vec::with_capacity(text.len() * 2);
    let mut plain = true;
    let coded = |c: char, out: &mut Vec<u8>| {
        if let Some(at) = crate::value::SORT_ORDER.find(c) {
            return out.push(0x20 + at as u8);
        }
        let mut buf = [0u8; 4];
        let (bytes, _, bad) = encoding_rs::GBK.encode(c.encode_utf8(&mut buf));
        if bad {
            out.push(0xFF);
            out.extend((c as u32).to_be_bytes());
        } else {
            out.extend_from_slice(&bytes);
        }
    };
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            '-' | '\'' => plain = false,
            _ if c.is_ascii() || common_han(c) => coded(c, &mut first),
            _ => {
                let mut buf = [0u8; 4];
                let folded = engine_core::find::normalize(c.encode_utf8(&mut buf)).text;
                plain &= folded.chars().eq([c]);
                match folded.as_str() {
                    "" if c.is_whitespace() => coded(' ', &mut first),
                    // 别的横线、撇号不是连字符，不能当它不存在
                    "-" | "'" => coded(c, &mut first),
                    _ => folded.chars().for_each(|c| coded(c, &mut first)),
                }
            }
        }
    }
    let second = if plain {
        vec![]
    } else {
        text.chars()
            .flat_map(char::to_lowercase)
            .collect::<String>()
            .into_bytes()
    };
    (first, second)
}

/// GB2312 一级字：编码的先后就是拼音的先后。
fn common_han(c: char) -> bool {
    let mut buf = [0u8; 4];
    let (bytes, _, bad) = encoding_rs::GBK.encode(c.encode_utf8(&mut buf));
    !bad && matches!(bytes[..], [0xB0..=0xD7, 0xA1..=0xFF])
}

/// 汉字（基本区、扩展 A、兼容区和增补平面）。
fn han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFF}')
}

/// `a` 排在 `b` 前面吗（`Less`）。
pub(super) fn compare_keys(a: &Key, b: &Key, descending: bool) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    let rank = |k: &Key| match k {
        Key::Num(_) => 0,
        Key::Text(_) => 1,
        Key::Bool(_) => 2,
        Key::Error => 3,
        Key::Blank => 4,
    };
    match (a, b) {
        (Key::Blank, Key::Blank) => return Equal,
        (Key::Blank, _) => return Greater,
        (_, Key::Blank) => return Less,
        _ => {}
    }
    let ord = rank(a).cmp(&rank(b)).then_with(|| match (a, b) {
        (Key::Num(x), Key::Num(y)) => x.partial_cmp(y).unwrap_or(Equal),
        (Key::Text(x), Key::Text(y)) => x.cmp(y),
        (Key::Bool(x), Key::Bool(y)) => x.cmp(y),
        _ => Equal,
    });
    if descending { ord.reverse() } else { ord }
}

fn hidden(row: &Row) -> bool {
    row.attrs.contains("hidden=\"1\"") || row.attrs.contains("hidden=\"true\"")
}

fn crosses((a, b, c, d): (u32, u32, u32, u32), (e, f, g, h): (u32, u32, u32, u32)) -> bool {
    a <= g && e <= c && b <= h && f <= d
}

fn area_text((a, b, c, d): (u32, u32, u32, u32)) -> String {
    if (a, b) == (c, d) {
        cell_name(a, b)
    } else {
        format!("{}:{}", cell_name(a, b), cell_name(c, d))
    }
}

/// 一格的文字或空串（预览用）。
pub(super) fn shown(text: &str) -> &str {
    if text.is_empty() { "（空）" } else { text }
}

impl Workbook {
    pub(super) fn cell_at<'s>(&self, s: &'s Sheet, col: u32, row: u32) -> Option<&'s Cell> {
        let k = s.rows.binary_search_by_key(&row, |r| r.r).ok()?;
        let cells = &s.rows[k].cells;
        Some(&cells[cells.binary_search_by_key(&col, |c| c.col).ok()?])
    }

    /// 一处查找替换。
    pub(super) fn plan_replace(&self, r: &Replace) -> Result<Item, String> {
        if r.find.is_empty() {
            return Err("find 不能是空的".into());
        }
        let sheets: Vec<usize> = if r.sheet.trim().is_empty() {
            (0..self.sheets.len()).collect()
        } else {
            vec![self.sheet_index(&r.sheet)?]
        };
        let area = match r.range.trim() {
            "" => None,
            range => Some(
                Target::parse(range)
                    .ok_or_else(|| format!("「{range}」不是范围（写 A2:F200 这样的）"))?
                    .area(),
            ),
        };
        let mut item = Item::default();
        let mut total = 0usize;
        // 没列出来的几格的提醒：并成的那一条出来以后再挂
        let mut later = vec![];
        for i in sheets {
            let s = &self.sheets[i];
            let arrays = self.array_ranges(s);
            for row in &s.rows {
                check_cancel(self.cancel.as_ref())?;
                if area.is_some_and(|a| row.r < a.first_row || row.r > a.last_row) {
                    continue;
                }
                for c in &row.cells {
                    if area.is_some_and(|a| !a.contains(c.col, row.r)) {
                        continue;
                    }
                    let Some((before, after, value)) = self.replaced_cell(s, row.r, c, r)? else {
                        continue;
                    };
                    total += 1;
                    if total > MAX_REPLACED {
                        return Err(format!(
                            "一处最多替换 {MAX_REPLACED} 格，找到的超过了：缩小 range 分几批"
                        ));
                    }
                    let addr = cell_name(c.col, row.r);
                    self.writable(i, (c.col, row.r), &arrays, Some(&value))
                        .map_err(|e| format!("表「{}」{e}", s.name))?;
                    let warning = (c.f.is_none()
                        && c.t.as_deref().is_none_or(|t| t == "n")
                        && matches!(value, Typed::Text(_)))
                    .then(|| {
                        format!(
                            "表「{}」{addr} 原来是数，换完「{after}」不像数，写成了文字",
                            s.name
                        )
                    });
                    if total <= SHOWN {
                        item.report.done(
                            piece(Kind::Cell, &s.name, addr.clone())
                                .before(before.clone())
                                .after(after.clone()),
                            format!(
                                "表「{}」{addr}：{} → {}",
                                s.name,
                                shown(&before),
                                shown(&after)
                            ),
                        );
                        if let Some(w) = warning {
                            item.report.warn("", 0, w);
                        }
                    } else if let Some(w) = warning {
                        later.push(w);
                    }
                    item.cells.push((i, (c.col, row.r, c.col, row.r)));
                    item.ops.push(Op::Put {
                        sheet: s.name.clone(),
                        cell: addr,
                        value,
                    });
                }
            }
        }
        item.size = total as u64;
        let line = format!("「{}」换成「{}」：一共替换 {total} 格", r.find, r.with);
        // 并成的那一条和没找到时的那一条：在查找的范围上（整张表是空串）
        let sheet = if r.sheet.trim().is_empty() {
            String::new()
        } else {
            self.sheets[self.sheet_index(&r.sheet)?].name.clone()
        };
        let range = r.range.trim().to_ascii_uppercase();
        if total > SHOWN {
            item.report.done(
                piece(Kind::Range, &sheet, range.clone()).count((total - SHOWN) as u64),
                format!("……另有 {} 格没列", total - SHOWN),
            );
            for w in later {
                item.report.warn("", 0, w);
            }
        }
        if total == 0 {
            item.report.done(piece(Kind::Range, &sheet, range), line);
            item.report.warn("", 0, format!("没找到「{}」", r.find));
        } else {
            item.report.summary(line);
        }
        Ok(item)
    }

    /// 一格照查找替换换完的样子：(原来的字, 换完的字, 要写的值)；不用换交 `None`。
    fn replaced_cell(
        &self,
        s: &Sheet,
        row: u32,
        c: &Cell,
        r: &Replace,
    ) -> Result<Option<(String, String, Typed)>, String> {
        let swap = |text: &str| replaced_text(text, &r.find, &r.with, r.match_case, r.whole_cell);
        let addr = cell_name(c.col, row);
        if c.f.is_some() {
            if r.within != ReplaceIn::Formulas {
                return Ok(None);
            }
            let Some(old) = self.formula_text(s, row, c).map(|f| no_prefix(&f)) else {
                return Ok(None);
            };
            let Some(new) = swap(&old) else {
                return Ok(None);
            };
            let f = formula_for_file(new.trim())
                .map_err(|e| format!("表「{}」{addr} 换完的公式 ={new}：{e}", s.name))?;
            if names_itself(&f, &s.name, c.col, row) {
                return Err(format!("表「{}」{addr} 换完的{}", s.name, self_loop(&addr)));
            }
            return Ok(Some((
                format!("={old}"),
                format!("={new}"),
                Typed::Formula(f),
            )));
        }
        if r.within != ReplaceIn::Values {
            return Ok(None);
        }
        let checked = |new: String| -> Result<String, String> {
            crate::xml::text_ok(&new).map_err(|e| format!("表「{}」{addr} 换完的字{e}", s.name))?;
            Ok(new)
        };
        match c.t.as_deref() {
            Some("s" | "inlineStr" | "str") => {
                let old = self.value_text(c);
                let Some(new) = swap(&old) else {
                    return Ok(None);
                };
                let new = checked(new)?;
                let value = if new.is_empty() {
                    Typed::Empty
                } else {
                    Typed::Text(new.clone())
                };
                Ok(Some((old, new, value)))
            }
            None | Some("n") => {
                let Some(x) = c.v.as_deref().and_then(|v| v.trim().parse::<f64>().ok()) else {
                    return Ok(None);
                };
                let date = self.styles.is_date(c.s);
                let old = if date {
                    serial_text(x, self.date1904)
                } else {
                    crate::value::number_text(x)
                };
                let Some(new) = swap(&old) else {
                    return Ok(None);
                };
                let new = checked(new)?;
                let value = match typed(&new, None, false, date, self.date1904) {
                    Ok(v @ (Typed::Empty | Typed::Num(_) | Typed::Percent(_) | Typed::Date(_))) => {
                        v
                    }
                    _ => Typed::Text(new.clone()),
                };
                Ok(Some((old, new, value)))
            }
            _ => Ok(None),
        }
    }

    /// 一处填充。
    pub(super) fn plan_fill(&self, f: &Fill) -> Result<Item, String> {
        let i = self.sheet_index(&f.sheet)?;
        let s = &self.sheets[i];
        let range = f.range.trim();
        let a = match Target::parse(range) {
            Some(Target::Area(a)) => a,
            _ => return Err(format!("「{range}」不是一块范围（写 D3:D20 这样的）")),
        };
        let right = f.direction == Direction::Right;
        let bounds = a.bounds();
        let (c1, r1, c2, r2) = bounds;
        if (!right && r1 == r2) || (right && c1 == c2) {
            return Err(format!(
                "{range} 只有一{}，没有要填的（{}）",
                if right { "列" } else { "行" },
                if right {
                    "right 把第一列抄到右边几列"
                } else {
                    "down 把第一行抄到下面几行"
                }
            ));
        }
        if (c2 - c1 + 1) as u64 * (r2 - r1 + 1) as u64 > MAX_FILLED {
            return Err(format!("一处最多填 {MAX_FILLED} 格：缩小 range 分几批"));
        }
        if s.protected {
            return Err(format!("表「{}」设了保护，不能改", s.name));
        }
        if let Some(m) = s.merged.iter().find(|m| crosses(**m, bounds)) {
            return Err(format!(
                "{range} 里有合并的格子 {}，不能填充",
                area_text(*m)
            ));
        }
        let arrays = self.array_ranges(s);
        if let Some((_, at)) = arrays.iter().find(|(m, _)| crosses(*m, bounds)) {
            return Err(format!("{range} 碰到数组公式 {at}，不能填充"));
        }
        let mut item = Item {
            cells: vec![(i, bounds)],
            ..Item::default()
        };
        let mut shown_cells = vec![];
        let targets = (r1..=r2).flat_map(|r| (c1..=c2).map(move |c| (c, r)));
        for (col, row) in targets {
            check_cancel(self.cancel.as_ref())?;
            let (sc, sr) = if right { (c1, row) } else { (col, r1) };
            if (col, row) == (sc, sr) {
                continue;
            }
            let source = self.cell_at(s, sc, sr);
            let written = source.and_then(|c| {
                matches!(c.t.as_deref(), Some("s" | "inlineStr"))
                    .then(|| Typed::Text(self.value_text(c)))
            });
            self.check_table_cell(i, (col, row), written.as_ref(), false)?;
            let formula = source.and_then(|c| self.formula_text(s, sr, c));
            let new = formula
                .as_ref()
                .map(|f| crate::formula::copied(f, col as i64 - sc as i64, row as i64 - sr as i64));
            if let Some(new) = &new
                && names_itself(new, &s.name, col, row)
            {
                let addr = cell_name(col, row);
                return Err(format!("填进 {addr} 的{}", self_loop(&addr)));
            }
            if shown_cells.len() < 10 {
                let text = match &new {
                    Some(f) => format!("={}", no_prefix(f)),
                    None => source.map(|c| self.value_text(c)).unwrap_or_default(),
                };
                shown_cells.push(format!("{} {}", cell_name(col, row), shown(&text)));
            }
        }
        let count = (c2 - c1 + 1) as usize * (r2 - r1 + 1) as usize
            - if right {
                (r2 - r1 + 1) as usize
            } else {
                (c2 - c1 + 1) as usize
            };
        item.size = count as u64;
        if count > shown_cells.len() {
            shown_cells.push(format!("……一共 {count} 格"));
        }
        let from = if right {
            format!("照 {} 列往右", col_name(c1))
        } else {
            format!("照第 {r1} 行往下")
        };
        item.report.done(
            piece(Kind::Range, &s.name, area_text(bounds)).many(count as u64),
            format!(
                "表「{}」{} 填充（{from}）：{}",
                s.name,
                area_text(bounds),
                shown_cells.join("；")
            ),
        );
        item.ops.push(Op::Fill {
            sheet: s.name.clone(),
            area: bounds,
            right,
        });
        Ok(item)
    }

    /// 一处排序。
    pub(super) fn plan_sort(&self, x: &Sort) -> Result<Item, String> {
        let i = self.sheet_index(&x.sheet)?;
        let s = &self.sheets[i];
        let range = x.range.trim();
        let last = |c1: u32, c2: u32| {
            s.rows
                .iter()
                .rev()
                .find(|r| r.cells.iter().any(|c| (c1..=c2).contains(&c.col)))
                .map_or(0, |r| r.r)
        };
        let a = crate::format::filter_area(range, last)
            .ok_or_else(|| format!("「{range}」不是一块范围（写 A1:F200 这样的）"))?;
        let (c1, r1, wide, tall) = a.bounds();
        if x.by.is_empty() || x.by.len() > 3 {
            return Err("by 写 1 到 3 列（先按第一列排）".into());
        }
        if s.protected {
            return Err(format!("表「{}」设了保护，不能改", s.name));
        }
        let first = r1 + x.header as u32;
        if first > tall {
            return Err(format!("{range} 里除了表头没有要排的行"));
        }
        // 不管怎么写（A1:F、A1:XFD1048576），都收到这几列里有格子的最后一行、这几行里有格子的最后一列：
        // 后面全是空的，排不排都一样。
        let r2 = last(c1, wide).clamp(r1, tall);
        let from = s.rows.partition_point(|r| r.r < r1);
        let c2 = s.rows[from..]
            .iter()
            .take_while(|r| r.r <= r2)
            .flat_map(|r| r.cells.iter().map(|c| c.col))
            .filter(|c| (c1..=wide).contains(c))
            .max()
            .unwrap_or(c1);
        let bounds = (c1, r1, c2, r2);
        let cells = (c2 - c1 + 1) as u64 * (r2 + 1).saturating_sub(first) as u64;
        if cells > MAX_SORTED {
            return Err(format!(
                "{range} 有内容的部分超过 {MAX_SORTED} 格，排不了：请用户在 Excel 里排"
            ));
        }
        let header: Vec<(u32, String)> = if x.header {
            (c1..=c2)
                .filter_map(|c| {
                    let text = self.cell_at(s, c, r1).map(|cell| self.value_text(cell))?;
                    (!text.is_empty()).then_some((c, text))
                })
                .collect()
        } else {
            vec![]
        };
        let mut keys = vec![];
        for k in &x.by {
            let item = k.column.trim();
            let col = crate::read::one_column(item, &header).map_err(|_| {
                if header.is_empty() {
                    format!("「{item}」不是列字母（header 为 false 时 column 写列字母）")
                } else {
                    format!(
                        "排序范围第一行没有叫「{item}」的列（有：{}）",
                        header
                            .iter()
                            .map(|(c, h)| format!("{} {h}", col_name(*c)))
                            .collect::<Vec<_>>()
                            .join("、")
                    )
                }
            })?;
            if !(c1..=wide).contains(&col) {
                return Err(format!("「{item}」不在排序范围 {range} 里"));
            }
            keys.push((col, k.descending, item));
        }
        if let Some(row) = s
            .rows
            .iter()
            .find(|row| (first..=r2).contains(&row.r) && hidden(row))
        {
            return Err(format!(
                "第 {} 行是隐藏的：先取消筛选（excel_format 的 filter 写 range 为空字符串）或把行显示出来，再排序",
                row.r
            ));
        }
        if let Some(m) = s.merged.iter().find(|m| crosses(**m, bounds)) {
            return Err(format!(
                "{range} 里有合并的格子 {}，不能排序",
                area_text(*m)
            ));
        }
        if let Some((_, at)) = self
            .array_ranges(s)
            .iter()
            .find(|(m, _)| crosses(*m, bounds))
        {
            return Err(format!("{range} 碰到数组公式 {at}，不能排序"));
        }
        if let Some(t) = self
            .tables
            .iter()
            .find(|t| t.sheet == i && crosses(t.now.area.bounds(), bounds))
        {
            return Err(format!(
                "{range} 和表格对象「{}」重叠：表格对象请在 Excel 里排序",
                t.now.name
            ));
        }
        if self.pivots.list.iter().any(|p| p.sheet == i) {
            return Err(format!(
                "表「{}」有数据透视表，排序会错位：请在 Excel 里排",
                s.name
            ));
        }
        let data = (c1, first, c2, r2);
        let inside = |&(c, r): &(u32, u32)| crosses((c, r, c, r), data);
        if let Some(&(c, r)) = s
            .notes
            .iter()
            .chain(&s.note_parts.threaded_cells)
            .find(|at| inside(at))
        {
            return Err(format!(
                "{} 有备注，排序后备注不跟着格子走：先用 set_note 删掉，或请用户在 Excel 里排",
                cell_name(c, r)
            ));
        }
        if let Some(link) = super::links::sheet_links(&s.tail)?
            .into_iter()
            .find(|l| l.area.is_some_and(|a| crosses(a, data)))
        {
            return Err(format!(
                "{} 有超链接，排序后超链接不跟着格子走：先用 set_link 删掉，或请用户在 Excel 里排",
                link.at
            ));
        }
        // 每行的键。
        let mut rows: Vec<(u32, Vec<Key>)> = vec![];
        for r in first..=r2 {
            check_cancel(self.cancel.as_ref())?;
            let mut row_keys = vec![];
            for &(col, _, _) in &keys {
                row_keys.push(self.sort_key(s, col, r)?);
            }
            rows.push((r, row_keys));
        }
        let chinese = keys.iter().any(|&(col, _, _)| {
            (first..=r2).any(|r| {
                self.cell_at(s, col, r)
                    .is_some_and(|c| self.value_text(c).chars().any(han))
            })
        });
        rows.sort_by(|(_, a), (_, b)| {
            keys.iter()
                .enumerate()
                .map(|(k, (_, desc, _))| compare_keys(&a[k], &b[k], *desc))
                .find(|o| o.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let order: Vec<u32> = rows.into_iter().map(|(r, _)| r).collect();
        let mut item = Item {
            cells: if first <= r2 {
                vec![(i, (c1, first, c2, r2))]
            } else {
                vec![]
            },
            size: cells,
            ..Item::default()
        };
        let moves: Vec<String> = order
            .iter()
            .enumerate()
            .filter(|(k, old)| **old != first + *k as u32)
            .map(|(k, old)| format!("第 {old} 行 → 第 {} 行", first + k as u32))
            .collect();
        let how: Vec<String> = keys
            .iter()
            .map(|(col, desc, item)| {
                let name = header
                    .iter()
                    .find(|(c, _)| c == col)
                    .map_or_else(|| format!("{} 列", col_name(*col)), |_| item.to_string());
                format!(
                    "{name}{}",
                    if *desc {
                        "从大到小"
                    } else {
                        "从小到大"
                    }
                )
            })
            .collect();
        let after = if moves.is_empty() {
            "顺序没变".to_string()
        } else if moves.len() > 20 {
            format!("{}；……一共挪了 {} 行", moves[..20].join("；"), moves.len())
        } else {
            moves.join("；")
        };
        item.report.done(
            piece(Kind::Range, &s.name, area_text(data)).many(order.len() as u64),
            format!(
                "表「{}」{} 按 {} 排：{after}",
                s.name,
                area_text(data),
                how.join("，再按 ")
            ),
        );
        if chinese {
            item.report.warn(
                "",
                0,
                "排序的列里有汉字：按编码排，常用字就是拼音序，多音字、生僻字的先后可能和 Excel 不同",
            );
        }
        if !order.is_empty() {
            item.ops.push(Op::Sort {
                sheet: s.name.clone(),
                cols: (c1, c2),
                first,
                order,
            });
        }
        Ok(item)
    }

    /// 排序时一格的值：公式格按文件里存的结果，没存结果拒绝。
    fn sort_key(&self, s: &Sheet, col: u32, row: u32) -> Result<Key, String> {
        let Some(c) = self.cell_at(s, col, row) else {
            return Ok(Key::Blank);
        };
        if c.f.is_some() && c.v.is_none() {
            return Err(format!(
                "{} 是公式，文件里没存结果，排不了：请用户在 Excel 里打开存一次再排（recalc 算出的值不写进文件，帮不上）",
                cell_name(col, row)
            ));
        }
        let v = c.v.as_deref().unwrap_or("");
        Ok(match c.t.as_deref() {
            Some("s" | "inlineStr") => match self.value_text(c) {
                t if t.is_empty() && c.f.is_none() => Key::Blank,
                t => Key::Text(text_key(&t)),
            },
            Some("str") => Key::Text(text_key(&unescape_raw(v))),
            Some("b") => Key::Bool(v.trim() == "1"),
            Some("e") => Key::Error,
            _ => match v.trim().parse::<f64>() {
                Ok(x) => Key::Num(x),
                Err(_) => Key::Blank,
            },
        })
    }

    /// 一处备注。
    pub(super) fn plan_note(&self, n: &NoteEdit) -> Result<Item, String> {
        let i = self.sheet_index(&n.sheet)?;
        let s = &self.sheets[i];
        let cell = n.cell.trim();
        let (col, row) =
            parse_addr(cell).ok_or_else(|| format!("「{cell}」不是格子的位置（写 B3 这样的）"))?;
        let addr = cell_name(col, row);
        if s.protected {
            return Err(format!("表「{}」设了保护，不能改", s.name));
        }
        if let Some((a, b, _, _)) = s.merged.iter().find(|(a, b, c, d)| {
            col >= *a && col <= *c && row >= *b && row <= *d && (col, row) != (*a, *b)
        }) {
            return Err(format!(
                "{addr} 合并在别的格子里：备注写在左上角的 {}{b}",
                col_name(*a)
            ));
        }
        if s.fixed.contains(&"读不懂的备注") || (s.legacy.is_some() && s.note_parts.vml.is_none())
        {
            return Err(format!(
                "表「{}」的绘图里有表单控件或读不懂的备注，备注请在 Excel 里改",
                s.name
            ));
        }
        let text = n.text.as_str();
        crate::xml::text_ok(text).map_err(|e| format!("{addr} 的备注{e}"))?;
        if let Some(a) = &n.author {
            crate::xml::text_ok(a).map_err(|e| format!("{addr} 备注的作者{e}"))?;
            if a.chars().count() > 255 {
                return Err(format!("{addr} 备注的作者超过 255 个字"));
            }
        }
        let threaded = s.note_parts.threaded_cells.contains(&(col, row));
        if threaded && !text.is_empty() {
            return Err(format!(
                "{addr} 是新式批注（对话式），只能删、不能改内容：请用户在 Excel 里改"
            ));
        }
        let had = s.notes.contains(&(col, row));
        let author = n
            .author
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .map(str::to_string);
        let mut item = Item::default();
        if text.is_empty() && !had && !threaded {
            // 没什么可做的也出一条：text 和提醒是同一句
            let line = format!("表「{}」{addr} 没有备注，不用删", s.name);
            item.report
                .done(piece(Kind::Cell, &s.name, addr), line.clone());
            item.report.warn("", 0, line);
            return Ok(item);
        }
        let what = if text.is_empty() {
            if threaded {
                "删掉新式批注（连同对话）".to_string()
            } else {
                "删掉".to_string()
            }
        } else {
            let by = author
                .as_deref()
                .map(|a| format!("（{a}）"))
                .unwrap_or_default();
            format!("{}「{text}」{by}", if had { "改成" } else { "加" })
        };
        item.report.done(
            piece(Kind::Cell, &s.name, addr.clone()).after(text),
            format!("表「{}」{addr} 备注：{what}", s.name),
        );
        item.cells.push((i, (col, row, col, row)));
        item.ops.push(Op::Note {
            sheet: s.name.clone(),
            col,
            row,
            text: text.to_string(),
            author,
            threaded,
        });
        Ok(item)
    }

    /// 超链接要去的文件里的位置：`表!A1`（表名照文件里的写法，要引号时加上）或定义的名称。
    fn location(&self, to: &str) -> Result<String, String> {
        if let Some((name, at)) = crate::formula::split_sheet(to) {
            let actual =
                crate::book::pick_sheet(self.sheets.iter().map(|s| s.name.as_str()), &name)
                    .map(|k| self.sheets[k].name.clone())
                    .ok_or_else(|| {
                        format!("to 里没有叫「{name}」的表（有：{}）", self.sheet_names())
                    })?;
            let at = at.trim().to_ascii_uppercase();
            if !matches!(Target::parse(&at), Some(Target::Area(_))) {
                return Err(format!("to 里的「{at}」不是格子（写 表!A1 这样的）"));
            }
            return Ok(format!(
                "{}!{at}",
                crate::sheets::refs::prefix_text(&[&actual])
            ));
        }
        let to = to.trim();
        if let Some(name) = self.names.iter().find(|n| n.eq_ignore_ascii_case(to)) {
            return Ok(name.clone());
        }
        if parse_addr(&to.to_ascii_uppercase()).is_some() {
            return Err(format!("to 写成 表!{to} 这样带表名的"));
        }
        Err(format!(
            "to 里的「{to}」不是表!格子，也没有叫这个的定义的名称"
        ))
    }

    /// 一处超链接。
    pub(super) fn plan_link(&self, l: &LinkEdit) -> Result<Item, String> {
        let i = self.sheet_index(&l.sheet)?;
        let s = &self.sheets[i];
        let cell = l.cell.trim();
        let (col, row) =
            parse_addr(cell).ok_or_else(|| format!("「{cell}」不是格子的位置（写 B3 这样的）"))?;
        let addr = cell_name(col, row);
        let arrays = self.array_ranges(s);
        let text = l.text.as_deref().filter(|t| !t.is_empty());
        for (what, t) in [("text", text), ("tip", l.tip.as_deref())] {
            if let Some(t) = t {
                crate::xml::text_ok(t).map_err(|e| format!("{addr} 的 {what}{e}"))?;
            }
        }
        let display = text.map(|t| Typed::Text(t.to_string()));
        self.writable(i, (col, row), &arrays, display.as_ref())?;
        let url = l.url.as_deref().map(str::trim);
        let to = l.to.as_deref().map(str::trim).filter(|t| !t.is_empty());
        let tip = l.tip.as_deref().filter(|t| !t.is_empty());
        if tip.is_some_and(|t| t.chars().count() > 255) {
            return Err(format!("{addr} 的 tip 超过 255 字"));
        }
        let link = match (url, to) {
            (Some(_), Some(_)) => return Err("url 和 to 只写一个".into()),
            (None, None) => {
                return Err(
                    "写 url（网址、邮件）或 to（文件里的位置）；删掉超链接写 url 为空字符串".into(),
                );
            }
            (Some(""), None) => None,
            (Some(u), None) => {
                let low = u.to_ascii_lowercase();
                if !["http://", "https://", "mailto:"]
                    .iter()
                    .any(|p| low.starts_with(p) && low.len() > p.len())
                {
                    return Err(format!(
                        "{addr} 的网址只认 http://、https://、mailto: 开头的（file:、javascript: 这类不写）"
                    ));
                }
                if u.chars().count() > 2079 || u.chars().any(|c| c.is_control()) {
                    return Err(format!("{addr} 的网址太长或含控制字符"));
                }
                Some(NewLink {
                    url: Some(super::links::uri(u)),
                    location: None,
                    tip: tip.map(str::to_string),
                    display: text.map(str::to_string),
                })
            }
            (None, Some(t)) => Some(NewLink {
                url: None,
                location: Some(self.location(t)?),
                tip: tip.map(str::to_string),
                display: text.map(str::to_string),
            }),
        };
        let existing = super::links::sheet_links(&s.tail)?;
        if let Some(wide) = existing.iter().find(|x| {
            x.area.is_some_and(|a| a.0 != a.2 || a.1 != a.3)
                && x.area.is_some_and(|a| crosses(a, (col, row, col, row)))
        }) {
            return Err(format!("超链接 {} 盖住了好几格，请在 Excel 里改", wide.at));
        }
        let had = existing
            .iter()
            .any(|x| x.area == Some((col, row, col, row)));
        let mut item = Item::default();
        if link.is_none() && !had {
            let line = format!("表「{}」{addr} 没有超链接，不用删", s.name);
            item.report
                .done(piece(Kind::Cell, &s.name, addr.clone()), line.clone());
            item.report.warn("", 0, line);
        } else {
            let what = match &link {
                None => "删掉".to_string(),
                Some(k) => {
                    let goes = k
                        .url
                        .clone()
                        .or_else(|| k.location.as_ref().map(|l| format!("→ {l}")))
                        .unwrap_or_default();
                    let tip = k
                        .tip
                        .as_deref()
                        .map(|t| format!("（提示：{t}）"))
                        .unwrap_or_default();
                    format!("{}{goes}{tip}", if had { "换成 " } else { "" })
                }
            };
            let new = link
                .as_ref()
                .and_then(|k| k.url.clone().or_else(|| k.location.clone()))
                .unwrap_or_default();
            item.report.done(
                piece(Kind::Cell, &s.name, addr.clone()).after(new),
                format!("表「{}」{addr} 超链接：{what}", s.name),
            );
            item.ops.push(Op::Link {
                sheet: s.name.clone(),
                col,
                row,
                link,
            });
        }
        if let Some(t) = text {
            let before = self
                .cell_at(s, col, row)
                .map(|c| self.cell_text(s, row, c))
                .unwrap_or_default();
            item.report.done(
                piece(Kind::Cell, &s.name, addr.clone())
                    .before(before.clone())
                    .after(t),
                format!("表「{}」{addr}：{} → {t}", s.name, shown(&before)),
            );
            item.ops.push(Op::Put {
                sheet: s.name.clone(),
                cell: addr,
                value: Typed::Text(t.to_string()),
            });
        }
        item.cells.push((i, (col, row, col, row)));
        Ok(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_ignores_case_unless_asked() {
        assert_eq!(
            replaced_text("Abc abc", "ABC", "x", false, false).as_deref(),
            Some("x x")
        );
        assert_eq!(
            replaced_text("Abc abc", "abc", "x", true, false).as_deref(),
            Some("Abc x")
        );
        assert_eq!(replaced_text("abc", "ab", "x", false, true), None);
        assert_eq!(
            replaced_text("网费", "网费", "宽带", false, true).as_deref(),
            Some("宽带")
        );
        assert_eq!(
            replaced_text("aaa", "aa", "b", false, false).as_deref(),
            Some("ba")
        );
    }

    #[test]
    fn keys_sort_like_excel() {
        use std::cmp::Ordering::*;
        let n = Key::Num(1.0);
        let t = Key::Text(text_key("a"));
        assert_eq!(compare_keys(&n, &t, false), Less);
        assert_eq!(compare_keys(&n, &t, true), Greater);
        assert_eq!(compare_keys(&Key::Blank, &n, true), Greater);
        assert_eq!(compare_keys(&Key::Bool(true), &Key::Error, false), Less);
        let sorted = |words: &[&str]| words.windows(2).all(|w| text_key(w[0]) < text_key(w[1]));
        assert_eq!(text_key("ABC"), text_key("abc"));
        // 标点照文档的次序，都在数字、字母前面；连字符、撇号当没有，别的一样才排后面
        assert!(sorted(&[
            "a b", "a!b", "a_b", "a{b", "a~b", "a+b", "a>b", "a1b", "ab"
        ]));
        assert!(sorted(&[
            "co", "coop", "co-op", "coops", "it", "its", "it's", "itt"
        ]));
        // 重音、全角、繁体跟着本来的字
        assert!(sorted(&["e", "é", "ea", "f", "ｆ", "fa"]));
        assert!(sorted(&["z", "阿", "波", "车", "車", "车a", "大"]));
    }
}
