//! 不拒、只提醒的：删行列让公式、超链接新冒出 `#REF!`，删掉的格子上的备注一起删了；加在范围末尾的行列，
//! 格子公式、定义的名称、数据验证、条件格式扩进去了，图表没扩。地址都按改之前的号。
use super::*;

/// 每张表一条提醒最多点名几处。
const SHOWN: usize = 5;

/// 「B3、C4、D5 等 8 格」。
fn listed(cells: &[String], unit: &str) -> String {
    let head = cells
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join("、");
    if cells.len() > SHOWN {
        format!("{head} 等 {} {unit}", cells.len())
    } else {
        head
    }
}

/// 这一批每张表删掉的行、列（排好、去重）：(表名, 方向, 号)。
fn removals(ops: &[Op]) -> Vec<(String, Axis, Vec<u32>)> {
    let mut out: Vec<(String, Axis, Vec<u32>)> = vec![];
    for op in ops {
        let (sheet, axis, n) = match op {
            Op::DeleteRow { sheet, row } => (sheet, Axis::Row, *row),
            Op::DeleteCol { sheet, col } => (sheet, Axis::Col, *col),
            _ => continue,
        };
        match out.iter_mut().find(|(s, a, _)| s == sheet && *a == axis) {
            Some((_, _, all)) => all.push(n),
            None => out.push((sheet.clone(), axis, vec![n])),
        }
    }
    for (_, _, all) in &mut out {
        all.sort_unstable();
        all.dedup();
    }
    out
}

fn shift_of(axis: Axis, gone: &[u32]) -> Shift<'_> {
    match axis {
        Axis::Row => Shift::Delete(gone),
        Axis::Col => Shift::DeleteCols(gone),
    }
}

/// 照这一批所有的删除挪一遍；认不出的交 `None`（不提醒）。
fn after_deletes(text: &str, here: &str, gone: &[(String, Axis, Vec<u32>)]) -> Option<String> {
    let mut f = text.to_string();
    for (sheet, axis, rows) in gone {
        f = shift_formula(&f, here, sheet, shift_of(*axis, rows)).ok()?;
    }
    Some(f)
}

/// 删行列后新冒出 `#REF!` 的格子公式和超链接（所有表上的），每张表一条提醒。照 Excel 不拒。
pub(super) fn ref_warnings(book: &Workbook, ops: &[Op]) -> Vec<String> {
    let gone = removals(ops);
    if gone.is_empty() {
        return vec![];
    }
    let deleted = |sheet: &str, col: u32, row: u32| {
        gone.iter().any(|(s, axis, all)| {
            s == sheet
                && all
                    .binary_search(&match axis {
                        Axis::Row => row,
                        Axis::Col => col,
                    })
                    .is_ok()
        })
    };
    let broken = |text: &str, here: &str| {
        !text.contains("#REF!")
            && after_deletes(text, here, &gone).is_some_and(|f| f.contains("#REF!"))
    };
    let mut out = vec![];
    for s in &book.sheets {
        if check_cancel(book.cancel.as_ref()).is_err() {
            return out;
        }
        // 这一批改成的值：公式照它查，改成别的就不查原来的公式。
        let mut set: HashMap<(u32, u32), &str> = HashMap::new();
        for op in ops {
            if let Op::Cell { sheet, cell, value } = op
                && *sheet == s.name
                && let Some(at) = parse_addr(cell)
            {
                set.insert(at, value);
            }
        }
        let mut cells: Vec<(u32, u32)> = vec![];
        for r in &s.rows {
            for c in &r.cells {
                if set.contains_key(&(c.col, r.r)) || deleted(&s.name, c.col, r.r) {
                    continue;
                }
                if let Some(f) = book.formula_text(s, r.r, c)
                    && broken(&f, &s.name)
                {
                    cells.push((c.col, r.r));
                }
            }
        }
        for (&(col, row), value) in &set {
            if let Some(f) = value.trim().strip_prefix('=')
                && !deleted(&s.name, col, row)
                && let Ok(f) = formula_for_file(f.trim())
                && broken(&f, &s.name)
            {
                cells.push((col, row));
            }
        }
        cells.sort_unstable_by_key(|&(c, r)| (r, c));
        if !cells.is_empty() {
            let names: Vec<String> = cells.iter().map(|&(c, r)| cell_name(c, r)).collect();
            out.push(format!(
                "表「{}」{} 的公式用到的格子被删掉，会变成 #REF!（地址按改之前的号）",
                s.name,
                listed(&names, "格")
            ));
        }
        let links: Vec<String> = hyperlinks(&s.tail)
            .into_iter()
            .filter(|(at, location)| {
                let own_gone = gone.iter().any(|(sheet, axis, all)| {
                    *sheet == s.name && kept_sqref(at, shift_of(*axis, all)).is_none()
                });
                !own_gone && broken(location, &s.name)
            })
            .map(|(at, location)| format!("{at}（指向 {location}）"))
            .collect();
        if !links.is_empty() {
            out.push(format!(
                "表「{}」{} 的超链接指向的格子被删掉，会变成 #REF!（地址按改之前的号）",
                s.name,
                listed(&links, "个")
            ));
        }
    }
    out
}

