//! 表格对象部件（`xl/tables/tableN.xml`）和表上 `tableParts` 的写法：新部件照 Excel 的样子写；改已有的只换
//! 动到的属性和元素（`xml/patch.rs` 按位置换），认不出的属性、`extLst` 原样留着。`excel_edit` 在表格里增删列、
//! 改列名也用这里的 `tableColumns` 写法。

use crate::addr::Area;
use crate::xml::patch::{El, Patches, parse, shallow};
use crate::xml::{WORKSHEET_ORDER, esc_attr, ooxml_escape};

pub(crate) const TABLE_CT: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml";
pub(crate) const TABLE_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/table";
const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// CT_Table 里直属元素的先后。
const TABLE_ORDER: &[&str] = &[
    "autoFilter",
    "sortState",
    "tableColumns",
    "tableStyleInfo",
    "extLst",
];

/// 汇总行一列：标签、函数（`totalsRowFunction` 的写法）或什么都没有。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TotalCell {
    None,
    Label(String),
    Function(&'static str),
}

/// 清单里的函数名 → (`totalsRowFunction`, `SUBTOTAL` 的代码)。`none` 交 `None`。
pub(crate) fn total_function(name: &str) -> Option<Option<(&'static str, u32)>> {
    Some(match name.trim().to_ascii_lowercase().as_str() {
        "" | "sum" => Some(("sum", 109)),
        "average" => Some(("average", 101)),
        "count" => Some(("count", 103)),
        "count_numbers" => Some(("countNums", 102)),
        "max" => Some(("max", 104)),
        "min" => Some(("min", 105)),
        "std_dev" => Some(("stdDev", 107)),
        "var" => Some(("var", 110)),
        "none" => None,
        _ => return None,
    })
}

/// `totalsRowFunction` → `SUBTOTAL` 的代码（`custom`、`none` 没有）。
pub(crate) fn subtotal_code(function: &str) -> Option<u32> {
    Some(match function {
        "sum" => 109,
        "average" => 101,
        "count" => 103,
        "countNums" => 102,
        "max" => 104,
        "min" => 105,
        "stdDev" => 107,
        "var" => 110,
        _ => return None,
    })
}

/// 开始标签里设（`Some`）或去掉（`None`）一个属性。
pub(crate) fn with_attr(tag: &str, key: &str, value: Option<&str>) -> String {
    let bytes = tag.as_bytes();
    // 找 ` key=` 或 ` key =`（前面是空白）
    let mut at = None;
    let mut i = 0;
    while let Some(k) = tag[i..].find(key) {
        let s = i + k;
        let before = s.checked_sub(1).map(|b| bytes[b]);
        let rest = tag[s + key.len()..].trim_start();
        if before.is_some_and(|b| b.is_ascii_whitespace()) && rest.starts_with('=') {
            at = Some(s);
            break;
        }
        i = s + key.len();
    }
    if let Some(s) = at {
        let eq = s + key.len() + tag[s + key.len()..].find('=').unwrap_or(0);
        let after = tag[eq + 1..].trim_start();
        let q0 = eq + 1 + (tag[eq + 1..].len() - after.len());
        let quote = tag.as_bytes().get(q0).copied().unwrap_or(b'"') as char;
        let q1 = tag[q0 + 1..].find(quote).map_or(tag.len(), |k| q0 + 1 + k);
        let start = tag[..s].trim_end().len();
        return match value {
            Some(v) => format!("{}{key}=\"{}\"{}", &tag[..s], esc_attr(v), &tag[q1 + 1..]),
            None => format!("{}{}", &tag[..start], &tag[q1 + 1..]),
        };
    }
    match value {
        None => tag.to_string(),
        Some(v) => {
            let end = if tag.ends_with("/>") {
                tag.len() - 2
            } else {
                tag.len() - 1
            };
            let head = tag[..end].trim_end();
            format!("{head} {key}=\"{}\"{}", esc_attr(v), &tag[end..])
        }
    }
}

/// 元素 `el` 的开始标签换成设好属性的。
fn put_attrs(p: &mut Patches, xml: &str, el: &El, attrs: &[(&str, Option<String>)]) {
    let mut tag = el.tag(xml).to_string();
    for (k, v) in attrs {
        tag = with_attr(&tag, k, v.as_deref());
    }
    let end = if el.empty { el.end } else { el.inner };
    p.put(el.start, end, tag);
}

