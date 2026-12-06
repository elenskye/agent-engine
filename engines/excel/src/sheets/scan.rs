//! 部件里哪些地方写着表名：格子的公式、条件格式（含 `cfvo` 的公式阈值）和数据验证（含 `extLst` 里的）、超链接的位置、图表的数据、
//! 透视表的数据源、表格对象的计算列、图形和控件链到的格子。逐处交给回调，回调给了新写法就换掉，别的字节不动。

use crate::xlsx::{esc, esc_attr};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

/// 哪一类部件。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Worksheet,
    Chart,
    PivotCache,
    Table,
    Drawing,
    Control,
}

impl Kind {
    /// 关系的类型（最后一段）→ 哪一类；不写表名的交 `None`。工作表另外认。
    pub(super) fn of_rel(kind: &str) -> Option<Kind> {
        Some(match kind {
            "chart" | "chartEx" => Kind::Chart,
            "pivotCacheDefinition" => Kind::PivotCache,
            "table" => Kind::Table,
            "drawing" => Kind::Drawing,
            "ctrlProp" => Kind::Control,
            _ => return None,
        })
    }
}

/// 写着表名的一处。
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Site {
    /// 格子的公式，带地址。
    Cell(String),
    /// 条件格式、数据验证、迷你图的公式。
    Rule,
    /// 超链接的位置（`location`，写法同公式）。
    Link,
    /// 图表的数据（`c:f`）。
    Chart,
    /// 透视表数据源的表名（`worksheetSource sheet=`，只是表名，不是公式）。
    PivotSheet,
    /// 透视表数据源的名称（`worksheetSource name=`，定义的名称或表格对象名）。
    PivotName,
    /// 表格对象的计算列、汇总行公式。
    TableFormula,
    /// 图形、控件链到的格子。
    Shape,
}

