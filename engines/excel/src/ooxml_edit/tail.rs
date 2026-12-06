//! sheetData 之后的部分（合并格、条件格式、数据验证、超链接、筛选）、定义的名称、全量重算和计算链。
use super::*;

/// 读取 sheetData 尾部，从结束标签开始。
pub(super) fn tail_reader(tail: &str) -> Reader<&[u8]> {
    let mut r = Reader::from_str(tail);
    r.config_mut().allow_unmatched_ends = true;
    r
}

/// sheetData 后带行列引用的元素和属性。
pub(super) const POINTING: &[(&str, &str)] = &[
    ("mergeCell", "ref"),
    ("conditionalFormatting", "sqref"),
    ("dataValidation", "sqref"),
    ("hyperlink", "ref"),
    ("autoFilter", "ref"),
    ("sortState", "ref"),
    ("sortCondition", "ref"),
];

/// 移动后是否会留下无范围的元素。
pub(super) fn vanishes(tail: &str, m: Shift) -> bool {
    let mut r = tail_reader(tail);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) => {
                if let Some((_, key)) = POINTING.iter().find(|(n, _)| *n == e.local_name().as_ref())
                    && attr(&e, key).is_some_and(|v| moved_sqref(&v, m).is_none())
                {
                    return true;
                }
            }
            Ok(Event::Eof) | Err(_) => return false,
            _ => {}
        }
    }
}

/// 平移尾部元素的引用属性及规则公式。一批删行（列）删光了某条规则的范围时拒绝。
/// 增删列时，筛选条件的 `colId`（从筛选范围第一列数起）跟着换；条件所在的列被删时拒绝。
pub(super) fn moved_tail(tail: &str, sheet: &str, m: Shift) -> Result<String, String> {
    let mut patches: Vec<(usize, usize, String)> = vec![];
    let mut r = tail_reader(tail);
    let unit = m.axis().unit();
    // 增删列时：当前筛选范围原来、现在的第一列。
    let mut filter: Option<(u32, u32)> = None;
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) => {
                let name = e.local_name().as_ref().to_string();
                if let Some((_, key)) = POINTING.iter().find(|(n, _)| *n == name.as_str())
                    && let Some(old) = attr(&e, key)
                {
                    check_range_bounds(&old, m, sheet)?;
                    let new = moved_sqref(&old, m).ok_or_else(|| {
                        format!(
                            "表「{sheet}」要删的{unit}盖住了整段条件格式、数据验证或超链接，不能删"
                        )
                    })?;
                    if name == "autoFilter" && m.axis() == Axis::Col {
                        filter = Area::parse(&old)
                            .zip(Area::parse(&new))
                            .map(|(o, n)| (o.first_col, n.first_col));
                    }
                    let end = r.buffer_position() as usize;
                    let raw = &tail[at..end];
                    if let Some((a, b)) = attribute_value(raw, key) {
                        patches.push((at + a, at + b, esc_attr(&new)));
                    }
                }
                if name == "filterColumn"
                    && let Some((old_first, new_first)) = filter
                    && let Some(id) = attr(&e, "colId").and_then(|v| v.parse::<u32>().ok())
                {
                    let col = m.one(old_first + id).ok_or_else(|| {
                        format!(
                            "表「{sheet}」第 {} 列有筛选条件，不能删：请先在 Excel 里清除这一列的筛选",
                            col_name(old_first + id)
                        )
                    })?;
                    let end = r.buffer_position() as usize;
                    let raw = &tail[at..end];
                    if col - new_first != id
                        && let Some((a, b)) = attribute_value(raw, "colId")
                    {
                        patches.push((at + a, at + b, (col - new_first).to_string()));
                    }
                }
                if matches!(name.as_str(), "formula" | "formula1" | "formula2") {
                    // 自闭合元素没有公式文字。
                    if tail[at..r.buffer_position() as usize].ends_with("/>") {
                        continue;
                    }
                    let end = e.to_end().into_owned();
                    let span = r.read_to_end(end.name()).map_err(|_| tail_bad(sheet))?;
                    let (a, b) = (span.start as usize, span.end as usize);
                    let new = shift_formula(&unesc(&tail[a..b]), sheet, sheet, m)
                        .map_err(|e| format!("表「{sheet}」的条件格式或数据验证：{e}"))?;
                    patches.push((a, b, esc(&new)));
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return Err(tail_bad(sheet)),
            _ => {}
        }
    }
    patches.sort_by_key(|p| std::cmp::Reverse(p.0));
    let mut out = tail.to_string();
    for (a, b, t) in patches {
        out.replace_range(a..b, &t);
    }
    Ok(out)
}

