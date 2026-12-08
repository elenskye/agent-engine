//! 条件格式、数据验证里的公式跟着增删行列走（`docs/decisions/0017`「核对补盲点」）。范围在 `tail.rs` 比；这里比
//! 每条规则里的公式（`formula`、`formula1`、`formula2`、`cfvo` 的 `val`）：相对引用照规则范围的左上角算，左上角
//! 那几行（列）删掉、范围的左上角挪到下面还在的那格时，公式先跟着这个新的左上角平移，再按整批的行列去向换算。
//! 扩展里的（`extLst` 的 `xm:f`、`xm:sqref`）增删行列时写入器不动（点到增删的表就拒绝），这里查它们一字不变。
//! 自己读 XML，不调用写入器的函数。

use super::bulk::shifted;
use super::tail::ends;
use super::{Plan, Rows, Where, moved, normalized};
use crate::addr::Area;
use crate::error::{Error, Result};
use crate::xml::attr;
use quick_xml::Reader;
use quick_xml::events::Event;

/// 范围的一段：(列, 行, 列, 行)。
type Piece = (u32, u32, u32, u32);

/// 一条条件格式、数据验证：范围的每一段和里面的公式（照先后）。
#[derive(Debug, Default)]
struct Rule {
    pieces: Vec<Piece>,
    formulas: Vec<String>,
}

/// 一张表上的规则（照先后），和扩展里的公式、范围的字。
fn read(xml: &str) -> Result<(Vec<Rule>, Vec<String>)> {
    let fail = || Error::VerifyFailed;
    let mut rules: Vec<Rule> = vec![];
    let mut ext: Vec<String> = vec![];
    let mut r = Reader::from_str(xml);
    // 现在几层深；`extLst`、规则（`conditionalFormatting`、`dataValidation`）从第几层开始。
    let mut depth = 0usize;
    let (mut ext_at, mut rule_at): (Option<usize>, Option<usize>) = (None, None);
    let text = |r: &mut Reader<&[u8]>, e: &quick_xml::events::BytesStart| -> Result<&str> {
        let end = e.to_end().into_owned();
        let span = r.read_to_end(end.name()).map_err(|_| fail())?;
        Ok(&xml[span.start as usize..span.end as usize])
    };
    loop {
        let (e, empty) = match r.read_event().map_err(|_| fail())? {
            Event::Start(e) => (e, false),
            Event::Empty(e) => (e, true),
            Event::End(_) => {
                depth = depth.checked_sub(1).ok_or_else(fail)?;
                if ext_at == Some(depth) {
                    ext_at = None;
                }
                if rule_at == Some(depth) {
                    rule_at = None;
                }
                continue;
            }
            Event::Eof => return Ok((rules, ext)),
            _ => continue,
        };
        let local = e.local_name();
        let name: &str = local.as_ref();
        if ext_at.is_some() {
            if !empty && matches!(name, "f" | "sqref") {
                ext.push(text(&mut r, &e)?.to_string());
                continue;
            }
        } else {
            match name {
                "extLst" => ext_at = Some(depth),
                "conditionalFormatting" | "dataValidation" => {
                    let pieces = attr(&e, "sqref")
                        .unwrap_or_default()
                        .split_whitespace()
                        .map(|p| Area::parse(p).map(|a| a.bounds()))
                        .collect::<Option<Vec<_>>>()
                        .ok_or_else(fail)?;
                    rules.push(Rule {
                        pieces,
                        formulas: vec![],
                    });
                    rule_at = Some(depth);
                }
                "formula" | "formula1" | "formula2" if rule_at.is_some() => {
                    let f = if empty {
                        String::new()
                    } else {
                        quick_xml::escape::unescape(text(&mut r, &e)?)
                            .map_err(|_| fail())?
                            .into_owned()
                    };
                    rules.last_mut().ok_or_else(fail)?.formulas.push(f);
                    continue;
                }
                "cfvo" if rule_at.is_some() && attr(&e, "type").as_deref() == Some("formula") => {
                    let val = attr(&e, "val").unwrap_or_default();
                    rules.last_mut().ok_or_else(fail)?.formulas.push(val);
                }
                _ => {}
            }
        }
        if empty {
            // 空元素没有结束标签：刚记的开始层随它结束。
            if ext_at == Some(depth) {
                ext_at = None;
            }
            if rule_at == Some(depth) {
                rule_at = None;
            }
        } else {
            depth += 1;
        }
    }
}

/// 一段（`a..=b`）里第一行（列）还在的号；没有的交 `None`。
fn first_alive(lines: Option<&Rows>, a: u32, b: u32) -> Option<u32> {
    match lines {
        None => Some(a),
        Some(l) => (a..=b).find(|&x| !l.is_deleted(x)),
    }
}

