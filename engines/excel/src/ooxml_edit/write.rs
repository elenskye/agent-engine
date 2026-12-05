//! 写出：先改格子，再按和顺序无关的步骤增删行，最后只重写动过的部件，别的按原压缩字节复制。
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

/// 一张表上的一步移动：插行（带新行的值），或一次删掉几行。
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
}

/// 增删行的做法和处理顺序无关：先做完所有插入（从下往上），再每张表一次删掉要删的行。
/// 删的行号按插入换算（原行号加上它上面插进来的行数），所以插在被删范围里的新行留在范围里。
pub(super) fn steps(ops: &[Op]) -> Vec<Step<'_>> {
    let mut adds: Vec<(&str, u32, &[Vec<String>])> = ops
        .iter()
        .filter_map(|o| match o {
            Op::AddRows { sheet, after, rows } => Some((sheet.as_str(), *after, rows.as_slice())),
            _ => None,
        })
        .collect();
    adds.sort_by_key(|(_, after, _)| std::cmp::Reverse(*after));
    let mut deletes: Vec<(&str, Vec<u32>)> = vec![];
    for op in ops {
        if let Op::DeleteRow { sheet, row } = op {
            let above: usize = adds
                .iter()
                .filter(|(s, after, _)| s == sheet && after < row)
                .map(|(_, _, rows)| rows.len())
                .sum();
            let row = row + above as u32;
            match deletes.iter_mut().find(|(s, _)| s == sheet) {
                Some((_, rows)) => rows.push(row),
                None => deletes.push((sheet, vec![row])),
            }
        }
    }
    let mut out: Vec<Step> = adds
        .into_iter()
        .map(|(sheet, after, rows)| Step::Add { sheet, after, rows })
        .collect();
    for (sheet, mut rows) in deletes {
        rows.sort_unstable();
        rows.dedup();
        out.push(Step::Delete { sheet, rows });
    }
    out
}

/// 新行里的公式按「原表只做完这一组插入」的行号写：新行占 `after+1 … after+count`，原来在
/// `after` 下面的行下移 `count`，所以新行能引用自己。已经做过的插入（`done`：表、after、行数，
/// 都在它下面）换到这套行号里照常挪（合计照常扩）；之后的插入和最后的删除像对别的公式一样作用在它上面。
pub(super) fn new_row_formula(
    formula: String,
    here: &str,
    row: u32,
    after: u32,
    count: u32,
    done: &[(String, u32, u32)],
) -> Result<String, String> {
    let mut f = formula;
    for (sheet, a, c) in done {
        let a = if sheet.eq_ignore_ascii_case(here) && *a > after {
            a + count
        } else {
            *a
        };
        let m = Shift::Insert {
            after: a,
            count: *c,
        };
        let moved = shift_formula(&f, here, sheet, m)?;
        f = if grows_into(&f, here, sheet, row, a) {
            grown_into(&moved, here, sheet, row, a, *c)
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
    // 再从下向上增删行，避免上方位置改变。
    let mut done: Vec<(String, u32, u32)> = vec![];
    for step in steps(ops) {
        check_cancel(cancel)?;
        let (sheet, m) = match &step {
            Step::Add {
                sheet, after, rows, ..
            } => (
                *sheet,
                Shift::Insert {
                    after: *after,
                    count: rows.len() as u32,
                },
            ),
            Step::Delete { sheet, rows } => (*sheet, Shift::Delete(rows)),
        };
        let i = book.sheet_index(sheet)?;
        let name = book.sheets[i].name.clone();
        if !book.sheets[i].fixed.is_empty() {
            return Err(format!(
                "表「{name}」有{}，加行删行会错位",
                book.sheets[i].fixed.join("、")
            )
            .into());
        }
        for other in book.sheets.iter_mut() {
            other.formulas_moved(&name, m, cancel)?;
        }
        match &step {
            Step::Add { after, rows, .. } => {
                let (after, count) = (*after, rows.len() as u32);
                let adjust =
                    |f: String, row: u32| new_row_formula(f, &name, row, after, count, &done);
                let styles = &mut book.styles;
                book.sheets[i]
                    .insert_rows(styles, has_styles, date1904, after, rows, &adjust, cancel)?;
            }
            Step::Delete { .. } => book.sheets[i].move_rows(m, cancel)?,
        }
        workbook = moved_names(&workbook, &name, m)?;
        if let Step::Add { after, rows, .. } = step {
            done.push((name, after, rows.len() as u32));
        }
    }
    workbook = with_recalc(&workbook);
    let changed: HashMap<String, String> = book
        .sheets
        .iter()
        .filter(|s| s.changed)
        .map(|s| (s.part.clone(), s.xml()))
        .collect();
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
            n => changed.get(n).cloned(),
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
