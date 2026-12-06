//! 增删行列时引用怎么移：行号、列号的平移（`Shift`）、公式和范围的改写、合计扩进新行新列、自引用和点名某张表的判断。
use super::*;

/// 增删的是行还是列。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Axis {
    Row,
    Col,
}

impl Axis {
    /// 这个方向的上限：1048576 行、16384 列。
    pub(super) fn max(self) -> u32 {
        match self {
            Axis::Row => MAX_ROW,
            Axis::Col => MAX_COL,
        }
    }

    /// 拒绝原因里的说法。
    pub(super) fn verb(self) -> &'static str {
        match self {
            Axis::Row => "加行删行",
            Axis::Col => "增删列",
        }
    }

    pub(super) fn unit(self) -> &'static str {
        match self {
            Axis::Row => "行",
            Axis::Col => "列",
        }
    }

    /// 一端在这个方向上的号。
    pub(super) fn of(self, e: End) -> u32 {
        match self {
            Axis::Row => e.row,
            Axis::Col => e.col,
        }
    }

    pub(super) fn with(self, e: End, n: u32) -> End {
        match self {
            Axis::Row => End { row: n, ..e },
            Axis::Col => End { col: n, ..e },
        }
    }

    /// 插入的一步。
    pub(super) fn insert<'a>(self, after: u32, count: u32) -> Shift<'a> {
        match self {
            Axis::Row => Shift::Insert { after, count },
            Axis::Col => Shift::InsertCols { after, count },
        }
    }
}

/// 写入时的一步：在 `after` 后插 `count` 行（列），或一次删掉几行（列）（号从小到大、不重复）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Shift<'a> {
    Insert { after: u32, count: u32 },
    Delete(&'a [u32]),
    InsertCols { after: u32, count: u32 },
    DeleteCols(&'a [u32]),
}

impl Shift<'_> {
    pub(super) fn axis(self) -> Axis {
        match self {
            Shift::Insert { .. } | Shift::Delete(_) => Axis::Row,
            Shift::InsertCols { .. } | Shift::DeleteCols(_) => Axis::Col,
        }
    }

    /// 插入时的 (after, count)。
    pub(super) fn inserted(self) -> Option<(u32, u32)> {
        match self {
            Shift::Insert { after, count } | Shift::InsertCols { after, count } => {
                Some((after, count))
            }
            Shift::Delete(_) | Shift::DeleteCols(_) => None,
        }
    }

    /// 一个号（行号或列号，看 `axis`）的去向；被删的交 `None`。
    pub(super) fn one(self, n: u32) -> Option<u32> {
        match self {
            Shift::Insert { after, count } | Shift::InsertCols { after, count } => {
                Some(if n > after { n + count } else { n })
            }
            Shift::Delete(gone) | Shift::DeleteCols(gone) => match gone.binary_search(&n) {
                Ok(_) => None,
                Err(below) => Some(n - below as u32),
            },
        }
    }

    /// 平移范围的两端，整段删光时返回空。停在最后一行（列）的范围照 Excel：末端留在最后一行（列）。
    pub(super) fn span(self, a: u32, b: u32) -> Option<(u32, u32)> {
        let max = self.axis().max();
        match self {
            Shift::Insert { .. } | Shift::InsertCols { .. } => {
                Some((self.one(a)?, if b == max { max } else { self.one(b)? }))
            }
            Shift::Delete(gone) | Shift::DeleteCols(gone) => {
                let x = a - gone.partition_point(|&d| d < a) as u32;
                let y = if b == max {
                    max
                } else {
                    b - gone.partition_point(|&d| d <= b) as u32
                };
                (y >= x).then_some((x, y))
            }
        }
    }
}