/// 根元素（`table`）上设属性。
pub(crate) fn root_attrs(xml: &str, attrs: &[(&str, Option<String>)]) -> Option<String> {
    let root = shallow(xml)?;
    let mut p = Patches::default();
    put_attrs(&mut p, xml, &root, attrs);
    p.apply(xml)
}

/// 直属元素 `local` 上设属性（没有这个元素就不动）。
pub(crate) fn child_attrs(
    xml: &str,
    local: &str,
    attrs: &[(&str, Option<String>)],
) -> Option<String> {
    let root = shallow(xml)?;
    let Some(el) = root.child(local) else {
        return Some(xml.to_string());
    };
    let mut p = Patches::default();
    put_attrs(&mut p, xml, el, attrs);
    p.apply(xml)
}

/// 去掉直属元素 `local`。
pub(crate) fn without_child(xml: &str, local: &str) -> Option<String> {
    let root = shallow(xml)?;
    let mut p = Patches::default();
    for el in root.kids(local) {
        p.put(el.start, el.end, "");
    }
    p.apply(xml)
}

/// 加直属元素（照 CT_Table 的先后）；已有的先去掉。
pub(crate) fn with_child(xml: &str, local: &str, text: &str) -> Option<String> {
    let xml = without_child(xml, local)?;
    let root = shallow(&xml)?;
    let at = root.place(local, TABLE_ORDER);
    let mut p = Patches::default();
    p.put(at, at, text);
    p.apply(&xml)
}

/// 表格部件里每个 `tableColumn` 的原文。
pub(crate) fn column_xmls(xml: &str) -> Option<Vec<String>> {
    let root = parse(xml)?;
    let cols = root.child("tableColumns")?;
    Some(
        cols.kids("tableColumn")
            .map(|c| c.raw(xml).to_string())
            .collect(),
    )
}

/// `tableColumns` 换成这几列（`count` 跟着改）。
pub(crate) fn with_columns(xml: &str, cols: &[String]) -> Option<String> {
    let root = shallow(xml)?;
    let el = root.child("tableColumns")?;
    let open = with_attr(el.tag(xml), "count", Some(&cols.len().to_string()));
    let open = open
        .trim_end_matches("/>")
        .trim_end_matches('>')
        .to_string()
        + ">";
    let mut p = Patches::default();
    p.put(
        el.start,
        el.end,
        format!("{open}{}</{}>", cols.concat(), el.name),
    );
    p.apply(xml)
}

/// 一列 `tableColumn` 的开始标签和里面的东西：设属性（标签部分）。
pub(crate) fn column_with(col: &str, attrs: &[(&str, Option<String>)]) -> String {
    let Some(el) = parse(col) else {
        return col.to_string();
    };
    let mut p = Patches::default();
    put_attrs(&mut p, col, &el, attrs);
    p.apply(col).unwrap_or_else(|| col.to_string())
}

/// 去掉一列里的 `totalsRowFormula`（换汇总的算法时）。
pub(crate) fn column_without_totals_formula(col: &str) -> String {
    let Some(el) = parse(col) else {
        return col.to_string();
    };
    let mut p = Patches::default();
    for c in el.kids("totalsRowFormula") {
        p.put(c.start, c.end, "");
    }
    p.apply(col).unwrap_or_else(|| col.to_string())
}

/// 一列的 `id`。
pub(crate) fn column_id(col: &str) -> Option<u32> {
    parse(col)?.attr("id")?.parse().ok()
}

/// 表格部件里最大的列 `id`。
pub(crate) fn max_column_id(xml: &str) -> u32 {
    column_xmls(xml)
        .unwrap_or_default()
        .iter()
        .filter_map(|c| column_id(c))
        .max()
        .unwrap_or(0)
}

/// 新的一列：前缀照表格部件根上的。
pub(crate) fn new_column(prefix: &str, id: u32, name: &str) -> String {
    format!(
        "<{prefix}tableColumn id=\"{id}\" name=\"{}\"/>",
        esc_attr(&ooxml_escape(name))
    )
}

