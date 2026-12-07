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
    ("protectedRange", "sqref"),
    ("ignoredError", "sqref"),
];

/// 删行列时整段落空就去掉的元素（照 Excel）；别的（合并格、筛选、排序）落空时拒绝。
const DROPPABLE: &[&str] = &[
    "conditionalFormatting",
    "dataValidation",
    "hyperlink",
    "protectedRange",
    "ignoredError",
];

/// 装着几条可去掉的元素的外壳：里面一条不剩时整个去掉，有 `count` 的改数目。
const SHELLS: &[&str] = &[
    "dataValidations",
    "hyperlinks",
    "protectedRanges",
    "ignoredErrors",
];

fn kind_of(name: &str) -> &'static str {
    match name {
        "conditionalFormatting" => "条件格式",
        "dataValidation" => "数据验证",
        "protectedRange" => "允许编辑的区域",
        "ignoredError" => "忽略错误的设置",
        _ => "超链接",
    }
}

/// 分页符（`rowBreaks`、`colBreaks`）跟着增删行列走。`brk` 的 `id` 是分页符上面那一行（左边那一列）的号，
/// 分页符跟着它下面那一行（右边那一列）走（照 Excel：在那里插行，新行在分页符上面；删掉那一行，分页符一起去掉）。
/// 一个不剩时整个去掉；`count`、`manualBreakCount` 跟着改。没变交 `None`。
pub(super) fn moved_breaks(xml: &str, m: Shift) -> Option<String> {
    use crate::xml::patch::{Patches, parse};
    let root = parse(xml)?;
    let mut p = Patches::default();
    let (mut kept, mut manual) = (0u32, 0u32);
    for b in root.kids("brk") {
        let id = b
            .attr("id")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0);
        match m.one(id + 1).filter(|n| *n <= m.axis().max()) {
            None => p.put(b.start, b.end, ""),
            Some(n) => {
                kept += 1;
                manual += matches!(b.attr("man"), Some("1" | "true")) as u32;
                if n - 1 != id {
                    let tag = b.tag(xml);
                    if let Some((x, y)) = attribute_value(tag, "id") {
                        p.put(b.start + x, b.start + y, (n - 1).to_string());
                    }
                }
            }
        }
    }
    if p.is_empty() {
        return None;
    }
    if kept == 0 {
        return Some(String::new());
    }
    let tag = root.tag(xml);
    for (key, n) in [("count", kept), ("manualBreakCount", manual)] {
        if let Some((x, y)) = attribute_value(tag, key) {
            p.put(root.start + x, root.start + y, n.to_string());
        }
    }
    p.apply(xml)
}