/// 平移公式对 `sheet` 的行号（或列号，看 `m`）的引用。`here` 是公式所在表。
pub(super) fn shift_formula(
    formula: &str,
    here: &str,
    sheet: &str,
    m: Shift,
) -> Result<String, String> {
    let axis = m.axis();
    let max = axis.max();
    let mut outside = false;
    rewrite(formula, &mut |named, r| {
        if !named.unwrap_or(here).eq_ignore_ascii_case(sheet) {
            return Ok(r.text());
        }
        // 一段的两端，照原来的先后：挪出上限交 None，整段删光交 Some(None)。
        let ends = |p: u32, q: u32| match m.span(p.min(q), p.max(q)) {
            Some((x, y)) if x > max || y > max => None,
            Some((x, y)) => Some(Some(if p <= q { (x, y) } else { (y, x) })),
            None => Some(None),
        };
        let gone = || "#REF!".to_string();
        let text = match r {
            Ref::One(e) => match m.one(axis.of(e)) {
                Some(n) if n > max => None,
                Some(n) => Some(Ref::One(axis.with(e, n)).text()),
                None => Some(gone()),
            },
            Ref::Two(a, b) => ends(axis.of(a), axis.of(b)).map(|e| {
                e.map_or_else(gone, |(x, y)| {
                    Ref::Two(axis.with(a, x), axis.with(b, y)).text()
                })
            }),
            Ref::Rows(a, b) if axis == Axis::Row => ends(a.0, b.0)
                .map(|e| e.map_or_else(gone, |(x, y)| Ref::Rows((x, a.1), (y, b.1)).text())),
            Ref::Cols(a, b) if axis == Axis::Col => ends(a.0, b.0)
                .map(|e| e.map_or_else(gone, |(x, y)| Ref::Cols((x, a.1), (y, b.1)).text())),
            Ref::Rows(..) | Ref::Cols(..) => Some(r.text()),
        };
        text.ok_or_else(|| outside = true)
    })
    .map_err(|()| {
        if outside {
            format!(
                "新增{}会把引用移出 Excel 的{}数上限",
                axis.unit(),
                axis.unit()
            )
        } else {
            "公式里有跨几张表的引用".into()
        }
    })
}

/// `target` 表上停在第 `after` 行（列，看 `axis`）的范围要扩进新行（列）吗。`here`、`pos` 是公式所在的表和
/// 这个方向上的号；同一张表上，公式在范围里面（逐行累计）的不扩。
pub(super) fn grows_into(
    axis: Axis,
    formula: &str,
    here: &str,
    target: &str,
    pos: u32,
    after: u32,
) -> bool {
    let mut hit = false;
    let _ = rewrite(formula, &mut |named, r| {
        if let Ref::Two(a, b) = r {
            hit |= ends_at(named, here, target, pos, after, axis.of(a), axis.of(b));
        }
        Ok(r.text())
    });
    hit
}

pub(super) fn ends_at(
    named: Option<&str>,
    here: &str,
    target: &str,
    pos: u32,
    after: u32,
    a: u32,
    b: u32,
) -> bool {
    let (lo, hi) = (a.min(b), a.max(b));
    let same = here.eq_ignore_ascii_case(target);
    named.unwrap_or(here).eq_ignore_ascii_case(target)
        && hi == after
        && lo < after
        && (!same || pos > after || pos < lo)
}

/// 把合计类公式的范围扩进新增的行（列）（条件同 `grows_into`）。
pub(super) fn grown_into(
    axis: Axis,
    formula: &str,
    here: &str,
    target: &str,
    pos: u32,
    after: u32,
    count: u32,
) -> String {
    rewrite(formula, &mut |named, r| {
        Ok(match r {
            Ref::Two(a, b) if ends_at(named, here, target, pos, after, axis.of(a), axis.of(b)) => {
                if axis.of(a) > axis.of(b) {
                    Ref::Two(axis.with(a, after + count), b)
                } else {
                    Ref::Two(a, axis.with(b, after + count))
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
    let axis = m.axis();
    for piece in sqref.split_whitespace() {
        let (first_col, first_row, last_col, last_row) = Area::parse(piece)
            .map(|a| a.bounds())
            .ok_or_else(|| tail_bad(sheet))?;
        let (start, end) = match axis {
            Axis::Row => (first_row, last_row),
            Axis::Col => (first_col, last_col),
        };
        if m.span(start, end)
            .is_some_and(|(x, y)| x > axis.max() || y > axis.max())
        {
            return Err(format!(
                "新增{}会把范围移出 Excel 的{}数上限",
                axis.unit(),
                axis.unit()
            ));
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
        match (b, m.axis()) {
            (None, Axis::Row) => out.push(format!("{}{}", col_name(ca), m.one(ra)?)),
            (None, Axis::Col) => out.push(format!("{}{ra}", col_name(m.one(ca)?))),
            (Some(b), axis) => {
                let (cb, rb) = parse_addr(b)?;
                let ((ca, ra), (cb, rb)) = match axis {
                    Axis::Row => {
                        let (x, y) = m.span(ra, rb)?;
                        ((ca, x), (cb, y))
                    }
                    Axis::Col => {
                        let (x, y) = m.span(ca, cb)?;
                        ((x, ra), (y, rb))
                    }
                };
                out.push(format!("{}{ra}:{}{rb}", col_name(ca), col_name(cb)));
            }
        }
    }
    Some(out.join(" "))
}
