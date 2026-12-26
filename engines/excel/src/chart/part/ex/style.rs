//! 图表样式、配色两个部件：缺一个，PowerPoint 就打不开整份文稿。31 个条目的名字和先后是固定的，样子照 Office 自己写的。

const NS: &str = r#"xmlns:cs="http://schemas.microsoft.com/office/drawing/2012/chartStyle" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;

/// 主题的文字色调浅：(`lumMod`, `lumOff`)。
type Tint = (u32, u32);
const SOFT: Tint = (65000, 35000);
const PALE: Tint = (15000, 85000);

fn text(tint: Option<Tint>) -> String {
    match tint {
        None => r#"<a:schemeClr val="tx1"/>"#.into(),
        Some((m, o)) => format!(
            r#"<a:schemeClr val="tx1"><a:lumMod val="{m}"/><a:lumOff val="{o}"/></a:schemeClr>"#
        ),
    }
}

fn line(w: u32, color: &str) -> String {
    format!(
        r#"<a:ln w="{w}" cap="flat" cmpd="sng" algn="ctr"><a:solidFill>{color}</a:solidFill><a:round/></a:ln>"#
    )
}

fn entry(name: &str) -> String {
    const PH: &str = r#"<a:schemeClr val="phClr"/>"#;
    let auto = r#"<cs:styleClr val="auto"/>"#;
    // (线用系列色, 填充用系列色, 字的深浅, 形状, 字号)
    let (own_line, own_fill, font, shape, size) = match name {
        "axisTitle" | "dataLabel" | "legend" | "trendlineLabel" | "valueAxis" => {
            (false, false, Some(SOFT), String::new(), 900)
        }
        "categoryAxis" | "seriesAxis" | "dataTable" => {
            (false, false, Some(SOFT), line(9525, &text(Some(PALE))), 900)
        }
        "title" => (false, false, Some(SOFT), String::new(), 1400),
        "chartArea" => (
            false,
            false,
            None,
            format!(
                r#"<a:solidFill><a:schemeClr val="bg1"/></a:solidFill>{}"#,
                line(9525, &text(Some(PALE)))
            ),
            1000,
        ),
        "dataLabelCallout" => (
            false,
            false,
            Some(SOFT),
            format!(
                r#"<a:solidFill><a:schemeClr val="bg1"/></a:solidFill>{}"#,
                line(9525, &text(Some((25000, 75000))))
            ),
            900,
        ),
        "dataPoint" | "dataPoint3D" | "dataPointMarker" => (
            false,
            true,
            None,
            format!("<a:solidFill>{PH}</a:solidFill>"),
            0,
        ),
        "dataPointLine" | "dataPointWireframe" => (true, false, None, line(28575, PH), 0),
        "trendline" => (true, false, None, line(19050, PH), 0),
        "downBar" => (
            false,
            false,
            None,
            format!("<a:solidFill>{}</a:solidFill>", text(Some(SOFT))),
            0,
        ),
        "upBar" => (
            false,
            false,
            None,
            format!(
                r#"<a:solidFill><a:schemeClr val="bg1"/></a:solidFill>{}"#,
                line(9525, &text(Some(PALE)))
            ),
            0,
        ),
        "gridlineMajor" | "gridlineMinor" | "seriesLine" => {
            (false, false, None, line(9525, &text(Some(PALE))), 0)
        }
        "dropLine" | "leaderLine" => (
            false,
            false,
            None,
            line(9525, &text(Some((35000, 65000)))),
            0,
        ),
        "errorBar" => (false, false, None, line(9525, &text(Some(SOFT))), 0),
        "hiLoLine" => (
            false,
            false,
            None,
            line(9525, &text(Some((75000, 25000)))),
            0,
        ),
        _ => (false, false, None, String::new(), 0),
    };
    let reference = |tag: &str, own: bool| {
        if own {
            format!(r#"<cs:{tag} idx="0">{auto}</cs:{tag}>"#)
        } else {
            format!(r#"<cs:{tag} idx="0"/>"#)
        }
    };
    let mods = if matches!(name, "chartArea" | "plotArea" | "plotArea3D") {
        r#" mods="allowNoFillOverride allowNoLineOverride""#
    } else {
        ""
    };
    let shape = if shape.is_empty() {
        shape
    } else {
        format!("<cs:spPr>{shape}</cs:spPr>")
    };
    let size = if size == 0 {
        String::new()
    } else {
        format!(
            r#"<cs:defRPr sz="{size}"><a:solidFill>{}</a:solidFill></cs:defRPr>"#,
            text(font)
        )
    };
    format!(
        r#"<cs:{name}{mods}>{}{}<cs:effectRef idx="0"/><cs:fontRef idx="minor">{}</cs:fontRef>{shape}{size}</cs:{name}>"#,
        reference("lnRef", own_line),
        reference("fillRef", own_fill),
        text(font),
    )
}

/// 新式图表的样式、配色部件（`style`、`colors` 两份 XML）。
pub fn extended_style() -> (String, String) {
    const ENTRIES: &str = "axisTitle categoryAxis chartArea dataLabel dataLabelCallout dataPoint dataPoint3D dataPointLine dataPointMarker dataPointMarkerLayout dataPointWireframe dataTable downBar dropLine errorBar floor gridlineMajor gridlineMinor hiLoLine leaderLine legend plotArea plotArea3D seriesAxis seriesLine title trendline trendlineLabel upBar valueAxis wall";
    let entries: String = ENTRIES
        .split(' ')
        .map(|name| match name {
            "dataPointMarkerLayout" => {
                r#"<cs:dataPointMarkerLayout symbol="circle" size="5"/>"#.into()
            }
            _ => entry(name),
        })
        .collect();
    let colors: String = (1..=6)
        .map(|i| format!(r#"<a:schemeClr val="accent{i}"/>"#))
        .collect();
    // 超过六个系列时换深浅。
    let shades: String = [
        (60000, 0),
        (80000, 20000),
        (80000, 0),
        (60000, 40000),
        (50000, 0),
        (70000, 30000),
        (70000, 0),
        (50000, 50000),
    ]
    .iter()
    .map(|(m, o)| {
        let off = if *o == 0 {
            String::new()
        } else {
            format!(r#"<a:lumOff val="{o}"/>"#)
        };
        format!(r#"<cs:variation><a:lumMod val="{m}"/>{off}</cs:variation>"#)
    })
    .collect();
    const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
    (
        format!(r#"{HEAD}<cs:chartStyle {NS} id="395">{entries}</cs:chartStyle>"#),
        format!(
            r#"{HEAD}<cs:colorStyle {NS} meth="cycle" id="10">{colors}<cs:variation/>{shades}</cs:colorStyle>"#
        ),
    )
}