/// 比一张表（`name`）上每条规则的公式。`kept` 是 `tail.rs` 算出的每条规则还在不在（照先后，和 `read` 的一样）。
///
/// 和写入的先后一样算（`0017`「核对补盲点」）：先做完所有加行加列（范围停在加的位置上的扩进去，公式照常
/// 挪），再删行、删列；删的那一步左上角那行（列）没了时，公式先照还在的新左上角平移，再跟着删。删行时
/// 左上角取每段还在的第一行里最小的；删列时只看删行以后还在的那几段。
pub(super) fn follow(
    old_xml: &str,
    new_xml: &str,
    name: &str,
    plan: &Plan<'_>,
    kept: &dyn Fn(&[Piece]) -> bool,
) -> Result<()> {
    let (was, was_ext) = read(old_xml)?;
    let (got, got_ext) = read(new_xml)?;
    if was_ext != got_ext {
        return Err(Error::VerifyFailed);
    }
    let (adds, gone) = plan.phases();
    let (add_rows, add_cols) = (adds.rows(name), adds.cols(name));
    let (del_rows, del_cols) = (gone.rows(name), gone.cols(name));
    let here = Where {
        here: Some(name),
        at: None,
        at_col: None,
        own: None,
        own_col: None,
        grow: false,
    };
    let mut want: Vec<Vec<String>> = vec![];
    for rule in was.iter().filter(|r| kept(&r.pieces)) {
        // 加完以后的范围（加行列不删东西，每段都在）。
        let mid: Vec<(u32, u32, u32, u32)> = rule
            .pieces
            .iter()
            .filter_map(|&(c1, r1, c2, r2)| {
                let (r1, r2) = ends(add_rows, r1, r2, true)?;
                let (c1, c2) = ends(add_cols, c1, c2, true)?;
                Some((c1, r1, c2, r2))
            })
            .collect();
        // 删行：左上角的行。
        let top_row = mid.iter().map(|p| p.1).min();
        let rows_left: Vec<(u32, u32, u32, u32, u32)> = mid
            .iter()
            .filter_map(|&(c1, r1, c2, r2)| Some((c1, r1, c2, r2, first_alive(del_rows, r1, r2)?)))
            .collect();
        let dr = match (top_row, rows_left.iter().map(|p| p.4).min()) {
            (Some(a), Some(b)) => i64::from(b) - i64::from(a),
            _ => 0,
        };
        // 删列：只看删行以后还在的那几段。
        let top_col = rows_left.iter().map(|p| p.0).min();
        let now_col = rows_left
            .iter()
            .filter_map(|p| first_alive(del_cols, p.0, p.2))
            .min();
        let dc = match (top_col, now_col) {
            (Some(a), Some(b)) => i64::from(b) - i64::from(a),
            _ => 0,
        };
        want.push(
            rule.formulas
                .iter()
                .map(|f| {
                    let f = moved(f, &adds, &here);
                    let f = if (dc, dr) == (0, 0) {
                        f
                    } else {
                        shifted(&f, dc, dr, &plan.names)
                    };
                    normalized(&moved(&f, &gone, &here))
                })
                .collect(),
        );
    }
    let have: Vec<Vec<String>> = got
        .iter()
        .map(|r| r.formulas.iter().map(|f| normalized(f)).collect())
        .collect();
    if want != have {
        return Err(Error::VerifyFailed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_rules_and_extensions() {
        let xml = r#"<worksheet><conditionalFormatting sqref="A1:A5 C2"><cfRule type="expression"><formula>A1&gt;0</formula></cfRule><cfRule type="colorScale"><colorScale><cfvo type="formula" val="$B$1"/><cfvo type="max"/></colorScale></cfRule></conditionalFormatting><dataValidations><dataValidation sqref="B2"><formula1>1</formula1><formula2>9</formula2></dataValidation></dataValidations><extLst><ext><x14:conditionalFormattings><x14:conditionalFormatting><x14:cfRule><xm:f>A1</xm:f></x14:cfRule><xm:sqref>D1:D3</xm:sqref></x14:conditionalFormatting></x14:conditionalFormattings></ext></extLst></worksheet>"#;
        let (rules, ext) = read(xml).unwrap();
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].pieces, vec![(1, 1, 1, 5), (3, 2, 3, 2)]);
        assert_eq!(rules[0].formulas, vec!["A1>0", "$B$1"]);
        assert_eq!(rules[1].formulas, vec!["1", "9"]);
        assert_eq!(ext, vec!["A1", "D1:D3"]);
    }
}
