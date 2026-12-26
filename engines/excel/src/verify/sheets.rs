//! `excel_sheet` 写出后的独立核对：calamine 重读新旧两份，表名、顺序、类型、隐藏、每张表的格子和公式、定义的名称、
//! 打开时显示的表，预期都在这里自己从请求算（自己排先后、自己认公式里的表名），不调用 `sheets` 的写入代码。
//! calamine 读不出的条件格式、数据验证、超链接、图表、表格对象、透视表数据源里的公式，改名时自己读 XML 逐个部件比
//! （`names::compare_parts`）。名称（`names`）的预期在 `names.rs`。

use super::names::{Named, Wanted, compare_parts};
use super::structured::renamed_table;
use super::{Contents, Workbook, check_contents, expect_cell, worksheet};
use crate::error::{Error, Result};
use crate::sheets::SheetEdit;
use calamine::{Reader, SheetType, SheetVisible};
use std::collections::HashMap;
use std::io::Cursor;

/// 改完以后的一张表：从哪来（原来的第几张 / 复制的第几项 / 新建的第几项）、名字、类型、隐藏。
#[derive(Debug, Clone, PartialEq)]
enum From {
    Old(usize),
    Copy(usize),
    Add(usize),
}

#[derive(Debug, Clone)]
struct Want {
    from: From,
    name: String,
    typ: SheetType,
    visible: SheetVisible,
}

/// 照请求排出改完以后的表。找不到的表名算核对不过（写入器那边应该已经拒绝了）。
fn expected(old: &[calamine::Sheet], req: &SheetEdit) -> Result<Vec<Want>> {
    let idx = |name: &str| -> Result<usize> {
        old.iter()
            .position(|s| s.name == name)
            .or_else(|| {
                let lower = name.to_lowercase();
                old.iter().position(|s| s.name.to_lowercase() == lower)
            })
            .ok_or(Error::VerifyFailed)
    };
    let mut gone = vec![false; old.len()];
    for d in &req.delete {
        gone[idx(d)?] = true;
    }
    // 每张原表后面跟着的新表
    let mut after: Vec<Vec<From>> = vec![vec![]; old.len()];
    for (k, c) in req.copy.iter().enumerate() {
        let anchor = idx(c.after.as_deref().unwrap_or(&c.sheet))?;
        after[anchor].push(From::Copy(k));
    }
    let mut tail = vec![];
    for (k, a) in req.add.iter().enumerate() {
        match &a.after {
            Some(name) => after[idx(name)?].push(From::Add(k)),
            None => tail.push(From::Add(k)),
        }
    }
    let mut list: Vec<From> = vec![];
    for (i, extra) in after.into_iter().enumerate() {
        if !gone[i] {
            list.push(From::Old(i));
        }
        list.extend(extra);
    }
    list.extend(tail);
    // 挪：先拿出来，再按目标位置从小到大插回去
    // 原来没有这个名字时，认复制、新建的表的名字
    let fresh = |name: &str| -> Option<From> {
        let lower = name.to_lowercase();
        let new = req
            .copy
            .iter()
            .enumerate()
            .map(|(k, c)| (From::Copy(k), &c.name))
            .chain(
                req.add
                    .iter()
                    .enumerate()
                    .map(|(k, a)| (From::Add(k), &a.name)),
            );
        let all: Vec<_> = new.collect();
        all.iter()
            .find(|(_, n)| n.as_str() == name)
            .or_else(|| all.iter().find(|(_, n)| n.to_lowercase() == lower))
            .map(|(f, _)| f.clone())
    };
    let mut moves: Vec<(usize, From)> = vec![];
    for m in &req.moves {
        let from = match idx(&m.sheet) {
            Ok(i) => From::Old(i),
            Err(e) => fresh(&m.sheet).ok_or(e)?,
        };
        moves.push((m.to as usize, from));
    }
    moves.sort_by_key(|(to, _)| *to);
    list.retain(|f| !moves.iter().any(|(_, m)| m == f));
    for (to, from) in moves {
        if to == 0 || to > list.len() + 1 {
            return Err(Error::VerifyFailed);
        }
        list.insert(to - 1, from);
    }
    let mut names: Vec<String> = old.iter().map(|s| s.name.clone()).collect();
    for r in &req.rename {
        names[idx(&r.sheet)?] = r.to.clone();
    }
    let mut visible: Vec<SheetVisible> = old.iter().map(|s| s.visible).collect();
    for h in &req.hide {
        let i = idx(h)?;
        if visible[i] == SheetVisible::Visible {
            visible[i] = SheetVisible::Hidden;
        }
    }
    for s in &req.show {
        visible[idx(s)?] = SheetVisible::Visible;
    }
    Ok(list
        .into_iter()
        .map(|from| match from {
            From::Old(i) => Want {
                from,
                name: names[i].clone(),
                typ: old[i].typ,
                visible: visible[i],
            },
            From::Copy(k) => Want {
                name: req.copy[k].name.clone(),
                from,
                typ: SheetType::WorkSheet,
                visible: SheetVisible::Visible,
            },
            From::Add(k) => Want {
                name: req.add[k].name.clone(),
                from,
                typ: SheetType::WorkSheet,
                visible: SheetVisible::Visible,
            },
        })
        .collect())
}

