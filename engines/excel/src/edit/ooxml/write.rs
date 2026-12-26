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
    .map(|(out, _)| out)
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
/// 同一张表两个方向都动时（`docs/decisions.md`「改与建」）：新行的值照改之前的列排，加行时换成加列以后的列号（`spread`）；
/// 新列的值只写原有的行，后面的加行、删行照常挪它们。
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
            _ => {}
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
/// `pos` 是公式所在格在 `axis` 方向上的号，`cross` 是另一个方向上改之前的号（同一张表先加了列再加行时，
/// 新行里的公式照常跟着加的列挪）。
pub(super) fn new_line_formula(
    formula: String,
    here: &str,
    (axis, pos, cross): (Axis, u32, u32),
    after: u32,
    count: u32,
    done: &[(String, Axis, u32, u32)],
) -> Result<String, String> {
    let mut f = formula;
    for (sheet, done_axis, a, c) in done {
        let same = sheet.eq_ignore_ascii_case(here) && *done_axis == axis;
        let a = if same && *a > after { a + count } else { *a };
        let pos = if *done_axis == axis { pos } else { cross };
        let moved = shift_formula(&f, here, sheet, done_axis.insert(a, *c))?;
        f = if grows_into(*done_axis, &f, here, sheet, pos, a) {
            grown_into(*done_axis, &moved, here, sheet, pos, a, *c)
        } else {
            moved
        };
    }
    Ok(f)
}

/// 新行的值（照改之前的列排）换到这张表已经加过的列之后的列号，新列空着；交回换好的几行和「新列号 → 原列号」。
fn spread(
    rows: &[Vec<String>],
    sheet: &str,
    done: &[(String, Axis, u32, u32)],
) -> (Vec<Vec<String>>, HashMap<u32, u32>) {
    let inserts: Vec<(u32, u32)> = done
        .iter()
        .filter(|(s, axis, ..)| s.eq_ignore_ascii_case(sheet) && *axis == Axis::Col)
        .map(|(_, _, a, c)| (*a, *c))
        .collect();
    let mut back = HashMap::new();
    if inserts.is_empty() {
        return (rows.to_vec(), back);
    }
    // 加列从右往左做，`a` 都是改之前的列号
    let to = |col: u32| {
        col + inserts
            .iter()
            .filter(|(a, _)| *a < col)
            .map(|(_, c)| c)
            .sum::<u32>()
    };
    let spread = rows
        .iter()
        .map(|r| {
            let mut out = vec![String::new(); r.len().max(1)];
            for (k, v) in r.iter().enumerate() {
                let col = to(k as u32 + 1);
                if out.len() < col as usize {
                    out.resize(col as usize, String::new());
                }
                out[col as usize - 1] = v.clone();
                back.insert(col, k as u32 + 1);
            }
            out
        })
        .collect();
    (spread, back)
}