/// 根元素的前缀（`x:table` 的 `x:`）。
pub(crate) fn prefix_of(xml: &str) -> String {
    shallow(xml)
        .map(|r| r.prefix().to_string())
        .unwrap_or_default()
}

/// 新表格对象部件要的东西。
pub(crate) struct NewTable<'a> {
    pub id: u32,
    pub name: &'a str,
    pub area: Area,
    pub header: bool,
    pub totals: bool,
    /// (列名, 汇总行这一格)。
    pub columns: &'a [(String, TotalCell)],
    /// 空的不要样式。
    pub style: &'a str,
}

/// 新表格对象部件，照 Excel 的写法。
pub(crate) fn table_xml(t: &NewTable<'_>) -> String {
    let a = t.area;
    let mut root = format!(
        "<table xmlns=\"{MAIN}\" id=\"{}\" name=\"{}\" displayName=\"{}\" ref=\"{a}\"",
        t.id,
        esc_attr(t.name),
        esc_attr(t.name)
    );
    if !t.header {
        root.push_str(" headerRowCount=\"0\"");
    }
    if t.totals {
        root.push_str(" totalsRowCount=\"1\"");
    }
    root.push('>');
    if t.header {
        let last = a.last_row - t.totals as u32;
        root.push_str(&format!(
            "<autoFilter ref=\"{}\"/>",
            Area {
                last_row: last,
                ..a
            }
        ));
    }
    root.push_str(&format!("<tableColumns count=\"{}\">", t.columns.len()));
    for (i, (name, total)) in t.columns.iter().enumerate() {
        let extra = match total {
            TotalCell::None => String::new(),
            TotalCell::Label(l) => format!(" totalsRowLabel=\"{}\"", esc_attr(l)),
            TotalCell::Function(f) => format!(" totalsRowFunction=\"{f}\""),
        };
        root.push_str(&format!(
            "<tableColumn id=\"{}\" name=\"{}\"{extra}/>",
            i + 1,
            esc_attr(&ooxml_escape(name))
        ));
    }
    root.push_str("</tableColumns>");
    let style = if t.style.is_empty() {
        String::new()
    } else {
        format!(" name=\"{}\"", esc_attr(t.style))
    };
    root.push_str(&format!(
        "<tableStyleInfo{style} showFirstColumn=\"0\" showLastColumn=\"0\" showRowStripes=\"1\" showColumnStripes=\"0\"/></table>"
    ));
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n{root}")
}

/// 表上加一个 `tablePart`（关系号 `rid`）：已有 `tableParts` 就接上、改 `count`，没有就照 CT_Worksheet 的先后
/// 插进去；根上没声明关系的命名空间就加上。
pub(crate) fn sheet_with_part(xml: &str, rid: &str) -> Option<String> {
    let root = shallow(xml)?;
    let pfx = root.prefix().to_string();
    let mut p = Patches::default();
    let r = match root.prefix_for(R_NS) {
        Some(r) => r,
        None => {
            let tag = root.tag(xml);
            let end = tag.len() - if root.empty { 2 } else { 1 };
            p.put(
                root.start + end,
                root.start + end,
                format!(" xmlns:r=\"{R_NS}\""),
            );
            "r:".to_string()
        }
    };
    let part = format!("<{pfx}tablePart {r}id=\"{}\"/>", esc_attr(rid));
    match root.child("tableParts") {
        Some(el) => {
            let n = el
                .children
                .iter()
                .filter(|c| c.local() == "tablePart")
                .count();
            let n = if el.empty { 0 } else { count_parts(xml, el) }.max(n) + 1;
            let open = with_attr(el.tag(xml), "count", Some(&n.to_string()));
            let open = open
                .trim_end_matches("/>")
                .trim_end_matches('>')
                .to_string()
                + ">";
            let inner = if el.empty {
                String::new()
            } else {
                xml[el.inner..el.inner_end].to_string()
            };
            p.put(
                el.start,
                el.end,
                format!("{open}{inner}{part}</{}>", el.name),
            );
        }
        None => {
            let at = root.place("tableParts", WORKSHEET_ORDER);
            p.put(
                at,
                at,
                format!("<{pfx}tableParts count=\"1\">{part}</{pfx}tableParts>"),
            );
        }
    }
    p.apply(xml)
}