/// 公式的比较写法：字符串原样；表名一律写成 `'小写的名字'!`（`name` 先换成改完以后的名字）；别的去掉空白、
/// 大写、去掉 `_xlfn.` 这类前缀。外部工作簿 `[1]表!` 的表名不换。
pub(super) fn canon(formula: &str, name: &dyn Fn(&str) -> String) -> String {
    let f = formula.trim_start();
    let f = f.strip_prefix('=').unwrap_or(f);
    let chars: Vec<char> = f.chars().collect();
    let plain = |c: char| {
        c.is_alphanumeric()
            || c == '_'
            || c == '.'
            || c == '\\'
            || (!c.is_ascii() && !c.is_whitespace())
    };
    let mut out = String::new();
    let mut i = 0;
    let mut outside = false; // 刚过了 `[…]`
    let mut after_prefix = false;
    let sheet = |names: &str, outside: bool| -> String {
        if outside {
            return format!("'{}'!", names.to_uppercase());
        }
        let mapped: Vec<String> = names.split(':').map(|n| name(n).to_lowercase()).collect();
        format!("'{}'!", mapped.join(":"))
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '"' {
            let start = i;
            i += 1;
            loop {
                match chars.get(i) {
                    None => break,
                    Some('"') if chars.get(i + 1) == Some(&'"') => i += 2,
                    Some('"') => {
                        i += 1;
                        break;
                    }
                    _ => i += 1,
                }
            }
            out.extend(&chars[start..i]);
            outside = false;
            after_prefix = false;
        } else if c == '#' {
            out.push('#');
            i += 1;
            while let Some(&d) = chars.get(i)
                && (d.is_ascii_alphanumeric() || d == '/' || d == '!' || d == '?')
            {
                out.push(d.to_ascii_uppercase());
                i += 1;
                if d == '!' || d == '?' {
                    break;
                }
            }
        } else if c == '\'' {
            let mut j = i + 1;
            let mut n = String::new();
            while let Some(&d) = chars.get(j) {
                if d == '\'' {
                    if chars.get(j + 1) == Some(&'\'') {
                        n.push('\'');
                        j += 2;
                        continue;
                    }
                    break;
                }
                n.push(d);
                j += 1;
            }
            if chars.get(j + 1) == Some(&'!') {
                out.push_str(&sheet(&n, outside || n.contains('[')));
                i = j + 2;
                after_prefix = true;
            } else {
                out.extend(&chars[i..(j + 1).min(chars.len())]);
                i = j + 1;
                after_prefix = false;
            }
            outside = false;
        } else if c == '[' {
            let mut depth = 0;
            while let Some(&d) = chars.get(i) {
                depth += (d == '[') as i32 - (d == ']') as i32;
                out.push(d.to_uppercase().next().unwrap_or(d));
                i += 1;
                if depth == 0 {
                    break;
                }
            }
            outside = true;
            after_prefix = false;
        } else if plain(c) {
            let s = i;
            while chars.get(i).is_some_and(|d| plain(*d)) {
                i += 1;
            }
            let word: String = chars[s..i].iter().collect();
            if chars.get(i) == Some(&'!') {
                out.push_str(&sheet(&word, outside));
                i += 1;
                outside = false;
                after_prefix = true;
                continue;
            }
            // 跨几张表：`一月:三月!A1`
            if chars.get(i) == Some(&':') && !after_prefix && !outside {
                let t = i + 1;
                let mut k = t;
                while chars.get(k).is_some_and(|d| plain(*d)) {
                    k += 1;
                }
                if k > t && chars.get(k) == Some(&'!') {
                    let second: String = chars[t..k].iter().collect();
                    out.push_str(&sheet(&format!("{word}:{second}"), false));
                    i = k + 1;
                    after_prefix = true;
                    continue;
                }
            }
            out.push_str(&word.to_uppercase());
            if chars.get(i) != Some(&'[') {
                outside = false;
            }
            after_prefix = false;
        } else {
            if !c.is_whitespace() {
                out.extend(c.to_uppercase());
            }
            i += 1;
            outside = false;
            after_prefix = false;
        }
    }
    for prefix in ["_XLFN._XLWS.", "_XLFN.", "_XLWS.", "_XLUDF.", "_XLPM."] {
        out = out.replace(prefix, "");
    }
    out
}