/// 别的表（`here`）上的条件格式、数据验证公式里点到 `sheet` 的引用跟着移；没变时交 `None`，原字节不动。
pub(super) fn moved_rule_formulas(
    tail: &str,
    here: &str,
    sheet: &str,
    m: Shift,
) -> Result<Option<String>, String> {
    let mut patches: Vec<(usize, usize, String)> = vec![];
    let mut r = tail_reader(tail);
    loop {
        match r.read_event() {
            Ok(Event::Start(e))
                if matches!(e.local_name().as_ref(), "formula" | "formula1" | "formula2") =>
            {
                let end = e.to_end().into_owned();
                let span = r.read_to_end(end.name()).map_err(|_| tail_bad(here))?;
                let (a, b) = (span.start as usize, span.end as usize);
                let old = unesc(&tail[a..b]);
                let new = shift_formula(&old, here, sheet, m)
                    .map_err(|e| format!("表「{here}」的条件格式或数据验证：{e}"))?;
                if new != old {
                    patches.push((a, b, esc(&new)));
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return Err(tail_bad(here)),
            _ => {}
        }
    }
    if patches.is_empty() {
        return Ok(None);
    }
    let mut out = tail.to_string();
    for (a, b, t) in patches.into_iter().rev() {
        out.replace_range(a..b, &t);
    }
    Ok(Some(out))
}

/// 平移定义名称对工作表的引用。
pub(super) fn moved_names(workbook: &str, sheet: &str, m: Shift) -> Result<String, String> {
    let mut patches = vec![];
    let mut r = Reader::from_str(workbook);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "definedName" => {
                let end = e.to_end().into_owned();
                let span = r.read_to_end(end.name()).map_err(|_| bad())?;
                let (a, b) = (span.start as usize, span.end as usize);
                let new = shift_formula(&unesc(&workbook[a..b]), "", sheet, m)
                    .map_err(|e| format!("工作簿里定义的名称：{e}，{}算不对", m.axis().verb()))?;
                patches.push((a, b, esc(&new)));
            }
            Ok(Event::Eof) => break,
            Err(_) => return Err(bad()),
            _ => {}
        }
    }
    let mut out = workbook.to_string();
    for (a, b, t) in patches.into_iter().rev() {
        out.replace_range(a..b, &t);
    }
    Ok(out)
}

pub(super) fn attribute_value(tag: &str, key: &str) -> Option<(usize, usize)> {
    for (index, _) in tag.match_indices(key) {
        if index == 0 || !tag.as_bytes()[index - 1].is_ascii_whitespace() {
            continue;
        }
        let rest = tag[index + key.len()..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(quote @ ('"' | '\'')) = rest.chars().next() else {
            continue;
        };
        let start = tag.len() - rest.len() + 1;
        let end = tag[start..].find(quote)? + start;
        return Some((start, end));
    }
    None
}

/// 要求 Excel 打开时全量重算。
pub(super) fn with_recalc(workbook: &str) -> String {
    let mut r = Reader::from_str(workbook);
    // calcPr 按工作簿格式规定的顺序插入。
    let mut after = None;
    let mut pfx = String::new();
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "calcPr" => {
                let end = r.buffer_position() as usize;
                let tag = &workbook[at..end];
                if let Some((a, b)) = attribute_value(tag, "fullCalcOnLoad") {
                    if matches!(&tag[a..b], "1" | "true") {
                        return workbook.to_owned();
                    }
                    let mut result = workbook.to_owned();
                    result.replace_range(at + a..at + b, "1");
                    return result;
                }
                let close = if tag.ends_with("/>") {
                    end - 2
                } else {
                    end - 1
                };
                return format!(
                    "{} fullCalcOnLoad=\"1\"{}",
                    &workbook[..close],
                    &workbook[close..]
                );
            }
            Ok(Event::End(e))
                if matches!(
                    e.local_name().as_ref(),
                    "sheets" | "externalReferences" | "definedNames" | "functionGroups"
                ) =>
            {
                after = Some(r.buffer_position() as usize);
                pfx = e
                    .name()
                    .as_ref()
                    .rsplit_once(':')
                    .map_or(String::new(), |(p, _)| format!("{p}:"));
            }
            Ok(Event::Empty(e))
                if matches!(
                    e.local_name().as_ref(),
                    "externalReferences" | "definedNames" | "functionGroups"
                ) =>
            {
                after = Some(r.buffer_position() as usize);
                pfx = e
                    .name()
                    .as_ref()
                    .rsplit_once(':')
                    .map_or(String::new(), |(p, _)| format!("{p}:"));
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    match after {
        Some(at) => format!(
            "{}<{pfx}calcPr fullCalcOnLoad=\"1\"/>{}",
            &workbook[..at],
            &workbook[at..]
        ),
        None => workbook.to_string(),
    }
}

/// 只移除计算链的关系和内容类型。
pub(super) fn without_calc_chain(xml: &str) -> Result<Option<String>, String> {
    let mut reader = Reader::from_str(xml);
    let mut remove = Vec::new();
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event().map_err(|_| bad())?;
        let e = match &event {
            Event::Start(e) | Event::Empty(e) => e,
            Event::Eof => break,
            _ => continue,
        };
        let is_chain = match e.local_name().as_ref() {
            "Relationship" => attr(e, "Type").is_some_and(|ty| ty.ends_with("/calcChain")),
            "Override" => attr(e, "PartName").as_deref() == Some("/xl/calcChain.xml"),
            _ => false,
        };
        if is_chain {
            if matches!(event, Event::Start(_)) {
                reader.read_to_end(e.name()).map_err(|_| bad())?;
            }
            remove.push(start..reader.buffer_position() as usize);
        }
    }
    if remove.is_empty() {
        return Ok(None);
    }
    let mut output = xml.to_string();
    for span in remove.into_iter().rev() {
        output.replace_range(span, "");
    }
    Ok(Some(output))
}