/// 认不出范围的名称（`OFFSET` 这类）作透视表数据源时，改掉的格子原来正好写着透视表用着的字段名：多半是数据源的
/// 表头，刷新时这个字段会丢。不知道范围，只提醒。
pub(super) fn field_warnings(book: &Workbook, ops: &[Op]) -> Vec<String> {
    let mut out = vec![];
    for op in ops {
        let Op::Cell { sheet, cell, value } = op else {
            continue;
        };
        let (Ok(i), Some((col, row))) = (book.sheet_index(sheet), parse_addr(cell)) else {
            continue;
        };
        let s = &book.sheets[i];
        let Some(old) = book.cell_at(s, col, row).filter(|c| c.f.is_none()) else {
            continue;
        };
        let was = book.value_text(old).trim().to_lowercase();
        if was.is_empty() || was == value.trim().trim_start_matches('\'').to_lowercase() {
            continue;
        }
        for (k, c) in book.pivots.caches.iter().enumerate() {
            let Source::Name {
                name,
                at: None,
                sheets,
            } = &c.source
            else {
                continue;
            };
            let used = |p: &&PivotAt| {
                p.cache == Some(k)
                    && p.used.iter().any(|u| {
                        c.fields
                            .get(*u)
                            .is_some_and(|f| f.trim().to_lowercase() == was)
                    })
            };
            if sheets.contains(&i)
                && let Some(p) = book.pivots.list.iter().find(used)
            {
                out.push(format!(
                    "表「{}」{cell} 原来的字「{}」是透视表「{}」用着的字段名，它的数据源（名称「{name}」）认不出范围：这一格要是数据源的表头，改了以后刷新会丢掉这个字段，请核对",
                    s.name,
                    book.value_text(old).trim(),
                    p.name
                ));
            }
        }
    }
    out
}