/// 定义的名称和打开时显示的第几张表。自己从 workbook.xml 读（calamine 不给局部的是哪张表）。
fn defined_names(bytes: &[u8], max: u64) -> Result<(Vec<Named>, usize)> {
    let zip = super::pkg::Zip::open(bytes, max)?;
    let xml = zip.text(&zip.workbook()?)?.ok_or(Error::VerifyFailed)?;
    let mut out = vec![];
    let mut active = 0;
    let mut r = quick_xml::Reader::from_str(&xml);
    let mut first_view = true;
    loop {
        match r.read_event().map_err(|_| Error::VerifyFailed)? {
            quick_xml::events::Event::Start(e) if e.local_name().as_ref() == "definedName" => {
                let name = crate::xml::attr(&e, "name").unwrap_or_default();
                let local = crate::xml::attr(&e, "localSheetId").and_then(|v| v.parse().ok());
                let comment = crate::xml::attr(&e, "comment").filter(|c| !c.is_empty());
                let span = r
                    .read_to_end(e.to_end().name())
                    .map_err(|_| Error::VerifyFailed)?;
                let text =
                    quick_xml::escape::unescape(&xml[span.start as usize..span.end as usize])
                        .map_err(|_| Error::VerifyFailed)?
                        .trim()
                        .to_string();
                out.push((name, local, text, comment));
            }
            quick_xml::events::Event::Empty(e) if e.local_name().as_ref() == "definedName" => {
                let name = crate::xml::attr(&e, "name").unwrap_or_default();
                let local = crate::xml::attr(&e, "localSheetId").and_then(|v| v.parse().ok());
                let comment = crate::xml::attr(&e, "comment").filter(|c| !c.is_empty());
                out.push((name, local, String::new(), comment));
            }
            quick_xml::events::Event::Start(e) | quick_xml::events::Event::Empty(e)
                if e.local_name().as_ref() == "workbookView" && first_view =>
            {
                active = crate::xml::attr(&e, "activeTab")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                first_view = false;
            }
            quick_xml::events::Event::Eof => break,
            _ => {}
        }
    }
    Ok((out, active))
}

