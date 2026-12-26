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

/// 平移公式对 `sheet` 的行号（或列号，看 `m`）的引用。`here` 是公式所在表。跨几张表的引用（`一:三!C5`）
/// 照 [`span_moves`]：跟着 `sheet` 挪或原样留着，认不出两头时交 `Err`。
pub(super) fn shift_formula(
    formula: &str,
    here: &str,
    sheet: &str,
    m: Shift,
) -> Result<String, String> {
    let axis = m.axis();
    let max = axis.max();
    let mut outside = false;
    let mut span: Option<String> = None;
    rewrite_spans(
        formula,
        &mut |named, r| {
            if let Some(n) = named.filter(|n| n.contains(':')) {
                match span_moves(n, sheet) {
                    Some(false) => return Ok(r.text()),
                    Some(true) => {}
                    None => {
                        span = Some(n.to_string());
                        return Err(());
                    }
                }
            } else if !named.unwrap_or(here).eq_ignore_ascii_case(sheet) {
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
        },
        true,
    )
    .map_err(|()| {
        if let Some(n) = &span {
            format!("公式里有跨几张表的引用（{n}），认不出它包含哪些表")
        } else if outside {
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

/// 跨几张表的引用 `span`（`一:三`）在 `sheet` 上增删行列时跟着挪吗（[`crate::formula::SpanEdit`]）；
/// 两头有认不出的交 `None`。
pub(super) fn span_moves(span: &str, sheet: &str) -> Option<bool> {
    let held = crate::formula::span_holds(span, sheet)?;
    let end = span
        .split(':')
        .any(|n| n.trim().to_lowercase() == sheet.trim().to_lowercase());
    Some(
        held && match crate::formula::span_edit() {
            SpanEdit::Stays => false,
            SpanEdit::Follows => true,
            SpanEdit::Ends => end,
        },
    )
}

/// `formula` 里跨几张表的引用，包含 `sheet`、照 `m` 该挪却不跟着挪的（写成 `一:三!C5`）。
pub(super) fn left_behind(formula: &str, sheet: &str, m: Shift) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    // 只点着 `sheet` 的同一个引用挪了，就是该挪的
    let _ = rewrite_spans(
        formula,
        &mut |named, r| {
            if let Some(n) = named.filter(|n| n.contains(':'))
                && crate::formula::span_holds(n, sheet) == Some(true)
                && span_moves(n, sheet) == Some(false)
                && shift_formula(&r.text(), sheet, sheet, m) != Ok(r.text())
            {
                out.push(format!("{n}!{}", r.text()));
            }
            Ok(r.text())
        },
        true,
    );
    out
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
    let _ = rewrite_spans(
        formula,
        &mut |named, r| {
            if let Ref::Two(a, b) = r {
                hit |= ends_at(named, here, target, pos, after, axis.of(a), axis.of(b));
            }
            Ok(r.text())
        },
        true,
    );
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
    rewrite_spans(
        formula,
        &mut |named, r| {
            Ok(match r {
                Ref::Two(a, b)
                    if ends_at(named, here, target, pos, after, axis.of(a), axis.of(b)) =>
                {
                    if axis.of(a) > axis.of(b) {
                        Ref::Two(axis.with(a, after + count), b)
                    } else {
                        Ref::Two(a, axis.with(b, after + count))
                    }
                    .text()
                }
                r => r.text(),
            })
        },
        true,
    )
    .unwrap_or_else(|_| formula.to_string())
}

/// 公式点到 `sheet` 了吗（认不出时按字面找表名，宁可多算）。
pub(super) fn refers_to(formula: &str, sheet: &str) -> bool {
    let mut hit = false;
    let parsed = rewrite_spans(
        formula,
        &mut |named, r| {
            hit |= named.is_some_and(|n| {
                n.eq_ignore_ascii_case(sheet)
                    || (n.contains(':') && crate::formula::span_holds(n, sheet) != Some(false))
            });
            Ok(r.text())
        },
        true,
    );
    hit || (parsed.is_err() && formula.contains(sheet))
}

/// 检查公式是否直接引用自己。
pub(super) fn names_itself(formula: &str, here: &str, col: u32, row: u32) -> bool {
    let mut hit = false;
    let _ = rewrite_spans(
        formula,
        &mut |named, r| {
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
        },
        true,
    );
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

/// 一段范围在 `axis` 方向上停在第 `after` 号、至少两格长（和格子公式扩进新行的条件一样）。
pub(super) fn piece_ends_at(piece: &str, axis: Axis, after: u32) -> bool {
    Area::parse(piece).is_some_and(|a| {
        let (lo, hi) = match axis {
            Axis::Row => (a.first_row, a.last_row),
            Axis::Col => (a.first_col, a.last_col),
        };
        hi == after && lo < after
    })
}

/// 一组范围（`sqref`）里停在第 `after` 号的几段扩进在那里加的 `count` 行（列）。
pub(super) fn grown_sqref(sqref: &str, axis: Axis, after: u32, count: u32) -> String {
    sqref
        .split_whitespace()
        .map(|piece| match Area::parse(piece) {
            Some(a) if piece_ends_at(piece, axis, after) => {
                let (c2, r2) = match axis {
                    Axis::Row => (a.last_col, after + count),
                    Axis::Col => (after + count, a.last_row),
                };
                format!(
                    "{}{}:{}{r2}",
                    col_name(a.first_col),
                    a.first_row,
                    col_name(c2)
                )
            }
            _ => piece.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// 平移以空白分隔的一组范围。任一范围全删时返回空。
pub(super) fn moved_sqref(sqref: &str, m: Shift) -> Option<String> {
    let pieces: Option<Vec<String>> = sqref
        .split_whitespace()
        .map(|piece| moved_piece(piece, m))
        .collect();
    Some(pieces?.join(" "))
}

/// 平移一组范围，整段删光的那几段去掉（照 Excel 删行列时的条件格式、数据验证、超链接）；一段不剩交 `None`。
pub(super) fn kept_sqref(sqref: &str, m: Shift) -> Option<String> {
    let pieces: Vec<String> = sqref
        .split_whitespace()
        .filter_map(|piece| moved_piece(piece, m))
        .collect();
    (!pieces.is_empty()).then(|| pieces.join(" "))
}

/// 一段范围（`A1` 或 `A1:C3`）平移后的写法；删光或读不懂交 `None`。
fn moved_piece(piece: &str, m: Shift) -> Option<String> {
    let (a, b) = piece
        .split_once(':')
        .map_or((piece, None), |(a, b)| (a, Some(b)));
    let (ca, ra) = parse_addr(a)?;
    Some(match (b, m.axis()) {
        (None, Axis::Row) => format!("{}{}", col_name(ca), m.one(ra)?),
        (None, Axis::Col) => format!("{}{ra}", col_name(m.one(ca)?)),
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
            format!("{}{ra}:{}{rb}", col_name(ca), col_name(cb))
        }
    })
}

/// `lo..=hi` 里第一个没被删的号。
fn first_alive(m: Shift, lo: u32, hi: u32) -> Option<u32> {
    let mut n = lo;
    if let Shift::Delete(gone) | Shift::DeleteCols(gone) = m {
        for &d in gone.iter().skip_while(|&&d| d < lo) {
            if d != n {
                break;
            }
            n += 1;
        }
    }
    (n <= hi).then_some(n)
}

/// 条件格式、数据验证的公式按范围左上角那格写（相对引用相对于它）。删掉左上角所在的行（列）后，新的左上角
/// 是原来的另一格：交回那一格离原左上角的 (列, 行)，公式里的相对引用先照它平移，再整体随增删移动（照 Excel）。
pub(super) fn anchor_shift(sqref: &str, m: Shift) -> (i64, i64) {
    let areas: Vec<Area> = sqref.split_whitespace().filter_map(Area::parse).collect();
    let (Some(c0), Some(r0)) = (
        areas.iter().map(|a| a.first_col).min(),
        areas.iter().map(|a| a.first_row).min(),
    ) else {
        return (0, 0);
    };
    let mut top: Option<(u32, u32)> = None;
    for a in &areas {
        let (c, r) = match m.axis() {
            Axis::Row => match first_alive(m, a.first_row, a.last_row) {
                Some(r) => (a.first_col, r),
                None => continue,
            },
            Axis::Col => match first_alive(m, a.first_col, a.last_col) {
                Some(c) => (c, a.first_row),
                None => continue,
            },
        };
        top = Some(top.map_or((c, r), |(x, y)| (x.min(c), y.min(r))));
    }
    top.map_or((0, 0), |(c, r)| {
        (c as i64 - c0 as i64, r as i64 - r0 as i64)
    })
}
