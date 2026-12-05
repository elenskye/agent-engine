//! 增删行时引用怎么移：行号的平移（`Shift`）、公式和范围的改写、合计扩进新行、自引用和点名某张表的判断。
use super::*;

/// 写入时的一步：在 `after` 后插 `count` 行，或一次删掉几行（行号从小到大、不重复）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Shift<'a> {
    Insert { after: u32, count: u32 },
    Delete(&'a [u32]),
}

impl Shift<'_> {
    pub(super) fn one(self, row: u32) -> Option<u32> {
        match self {
            Shift::Insert { after, count } => Some(if row > after { row + count } else { row }),
            Shift::Delete(gone) => match gone.binary_search(&row) {
                Ok(_) => None,
                Err(below) => Some(row - below as u32),
            },
        }
    }

    /// 平移范围的两端，整段删光时返回空。停在最后一行（1048576）的范围照 Excel：末端留在最后一行。
    pub(super) fn span(self, a: u32, b: u32) -> Option<(u32, u32)> {
        match self {
            Shift::Insert { .. } => Some((
                self.one(a)?,
                if b == MAX_ROW { MAX_ROW } else { self.one(b)? },
            )),
            Shift::Delete(gone) => {
                let x = a - gone.partition_point(|&d| d < a) as u32;
                let y = if b == MAX_ROW {
                    MAX_ROW
                } else {
                    b - gone.partition_point(|&d| d <= b) as u32
                };
                (y >= x).then_some((x, y))
            }
        }
    }
}

/// 平移公式对 `sheet` 行号的引用。`here` 是公式所在表。
pub(super) fn shift_formula(
    formula: &str,
    here: &str,
    sheet: &str,
    m: Shift,
) -> Result<String, String> {
    let mut outside = false;
    rewrite(formula, &mut |named, r| {
        if !named.unwrap_or(here).eq_ignore_ascii_case(sheet) {
            return Ok(r.text());
        }
        let text = match r {
            Ref::One(e) => match m.one(e.row) {
                Some(row) if row > MAX_ROW => None,
                Some(row) => Some(Ref::One(End { row, ..e }).text()),
                None => Some("#REF!".into()),
            },
            Ref::Two(a, b) => match m.span(a.row.min(b.row), a.row.max(b.row)) {
                Some((x, y)) if x > MAX_ROW || y > MAX_ROW => None,
                Some((x, y)) => {
                    let (x, y) = if a.row <= b.row { (x, y) } else { (y, x) };
                    Some(Ref::Two(End { row: x, ..a }, End { row: y, ..b }).text())
                }
                None => Some("#REF!".into()),
            },
            Ref::Rows(a, b) => match m.span(a.0.min(b.0), a.0.max(b.0)) {
                Some((x, y)) if x > MAX_ROW || y > MAX_ROW => None,
                Some((x, y)) => {
                    let (x, y) = if a.0 <= b.0 { (x, y) } else { (y, x) };
                    Some(Ref::Rows((x, a.1), (y, b.1)).text())
                }
                None => Some("#REF!".into()),
            },
            Ref::Cols(..) => Some(r.text()),
        };
        text.ok_or_else(|| outside = true)
    })
    .map_err(|()| {
        if outside {
            "新增行会把引用移出 Excel 的行数上限".into()
        } else {
            "公式里有跨几张表的引用".into()
        }
    })
}

/// `target` 表上停在 `after` 行的范围要扩进新行吗。`here`、`row` 是公式所在的表和行；
/// 同一张表上，公式在范围里面（逐行累计）的不扩。
pub(super) fn grows_into(formula: &str, here: &str, target: &str, row: u32, after: u32) -> bool {
    let mut hit = false;
    let _ = rewrite(formula, &mut |named, r| {
        if let Ref::Two(a, b) = r {
            hit |= ends_at(named, here, target, row, after, a.row, b.row);
        }
        Ok(r.text())
    });
    hit
}