/// 逐处交给 `f`（处、原来的文字），`f` 交回 `Some(新文字)` 就换掉。有换的交回新的 XML。
/// XML 读不懂时交 `Err`。
pub(super) fn visit(
    kind: Kind,
    xml: &str,
    f: &mut dyn FnMut(&Site, &str) -> Option<String>,
) -> Result<Option<String>, ()> {
    let mut patches: Vec<(usize, usize, String)> = vec![];
    let mut r = Reader::from_str(xml);
    r.config_mut().check_end_names = false;
    let mut cell: Option<String> = None;
    loop {
        let at = r.buffer_position() as usize;
        let event = r.read_event().map_err(|_| ())?;
        let (e, empty) = match &event {
            Event::Start(e) => (e, false),
            Event::Empty(e) => (e, true),
            Event::End(e) => {
                if kind == Kind::Worksheet && e.local_name().as_ref() == "c" {
                    cell = None;
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        let end = r.buffer_position() as usize;
        let local = e.local_name();
        let local = local.as_ref();
        // 元素里的文字是公式的
        let text_site = match (kind, local) {
            (Kind::Worksheet, "c") => {
                cell = crate::xlsx::attr(e, "r");
                if empty {
                    cell = None;
                }
                None
            }
            (Kind::Worksheet, "f") => Some(match &cell {
                Some(at) => Site::Cell(at.clone()),
                None => Site::Rule,
            }),
            (Kind::Worksheet, "formula" | "formula1" | "formula2") => Some(Site::Rule),
            (Kind::Chart, "f") => Some(Site::Chart),
            (Kind::Table, "calculatedColumnFormula" | "totalsRowFormula") => {
                Some(Site::TableFormula)
            }
            _ => None,
        };
        if let Some(site) = text_site {
            if empty {
                continue;
            }
            // 只认里面只有文字的（`<x14:formula1><xm:f>…` 这种由里面的 `f` 认）。
            let Some(k) = xml[end..].find('<') else {
                return Err(());
            };
            if !xml[end + k..].starts_with("</") {
                continue;
            }
            let raw = &xml[end..end + k];
            let old = quick_xml::escape::unescape(raw).map_err(|_| ())?;
            if let Some(new) = f(&site, &old)
                && new != old
            {
                patches.push((end, end + k, esc(&new)));
            }
            continue;
        }
        // 属性里的
        let attrs: &[(&str, Site)] = match (kind, local) {
            (Kind::Worksheet, "hyperlink") => &[("location", Site::Link)],
            // 色阶、数据条、图标集的阈值写成公式时。
            (Kind::Worksheet, "cfvo")
                if crate::xlsx::attr(e, "type").as_deref() == Some("formula") =>
            {
                &[("val", Site::Rule)]
            }
            (Kind::PivotCache, "worksheetSource") => {
                &[("sheet", Site::PivotSheet), ("name", Site::PivotName)]
            }
            (Kind::Drawing, _) => &[("textlink", Site::Shape)],
            (Kind::Control, "formControlPr") => &[
                ("fmlaLink", Site::Shape),
                ("fmlaRange", Site::Shape),
                ("fmlaTxbx", Site::Shape),
                ("fmlaGroup", Site::Shape),
            ],
            _ => &[],
        };
        for (key, site) in attrs {
            if let Some(old) = local_attr(e, key)
                && let Some(new) = f(site, &old)
                && new != old
            {
                let tag = &xml[at..end];
                let (a, b) = value_span(tag, key).ok_or(())?;
                patches.push((at + a, at + b, esc_attr(&new)));
            }
        }
    }
    if patches.is_empty() {
        return Ok(None);
    }
    patches.sort_by_key(|p| p.0);
    let mut out = String::with_capacity(xml.len() + 64);
    let mut last = 0;
    for (a, b, t) in patches {
        out.push_str(&xml[last..a]);
        out.push_str(&t);
        last = b;
    }
    out.push_str(&xml[last..]);
    Ok(Some(out))
}

/// 不带前缀的属性（`location`、`sheet`…），反转义过。
fn local_attr(e: &BytesStart, key: &str) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.as_ref() == key)
        .and_then(|a| {
            quick_xml::escape::unescape(&a.value)
                .ok()
                .map(|v| v.into_owned())
        })
}

/// 开始标签里属性 `key`（不带前缀）的值在哪（引号里面）。
pub(super) fn value_span(tag: &str, key: &str) -> Option<(usize, usize)> {
    attr_span(tag, key).map(|(_, a, b)| (a, b))
}

/// 属性 `key` 在开始标签里的位置：(属性名前的空白起, 值起, 值止)。
pub(super) fn attr_span(tag: &str, key: &str) -> Option<(usize, usize, usize)> {
    let bytes = tag.as_bytes();
    for (index, _) in tag.match_indices(key) {
        if index == 0 || !bytes[index - 1].is_ascii_whitespace() {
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
        let mut ws = index;
        while ws > 0 && bytes[ws - 1].is_ascii_whitespace() {
            ws -= 1;
        }
        return Some((ws, start, end));
    }
    None
}

/// 改开始标签里的一个属性：`Some` 换成或加上这个值，`None` 去掉它。
pub(super) fn set_attr(tag: &str, key: &str, value: Option<&str>) -> String {
    match (attr_span(tag, key), value) {
        (Some((_, a, b)), Some(v)) => format!("{}{}{}", &tag[..a], esc_attr(v), &tag[b..]),
        (Some((ws, _, b)), None) => format!("{}{}", &tag[..ws], &tag[b + 1..]),
        (None, None) => tag.to_string(),
        (None, Some(v)) => {
            let close = if tag.ends_with("/>") {
                tag.len() - 2
            } else {
                tag.len() - 1
            };
            format!(
                "{} {key}=\"{}\"{}",
                &tag[..close],
                esc_attr(v),
                &tag[close..]
            )
        }
    }
}

/// 工作表、图表页开头的 `sheetView` 有没有 `tabSelected`。`xml` 可以只是开头一段。
pub(super) fn tab_selected(xml: &str) -> bool {
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "sheetView" => {
                if matches!(local_attr(&e, "tabSelected").as_deref(), Some("1" | "true")) {
                    return true;
                }
            }
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "sheetData" => {
                return false;
            }
            Ok(Event::Eof) | Err(_) => return false,
            _ => {}
        }
    }
}