pub(super) fn apply_edits(
    data: &[u8],
    mut book: Workbook,
    ops: &[Op],
    max_part: u64,
    cancel: Option<&Cancel>,
) -> Result<(Vec<u8>, Vec<String>), Fail> {
    let pkg = Package::open(data, max_part)?;
    let paths = book.paths.clone();
    let mut workbook = pkg.read(&paths.workbook)?.ok_or_else(bad)?;
    let workbook_before = workbook.clone();
    let (date1904, has_styles) = (book.date1904, book.has_styles);
    let headers = book.guessed_headers(ops);
    let strings = std::mem::take(&mut book.strings);
    let mut parts = Parts::new(&pkg);
    // 先按原行号修改格子（改格子、查找替换、超链接的显示字），再填充、排序。
    for op in ops {
        check_cancel(cancel)?;
        match op {
            Op::Cell { sheet, cell, value } => {
                let i = book.sheet_index(sheet)?;
                let (col, row) =
                    parse_addr(cell).ok_or_else(|| format!("「{cell}」不是格子的位置"))?;
                let styles = &mut book.styles;
                book.sheets[i].set(styles, has_styles, date1904, &strings, (col, row), value)?;
            }
            Op::Put { sheet, cell, value } => {
                let i = book.sheet_index(sheet)?;
                let (col, row) =
                    parse_addr(cell).ok_or_else(|| format!("「{cell}」不是格子的位置"))?;
                let styles = &mut book.styles;
                book.sheets[i].put(styles, has_styles, (col, row), value.clone());
            }
            _ => {}
        }
    }
    for op in ops {
        check_cancel(cancel)?;
        match op {
            Op::Fill { sheet, area, right } => {
                let i = book.sheet_index(sheet)?;
                book.sheets[i].fill_area(*area, *right);
            }
            Op::Sort {
                sheet,
                cols,
                first,
                order,
            } => {
                let i = book.sheet_index(sheet)?;
                let s = &mut book.sheets[i];
                s.sort_rows(*cols, *first, order);
                s.tail = without_sort_state(&s.tail)?;
            }
            _ => {}
        }
    }
    // 超链接：一张表一次改完表尾和关系。
    for i in 0..book.sheets.len() {
        let name = book.sheets[i].name.clone();
        let edits: Vec<(u32, u32, Option<&NewLink>)> = ops
            .iter()
            .filter_map(|op| match op {
                Op::Link {
                    sheet,
                    col,
                    row,
                    link,
                } if *sheet == name => Some((*col, *row, link.as_ref())),
                _ => None,
            })
            .collect();
        write_links(&mut book.sheets[i], &edits, &mut parts)?;
    }
    // 超链接随行列删掉时，它们的关系也要去掉：先记下这一刻用到的。
    let old_links: Vec<_> = book.sheets.iter().map(|s| link_ids(&s.tail)).collect();
    // 备注：先改部件，同一批的增删行列再挪改过的。
    let mut notes = NoteFollow::read(&pkg, &book)?;
    write_notes(&mut book, ops, &mut notes, &mut parts)?;
    // 再按和顺序无关的步骤增删行、列。
    let mut done: Vec<(String, Axis, u32, u32)> = vec![];
    let mut follow = Follow::read(&pkg, &book, cancel)?;
    let mut pivots = PivotFollow::read(&book);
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
        let like = match &step {
            Step::Add { after, .. } => book.styled_like(i, *after, headers.get(&i).copied()),
            _ => 0,
        };
        // 落在表格对象里的新行：没给值的计算列照计算列的公式填上。这张表先加了列的，新行的值先换到加列以后的列号。
        let (filled, back) = match &step {
            Step::Add { after, rows, .. } => {
                let (rows, back) = spread(rows, &name, &done);
                (book.filled_rows(i, *after, &rows), back)
            }
            _ => (vec![], HashMap::new()),
        };
        follow.moved(&name, m)?;
        pivots.moved(&name, m)?;
        notes.moved(&name, m)?;
        let styles = &mut book.styles;
        match &step {
            Step::Add { after, .. } => {
                let (after, rows) = (*after, filled.as_slice());
                let count = rows.len() as u32;
                let adjust = |f: String, col: u32, row: u32| {
                    let cross = back.get(&col).copied().unwrap_or(col);
                    new_line_formula(f, &name, (Axis::Row, row, cross), after, count, &done)
                };
                book.sheets[i].insert_rows(
                    styles,
                    has_styles,
                    date1904,
                    (after, like),
                    rows,
                    &adjust,
                    cancel,
                )?;
            }
            Step::AddCols {
                after,
                from_row,
                cols,
                ..
            } => {
                let (after, count) = (*after, cols.len() as u32);
                let adjust = |f: String, col: u32, row: u32| {
                    new_line_formula(f, &name, (Axis::Col, col, row), after, count, &done)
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
    // 备注一条不剩时，表上的 legacyDrawing 要在写出表之前去掉。
    let note_out = notes.finish(&mut book)?;
    let step = crate::steps::step("写：表写成 XML");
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
    drop(step);
    for (s, old) in book.sheets.iter().zip(&old_links) {
        if !s.changed || old.is_empty() {
            continue;
        }
        let now = link_ids(&s.tail);
        let gone: std::collections::HashSet<String> = old.difference(&now).cloned().collect();
        if gone.is_empty() {
            continue;
        }
        let part = rels_of(&s.part);
        if let Some(rels) = parts.text(&part)?
            && let Some(new) = rels_without_links(&rels, &gone, &changed[&s.part])?
        {
            parts.put(&part, new);
        }
    }
    // 去掉的备注部件：表的关系里指着它们的去掉。
    for (sheet_part, ids) in &note_out.rels {
        parts.drop_rels(sheet_part, ids)?;
    }
    for (path, xml) in note_out.replaced {
        parts.put(&path, xml);
    }
    for path in &note_out.removed {
        parts.remove(path);
    }
    let styles_xml = if book.styles.xfs.len() > book.styles.read {
        match &paths.styles {
            Some(p) => pkg.read(p)?.map(|x| with_new_xfs(&x, &book.styles)),
            None => None,
        }
    } else {
        None
    };
    // 只重写动过的部件；去掉 calcChain 和指着它的关系、内容类型。
    let step = crate::steps::step("写：收尾（透视、关系）");
    let mut job = Repack::default();
    job.replaced.extend(changed);
    job.replaced.extend(follow.changed());
    // 透视表数据源的表头要读改完的字
    book.strings = strings;
    let (pivot_parts, warnings) = pivots.finish(&pkg, &workbook_before, &workbook, &book)?;
    job.replaced.extend(pivot_parts);
    for name in [paths.workbook_rels.as_str(), CONTENT_TYPES] {
        if let Some(xml) = pkg.read(name)?
            && let Some(new) = without_calc_chain(&xml)?
        {
            job.replaced.insert(name.into(), new);
        }
    }
    let types = match job.replaced.get(CONTENT_TYPES) {
        Some(x) => Some(x.clone()),
        None => pkg.read(CONTENT_TYPES)?,
    };
    if let Some(new) = parts.finish(&mut job, types)? {
        job.replaced.insert(CONTENT_TYPES.into(), new);
    }
    if let Some(xml) = styles_xml {
        job.replaced
            .insert(paths.styles.clone().expect("有样式表才改"), xml);
    }
    job.replaced.insert(paths.workbook, workbook);
    job.removed.extend(paths.calc_chain);
    drop(step);
    let _step = crate::steps::step("写：重新打包");
    Ok((repack(data, job, cancel)?, warnings))
}