/// 核对 `excel_sheet` 写出的文件。
pub fn compare_sheets(
    before: &[u8],
    after: &[u8],
    req: &SheetEdit,
    open: &crate::Open<'_>,
) -> Result<()> {
    super::pkg::rewritten_parts_sound(before, after, open.limits.max_part)?;
    let mut original = Workbook::new(Cursor::new(before)).map_err(|_| Error::VerifyFailed)?;
    let mut output = Workbook::new(Cursor::new(after)).map_err(|_| Error::VerifyFailed)?;
    if original.has_1904_epoch() != output.has_1904_epoch() {
        return Err(Error::VerifyFailed);
    }
    let date1904 = original.has_1904_epoch();
    let old = original.sheets_metadata().to_vec();
    let want = expected(&old, req)?;
    let got = output.sheets_metadata().to_vec();
    if got.len() != want.len()
        || got
            .iter()
            .zip(&want)
            .any(|(g, w)| g.name != w.name || g.typ != w.typ || g.visible != w.visible)
    {
        return Err(Error::VerifyFailed);
    }
    // 原来的表名（小写）→ 改完以后的名字
    let mut renamed: HashMap<String, String> = HashMap::new();
    for r in &req.rename {
        let i = old
            .iter()
            .position(|s| s.name.to_lowercase() == r.sheet.to_lowercase())
            .ok_or(Error::VerifyFailed)?;
        renamed.insert(old[i].name.to_lowercase(), r.to.clone());
    }
    let map = |n: &str| {
        renamed
            .get(&n.to_lowercase())
            .cloned()
            .unwrap_or_else(|| n.to_string())
    };
    let same = |n: &str| n.to_string();
    let canon_contents = |cells: Contents, name: &dyn Fn(&str) -> String| -> Contents {
        cells
            .into_iter()
            .map(|(at, (v, f))| (at, (v, f.map(|f| canon(&f, name)))))
            .collect()
    };
    // 定义的名称：请求要的改动；原来表上的公式里改了名的名称先换掉
    let max = open.limits.max_part;
    let (old_names, _) = defined_names(before, max)?;
    let old_sheet_names: Vec<String> = old.iter().map(|s| s.name.clone()).collect();
    let wanted = Wanted::of(&old_names, &old_sheet_names, req)?;
    // 复制带的对象（`copy.rs`）：图表、备注、表格对象和原表的比
    let mut chart_names = HashMap::new();
    let copied = super::copy::compare_copies(before, after, req, max, &mut chart_names)?;
    let named = |cells: Contents, ctx: usize| -> Contents {
        cells
            .into_iter()
            .map(|(at, (v, f))| (at, (v, f.map(|f| wanted.apply(&f, Some(ctx))))))
            .collect()
    };

    for w in &want {
        if let Some(c) = open.cancel {
            c.check()?;
        }
        if w.typ != SheetType::WorkSheet {
            continue;
        }
        let expected: Contents = match &w.from {
            From::Old(i) => canon_contents(
                named(worksheet(&mut original, &old[*i].name, open.cancel)?, *i),
                &map,
            ),
            From::Copy(k) => {
                let source = &req.copy[*k].sheet;
                let s = old
                    .iter()
                    .find(|s| s.name.to_lowercase() == source.to_lowercase())
                    .ok_or(Error::VerifyFailed)?;
                // 带过去的表格对象改了名：新表上点到它的公式跟着换
                let mut cells = worksheet(&mut original, &s.name, open.cancel)?;
                for (old_name, new_name) in copied.get(*k).into_iter().flatten() {
                    for (_, f) in cells.values_mut() {
                        if let Some(f) = f {
                            *f = renamed_table(f, old_name, new_name);
                        }
                    }
                }
                canon_contents(cells, &map)
            }
            From::Add(k) => {
                let mut cells = Contents::default();
                for (r, row) in req.add[*k].rows.iter().enumerate() {
                    for (c, value) in row.iter().enumerate() {
                        if let Some((v, f)) = expect_cell(value, None, date1904) {
                            cells.insert(
                                (r as u32 + 1, c as u32 + 1),
                                (v, f.map(|f| canon(&wanted.apply(&f, None), &map))),
                            );
                        }
                    }
                }
                cells
            }
        };
        let actual = canon_contents(worksheet(&mut output, &w.name, open.cancel)?, &same);
        check_contents(expected, actual)?;
    }

    // 定义的名称
    let (new_names, active) = defined_names(after, max)?;
    let position = |from: &From| want.iter().position(|w| w.from == *from);
    let mut expect_names = vec![];
    for (k, (name, local, text, comment)) in old_names.iter().enumerate() {
        if wanted.gone.contains(&k) {
            continue;
        }
        let local_new = match local {
            Some(i) => match position(&From::Old(*i)) {
                Some(p) => Some(p),
                None => continue, // 表删了，局部名称跟着删
            },
            None => None,
        };
        let name_now = wanted.to.get(&k).unwrap_or(name).clone();
        let text_now = wanted.refers.get(&k).unwrap_or(text);
        let comment_now = wanted.comment.get(&k).unwrap_or(comment).clone();
        expect_names.push((
            name_now,
            local_new,
            canon(&wanted.apply(text_now, *local), &map),
            comment_now,
        ));
        if let Some(i) = local {
            for (k, c) in req.copy.iter().enumerate() {
                if old[*i].name.to_lowercase() != c.sheet.to_lowercase() {
                    continue;
                }
                let source = old[*i].name.to_lowercase();
                let to_copy = |n: &str| {
                    if n.to_lowercase() == source {
                        c.name.clone()
                    } else {
                        map(n)
                    }
                };
                expect_names.push((
                    name.clone(),
                    position(&From::Copy(k)),
                    canon(text, &to_copy),
                    comment.clone(),
                ));
            }
        }
    }
    for (name, local, text, comment) in &wanted.added {
        let local_new = match local {
            Some(i) => Some(position(&From::Old(*i)).ok_or(Error::VerifyFailed)?),
            None => None,
        };
        expect_names.push((
            name.clone(),
            local_new,
            canon(&wanted.apply(text, *local), &map),
            comment.clone(),
        ));
    }
    expect_names.extend(chart_names.into_iter().map(|(n, t)| (n, None, t, None)));
    let mut got_names: Vec<_> = new_names
        .iter()
        .map(|(n, l, t, c)| (n.clone(), *l, canon(t, &same), c.clone()))
        .collect();
    expect_names.sort();
    got_names.sort();
    if expect_names != got_names {
        return Err(Error::VerifyFailed);
    }
    // 条件格式、数据验证、超链接、图表、表格对象、透视表数据源里的公式（改名的时候）
    if !req.rename.is_empty() || !wanted.to.is_empty() {
        compare_parts(
            before,
            after,
            max,
            &wanted,
            &|f| canon(f, &map),
            open.cancel,
        )?;
    }
    // 打开时显示的表得是显示着的
    if want
        .get(active)
        .is_none_or(|w| w.visible != SheetVisible::Visible)
    {
        return Err(Error::VerifyFailed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_formulas_ignore_quotes_and_case_of_sheet_names() {
        let id = |n: &str| n.to_string();
        assert_eq!(
            canon("='预算 表'!b3 + 数据!A1", &id),
            canon("'预算 表'!B3+'数据'!A1", &id)
        );
        let map = |n: &str| {
            if n == "数据" {
                "收支".to_string()
            } else {
                n.to_string()
            }
        };
        assert_eq!(
            canon("SUM(数据!A1,\"数据!A1\")", &map),
            canon("SUM(收支!A1,\"数据!A1\")", &id)
        );
        assert_ne!(
            canon("SUM(数据!A1,\"数据!A1\")", &map),
            canon("SUM(收支!A1,\"收支!A1\")", &id)
        );
        assert_eq!(canon("[1]数据!A1", &map), canon("[1]数据!A1", &id));
        assert_eq!(
            canon("SUM(数据:乙!A1)", &map),
            canon("SUM('收支:乙'!A1)", &id)
        );
        assert_eq!(
            canon("_xlfn.IFNA(#REF!,1)", &id),
            canon("IFNA(#REF!,1)", &id)
        );
    }
}
