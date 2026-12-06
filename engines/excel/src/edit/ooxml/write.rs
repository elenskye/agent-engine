//! 写出：先改格子，再按和顺序无关的步骤增删行、列，最后只重写动过的部件，别的按原压缩字节复制。
use super::*;

/// 按选定操作输出工作簿。
#[cfg(test)]
pub(super) fn apply(data: &[u8], ops: &[Op]) -> Result<Vec<u8>, Fail> {
    apply_edits(
        data,
        Workbook::open(data, None)?,
        ops,
        Limits::default().max_part,
        None,
    )
}

/// 一张表上的一步移动：插行（带新行的值）、一次删掉几行，插列、一次删掉几列。
pub(super) enum Step<'a> {
    Add {
        sheet: &'a str,
        after: u32,
        rows: &'a [Vec<String>],
    },
    Delete {
        sheet: &'a str,
        rows: Vec<u32>,
    },
    AddCols {
        sheet: &'a str,
        after: u32,
        from_row: u32,
        cols: &'a [Vec<String>],
    },
    DeleteCols {
        sheet: &'a str,
        cols: Vec<u32>,
    },
}

/// 一个方向上的一处插入：(表, 在第几号后, 加几个)。
type Insert<'a> = (&'a str, u32, usize);
/// 一张表上一次要删的号。
type Removal<'a> = (&'a str, Vec<u32>);

/// 同一个方向上的插入和删除：插入从后往前排；删的号按插入换算（原号加上它前面插进来的数目），
/// 所以插在被删范围里的新行（列）留在范围里。
fn line_steps<'a>(
    adds: Vec<Insert<'a>>,
    gone: Vec<(&'a str, u32)>,
) -> (Vec<Insert<'a>>, Vec<Removal<'a>>) {
    let mut adds = adds;
    adds.sort_by_key(|(_, after, _)| std::cmp::Reverse(*after));
    let mut deletes: Vec<Removal> = vec![];
    for (sheet, n) in gone {
        let before: usize = adds
            .iter()
            .filter(|(s, after, _)| *s == sheet && *after < n)
            .map(|(_, _, count)| count)
            .sum();
        let n = n + before as u32;
        match deletes.iter_mut().find(|(s, _)| *s == sheet) {
            Some((_, all)) => all.push(n),
            None => deletes.push((sheet, vec![n])),
        }
    }
    for (_, all) in &mut deletes {
        all.sort_unstable();
        all.dedup();
    }
    (adds, deletes)
}

/// 增删的做法和处理顺序无关：先做完所有插入（列再行，各自从后往前），再每张表一次删掉要删的行、列。
/// 一张表一批里只有一个方向（规划时拦下），所以行和列的先后不影响结果。
pub(super) fn steps(ops: &[Op]) -> Vec<Step<'_>> {
    let mut row_values: HashMap<(&str, u32), &[Vec<String>]> = HashMap::new();
    // 新列的值：(从第几行起, 新列)。
    type Cols<'a> = (u32, &'a [Vec<String>]);
    let mut col_values: HashMap<(&str, u32), Cols> = HashMap::new();
    let (mut row_adds, mut row_gone, mut col_adds, mut col_gone) = (vec![], vec![], vec![], vec![]);
    for op in ops {
        match op {
            Op::AddRows { sheet, after, rows } => {
                row_adds.push((sheet.as_str(), *after, rows.len()));
                row_values.insert((sheet.as_str(), *after), rows.as_slice());
            }
            Op::DeleteRow { sheet, row } => row_gone.push((sheet.as_str(), *row)),
            Op::AddCols {
                sheet,
                after,
                from_row,
                cols,
            } => {
                col_adds.push((sheet.as_str(), *after, cols.len()));
                col_values.insert((sheet.as_str(), *after), (*from_row, cols.as_slice()));
            }
            Op::DeleteCol { sheet, col } => col_gone.push((sheet.as_str(), *col)),
            Op::Cell { .. } => {}
        }
    }
    let (row_adds, row_deletes) = line_steps(row_adds, row_gone);
    let (col_adds, col_deletes) = line_steps(col_adds, col_gone);
    let mut out: Vec<Step> = vec![];
    for (sheet, after, _) in col_adds {
        let (from_row, cols) = col_values[&(sheet, after)];
        out.push(Step::AddCols {
            sheet,
            after,
            from_row,
            cols,
        });
    }
    for (sheet, after, _) in row_adds {
        let rows = row_values[&(sheet, after)];
        out.push(Step::Add { sheet, after, rows });
    }
    for (sheet, rows) in row_deletes {
        out.push(Step::Delete { sheet, rows });
    }
    for (sheet, cols) in col_deletes {
        out.push(Step::DeleteCols { sheet, cols });
    }
    out
}