/// `tableParts` 里有几个 `tablePart`（浅解析不展开孙子，自己数）。
fn count_parts(xml: &str, el: &El) -> usize {
    parse(&xml[el.start..el.end])
        .map(|e| e.kids("tablePart").count())
        .unwrap_or(0)
}

/// 表上去掉关系号是 `rid` 的 `tablePart`；一个不剩时去掉 `tableParts`。
pub(crate) fn sheet_without_part(xml: &str, rid: &str) -> Option<String> {
    let root = shallow(xml)?;
    let el = root.child("tableParts")?;
    let whole = &xml[el.start..el.end];
    let inner = parse(whole)?;
    let keep: Vec<&El> = inner
        .kids("tablePart")
        .filter(|c| c.attr("id") != Some(rid))
        .collect();
    let mut p = Patches::default();
    if keep.is_empty() {
        p.put(el.start, el.end, "");
    } else {
        let open = with_attr(inner.tag(whole), "count", Some(&keep.len().to_string()));
        let body: String = keep.iter().map(|c| c.raw(whole)).collect();
        p.put(el.start, el.end, format!("{open}{body}</{}>", el.name));
    }
    p.apply(xml)
}

/// 表格的筛选里有条件的列（`filterColumn` 的 `colId`，从 0 数）。
pub(crate) fn filter_columns(xml: &str) -> Vec<u32> {
    let Some(root) = parse(xml) else {
        return vec![];
    };
    root.child("autoFilter")
        .map(|f| {
            f.kids("filterColumn")
                .filter_map(|c| c.attr("colId")?.parse().ok())
                .collect()
        })
        .unwrap_or_default()
}

/// 表格的列变了以后的筛选和排序：`map(旧的列下标) → 新的列下标`（`None` 是删掉了）。删掉那列上的筛选条件、
/// 排序条件去掉（排序条件一条不剩时去掉 `sortState`）。排序条件的范围已经跟着表格挪过，这里只看去留。
pub(crate) fn with_columns_moved(
    xml: &str,
    map: &dyn Fn(u32) -> Option<u32>,
    gone_cols: &[u32],
) -> Option<String> {
    let root = parse(xml)?;
    let mut p = Patches::default();
    let mut walk = |holder: &El| {
        for c in holder.kids("filterColumn") {
            let Some(id) = c.attr("colId").and_then(|v| v.parse::<u32>().ok()) else {
                continue;
            };
            match map(id) {
                Some(n) if n == id => {}
                Some(n) => put_attrs(&mut p, xml, c, &[("colId", Some(n.to_string()))]),
                None => p.put(c.start, c.end, ""),
            }
        }
        if let Some(s) = holder.child("sortState") {
            let conds: Vec<&El> = s.kids("sortCondition").collect();
            let dead: Vec<&&El> = conds
                .iter()
                .filter(|c| {
                    c.attr("ref")
                        .and_then(Area::parse)
                        .is_some_and(|a| gone_cols.contains(&a.first_col))
                })
                .collect();
            if !dead.is_empty() && dead.len() == conds.len() {
                p.put(s.start, s.end, "");
            } else {
                for c in dead {
                    p.put(c.start, c.end, "");
                }
            }
        }
    };
    if let Some(f) = root.child("autoFilter") {
        walk(f);
    }
    walk(&root);
    p.apply(xml)
}