/// 表尾里点到本工作簿位置的超链接：(格子, location)。
fn hyperlinks(tail: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut r = tail_reader(tail);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "hyperlink" => {
                if let (Some(at), Some(location)) = (attr(&e, "ref"), attr(&e, "location")) {
                    out.push((at, location));
                }
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

/// 表尾里的条件格式、数据验证：(哪一种, 范围)。
fn rule_ranges(tail: &str) -> Vec<(&'static str, String)> {
    let mut out = vec![];
    let mut r = tail_reader(tail);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) => {
                let kind = match e.local_name().as_ref() {
                    "conditionalFormatting" => "条件格式",
                    "dataValidation" => "数据验证",
                    _ => continue,
                };
                if let Some(sqref) = attr(&e, "sqref") {
                    out.push((kind, sqref));
                }
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

/// 工作簿里定义的名称：(名字, 引用)。Excel 自己用的（`_xlnm.` 开头）不算。
fn defined_names(workbook: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut r = Reader::from_str(workbook);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "definedName" => {
                let name = attr(&e, "name").unwrap_or_default();
                let end = e.to_end().into_owned();
                let Ok(span) = r.read_to_end(end.name()) else {
                    return out;
                };
                if !name.starts_with("_xlnm.") {
                    out.push((
                        name,
                        unescape_raw(&workbook[span.start as usize..span.end as usize]),
                    ));
                }
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

/// 在 `sheet` 第 `after` 行（列）后加行（列）时，范围正好停在那里的：图表的数据、定义的名称、数据验证、条件格式
/// 扩进了新行（列），每样一句提醒（格子公式的扩展另有提醒）。按行分系列的图在最后一个系列后面加行（按列的加列）
/// 不会多出系列，另提醒。数据透视图不扩。
pub(super) fn growth_warnings(
    book: &Workbook,
    charts: &[crate::chart::ChartInfo],
    workbook: Option<&str>,
    (axis, sheet, after): (Axis, &str, u32),
) -> Vec<String> {
    let unit = axis.unit();
    let ends = |f: &str| grows_into(axis, f, "", sheet, 0, after);
    let mut out = vec![];
    for c in charts.iter().filter(|c| !c.pivot) {
        let refs = c.series.iter().flat_map(|s| {
            [&s.name_ref, &s.categories, &s.values]
                .into_iter()
                .flatten()
        });
        let mut hit: Vec<&String> = vec![];
        for f in refs.filter(|f| ends(f)) {
            if !hit.contains(&f) {
                hit.push(f);
            }
        }
        let place = if c.chartsheet { "图表页" } else { "表" };
        let title = c
            .title
            .as_deref()
            .map_or(" ".to_string(), |t| format!("「{t}」"));
        let who = format!("{place}「{}」的图 {}{title}", c.sheet, c.chart);
        if !hit.is_empty() {
            let refs: Vec<&str> = hit.iter().map(|f| f.as_str()).collect();
            out.push(format!("{who}的数据（{}）扩进了新{unit}", refs.join("、")));
        }
        if last_series_line(c, axis, sheet) == Some(after) {
            let (how, new) = match axis {
                Axis::Row => ("按行分系列", format!("第 {} 行", after + 1)),
                Axis::Col => ("按列分系列", format!(" {} 列", col_name(after + 1))),
            };
            out.push(format!(
                    "{place}「{}」的图 {} {how}，新加的{new}没有成为新系列：要的话用 excel_chart 改 data",
                    c.sheet, c.chart
                ));
        }
    }
    for (name, f) in workbook.map(defined_names).unwrap_or_default() {
        if ends(&f) {
            out.push(format!("定义的名称「{name}」（{f}）的范围扩进了新{unit}"));
        }
    }
    if let Ok(i) = book.sheet_index(sheet) {
        let s = &book.sheets[i];
        for (kind, sqref) in rule_ranges(&s.tail) {
            if sqref
                .split_whitespace()
                .any(|piece| piece_ends_at(piece, axis, after))
            {
                let line = format!("表「{}」{sqref} 的{kind}扩进了新{unit}", s.name);
                if !out.contains(&line) {
                    out.push(line);
                }
            }
        }
    }
    out
}

/// 每个系列的值都是 `sheet` 上的一行（`axis` 是行时；列同理）时，最后一个系列在第几行（列）。
fn last_series_line(c: &crate::chart::ChartInfo, axis: Axis, sheet: &str) -> Option<u32> {
    let mut last = None;
    for s in &c.series {
        let f = s.values.as_deref()?;
        let (name, range) = crate::formula::split_sheet(f)?;
        if !name.eq_ignore_ascii_case(sheet) {
            return None;
        }
        let a = crate::addr::Area::parse(&range.replace('$', ""))?;
        let n = match axis {
            Axis::Row if a.first_row == a.last_row && a.first_col < a.last_col => a.first_row,
            Axis::Col if a.first_col == a.last_col && a.first_row < a.last_row => a.first_col,
            _ => return None,
        };
        last = Some(last.map_or(n, |m: u32| m.max(n)));
    }
    last
}

/// 这一批在哪些表上增删行列，各怎么挪（各按改之前的号，插入的一条一步）。
fn line_shifts<'a>(ops: &[Op], gone: &'a [(String, Axis, Vec<u32>)]) -> Vec<(String, Shift<'a>)> {
    let added = ops.iter().filter_map(|op| match op {
        Op::AddRows { sheet, after, rows } => {
            Some((sheet.clone(), Axis::Row.insert(*after, rows.len() as u32)))
        }
        Op::AddCols {
            sheet, after, cols, ..
        } => Some((sheet.clone(), Axis::Col.insert(*after, cols.len() as u32))),
        _ => None,
    });
    let removed = gone
        .iter()
        .map(|(sheet, axis, all)| (sheet.clone(), shift_of(*axis, all)));
    added.chain(removed).collect()
}

/// 有跨几张表的引用的公式：(在哪里, 公式)。格子（这一批改掉的、删掉的不算）和定义的名称。
fn span_formulas(book: &Workbook, ops: &[Op], workbook: Option<&str>) -> Vec<(String, String)> {
    let gone = removals(ops);
    let spanning = |f: &str| {
        let mut hit = false;
        let _ = rewrite_spans(
            f,
            &mut |named, r| {
                hit |= named.is_some_and(|n| n.contains(':'));
                Ok(r.text())
            },
            true,
        );
        hit
    };
    let mut out = vec![];
    for s in &book.sheets {
        let set: std::collections::HashSet<(u32, u32)> = ops
            .iter()
            .filter_map(|op| match op {
                Op::Cell { sheet, cell, .. } if *sheet == s.name => parse_addr(cell),
                _ => None,
            })
            .collect();
        for r in &s.rows {
            for c in &r.cells {
                let dead = set.contains(&(c.col, r.r))
                    || gone.iter().any(|(sheet, axis, all)| {
                        let n = match axis {
                            Axis::Row => r.r,
                            Axis::Col => c.col,
                        };
                        *sheet == s.name && all.binary_search(&n).is_ok()
                    });
                if let Some(f) = book.formula_text(s, r.r, c).filter(|_| !dead)
                    && f.contains('!')
                    && f.contains(':')
                    && spanning(&f)
                {
                    let at = format!("表「{}」{}", s.name, cell_name(c.col, r.r));
                    out.push((at, f));
                }
            }
        }
    }
    for op in ops {
        if let Op::Cell { sheet, cell, value } = op
            && let Some(f) = value.trim().strip_prefix('=')
            && spanning(f)
        {
            out.push((format!("表「{sheet}」{cell}"), f.to_string()));
        }
    }
    for (name, f) in workbook.map(defined_names).unwrap_or_default() {
        if spanning(&f) {
            out.push((format!("定义的名称「{name}」"), f));
        }
    }
    out
}

/// 增删行列以后还指原来位置的跨几张表的引用（`一:三!C5`），每张表一句提醒。
pub(super) fn span_warnings(book: &Workbook, ops: &[Op], workbook: Option<&str>) -> Vec<String> {
    let gone = removals(ops);
    let shifts = line_shifts(ops, &gone);
    if shifts.is_empty() {
        return vec![];
    }
    let formulas = span_formulas(book, ops, workbook);
    let mut sheets: Vec<&String> = shifts.iter().map(|(s, _)| s).collect();
    sheets.dedup();
    let mut out = vec![];
    for sheet in sheets {
        let hit: Vec<String> = formulas
            .iter()
            .filter_map(|(at, f)| {
                let left = shifts
                    .iter()
                    .filter(|(s, _)| s == sheet)
                    .find_map(|(_, m)| left_behind(f, sheet, *m).into_iter().next())?;
                Some(format!("{at}（{left}）"))
            })
            .collect();
        let line = format!(
            "{} 用到跨几张表的引用，包含增删行列的表「{sheet}」：这种引用不跟着一张表挪，还指原来的位置，请核对要不要改",
            listed(&hit, "处")
        );
        if !hit.is_empty() && !out.contains(&line) {
            out.push(line);
        }
    }
    out
}

/// 跟着挪的做法下，一批里在同一个跨度的两张表上增删行列：引用跟哪张挪说不清，拒绝。
pub(super) fn crossed_spans(book: &Workbook, ops: &[Op], workbook: Option<&str>) -> Option<String> {
    let gone = removals(ops);
    let mut sheets: Vec<String> = line_shifts(ops, &gone)
        .into_iter()
        .map(|(s, _)| s)
        .collect();
    sheets.sort();
    sheets.dedup();
    if sheets.len() < 2 || crate::formula::span_edit() == SpanEdit::Stays {
        return None;
    }
    span_formulas(book, ops, workbook).iter().find_map(|(at, f)| {
        let mut both = None;
        let _ = rewrite_spans(
            f,
            &mut |named, r| {
                if let Some(n) = named.filter(|n| n.contains(':')) {
                    let moved = sheets.iter().filter(|s| span_moves(n, s) == Some(true));
                    if moved.count() > 1 {
                        both = Some(n.to_string());
                    }
                }
                Ok(r.text())
            },
            true,
        );
        both.map(|n| format!("{at} 用到跨几张表的引用（{n}），一批里在其中两张表上增删行列，它跟哪张挪说不清：请分两批提交"))
    })
}

/// 删行列时一起删掉的备注（格子被删的），每张表一句提醒（地址按改之前的号）。
pub(super) fn note_warnings(book: &Workbook, ops: &[Op]) -> Vec<String> {
    let mut out = vec![];
    for (sheet, axis, all) in removals(ops) {
        let Some(s) = book.sheets.iter().find(|s| s.name == sheet) else {
            continue;
        };
        let cells: Vec<String> = s
            .notes
            .iter()
            .filter(|&&(col, row)| {
                let n = match axis {
                    Axis::Row => row,
                    Axis::Col => col,
                };
                all.binary_search(&n).is_ok()
            })
            .map(|&(col, row)| cell_name(col, row))
            .collect();
        if !cells.is_empty() {
            out.push(format!(
                "表「{}」{} 的备注随{}删掉了（地址按改之前的号）",
                s.name,
                listed(&cells, "条"),
                axis.unit()
            ));
        }
    }
    out
}
