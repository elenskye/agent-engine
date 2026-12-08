//! 列宽和列样式（`<cols>`）跟着增删列走（`docs/decisions/0017`「核对补盲点」）。逐列比：每一列改完以后该是
//! 哪一段 `<col>` 的属性（不算 `min`、`max`）。原有的列跟着自己走；新加的列照加的位置那列（在最左边加的照
//! 第 1 列）；原来一直写到最后一列（16384）的那段，删列以后末尾空出来的列也归它。没增删列的表 `<cols>`
//! 一字不变。只读 `sheetData` 前面那一段，自己读 XML，不调用写入器的函数。

use super::{At, Rows};
use crate::addr::MAX_COL;
use crate::error::{Error, Result};
use quick_xml::Reader;
use quick_xml::events::Event;

/// 一段 `<col>`：`min`、`max` 和别的属性（照名字排好）。
type Def = (u32, u32, Vec<(String, String)>);

/// 表头里的每段 `<col>`。
fn defs(head: &str) -> Result<Vec<Def>> {
    let fail = || Error::VerifyFailed;
    let mut out = vec![];
    let mut r = Reader::from_str(head);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "col" => {
                let (mut min, mut max) = (None, None);
                let mut other = vec![];
                for a in e.attributes().flatten() {
                    let v = crate::xml::attr_value(&a.value).ok_or_else(fail)?;
                    match a.key.as_ref() {
                        "min" => min = v.parse::<u32>().ok(),
                        "max" => max = v.parse::<u32>().ok(),
                        k => other.push((k.to_string(), v)),
                    }
                }
                other.sort();
                let (Some(min), Some(max)) = (min, max) else {
                    return Err(fail());
                };
                if min == 0 || min > max || max > MAX_COL {
                    return Err(fail());
                }
                out.push((min, max, other));
            }
            Ok(Event::Eof) => return Ok(out),
            Err(_) => return Err(fail()),
            _ => {}
        }
    }
}

/// 每一列（1 起）落在哪一段（照文件里的先后取第一段）。
fn by_column(defs: &[Def]) -> Vec<Option<usize>> {
    let mut at = vec![None; MAX_COL as usize + 1];
    for (i, (min, max, _)) in defs.iter().enumerate() {
        for slot in &mut at[*min as usize..=*max as usize] {
            slot.get_or_insert(i);
        }
    }
    at
}

/// 比一张表的 `<cols>`。`cols` 是这张表整批的列去向；没增删列的交 `None`。
pub(super) fn follow(old_head: &str, new_head: &str, cols: Option<&Rows>) -> Result<()> {
    let (was, got) = (defs(old_head)?, defs(new_head)?);
    let Some(cols) = cols else {
        return if was == got {
            Ok(())
        } else {
            Err(Error::VerifyFailed)
        };
    };
    let old_at = by_column(&was);
    let attrs = |i: Option<usize>| i.map(|i| &was[i].2);
    let mut want: Vec<Option<&Vec<(String, String)>>> = vec![None; MAX_COL as usize + 1];
    let mut filled = vec![false; MAX_COL as usize + 1];
    for old in 1..=MAX_COL {
        if let Some(c) = cols.place(At::Old(old)).filter(|&c| c <= MAX_COL) {
            want[c as usize] = attrs(old_at[old as usize]);
            filled[c as usize] = true;
        }
    }
    for &(after, count) in &cols.inserts {
        for i in 0..count {
            if let Some(c) = cols.place(At::New(after, i)).filter(|&c| c <= MAX_COL) {
                want[c as usize] = attrs(old_at[after.max(1) as usize]);
                filled[c as usize] = true;
            }
        }
    }
    // 删列以后末尾空出来的列：原来写到最后一列的那段（还有列留下时）延到最后。
    let tail = was
        .iter()
        .position(|d| d.1 == MAX_COL)
        .filter(|&i| (was[i].0..=MAX_COL).any(|c| !cols.is_deleted(c)));
    for c in 1..=MAX_COL as usize {
        if !filled[c] {
            want[c] = attrs(tail);
        }
    }
    let new_at = by_column(&got);
    let ok = (1..=MAX_COL as usize).all(|c| want[c] == new_at[c].map(|i| &got[i].2));
    if ok { Ok(()) } else { Err(Error::VerifyFailed) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = r#"<worksheet><cols><col min="1" max="1" width="20" customWidth="1"/><col min="2" max="3" width="9" style="1" customWidth="1"/><col min="5" max="16384" width="7" customWidth="1"/></cols>"#;

    #[test]
    fn widths_follow_added_and_deleted_columns() {
        // C 列后加 1 列、删 A 列：B→A、C→B，新列 C 照原来的 C（宽 9），D 没有，E 起宽 7 一直到最后。
        let rows = Rows::new(vec![1], vec![(3, 1)], MAX_COL);
        let good = r#"<cols><col min="1" max="3" width="9" style="1" customWidth="1"/><col min="5" max="16384" width="7" customWidth="1"/></cols>"#;
        follow(HEAD, good, Some(&rows)).unwrap();
        let wrong = r#"<cols><col min="1" max="2" width="9" style="1" customWidth="1"/><col min="5" max="16384" width="7" customWidth="1"/></cols>"#;
        assert!(follow(HEAD, wrong, Some(&rows)).is_err());
        let short = r#"<cols><col min="1" max="3" width="9" style="1" customWidth="1"/><col min="5" max="16383" width="7" customWidth="1"/></cols>"#;
        assert!(follow(HEAD, short, Some(&rows)).is_err());
        assert!(follow(HEAD, HEAD, None).is_ok());
        assert!(follow(HEAD, good, None).is_err());
    }
}