/// 让这张表选中或不选中：选中的给第一个 `sheetView` 加 `tabSelected="1"`，不选中的都去掉。没变交 `None`。
pub(super) fn with_tab(xml: &str, selected: bool) -> Option<String> {
    let mut r = Reader::from_str(xml);
    let mut patches: Vec<(usize, usize, String)> = vec![];
    let mut first = true;
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "sheetView" => {
                let end = r.buffer_position() as usize;
                let tag = &xml[at..end];
                let on = matches!(local_attr(&e, "tabSelected").as_deref(), Some("1" | "true"));
                if selected && first && !on {
                    patches.push((at, end, set_attr(tag, "tabSelected", Some("1"))));
                } else if !selected && on {
                    patches.push((at, end, set_attr(tag, "tabSelected", None)));
                }
                first = false;
            }
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "sheetData" => {
                break;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    if patches.is_empty() {
        return None;
    }
    let mut out = xml.to_string();
    for (a, b, t) in patches.into_iter().rev() {
        out.replace_range(a..b, &t);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visits_formulas_rules_links_and_patches_only_them() {
        let xml = r#"<worksheet><sheetData><row r="1"><c r="A1"><f>数据!A1&amp;"x"</f><v>1</v></c><c r="B1"><f t="shared" si="0"/></c></row></sheetData><conditionalFormatting sqref="A1"><cfRule><formula>数据!B1&gt;1</formula></cfRule></conditionalFormatting><hyperlinks><hyperlink ref="A1" location="数据!A1" display="数据"/></hyperlinks><extLst><ext><x14:dataValidations><x14:dataValidation><x14:formula1><xm:f>数据!$A$1:$A$3</xm:f></x14:formula1></x14:dataValidation></x14:dataValidations></ext></extLst></worksheet>"#;
        let mut seen = vec![];
        let out = visit(Kind::Worksheet, xml, &mut |site, f| {
            seen.push((site.clone(), f.to_string()));
            Some(f.replace("数据", "表"))
        })
        .unwrap()
        .unwrap();
        assert_eq!(
            seen,
            [
                (Site::Cell("A1".into()), "数据!A1&\"x\"".into()),
                (Site::Rule, "数据!B1>1".into()),
                (Site::Link, "数据!A1".into()),
                (Site::Rule, "数据!$A$1:$A$3".into()),
            ]
        );
        assert_eq!(out, xml.replace("数据!", "表!"));
    }

    #[test]
    fn attributes_and_tabs() {
        let tag = r#"<sheetView tabSelected="1" workbookViewId="0">"#;
        assert_eq!(
            set_attr(tag, "tabSelected", None),
            r#"<sheetView workbookViewId="0">"#
        );
        assert_eq!(
            set_attr(r#"<sheet name="a"/>"#, "state", Some("hidden")),
            r#"<sheet name="a" state="hidden"/>"#
        );
        assert_eq!(
            set_attr(r#"<sheet name="a&amp;b"/>"#, "name", Some("x\"y")),
            r#"<sheet name="x&quot;y"/>"#
        );
        let xml = r#"<worksheet><sheetViews><sheetView workbookViewId="0"/></sheetViews><sheetData/></worksheet>"#;
        assert!(!tab_selected(xml));
        let on = with_tab(xml, true).unwrap();
        assert!(tab_selected(&on));
        assert_eq!(with_tab(&on, false).unwrap(), xml);
        assert_eq!(with_tab(xml, false), None);
    }
}