pub(super) fn ends_at(
    named: Option<&str>,
    here: &str,
    target: &str,
    row: u32,
    after: u32,
    a: u32,
    b: u32,
) -> bool {
    let (lo, hi) = (a.min(b), a.max(b));
    let same = here.eq_ignore_ascii_case(target);
    named.unwrap_or(here).eq_ignore_ascii_case(target)
        && hi == after
        && lo < after
        && (!same || row > after || row < lo)
}

/// 把合计类公式的范围扩进新增行（条件同 `grows_into`）。
pub(super) fn grown_into(
    formula: &str,
    here: &str,
    target: &str,
    row: u32,
    after: u32,
    count: u32,
) -> String {
    rewrite(formula, &mut |named, r| {
        Ok(match r {
            Ref::Two(a, b) if ends_at(named, here, target, row, after, a.row, b.row) => {
                if a.row > b.row {
                    Ref::Two(
                        End {
                            row: after + count,
                            ..a
                        },
                        b,
                    )
                } else {
                    Ref::Two(
                        a,
                        End {
                            row: after + count,
                            ..b
                        },
                    )
                }
                .text()
            }
            r => r.text(),
        })
    })
    .unwrap_or_else(|_| formula.to_string())
}

/// 公式点到 `sheet` 了吗（认不出时按字面找表名，宁可多算）。
pub(super) fn refers_to(formula: &str, sheet: &str) -> bool {
    let mut hit = false;
    let parsed = rewrite(formula, &mut |named, r| {
        hit |= named.is_some_and(|n| n.eq_ignore_ascii_case(sheet));
        Ok(r.text())
    });
    hit || (parsed.is_err() && formula.contains(sheet))
}

/// 检查公式是否直接引用自己。
pub(super) fn names_itself(formula: &str, here: &str, col: u32, row: u32) -> bool {
    let mut hit = false;
    let _ = rewrite(formula, &mut |named, r| {
        if named.is_none_or(|n| n.eq_ignore_ascii_case(here)) {
            hit |= match r {
                Ref::One(e) => (e.col, e.row) == (col, row),
                Ref::Two(a, b) => {
                    col >= a.col.min(b.col)
                        && col <= a.col.max(b.col)
                        && row >= a.row.min(b.row)
                        && row <= a.row.max(b.row)
                }
                Ref::Rows(a, b) => row >= a.0.min(b.0) && row <= a.0.max(b.0),
                Ref::Cols(a, b) => col >= a.0.min(b.0) && col <= a.0.max(b.0),
            };
        }
        Ok(r.text())
    });
    hit
}

pub(super) fn check_range_bounds(sqref: &str, m: Shift, sheet: &str) -> Result<(), String> {
    for piece in sqref.split_whitespace() {
        let (_, start, _, end) = Area::parse(piece)
            .map(|a| a.bounds())
            .ok_or_else(|| tail_bad(sheet))?;
        if m.span(start, end)
            .is_some_and(|(x, y)| x > MAX_ROW || y > MAX_ROW)
        {
            return Err("新增行会把范围移出 Excel 的行数上限".into());
        }
    }
    Ok(())
}

/// 平移以空白分隔的一组范围。任一范围全删时返回空。
pub(super) fn moved_sqref(sqref: &str, m: Shift) -> Option<String> {
    let mut out = vec![];
    for piece in sqref.split_whitespace() {
        let (a, b) = piece
            .split_once(':')
            .map_or((piece, None), |(a, b)| (a, Some(b)));
        let (ca, ra) = parse_addr(a)?;
        match b {
            None => out.push(format!("{}{}", col_name(ca), m.one(ra)?)),
            Some(b) => {
                let (cb, rb) = parse_addr(b)?;
                let (x, y) = m.span(ra, rb)?;
                out.push(format!("{}{x}:{}{y}", col_name(ca), col_name(cb)));
            }
        }
    }
    Some(out.join(" "))
}
