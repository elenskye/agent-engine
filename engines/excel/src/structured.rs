//! 结构化引用（`表1[金额]`、`表1[[#This Row],[单价]]`、`[@数量]`、只写表名的 `表1`）：认出、改表格名和列名、
//! 换成普通引用、看点没点到某一列；再加上把整份里写公式的地方（格子、条件格式和数据验证、表格对象的计算列、
//! 图表、定义的名称）逐处过一遍（[`sweep`]）。写入器用（`excel_table`、`excel_edit` 的表格增删列和改列名），
//! 改写时一段一段换，别的字节不动。独立核对另写一份（`verify/structured.rs`），不调这里。

use crate::addr::{Area, cell_name};
use crate::error::Result;
use crate::pkg::{Package, SheetKind, damaged};
use crate::sheets::scan::{self, Kind, Site};
use crate::table::names::SameText;
use crate::xml::patch::{Patches, parse};
use crate::{Cancel, xml};
use std::collections::HashMap;

/// 结构化引用里的特殊项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Item {
    All,
    Data,
    Headers,
    Totals,
    ThisRow,
}

impl Item {
    fn of(text: &str) -> Option<Item> {
        let t: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        Some(match t.to_lowercase().as_str() {
            "#all" => Item::All,
            "#data" => Item::Data,
            "#headers" => Item::Headers,
            "#totals" => Item::Totals,
            "#this row" => Item::ThisRow,
            _ => return None,
        })
    }
}

/// 引用里点名的一列。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Col {
    /// 列名在公式里的字节区间（不含方括号，转义照原样）。
    pub span: (usize, usize),
    /// 去掉转义的列名。
    pub name: String,
    /// 这一列自己带一对方括号（`[[金额]]`、`[@[单 价]]`），不是和整段共用（`表1[金额]`、`[@金额]`）。
    pub own: bool,
}

/// 公式里的一处结构化引用。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StructRef {
    /// 整段（含表名）的字节区间。
    pub span: (usize, usize),
    /// 表名的字节区间和名字；表格自己格子里的 `[@数量]` 没有。
    pub table: Option<((usize, usize), String)>,
    pub items: Vec<Item>,
    /// 点名的列：一列，或范围的两头。
    pub cols: Vec<Col>,
}

impl StructRef {
    /// 是不是点到表格 `table`（表格格子里不带表名的按 `own` 认）。
    fn of(&self, table: &str, own: Option<&str>) -> bool {
        match &self.table {
            Some((_, n)) => n.same_text(table),
            None => own.is_some_and(|o| o.same_text(table)),
        }
    }
}

/// 公式里的一段：结构化引用，或一个词（可能是只写表名的引用）和它后面的字。
#[derive(Debug, Clone)]
enum Tok {
    Ref(StructRef),
    Word((usize, usize), Option<char>, Option<char>),
    Str(String),
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '\\' | '?')
}

/// 从 `[` 开始找配对的 `]`（`'` 转义下一个字），交回 `]` 的位置。
fn close_of(s: &str, open: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut it = s[open..].char_indices();
    while let Some((k, c)) = it.next() {
        match c {
            '\'' => {
                it.next();
            }
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + k);
                }
            }
            _ => {}
        }
    }
    None
}