/// 表上第 `rows` 行的 `hidden` 去掉（删表格时放出筛选藏起来的行）。
pub(crate) fn unhide_rows(xml: &str, rows: &[u32]) -> String {
    use quick_xml::Reader;
    use quick_xml::events::Event;
    let mut r = Reader::from_str(xml);
    let mut p = Patches::default();
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "row" => {
                let end = r.buffer_position() as usize;
                let hidden = matches!(
                    crate::xml::attr(&e, "hidden").as_deref(),
                    Some("1" | "true")
                );
                let n = crate::xml::attr(&e, "r").and_then(|v| v.parse::<u32>().ok());
                if hidden && n.is_some_and(|n| rows.contains(&n)) {
                    p.put(at, end, with_attr(&xml[at..end], "hidden", None));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    p.apply(xml).unwrap_or_else(|| xml.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_are_set_and_removed() {
        let t = "<tableColumn id=\"1\" name=\"a\" totalsRowFunction=\"sum\"/>";
        assert_eq!(
            with_attr(t, "totalsRowFunction", None),
            "<tableColumn id=\"1\" name=\"a\"/>"
        );
        assert_eq!(
            with_attr(t, "name", Some("b&c")),
            "<tableColumn id=\"1\" name=\"b&amp;c\" totalsRowFunction=\"sum\"/>"
        );
        assert_eq!(
            with_attr("<a x=\"1\">", "y", Some("2")),
            "<a x=\"1\" y=\"2\">"
        );
        // 前缀里带着同名的不算
        assert_eq!(
            with_attr("<a xname=\"1\" name=\"2\"/>", "name", Some("3")),
            "<a xname=\"1\" name=\"3\"/>"
        );
    }

    #[test]
    fn new_tables_and_parts() {
        let cols = vec![
            ("项目".to_string(), TotalCell::Label("汇总".into())),
            ("金额".to_string(), TotalCell::Function("sum")),
        ];
        let x = table_xml(&NewTable {
            id: 3,
            name: "表1",
            area: Area::parse("A2:B6").unwrap(),
            header: true,
            totals: true,
            columns: &cols,
            style: "TableStyleMedium2",
        });
        assert!(x.contains("ref=\"A2:B6\" totalsRowCount=\"1\"><autoFilter ref=\"A2:B5\"/>"));
        assert!(x.contains("totalsRowLabel=\"汇总\""));
        let sheet = "<worksheet xmlns=\"m\"><sheetData/><pageMargins/><extLst/></worksheet>";
        let one = sheet_with_part(sheet, "rId1").unwrap();
        assert!(one.contains(
            "<pageMargins/><tableParts count=\"1\"><tablePart r:id=\"rId1\"/></tableParts><extLst/>"
        ));
        assert!(one.contains("xmlns:r="));
        let two = sheet_with_part(&one, "rId2").unwrap();
        assert!(two.contains("<tableParts count=\"2\"><tablePart r:id=\"rId1\"/><tablePart r:id=\"rId2\"/></tableParts>"));
        let back = sheet_without_part(&two, "rId1").unwrap();
        assert!(back.contains("<tableParts count=\"1\"><tablePart r:id=\"rId2\"/></tableParts>"));
        let none = sheet_without_part(&back, "rId2").unwrap();
        assert!(!none.contains("tableParts"));
    }

    #[test]
    fn columns_are_replaced_and_filters_follow() {
        let x = "<table ref=\"A1:C4\"><autoFilter ref=\"A1:C4\"><filterColumn colId=\"0\"/><filterColumn colId=\"2\"/></autoFilter><tableColumns count=\"3\"><tableColumn id=\"1\" name=\"a\"/><tableColumn id=\"2\" name=\"b\"/><tableColumn id=\"3\" name=\"c\"/></tableColumns></table>";
        let cols = column_xmls(x).unwrap();
        assert_eq!(cols.len(), 3);
        let y = with_columns(x, &[cols[0].clone(), cols[2].clone()]).unwrap();
        assert!(y.contains("<tableColumns count=\"2\"><tableColumn id=\"1\" name=\"a\"/><tableColumn id=\"3\" name=\"c\"/></tableColumns>"));
        assert_eq!(max_column_id(x), 3);
        let z = with_columns_moved(
            x,
            &|i| {
                if i == 1 {
                    None
                } else if i == 2 {
                    Some(1)
                } else {
                    Some(i)
                }
            },
            &[],
        )
        .unwrap();
        assert!(z.contains("<filterColumn colId=\"0\"/><filterColumn colId=\"1\"/>"));
        assert_eq!(
            unhide_rows(
                "<sheetData><row r=\"3\" hidden=\"1\"/><row r=\"4\" hidden=\"1\"/></sheetData>",
                &[3]
            ),
            "<sheetData><row r=\"3\"/><row r=\"4\" hidden=\"1\"/></sheetData>"
        );
    }
}