/// 新行（列）里的公式按「原表只做完这一组插入」的号写：新行占 `after+1 … after+count`，原来在
/// `after` 下面的行下移 `count`，所以新行能引用自己；列同理。已经做过的插入（`done`：表、方向、after、
/// 数目）换到这套号里照常挪（合计照常扩）；之后的插入和最后的删除像对别的公式一样作用在它上面。
/// `pos` 是公式所在格在 `axis` 方向上的号。
pub(super) fn new_line_formula(
    formula: String,
    here: &str,
    (axis, pos): (Axis, u32),
    after: u32,
    count: u32,
    done: &[(String, Axis, u32, u32)],
) -> Result<String, String> {
    let mut f = formula;
    for (sheet, done_axis, a, c) in done {
        let same = sheet.eq_ignore_ascii_case(here) && *done_axis == axis;
        let a = if same && *a > after { a + count } else { *a };
        let moved = shift_formula(&f, here, sheet, done_axis.insert(a, *c))?;
        f = if grows_into(*done_axis, &f, here, sheet, pos, a) {
            grown_into(*done_axis, &moved, here, sheet, pos, a, *c)
        } else {
            moved
        };
    }
    Ok(f)
}

pub(super) fn apply_edits(
    data: &[u8],
    mut book: Workbook,
    ops: &[Op],
    max_part: u64,
    cancel: Option<&Cancel>,
) -> Result<Vec<u8>, Fail> {
    let mut workbook = read_part(data, WORKBOOK, max_part)?.ok_or_else(bad)?;
    let (date1904, has_styles) = (book.date1904, book.has_styles);
    let strings = std::mem::take(&mut book.strings);
    // 先按原行号修改格子。
    for op in ops {
        check_cancel(cancel)?;
        if let Op::Cell { sheet, cell, value } = op {
            let i = book.sheet_index(sheet)?;
            let (col, row) = parse_addr(cell).ok_or_else(|| format!("「{cell}」不是格子的位置"))?;
            let styles = &mut book.styles;
            book.sheets[i].set(styles, has_styles, date1904, &strings, (col, row), value)?;
        }
    }
    // 超链接随行列删掉时，它们的关系也要去掉：先记下原来用到的。
    let old_links: Vec<_> = book.sheets.iter().map(|s| link_ids(&s.tail)).collect();
    // 再按和顺序无关的步骤增删行、列。
    let mut done: Vec<(String, Axis, u32, u32)> = vec![];
    let mut follow = Follow::read(data, &book, max_part, cancel)?;
    for step in steps(ops) {
        check_cancel(cancel)?;
        let (sheet, m) = match &step {
            Step::Add { sheet, after, rows } => (
                *sheet,
                Shift::Insert {
                    after: *after,
                    count: rows.len() as u32,
                },
            ),
            Step::Delete { sheet, rows } => (*sheet, Shift::Delete(rows)),
            Step::AddCols {
                sheet, after, cols, ..
            } => (
                *sheet,
                Shift::InsertCols {
                    after: *after,
                    count: cols.len() as u32,
                },
            ),
            Step::DeleteCols { sheet, cols } => (*sheet, Shift::DeleteCols(cols)),
        };
        let i = book.sheet_index(sheet)?;
        let name = book.sheets[i].name.clone();
        if !book.sheets[i].fixed.is_empty() {
            return Err(format!(
                "表「{name}」有{}，{}会错位",
                book.sheets[i].fixed.join("、"),
                m.axis().verb()
            )
            .into());
        }
        for other in book.sheets.iter_mut() {
            other.formulas_moved(&name, m, cancel)?;
        }
        // 落在表格对象里的新行：没给值的计算列照计算列的公式填上。
        let filled = match &step {
            Step::Add { after, rows, .. } => book.filled_rows(i, *after, rows),
            _ => vec![],
        };
        follow.moved(&name, m)?;
        let styles = &mut book.styles;
        match &step {
            Step::Add { after, .. } => {
                let (after, rows) = (*after, filled.as_slice());
                let count = rows.len() as u32;
                let adjust = |f: String, row: u32| {
                    new_line_formula(f, &name, (Axis::Row, row), after, count, &done)
                };
                book.sheets[i]
                    .insert_rows(styles, has_styles, date1904, after, rows, &adjust, cancel)?;
            }
            Step::AddCols {
                after,
                from_row,
                cols,
                ..
            } => {
                let (after, count) = (*after, cols.len() as u32);
                let adjust = |f: String, col: u32| {
                    new_line_formula(f, &name, (Axis::Col, col), after, count, &done)
                };
                book.sheets[i].insert_cols(
                    styles,
                    has_styles,
                    date1904,
                    (after, *from_row),
                    cols,
                    &adjust,
                    cancel,
                )?;
            }
            Step::Delete { .. } => book.sheets[i].move_rows(m, cancel)?,
            Step::DeleteCols { .. } => book.sheets[i].move_cols(m, cancel)?,
        }
        book.move_tables(i, m)?;
        workbook = moved_names(&workbook, &name, m)?;
        if let Some((after, count)) = m.inserted() {
            done.push((name, m.axis(), after, count));
        }
    }
    workbook = with_recalc(&workbook);
    let mut changed: HashMap<String, String> = book
        .sheets
        .iter()
        .filter(|s| s.changed)
        .map(|s| (s.part.clone(), s.xml()))
        .collect();
    changed.extend(
        book.tables
            .iter()
            .filter(|t| t.changed)
            .map(|t| (t.part.clone(), t.xml.clone())),
    );
    for (s, old) in book.sheets.iter().zip(&old_links) {
        if !s.changed || old.is_empty() {
            continue;
        }
        let now = link_ids(&s.tail);
        let gone: std::collections::HashSet<String> = old.difference(&now).cloned().collect();
        if gone.is_empty() {
            continue;
        }
        let (dir, file) = s.part.rsplit_once('/').unwrap_or(("", &s.part));
        let part = format!("{dir}/_rels/{file}.rels");
        if let Some(rels) = read_part(data, &part, max_part)?
            && let Some(new) = rels_without_links(&rels, &gone, &changed[&s.part])?
        {
            changed.insert(part, new);
        }
    }
    let styles_xml = if book.styles.xfs.len() > book.styles.read {
        read_part(data, STYLES, max_part)?.map(|x| with_new_xfs(&x, &book.styles))
    } else {
        None
    };
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|_| bad())?;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for i in 0..zip.len() {
        check_cancel(cancel)?;
        let name = zip
            .name_for_index(i)
            .ok_or_else(bad)?
            .map_err(|_| bad())?
            .to_string();
        let new: Option<String> = match name.as_str() {
            CALC_CHAIN => continue,
            WORKBOOK => Some(workbook.clone()),
            WORKBOOK_RELS | CONTENT_TYPES => match read_part(data, &name, max_part)? {
                Some(xml) => without_calc_chain(&xml)?,
                None => None,
            },
            STYLES => styles_xml.clone(),
            n => changed.get(n).cloned().or_else(|| follow.part(n)),
        };
        let written = match new {
            Some(text) => w
                .start_file(name, opts)
                .and_then(|()| Ok(w.write_all(text.as_bytes())?)),
            None => {
                let f = zip.by_index_raw(i).map_err(|_| bad())?;
                w.raw_copy_file(f)
            }
        };
        written.map_err(|_| "写新文件时出错，没有生成文件".to_string())?;
    }
    Ok(w.finish()
        .map_err(|_| "写新文件时出错，没有生成文件".to_string())?
        .into_inner())
}