fn unescape(raw: &str) -> String {
    let mut out = String::new();
    let mut it = raw.chars();
    while let Some(c) = it.next() {
        if c == '\'' {
            if let Some(n) = it.next() {
                out.push(n);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// 方括号里的内容（`body` 是 `[`、`]` 之间，`at` 是它在公式里的起点）→ 项目和列。认不出交 `None`。
fn body(f: &str, at: usize, end: usize) -> Option<(Vec<Item>, Vec<Col>)> {
    let text = &f[at..end];
    let mut items = vec![];
    let mut cols = vec![];
    let mut k = at;
    if text.starts_with('@') {
        items.push(Item::ThisRow);
        k += 1;
    }
    let rest = &f[k..end];
    if rest.trim().is_empty() {
        return Some((items, cols));
    }
    if rest.trim_start().starts_with('[') {
        // 几组 `[…]`，逗号或冒号隔开
        let mut i = k;
        while i < end {
            let c = f[i..].chars().next()?;
            match c {
                '[' => {
                    let close = close_of(f, i)?;
                    let inner = &f[i + 1..close];
                    if inner.trim_start().starts_with('#') {
                        items.push(Item::of(inner.trim())?);
                    } else {
                        cols.push(Col {
                            span: (i + 1, close),
                            name: unescape(inner),
                            own: true,
                        });
                    }
                    i = close + 1;
                }
                ',' | ':' | ' ' => i += 1,
                _ => return None,
            }
        }
        if cols.len() > 2 {
            return None;
        }
        return Some((items, cols));
    }
    if rest.starts_with('#') {
        items.push(Item::of(rest)?);
        return Some((items, cols));
    }
    cols.push(Col {
        span: (k, end),
        name: unescape(rest),
        own: false,
    });
    Some((items, cols))
}

/// 公式切成段：跳过字符串、带引号的表名、外部工作簿 `[1]`。
fn tokens(f: &str) -> Vec<Tok> {
    let mut out = vec![];
    let b = f.as_bytes();
    let mut i = 0;
    let mut prev: Option<char> = None;
    while i < f.len() {
        let c = f[i..].chars().next().unwrap_or(' ');
        match c {
            '"' => {
                let mut j = i + 1;
                let mut text = String::new();
                while j < f.len() {
                    if b[j] == b'"' {
                        if b.get(j + 1) == Some(&b'"') {
                            text.push('"');
                            j += 2;
                            continue;
                        }
                        break;
                    }
                    let ch = f[j..].chars().next().unwrap_or(' ');
                    text.push(ch);
                    j += ch.len_utf8();
                }
                out.push(Tok::Str(text));
                i = (j + 1).min(f.len());
                prev = Some('"');
            }
            '\'' => {
                let mut j = i + 1;
                while j < f.len() {
                    if b[j] == b'\'' {
                        if b.get(j + 1) == Some(&b'\'') {
                            j += 2;
                            continue;
                        }
                        break;
                    }
                    j += 1;
                }
                i = (j + 1).min(f.len());
                prev = Some('\'');
            }
            '[' => {
                let Some(close) = close_of(f, i) else {
                    return out;
                };
                let inner = &f[i + 1..close];
                if !inner.is_empty() && inner.bytes().all(|x| x.is_ascii_digit()) {
                    // 外部工作簿：跳过后面的表名、`!` 和名字（带的方括号也跳过）
                    let mut j = close + 1;
                    while j < f.len() {
                        let ch = f[j..].chars().next().unwrap_or(' ');
                        if word_char(ch) || ch == '!' || ch == '$' {
                            j += ch.len_utf8();
                        } else if ch == '[' {
                            j = close_of(f, j).map_or(f.len(), |x| x + 1);
                        } else {
                            break;
                        }
                    }
                    i = j;
                    prev = Some(']');
                    continue;
                }
                if let Some((items, cols)) = body(f, i + 1, close) {
                    out.push(Tok::Ref(StructRef {
                        span: (i, close + 1),
                        table: None,
                        items,
                        cols,
                    }));
                }
                i = close + 1;
                prev = Some(']');
            }
            c if word_char(c) && !prev.is_some_and(word_char) => {
                let n: usize = f[i..]
                    .chars()
                    .take_while(|c| word_char(*c))
                    .map(char::len_utf8)
                    .sum();
                let word = &f[i..i + n];
                let next = f[i + n..].chars().next();
                if next == Some('[') && prev != Some('!') {
                    let open = i + n;
                    if let Some(close) = close_of(f, open)
                        && let Some((items, cols)) = body(f, open + 1, close)
                    {
                        out.push(Tok::Ref(StructRef {
                            span: (i, close + 1),
                            table: Some(((i, i + n), word.to_string())),
                            items,
                            cols,
                        }));
                        i = close + 1;
                        prev = Some(']');
                        continue;
                    }
                }
                out.push(Tok::Word((i, i + n), prev, next));
                i += n;
                prev = word.chars().last();
            }
            _ => {
                i += c.len_utf8();
                if !c.is_whitespace() {
                    prev = Some(c);
                } else {
                    prev = Some(' ');
                }
            }
        }
    }
    out
}

/// 公式里的结构化引用（带表名的、不带的）。
pub(crate) fn scan(formula: &str) -> Vec<StructRef> {
    tokens(formula)
        .into_iter()
        .filter_map(|t| match t {
            Tok::Ref(r) => Some(r),
            _ => None,
        })
        .collect()
}

/// 只写表名的引用（`SUM(表1)`）：不在字符串、方括号、带表名的位置，后面不是 `(`、`!`、`[`。
fn bare(formula: &str, table: &str) -> Vec<(usize, usize)> {
    tokens(formula)
        .into_iter()
        .filter_map(|t| match t {
            Tok::Word(span, prev, next)
                if formula[span.0..span.1].same_text(table)
                    && !matches!(next, Some('(' | '!' | '['))
                    && !matches!(prev, Some('!' | '\'' | ']'))
                    && !first_of_3d(&formula[span.1..]) =>
            {
                Some(span)
            }
            _ => None,
        })
        .collect()
}

/// 词后面是 `:名字!`（三维引用 `表1:表3!A1` 的第一张表名），这个词是表名不是表格名。
fn first_of_3d(rest: &str) -> bool {
    let Some(r) = rest.strip_prefix(':') else {
        return false;
    };
    let n: usize = r
        .chars()
        .take_while(|c| word_char(*c))
        .map(char::len_utf8)
        .sum();
    n > 0 && r[n..].starts_with('!')
}

/// 名字写进结构化引用：`[ ] # '` 前加 `'`。
pub(crate) fn escape(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if matches!(c, '[' | ']' | '#' | '\'') {
            out.push('\'');
        }
        out.push(c);
    }
    out
}

/// 列名要不要自己带一对方括号（照 Excel：空白和这些符号）。
pub(crate) fn needs_brackets(name: &str) -> bool {
    name.chars().any(|c| {
        c.is_whitespace()
            || matches!(
                c,
                ',' | ':'
                    | '.'
                    | '['
                    | ']'
                    | '#'
                    | '\''
                    | '"'
                    | '{'
                    | '}'
                    | '$'
                    | '^'
                    | '&'
                    | '*'
                    | '+'
                    | '='
                    | '-'
                    | '>'
                    | '<'
                    | '/'
            )
    })
}

/// 一列写进引用的样子：自己带方括号的只转义；和整段共用一对的，要括号时补上。
pub(crate) fn column_text(name: &str, own: bool) -> String {
    if own || !needs_brackets(name) {
        escape(name)
    } else {
        format!("[{}]", escape(name))
    }
}

/// 把表格 `table` 的列 `old` 改名成 `new`（`own` 是公式所在的表格，认不带表名的）。没变交 `None`。
pub(crate) fn rename_column(
    formula: &str,
    table: &str,
    own: Option<&str>,
    old: &str,
    new: &str,
) -> Option<String> {
    let mut p = Patches::default();
    for r in scan(formula).iter().filter(|r| r.of(table, own)) {
        for c in r.cols.iter().filter(|c| c.name.same_text(old)) {
            p.put(c.span.0, c.span.1, column_text(new, c.own));
        }
    }
    if p.is_empty() {
        return None;
    }
    p.apply(formula).filter(|f| f != formula)
}

/// 表格改名：带表名的引用和只写表名的都换。没变交 `None`。
pub(crate) fn rename_table(formula: &str, old: &str, new: &str) -> Option<String> {
    let mut p = Patches::default();
    for r in scan(formula) {
        if let Some((span, name)) = &r.table
            && name.same_text(old)
        {
            p.put(span.0, span.1, new);
        }
    }
    for (a, b) in bare(formula, old) {
        p.put(a, b, new);
    }
    if p.is_empty() {
        return None;
    }
    p.apply(formula).filter(|f| f != formula)
}

/// 点没点名用到表格 `table` 的列 `col`（单列、范围的两头、`[[#Totals],[列]]`、`[@列]`；夹在范围中间的不算）。
pub(crate) fn uses_column(formula: &str, table: &str, own: Option<&str>, col: &str) -> bool {
    scan(formula)
        .iter()
        .filter(|r| r.of(table, own))
        .any(|r| r.cols.iter().any(|c| c.name.same_text(col)))
}

/// 用没用到表格 `table` 的某一项（如 `#Totals`）。
pub(crate) fn uses_item(formula: &str, table: &str, own: Option<&str>, item: Item) -> bool {
    scan(formula)
        .iter()
        .filter(|r| r.of(table, own))
        .any(|r| r.items.contains(&item))
}

/// 字符串里有没有写着 `表名[`（INDIRECT 这类，不改，进提醒）。
pub(crate) fn in_strings(formula: &str, table: &str) -> bool {
    let key = format!("{}[", table.to_lowercase());
    tokens(formula).iter().any(|t| match t {
        Tok::Str(s) => s.to_lowercase().contains(&key),
        _ => false,
    })
}

/// 换成普通引用时要的表格样子。
pub(crate) struct Geom<'a> {
    pub name: &'a str,
    pub sheet: &'a str,
    pub area: Area,
    pub header: bool,
    pub totals: bool,
    pub columns: &'a [String],
}

/// 公式在哪：哪张表、哪一行（`#This Row` 用），在哪个表格里（不带表名的引用用）。定义的名称、图表没有表和行。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Here<'a> {
    pub sheet: Option<&'a str>,
    pub row: Option<u32>,
    pub own: Option<&'a str>,
}

/// 一处引用的普通写法；`#This Row` 却不知道在哪一行时交 `Err`。
fn a1_of(r: &StructRef, g: &Geom<'_>, here: Here<'_>) -> std::result::Result<String, ()> {
    let a = g.area;
    let head = g.header.then_some(a.first_row);
    let (d1, d2) = (a.first_row + g.header as u32, a.last_row - g.totals as u32);
    let tot = g.totals.then_some(a.last_row);
    let prefix = match here.sheet {
        Some(s) if s.same_text(g.sheet) => String::new(),
        _ => format!("{}!", crate::sheets::refs::prefix_text(&[g.sheet])),
    };
    let rows: Option<(u32, u32)> = if r.items.contains(&Item::ThisRow) {
        let row = here.row.ok_or(())?;
        (d1..=d2).contains(&row).then_some((row, row))
    } else if r.items.contains(&Item::All) {
        Some((a.first_row, a.last_row))
    } else {
        let mut parts: Vec<(u32, u32)> = vec![];
        let has = |i| r.items.contains(&i);
        if has(Item::Headers) {
            match head {
                Some(h) => parts.push((h, h)),
                None => return Ok("#REF!".into()),
            }
        }
        if has(Item::Data) || r.items.is_empty() {
            parts.push((d1, d2));
        }
        if has(Item::Totals) {
            match tot {
                Some(t) => parts.push((t, t)),
                None => return Ok("#REF!".into()),
            }
        }
        Some((
            parts.iter().map(|p| p.0).min().unwrap_or(d1),
            parts.iter().map(|p| p.1).max().unwrap_or(d2),
        ))
    };
    let Some((r1, r2)) = rows else {
        return Ok("#REF!".into());
    };
    let index = |name: &str| {
        g.columns
            .iter()
            .position(|c| c.same_text(name))
            .map(|k| a.first_col + k as u32)
    };
    let (c1, c2) = match r.cols.as_slice() {
        [] => (a.first_col, a.last_col),
        [one] => match index(&one.name) {
            Some(c) => (c, c),
            None => return Ok("#REF!".into()),
        },
        [x, y] => match (index(&x.name), index(&y.name)) {
            (Some(p), Some(q)) => (p.min(q), p.max(q)),
            _ => return Ok("#REF!".into()),
        },
        _ => return Err(()),
    };
    let this_row = r.items.contains(&Item::ThisRow);
    let end = |c: u32, row: u32| {
        if this_row {
            cell_name(c, row)
        } else {
            format!("${}${row}", crate::addr::col_name(c))
        }
    };
    let text = if (c1, r1) == (c2, r2) {
        end(c1, r1)
    } else {
        format!("{}:{}", end(c1, r1), end(c2, r2))
    };
    Ok(format!("{prefix}{text}"))
}

/// 把点到表格 `g` 的结构化引用（和只写表名的）换成普通引用。没变交 `Ok(None)`；`#This Row` 却不在某一行上
/// （定义的名称、计算列、条件格式这类）交 `Err`。
pub(crate) fn to_a1(
    formula: &str,
    g: &Geom<'_>,
    here: Here<'_>,
) -> std::result::Result<Option<String>, ()> {
    let mut p = Patches::default();
    for r in scan(formula).iter().filter(|r| r.of(g.name, here.own)) {
        p.put(r.span.0, r.span.1, a1_of(r, g, here)?);
    }
    let whole = StructRef {
        span: (0, 0),
        table: None,
        items: vec![],
        cols: vec![],
    };
    for (a, b) in bare(formula, g.name) {
        p.put(a, b, a1_of(&whole, g, here)?);
    }
    if p.is_empty() {
        return Ok(None);
    }
    Ok(p.apply(formula).filter(|f| f != formula))
}

// ---------- 整份过一遍 ----------

/// 写公式的一处在哪。
#[derive(Debug, Clone)]
pub(crate) struct Spot {
    /// 在哪张表上（定义的名称：局部的写那张表；图表、全局名称没有）。
    pub sheet: Option<String>,
    /// 格子的地址。
    pub cell: Option<String>,
    /// 格子落在哪个表格对象里，或计算列是哪个表格对象的（认不带表名的引用）。
    pub own: Option<String>,
    pub kind: SpotKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpotKind {
    Cell,
    Rule,
    /// 超链接的位置（`hyperlink@location`）。
    Link,
    Table,
    Chart,
    Name,
}

impl Spot {
    /// 给人看的位置：「「汇总」B1」「名称「订单金额」」。
    pub(crate) fn label(&self) -> String {
        let sheet = self.sheet.as_deref().unwrap_or_default();
        match self.kind {
            SpotKind::Cell => format!("「{sheet}」{}", self.cell.as_deref().unwrap_or_default()),
            SpotKind::Rule => format!("「{sheet}」的条件格式或数据验证"),
            SpotKind::Link => format!("「{sheet}」的超链接"),
            SpotKind::Table => format!(
                "表格对象「{}」的计算列或汇总行",
                self.own.as_deref().unwrap_or_default()
            ),
            SpotKind::Chart => match &self.sheet {
                Some(s) => format!("「{s}」上的图表"),
                None => "图表".into(),
            },
            SpotKind::Name => format!("名称「{}」", self.cell.as_deref().unwrap_or_default()),
        }
    }

    /// 跟着改写的这一处公式的 item（`op`、`index` 由调用方填）：格子是那一格，名称是名字，
    /// 计算列是表格对象，条件格式、数据验证和图表没有位置。
    pub(crate) fn item(&self, old: &str, new: &str) -> crate::edit::Item {
        use crate::edit::{Item, Kind};
        let sheet = self.sheet.as_deref().unwrap_or_default();
        let at = |s: &Option<String>| s.clone().unwrap_or_default();
        let item = match self.kind {
            SpotKind::Cell => Item::new("", 0, Kind::Cell, sheet, at(&self.cell)),
            SpotKind::Rule | SpotKind::Link => Item::new("", 0, Kind::Range, sheet, ""),
            SpotKind::Table => Item::new("", 0, Kind::Table, sheet, at(&self.own)),
            SpotKind::Chart => Item::new("", 0, Kind::Chart, sheet, ""),
            SpotKind::Name => Item::new("", 0, Kind::Name, sheet, at(&self.cell)),
        };
        item.before(format!("={old}")).after(format!("={new}"))
    }

    /// 这一处公式所在的行（格子才有）。
    pub(crate) fn row(&self) -> Option<u32> {
        self.cell
            .as_deref()
            .filter(|_| self.kind == SpotKind::Cell)
            .and_then(crate::addr::parse_cell)
            .map(|(_, r)| r)
    }

    pub(crate) fn here(&self) -> Here<'_> {
        Here {
            sheet: match self.kind {
                SpotKind::Cell | SpotKind::Rule | SpotKind::Link | SpotKind::Table => {
                    self.sheet.as_deref()
                }
                _ => None,
            },
            row: self.row(),
            own: self.own.as_deref(),
        }
    }
}

/// 整份过一遍的结果：改过的部件、每处改写一行（`位置 =旧 → =新`）。
#[derive(Debug, Default)]
pub(crate) struct Swept {
    pub parts: HashMap<String, String>,
    pub lines: Vec<String>,
    /// 和 `lines` 一一对应的 item（跟着改的，`op`、`index` 由调用方填）。
    pub items: Vec<crate::edit::Item>,
}

/// 表格对象在哪：(表名小写, 表格名, 范围)。
fn table_areas(
    pkg: &Package,
    cancel: Option<&Cancel>,
) -> Result<Vec<(String, String, Area, String)>> {
    let mut out = vec![];
    for s in pkg.sheets(cancel)? {
        let Some(part) = &s.part else { continue };
        for rel in pkg.rels(part)? {
            if rel.external || rel.kind != "table" {
                continue;
            }
            if let Some(x) = pkg.read(&rel.target)?
                && let Some(t) = crate::tables::parse_table(&x)
            {
                out.push((s.name.to_lowercase(), t.name, t.area, rel.target.clone()));
            }
        }
    }
    Ok(out)
}

/// 整份写公式的地方逐处交给 `f`（位置、原公式），`f` 给了新写法就换掉。`skip` 里的部件（这一批要删的）不看；
/// `extra` 是已经改过的部件（先用它的新内容）。
pub(crate) fn sweep(
    pkg: &Package,
    extra: &HashMap<String, String>,
    cancel: Option<&Cancel>,
    f: &mut dyn FnMut(&Spot, &str) -> Option<String>,
) -> Result<Swept> {
    let check = || -> Result<()> {
        if let Some(c) = cancel {
            c.check()?;
        }
        Ok(())
    };
    let read = |part: &str| -> Result<Option<String>> {
        match extra.iter().find(|(k, _)| k.eq_ignore_ascii_case(part)) {
            Some((_, v)) => Ok(Some(v.clone())),
            None => pkg.read(part),
        }
    };
    let mut out = Swept::default();
    let areas = table_areas(pkg, cancel)?;
    let sheets = pkg.sheets(cancel)?;
    let graph = pkg.graph()?;
    // 部件 → 在哪张表上
    let mut owner: HashMap<String, String> = HashMap::new();
    for s in &sheets {
        if let Some(part) = &s.part {
            for p in graph.reach(&[part], &|_, _| false) {
                owner.entry(p).or_insert_with(|| s.name.clone());
            }
        }
    }
    let mut record = |spot: &Spot, old: &str, out: &mut Swept| -> Option<String> {
        let new = f(spot, old)?;
        if new == old {
            return None;
        }
        out.lines.push(format!("{} ={old} → ={new}", spot.label()));
        out.items.push(spot.item(old, &new));
        Some(new)
    };
    for s in sheets.iter().filter(|s| s.kind == SheetKind::Work) {
        check()?;
        let Some(part) = &s.part else { continue };
        let Some(text) = read(part)? else { continue };
        let low = s.name.to_lowercase();
        let new = scan::visit(Kind::Worksheet, &text, &mut |site, formula| {
            let (cell, kind) = match site {
                Site::Cell(at) => (Some(at.clone()), SpotKind::Cell),
                Site::Rule => (None, SpotKind::Rule),
                Site::Link => (None, SpotKind::Link),
                _ => return None,
            };
            let own = cell
                .as_deref()
                .and_then(crate::addr::parse_cell)
                .and_then(|(c, r)| {
                    areas
                        .iter()
                        .find(|(sh, _, a, _)| *sh == low && a.contains(c, r))
                        .map(|(_, n, _, _)| n.clone())
                });
            let spot = Spot {
                sheet: Some(s.name.clone()),
                cell,
                own,
                kind,
            };
            record(&spot, formula, &mut out)
        })
        .map_err(|()| damaged())?;
        if let Some(new) = new {
            out.parts.insert(part.clone(), new);
        }
    }
    let kinds = graph.kinds();
    let mut others: Vec<(&String, &String)> = kinds
        .iter()
        .filter(|(_, k)| matches!(k.as_str(), "table" | "chart" | "chartEx"))
        .collect();
    others.sort();
    for (part, kind) in others {
        check()?;
        let Some(text) = read(part)? else { continue };
        let sheet = owner.get(part).cloned();
        let (k, spot) = if kind == "table" {
            let name = areas
                .iter()
                .find(|(_, _, _, p)| p == part)
                .map(|(_, n, _, _)| n.clone());
            (
                Kind::Table,
                Spot {
                    sheet,
                    cell: None,
                    own: name,
                    kind: SpotKind::Table,
                },
            )
        } else {
            (
                Kind::Chart,
                Spot {
                    sheet,
                    cell: None,
                    own: None,
                    kind: SpotKind::Chart,
                },
            )
        };
        let new = scan::visit(k, &text, &mut |_, formula| record(&spot, formula, &mut out))
            .map_err(|()| damaged())?;
        if let Some(new) = new {
            out.parts.insert(part.clone(), new);
        }
    }
    // 定义的名称
    let wb_path = pkg.workbook_path()?;
    let wb = read(&wb_path)?.ok_or_else(damaged)?;
    let root = parse(&wb).ok_or_else(damaged)?;
    let sheet_names: Vec<String> = sheets.iter().map(|s| s.name.clone()).collect();
    let mut p = Patches::default();
    if let Some(list) = root.child("definedNames") {
        for d in list.kids("definedName") {
            if d.empty || !d.children.is_empty() {
                continue;
            }
            let name = d.attr("name").unwrap_or_default().to_string();
            let local = d
                .attr("localSheetId")
                .and_then(|i| i.parse::<usize>().ok())
                .and_then(|i| sheet_names.get(i).cloned());
            let spot = Spot {
                sheet: local,
                cell: Some(name),
                own: None,
                kind: SpotKind::Name,
            };
            let old = d.text(&wb);
            if let Some(new) = record(&spot, &old, &mut out) {
                p.put(d.inner, d.inner_end, xml::esc(&new));
            }
        }
    }
    if !p.is_empty() {
        out.parts.insert(wb_path, p.apply(&wb).ok_or_else(damaged)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geom(cols: &[String]) -> Geom<'_> {
        Geom {
            name: "订单",
            sheet: "订单",
            area: Area::parse("A1:F4").unwrap(),
            header: true,
            totals: false,
            columns: cols,
        }
    }

    #[test]
    fn references_are_found_with_items_and_columns() {
        let f = "SUM(订单[金额])+订单[[#This Row],[单价]]*[@数量]+T[[#Headers],[a]:[b]]+\"表1[x]\"+[1]Sheet!A1";
        let refs = scan(f);
        assert_eq!(refs.len(), 4);
        assert_eq!(refs[0].table.as_ref().unwrap().1, "订单");
        assert_eq!(refs[0].cols[0].name, "金额");
        assert_eq!(refs[1].items, vec![Item::ThisRow]);
        assert!(refs[1].cols[0].own);
        assert!(refs[2].table.is_none());
        assert_eq!(refs[2].cols[0].name, "数量");
        assert_eq!(refs[3].cols.len(), 2);
        assert!(in_strings(f, "表1"));
        // 转义的字
        let r = scan("T[[a'#b]]");
        assert_eq!(r[0].cols[0].name, "a#b");
    }

    #[test]
    fn columns_and_tables_are_renamed_piece_by_piece() {
        assert_eq!(
            rename_column("COUNTA(订单[客户])", "订单", None, "客户", "顾客").unwrap(),
            "COUNTA(订单[顾客])"
        );
        assert_eq!(
            rename_column("订单[@客户]&[@客户]", "订单", Some("订单"), "客户", "顾 客").unwrap(),
            "订单[@[顾 客]]&[@[顾 客]]"
        );
        assert_eq!(
            rename_column("订单[[#This Row],[单价]]", "订单", None, "单价", "a#b").unwrap(),
            "订单[[#This Row],[a'#b]]"
        );
        assert!(rename_column("别的[客户]", "订单", None, "客户", "顾客").is_none());
        assert_eq!(
            rename_table("SUM(订单[金额])+COUNTA(订单)+订单(1)", "订单", "订单表").unwrap(),
            "SUM(订单表[金额])+COUNTA(订单表)+订单(1)"
        );
    }

    #[test]
    fn references_turn_into_plain_ones() {
        let cols: Vec<String> = ["单号", "客户", "单价", "数量", "金额", "备注"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let g = geom(&cols);
        let far = Here {
            sheet: Some("汇总"),
            ..Here::default()
        };
        assert_eq!(
            to_a1("SUM(订单[金额])", &g, far).unwrap().unwrap(),
            "SUM(订单!$E$2:$E$4)"
        );
        assert_eq!(
            to_a1("订单[#All]", &g, Here::default()).unwrap().unwrap(),
            "订单!$A$1:$F$4"
        );
        let near = Here {
            sheet: Some("订单"),
            row: Some(3),
            own: Some("订单"),
        };
        assert_eq!(
            to_a1("[@单价]*订单[[#This Row],[数量]]", &g, near)
                .unwrap()
                .unwrap(),
            "C3*D3"
        );
        assert_eq!(
            to_a1("订单[[#Headers],[单价]:[数量]]", &g, near)
                .unwrap()
                .unwrap(),
            "$C$1:$D$1"
        );
        assert_eq!(to_a1("订单[#Totals]", &g, near).unwrap().unwrap(), "#REF!");
        assert!(to_a1("订单[@单价]", &g, Here::default()).is_err());
        assert_eq!(
            to_a1("SUM(订单)", &g, near).unwrap().unwrap(),
            "SUM($A$2:$F$4)"
        );
    }

    #[test]
    fn named_columns_count_but_the_middle_of_a_range_does_not() {
        let f = "SUM(订单[[单价]:[金额]])";
        assert!(uses_column(f, "订单", None, "金额"));
        assert!(!uses_column(f, "订单", None, "数量"));
        assert!(uses_item(
            "订单[[#Totals],[金额]]",
            "订单",
            None,
            Item::Totals
        ));
        assert_eq!(column_text("单 价", false), "[单 价]");
        assert_eq!(column_text("单价", false), "单价");
    }
}