/// 移动后是否会留下无范围的合并格、筛选或排序（条件格式、数据验证、超链接落空时去掉，不算）。
pub(super) fn vanishes(tail: &str, m: Shift) -> bool {
    let mut r = tail_reader(tail);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) => {
                let name = e.local_name();
                if let Some((_, key)) = POINTING
                    .iter()
                    .find(|(n, _)| *n == name.as_ref() && !DROPPABLE.contains(n))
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

/// 删行列后整段落空、会被去掉的条件格式、数据验证、超链接：(哪一种, 原来的范围)。
pub(super) fn dropped_rules(tail: &str, m: Shift) -> Vec<(&'static str, String)> {
    let mut out = vec![];
    let mut r = tail_reader(tail);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) => {
                let name = e.local_name();
                if let Some((n, key)) = POINTING
                    .iter()
                    .find(|(n, _)| *n == name.as_ref() && DROPPABLE.contains(n))
                    && let Some(v) = attr(&e, key)
                    && kept_sqref(&v, m).is_none()
                {
                    out.push((kind_of(n), v));
                }
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

/// 条件格式、数据验证的一条公式（或 `cfvo` 的值）：相对引用先照新的左上角平移 `anchor`（列, 行），
/// 再随增删移动。`here` 是规则所在的表，`sheet` 是增删的表。
fn moved_rule(
    text: &str,
    here: &str,
    sheet: &str,
    m: Shift,
    anchor: (i64, i64),
) -> Result<String, String> {
    let text = if anchor == (0, 0) {
        text.to_string()
    } else {
        translate(text, anchor.0, anchor.1)
    };
    shift_formula(&text, here, sheet, m)
        .map_err(|e| format!("表「{here}」的条件格式或数据验证：{e}"))
}

/// 平移尾部元素的引用属性及规则公式。条件格式、数据验证、超链接、允许编辑的区域、忽略错误的设置照 Excel：
/// 落空的那几段范围去掉，整条落空时去掉这一条（外壳一条不剩时也去掉）；加行（列）时停在那里的条件格式、
/// 数据验证范围扩进新行（列）；分页符跟着挪（`moved_breaks`）；规则公式按新的左上角重写，超链接的
/// `location` 当公式挪。合并格、筛选、排序的范围删光时拒绝。增删列时，筛选条件的 `colId`（从筛选范围第一列
/// 数起）跟着换；条件所在的列被删时拒绝。
pub(super) fn moved_tail(tail: &str, sheet: &str, m: Shift) -> Result<String, String> {
    let mut patches: Vec<(usize, usize, String)> = vec![];
    let mut r = tail_reader(tail);
    let unit = m.axis().unit();
    // 增删列时：当前筛选范围原来、现在的第一列。
    let mut filter: Option<(u32, u32)> = None;
    // 当前这条条件格式、数据验证的公式先要平移的 (列, 行)。
    let mut anchor = (0i64, 0i64);
    // 外壳 dataValidations、hyperlinks：(开始, 开始标签结尾, 几条, 去掉几条)。
    let mut shell: Option<(usize, usize, u32, u32)> = None;
    loop {
        let at = r.buffer_position() as usize;
        let ev = r.read_event();
        let (e, empty) = match ev {
            Ok(Event::Start(e)) => (e, false),
            Ok(Event::Empty(e)) => (e, true),
            Ok(Event::End(e)) => {
                match e.local_name().as_ref() {
                    "conditionalFormatting" | "dataValidation" => anchor = (0, 0),
                    n if SHELLS.contains(&n) => {
                        if let Some((start, tag_end, kids, dropped)) = shell.take() {
                            let end = r.buffer_position() as usize;
                            if kids > 0 && dropped == kids {
                                patches.retain(|p| p.1 <= start || p.0 >= end);
                                patches.push((start, end, String::new()));
                            } else if dropped > 0
                                && let Some((a, b)) =
                                    attribute_value(&tail[start..tag_end], "count")
                            {
                                patches.push((start + a, start + b, (kids - dropped).to_string()));
                            }
                        }
                    }
                    _ => {}
                }
                continue;
            }
            Ok(Event::Eof) => break,
            Err(_) => return Err(tail_bad(sheet)),
            _ => continue,
        };
        let name = e.local_name().as_ref().to_string();
        if !empty && SHELLS.contains(&name.as_str()) {
            shell = Some((at, r.buffer_position() as usize, 0, 0));
            continue;
        }
        let breaks = match m.axis() {
            Axis::Row => "rowBreaks",
            Axis::Col => "colBreaks",
        };
        if !empty && name == breaks {
            r.read_to_end(e.name()).map_err(|_| tail_bad(sheet))?;
            let end = r.buffer_position() as usize;
            if let Some(new) = moved_breaks(&tail[at..end], m) {
                patches.push((at, end, new));
            }
            continue;
        }
        if let Some((_, key)) = POINTING.iter().find(|(n, _)| *n == name.as_str())
            && let Some(old) = attr(&e, key)
        {
            check_range_bounds(&old, m, sheet)?;
            let droppable = DROPPABLE.contains(&name.as_str());
            if droppable && let Some(s) = shell.as_mut() {
                s.2 += 1;
            }
            let new = if droppable {
                kept_sqref(&old, m)
            } else {
                moved_sqref(&old, m)
            };
            let Some(new) = new else {
                if !droppable {
                    return Err(format!(
                        "表「{sheet}」要删的{unit}盖住了整段合并格、筛选或排序的范围，不能删"
                    ));
                }
                // 整条落空：连同里面的规则一起去掉。
                if !empty {
                    r.read_to_end(e.name()).map_err(|_| tail_bad(sheet))?;
                }
                let end = r.buffer_position() as usize;
                patches.retain(|p| p.1 <= at || p.0 >= end);
                patches.push((at, end, String::new()));
                if let Some(s) = shell.as_mut() {
                    s.3 += 1;
                }
                continue;
            };
            if matches!(name.as_str(), "conditionalFormatting" | "dataValidation") {
                anchor = anchor_shift(&old, m);
            }
            // 停在加行（列）位置上的条件格式、数据验证范围扩进新行（列），和格子里的合计一样。
            let new = match m.inserted() {
                Some((after, count))
                    if matches!(name.as_str(), "conditionalFormatting" | "dataValidation") =>
                {
                    grown_sqref(&new, m.axis(), after, count)
                }
                _ => new,
            };
            if name == "autoFilter" && m.axis() == Axis::Col {
                filter = Area::parse(&old)
                    .zip(Area::parse(&new))
                    .map(|(o, n)| (o.first_col, n.first_col));
            }
            let end = r.buffer_position() as usize;
            let raw = &tail[at..end];
            if new != old
                && let Some((a, b)) = attribute_value(raw, key)
            {
                patches.push((at + a, at + b, esc_attr(&new)));
            }
            // 超链接点到本表的位置当公式挪（认不出的照旧）。
            if name == "hyperlink"
                && let Some(location) = attr(&e, "location")
                && let Ok(moved) = shift_formula(&location, sheet, sheet, m)
                && moved != location
                && let Some((a, b)) = attribute_value(raw, "location")
            {
                patches.push((at + a, at + b, esc_attr(&moved)));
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
        if name == "cfvo"
            && attr(&e, "type").as_deref() == Some("formula")
            && let Some(val) = attr(&e, "val")
        {
            let new = moved_rule(&val, sheet, sheet, m, anchor)?;
            let end = r.buffer_position() as usize;
            if new != val
                && let Some((a, b)) = attribute_value(&tail[at..end], "val")
            {
                patches.push((at + a, at + b, esc_attr(&new)));
            }
        }
        if !empty && matches!(name.as_str(), "formula" | "formula1" | "formula2") {
            let end = e.to_end().into_owned();
            let span = r.read_to_end(end.name()).map_err(|_| tail_bad(sheet))?;
            let (a, b) = (span.start as usize, span.end as usize);
            let old = unescape_raw(&tail[a..b]);
            let new = moved_rule(&old, sheet, sheet, m, anchor)?;
            if new != old {
                patches.push((a, b, esc(&new)));
            }
        }
    }
    patches.sort_by_key(|p| std::cmp::Reverse(p.0));
    let mut out = tail.to_string();
    for (a, b, t) in patches {
        out.replace_range(a..b, &t);
    }
    Ok(out)
}

/// 别的表（`here`）上的条件格式、数据验证公式（含 `cfvo` 的值）和超链接位置里点到 `sheet` 的引用跟着移；
/// 没变时交 `None`，原字节不动。
pub(super) fn moved_rule_formulas(
    tail: &str,
    here: &str,
    sheet: &str,
    m: Shift,
) -> Result<Option<String>, String> {
    let mut patches: Vec<(usize, usize, String)> = vec![];
    let mut r = tail_reader(tail);
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event() {
            Ok(Event::Start(e))
                if matches!(e.local_name().as_ref(), "formula" | "formula1" | "formula2") =>
            {
                let end = e.to_end().into_owned();
                let span = r.read_to_end(end.name()).map_err(|_| tail_bad(here))?;
                let (a, b) = (span.start as usize, span.end as usize);
                let old = unescape_raw(&tail[a..b]);
                let new = moved_rule(&old, here, sheet, m, (0, 0))?;
                if new != old {
                    patches.push((a, b, esc(&new)));
                }
            }
            Ok(Event::Start(e) | Event::Empty(e)) => {
                let end = r.buffer_position() as usize;
                let (key, value) = match e.local_name().as_ref() {
                    "cfvo" if attr(&e, "type").as_deref() == Some("formula") => {
                        ("val", attr(&e, "val"))
                    }
                    "hyperlink" => ("location", attr(&e, "location")),
                    _ => continue,
                };
                let Some(old) = value else { continue };
                let new = if key == "val" {
                    moved_rule(&old, here, sheet, m, (0, 0))?
                } else {
                    shift_formula(&old, here, sheet, m).unwrap_or_else(|_| old.clone())
                };
                if new != old
                    && let Some((a, b)) = attribute_value(&tail[at..end], key)
                {
                    patches.push((at + a, at + b, esc_attr(&new)));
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
    patches.sort_by_key(|p| std::cmp::Reverse(p.0));
    let mut out = tail.to_string();
    for (a, b, t) in patches {
        out.replace_range(a..b, &t);
    }
    Ok(Some(out))
}

/// 删行列后整条落空、照 Excel 去掉的条件格式、数据验证、超链接、允许编辑的区域，每条一句提醒。按改之前的号算（同一批的插入
/// 不会让范围落空）。
pub(super) fn dropped_warnings(book: &Workbook, ops: &[Op]) -> Vec<String> {
    let mut out = vec![];
    for s in &book.sheets {
        for axis in [Axis::Row, Axis::Col] {
            let mut gone: Vec<u32> = ops
                .iter()
                .filter_map(|op| match (op, axis) {
                    (Op::DeleteRow { sheet, row }, Axis::Row) if *sheet == s.name => Some(*row),
                    (Op::DeleteCol { sheet, col }, Axis::Col) if *sheet == s.name => Some(*col),
                    _ => None,
                })
                .collect();
            if gone.is_empty() {
                continue;
            }
            gone.sort_unstable();
            gone.dedup();
            let m = match axis {
                Axis::Row => Shift::Delete(&gone),
                Axis::Col => Shift::DeleteCols(&gone),
            };
            // 忽略错误的设置（绿三角）去掉了不提醒。
            for (kind, range) in dropped_rules(&s.tail, m)
                .into_iter()
                .filter(|(k, _)| *k != "忽略错误的设置")
            {
                out.push(format!(
                    "表「{}」{range} 的{kind}随{}删掉了",
                    s.name,
                    axis.unit()
                ));
            }
        }
    }
    out
}

/// 平移定义名称对工作表的引用；加行（列）时停在那里的用户名称扩进新行（列）。
pub(super) fn moved_names(workbook: &str, sheet: &str, m: Shift) -> Result<String, String> {
    let mut patches = vec![];
    let mut r = Reader::from_str(workbook);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "definedName" => {
                let builtin = attr(&e, "name").is_some_and(|n| n.starts_with("_xlnm."));
                let end = e.to_end().into_owned();
                let span = r.read_to_end(end.name()).map_err(|_| bad())?;
                let (a, b) = (span.start as usize, span.end as usize);
                let old = unescape_raw(&workbook[a..b]);
                let mut new = shift_formula(&old, "", sheet, m)
                    .map_err(|e| format!("工作簿里定义的名称：{e}，{}算不对", m.axis().verb()))?;
                // 用户的名称停在加行（列）位置上的范围扩进新行（列）；Excel 自己的（打印区域、筛选范围）不扩。
                if let Some((after, count)) = m.inserted()
                    && !builtin
                    && grows_into(m.axis(), &old, "", sheet, 0, after)
                {
                    new = grown_into(m.axis(), &new, "", sheet, 0, after, count);
                }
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

/// 表尾里超链接用到的关系编号（`r:id`）。
pub(super) fn link_ids(tail: &str) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    let mut r = tail_reader(tail);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "hyperlink" => {
                out.extend(attr(&e, "id"));
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

/// 超链接随行列删掉后，工作表关系里没人再用的超链接关系去掉（关系一条不剩时留个空的 `Relationships`，同
/// 图表那边）；`gone` 是删掉的超链接原来的关系编号，`xml` 是新的工作表。没要去的交 `None`。
pub(super) fn rels_without_links(
    rels: &str,
    gone: &std::collections::HashSet<String>,
    xml: &str,
) -> Result<Option<String>, String> {
    use crate::xml::patch::{Patches, parse};
    let root = parse(rels).ok_or_else(bad)?;
    let mut p = Patches::default();
    for r in root.kids("Relationship") {
        if let Some(id) = r.attr("Id")
            && gone.contains(id)
            && r.attr("Type").is_some_and(|t| t.ends_with("/hyperlink"))
            && !xml.contains(&format!("\"{id}\""))
        {
            p.put(r.start, r.end, "");
        }
    }
    if p.is_empty() {
        return Ok(None);
    }
    p.apply(rels).map(Some).ok_or_else(bad)
}
