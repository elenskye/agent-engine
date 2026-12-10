//! 样子：图例、坐标轴的标题和数字格式、数据标签、系列颜色。每样一个「给 XML、交回新 XML」的函数（重新解析一遍，
//! 按位置打补丁，认不出的元素照旧）；数据标签的位置合不合类型、颜色和图例的写法也在这里。规则见
//! `docs/decisions.md`「图表」、`docs/design.md` §8.4。
use super::build::{self, ser_order};
use crate::pkg::A_NS;
use crate::xml::esc_attr;
use crate::xml::patch::{El, Patches, parse};

/// 数据标签的位置：(参数里的写法, XML 里的, 中文)。
const POSITIONS: &[(&str, &str, &str)] = &[
    ("center", "ctr", "居中"),
    ("inside_end", "inEnd", "内侧"),
    ("inside_base", "inBase", "靠底部"),
    ("outside_end", "outEnd", "外侧"),
    ("left", "l", "左边"),
    ("right", "r", "右边"),
    ("above", "t", "上方"),
    ("below", "b", "下方"),
    ("best_fit", "bestFit", "最佳位置"),
];

/// 这种图能放数据标签的位置（参数里的写法）。面积图一个都没有。
pub(crate) fn label_positions(kind: &str, stacked: bool) -> &'static [&'static str] {
    match kind {
        "column" | "bar" if stacked => &["center", "inside_end", "inside_base"],
        "column" | "bar" => &["center", "inside_end", "inside_base", "outside_end"],
        "line" | "scatter" => &["center", "left", "right", "above", "below"],
        "pie" => &["center", "inside_end", "outside_end", "best_fit"],
        _ => &[],
    }
}

pub(crate) fn position_code(p: &str) -> Option<&'static str> {
    POSITIONS.iter().find(|x| x.0 == p).map(|x| x.1)
}

fn position_of_code(c: &str) -> Option<&'static str> {
    POSITIONS.iter().find(|x| x.1 == c).map(|x| x.0)
}

pub(crate) fn position_name(p: &str) -> &'static str {
    POSITIONS.iter().find(|x| x.0 == p).map_or("", |x| x.2)
}

/// 颜色：`#RRGGBB`（`#` 可省，大小写都认），交回大写的六位。
pub(crate) fn color(s: &str) -> Result<String, String> {
    let t = s.trim();
    let hex = t.strip_prefix('#').unwrap_or(t);
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(hex.to_ascii_uppercase())
    } else {
        Err(format!("颜色写 #RRGGBB，如 #4472C4（写的是「{t}」）"))
    }
}

/// 图例的位置：`none` 交 `None`。
pub(crate) fn legend_code(s: &str) -> Result<Option<&'static str>, String> {
    Ok(Some(match s.trim() {
        "right" => "r",
        "left" => "l",
        "top" => "t",
        "bottom" => "b",
        "top_right" => "tr",
        "none" => return Ok(None),
        x => {
            return Err(format!(
                "legend 只能是 right、left、top、bottom、top_right、none（写的是「{x}」）"
            ));
        }
    }))
}

pub(crate) fn legend_name(code: Option<&str>) -> &'static str {
    match code {
        Some("r") => "在右边",
        Some("l") => "在左边",
        Some("t") => "在上面",
        Some("b") => "在下面",
        Some("tr") => "在右上角",
        _ => "去掉",
    }
}

/// 解析好的数据标签：显示什么（`value`、`category`、`series_name`、`percent`）、位置（参数里的写法）、
/// 数字格式（`Some("")` 跟着格子）。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Lab {
    pub show: Vec<String>,
    pub pos: Option<String>,
    pub fmt: Option<String>,
}

impl Lab {
    pub fn text(&self) -> String {
        if self.show.is_empty() {
            return "关掉".into();
        }
        let mut parts: Vec<String> = vec![
            self.show
                .iter()
                .map(|s| match s.as_str() {
                    "value" => "值",
                    "category" => "分类名",
                    "series_name" => "系列名",
                    _ => "百分比",
                })
                .collect::<Vec<_>>()
                .join("、"),
        ];
        if let Some(p) = &self.pos {
            parts.push(position_name(p).into());
        }
        match self.fmt.as_deref() {
            Some("") => parts.push("格式跟着格子".into()),
            Some(f) => parts.push(f.into()),
            None => {}
        }
        parts.join("，")
    }
}

/// `c:dLbls` 的整段（6 个 `show*` 全写：少写的 Excel 当成显示）。
pub(crate) fn labels_xml(cp: &str, kind: &str, lab: &Lab) -> String {
    let on = |k: &str| u8::from(lab.show.iter().any(|s| s == k));
    let mut out = format!("<{cp}dLbls>");
    if !lab.show.is_empty() {
        match lab.fmt.as_deref() {
            Some("") => out.push_str(&format!(
                "<{cp}numFmt formatCode=\"General\" sourceLinked=\"1\"/>"
            )),
            Some(f) => out.push_str(&format!(
                "<{cp}numFmt formatCode=\"{}\" sourceLinked=\"0\"/>",
                esc_attr(f)
            )),
            None => {}
        }
        if let Some(code) = lab.pos.as_deref().and_then(position_code) {
            out.push_str(&format!("<{cp}dLblPos val=\"{code}\"/>"));
        }
    }
    out.push_str(&format!(
        "<{cp}showLegendKey val=\"0\"/><{cp}showVal val=\"{}\"/><{cp}showCatName val=\"{}\"/><{cp}showSerName val=\"{}\"/><{cp}showPercent val=\"{}\"/><{cp}showBubbleSize val=\"0\"/>",
        on("value"),
        on("category"),
        on("series_name"),
        on("percent")
    ));
    if lab.show.len() > 1 {
        out.push_str(&format!("<{cp}separator>, </{cp}separator>"));
    }
    if kind == "pie" && !lab.show.is_empty() {
        out.push_str(&format!("<{cp}showLeaderLines val=\"1\"/>"));
    }
    out.push_str(&format!("</{cp}dLbls>"));
    out
}

fn ser_of(ser: &str) -> Result<El, String> {
    parse(ser).ok_or_else(|| "系列的 XML 认不出，不能改".to_string())
}

fn applied(p: Patches, xml: &str) -> Result<String, String> {
    p.apply(xml)
        .ok_or_else(|| "图的 XML 认不出，不能改".to_string())
}

/// 系列换上新的数据标签（整份换掉，单个点的去掉）。交回新 XML 和原来有没有单个点的标签。
pub(crate) fn with_labels(
    ser: &str,
    cp: &str,
    kind: &str,
    lab: &Lab,
) -> Result<(String, bool), String> {
    let root = ser_of(ser)?;
    let mut p = Patches::default();
    let mut points = false;
    let new = labels_xml(cp, kind, lab);
    match root.child("dLbls") {
        Some(d) => {
            points = d.child("dLbl").is_some();
            p.put(d.start, d.end, new);
        }
        None => {
            let at = root.place("dLbls", ser_order(kind));
            p.put(at, at, new);
        }
    }
    Ok((applied(p, ser)?, points))
}

/// 换了类型以后，系列（和单个点）的数据标签位置不合新类型的去掉。交回新 XML 和去掉了没有。
pub(crate) fn strip_position(
    ser: &str,
    kind: &str,
    stacked: bool,
) -> Result<(String, bool), String> {
    let root = ser_of(ser)?;
    let Some(d) = root.child("dLbls") else {
        return Ok((ser.to_string(), false));
    };
    let ok = label_positions(kind, stacked);
    let mut found = vec![];
    d.all("dLblPos", &mut found);
    let mut p = Patches::default();
    for e in found {
        let fine = e
            .attr("val")
            .and_then(position_of_code)
            .is_some_and(|x| ok.contains(&x));
        if !fine {
            p.put(e.start, e.end, "");
        }
    }
    if p.is_empty() {
        return Ok((ser.to_string(), false));
    }
    Ok((applied(p, ser)?, true))
}

const FILLS: &[&str] = &[
    "noFill",
    "solidFill",
    "gradFill",
    "blipFill",
    "pattFill",
    "grpFill",
];
const SP_ORDER: &[&str] = &[
    "xfrm",
    "custGeom",
    "prstGeom",
    "noFill",
    "solidFill",
    "gradFill",
    "blipFill",
    "pattFill",
    "grpFill",
    "ln",
    "effectLst",
    "effectDag",
    "scene3d",
    "sp3d",
    "extLst",
];
const LN_ORDER: &[&str] = &[
    "noFill",
    "solidFill",
    "gradFill",
    "pattFill",
    "prstDash",
    "custDash",
    "round",
    "bevel",
    "miter",
    "headEnd",
    "tailEnd",
    "extLst",
];
const MARKER_ORDER: &[&str] = &["symbol", "size", "spPr", "extLst"];

/// DrawingML 的前缀和要不要在新元素上声明它。
pub(crate) struct Ap<'a> {
    pub ap: &'a str,
    pub declare: bool,
}

impl Ap<'_> {
    fn ns(&self) -> String {
        if self.declare {
            format!(" xmlns:{}=\"{A_NS}\"", self.ap.trim_end_matches(':'))
        } else {
            String::new()
        }
    }

    fn solid(&self, hex: &str) -> String {
        let ap = self.ap;
        format!(
            "<{ap}solidFill{}><{ap}srgbClr val=\"{hex}\"/></{ap}solidFill>",
            self.ns()
        )
    }

    fn line(&self, hex: &str, w: &str) -> String {
        let ap = self.ap;
        format!(
            "<{ap}ln w=\"{w}\" cap=\"rnd\"{}><{ap}solidFill><{ap}srgbClr val=\"{hex}\"/></{ap}solidFill><{ap}round/></{ap}ln>",
            self.ns()
        )
    }
}

/// 换掉（或加上）元素里的填充。
fn fill(p: &mut Patches, el: &El, xml: &str, solid: &str, order: &[&str]) {
    if el.empty {
        let open = el.tag(xml).trim_end_matches("/>").trim_end();
        p.put(el.start, el.end, format!("{open}>{solid}</{}>", el.name));
        return;
    }
    match el.children.iter().find(|c| FILLS.contains(&c.local())) {
        Some(f) => p.put(f.start, f.end, solid),
        None => {
            let at = el.place("solidFill", order);
            p.put(at, at, solid);
        }
    }
}

/// 元素里加一段（空元素先撑开）。
fn insert(p: &mut Patches, el: &El, xml: &str, at: usize, text: &str) {
    if el.empty {
        let open = el.tag(xml).trim_end_matches("/>").trim_end();
        p.put(el.start, el.end, format!("{open}>{text}</{}>", el.name));
    } else {
        p.put(at, at, text);
    }
}

/// 形状属性里的线换颜色（没有线就加一条 `w` 粗的）。
fn line_color(p: &mut Patches, sp: &El, xml: &str, a: &Ap<'_>, hex: &str, w: &str) {
    match sp.child("ln") {
        Some(ln) => fill(p, ln, xml, &a.solid(hex), LN_ORDER),
        None => {
            let at = sp.place("ln", SP_ORDER);
            insert(p, sp, xml, at, &a.line(hex, w));
        }
    }
}

/// 标记换颜色：填充和边线。没有 `c:spPr` 的加一个。
fn marker_color(p: &mut Patches, m: &El, xml: &str, cp: &str, a: &Ap<'_>, hex: &str) {
    match m.child("spPr") {
        Some(sp) if !sp.empty => {
            fill(p, sp, xml, &a.solid(hex), SP_ORDER);
            line_color(p, sp, xml, a, hex, "9525");
        }
        Some(sp) => p.put(
            sp.start,
            sp.end,
            format!(
                "<{cp}spPr>{}{}</{cp}spPr>",
                a.solid(hex),
                a.line(hex, "9525")
            ),
        ),
        None => {
            let at = m.place("spPr", MARKER_ORDER);
            insert(
                p,
                m,
                xml,
                at,
                &format!(
                    "<{cp}spPr>{}{}</{cp}spPr>",
                    a.solid(hex),
                    a.line(hex, "9525")
                ),
            );
        }
    }
}

/// 系列换颜色：柱、条、面积换填充（线留着）；折线换线，有标记（`symbol` 不是 `none`）的标记也换；散点换标记，
/// 系列的线不是 `noFill` 的线也换。
pub(crate) fn with_color(
    ser: &str,
    cp: &str,
    a: &Ap<'_>,
    kind: &str,
    hex: &str,
) -> Result<String, String> {
    let root = ser_of(ser)?;
    let mut p = Patches::default();
    let order = ser_order(kind);
    let sp = root.child("spPr");
    match kind {
        "line" | "scatter" => {
            let line_hidden = sp
                .and_then(|s| s.child("ln"))
                .is_some_and(|l| l.child("noFill").is_some());
            if kind == "line" || (sp.is_some_and(|s| s.child("ln").is_some()) && !line_hidden) {
                match sp {
                    Some(s) if !s.empty => line_color(&mut p, s, ser, a, hex, "28575"),
                    Some(s) => p.put(
                        s.start,
                        s.end,
                        format!("<{cp}spPr>{}</{cp}spPr>", a.line(hex, "28575")),
                    ),
                    None => {
                        let at = root.place("spPr", order);
                        p.put(
                            at,
                            at,
                            format!("<{cp}spPr>{}</{cp}spPr>", a.line(hex, "28575")),
                        );
                    }
                }
            }
            match root.child("marker") {
                Some(m) => {
                    let none = m
                        .child("symbol")
                        .is_some_and(|s| s.attr("val") == Some("none"));
                    if !none || kind == "scatter" {
                        marker_color(&mut p, m, ser, cp, a, hex);
                    }
                }
                None if kind == "scatter" => {
                    let at = root.place("marker", order);
                    p.put(
                        at,
                        at,
                        format!(
                            "<{cp}marker><{cp}symbol val=\"circle\"/><{cp}size val=\"5\"/><{cp}spPr>{}{}</{cp}spPr></{cp}marker>",
                            a.solid(hex),
                            a.line(hex, "9525")
                        ),
                    );
                }
                None => {}
            }
        }
        _ => match sp {
            Some(s) => fill(&mut p, s, ser, &a.solid(hex), SP_ORDER),
            None => {
                let at = root.place("spPr", order);
                p.put(at, at, format!("<{cp}spPr>{}</{cp}spPr>", a.solid(hex)));
            }
        },
    }
    applied(p, ser)
}

/// `c:chart` 里子元素的先后。
const CHART_ORDER: &[&str] = &[
    "title",
    "autoTitleDeleted",
    "pivotFmts",
    "view3D",
    "floor",
    "sideWall",
    "backWall",
    "plotArea",
    "legend",
    "plotVisOnly",
    "dispBlanksAs",
    "showDLblsOverMax",
    "extLst",
];
const LEGEND_ORDER: &[&str] = &[
    "legendPos",
    "legendEntry",
    "layout",
    "overlay",
    "spPr",
    "txPr",
    "extLst",
];

/// 图例：`None` 去掉；有位置时换 `legendPos`、去掉手动拖的 `c:layout`（底色、字体留着）；没有图例的加一个。
pub(crate) fn with_legend(xml: &str, code: Option<&str>) -> Result<String, String> {
    let bad = || "图的 XML 认不出，不能改".to_string();
    let root = parse(xml).ok_or_else(bad)?;
    let cp = root.prefix().to_string();
    let chart = root.child("chart").ok_or_else(bad)?;
    let mut p = Patches::default();
    let pos = |c: &str| format!("<{cp}legendPos val=\"{c}\"/>");
    match (chart.child("legend"), code) {
        (Some(l), None) => p.put(l.start, l.end, ""),
        (None, None) => return Ok(xml.to_string()),
        (Some(l), Some(c)) if !l.empty => {
            match l.child("legendPos") {
                Some(lp) => p.put(lp.start, lp.end, pos(c)),
                None => {
                    let at = l.place("legendPos", LEGEND_ORDER);
                    p.put(at, at, pos(c));
                }
            }
            if let Some(lay) = l.child("layout") {
                p.put(lay.start, lay.end, "");
            }
        }
        (Some(l), Some(c)) => p.put(
            l.start,
            l.end,
            format!(
                "<{cp}legend>{}<{cp}overlay val=\"0\"/></{cp}legend>",
                pos(c)
            ),
        ),
        (None, Some(c)) => {
            let at = chart.place("legend", CHART_ORDER);
            p.put(
                at,
                at,
                format!(
                    "<{cp}legend>{}<{cp}overlay val=\"0\"/></{cp}legend>",
                    pos(c)
                ),
            );
        }
    }
    applied(p, xml)
}

/// 坐标轴里子元素的先后。
const AX_ORDER: &[&str] = &[
    "axId",
    "scaling",
    "delete",
    "axPos",
    "majorGridlines",
    "minorGridlines",
    "title",
    "numFmt",
    "majorTickMark",
    "minorTickMark",
    "tickLblPos",
    "spPr",
    "txPr",
    "crossAx",
    "crosses",
    "crossesAt",
    "crossBetween",
    "auto",
    "lblAlgn",
    "lblOffset",
    "baseTimeUnit",
    "majorUnit",
    "majorTimeUnit",
    "minorUnit",
    "minorTimeUnit",
    "tickLblSkip",
    "tickMarkSkip",
    "dispUnits",
    "noMultiLvlLbl",
    "extLst",
];

/// 一根坐标轴的标题和数字格式（`axId` 是 `id` 的那根）。标题 `Some("")` 去掉，改已有的只换字（格式留着），
/// 新加的竖着的轴（在左右两边）转 90°；格式 `Some("")` 写 `General` + `sourceLinked="1"`。
pub(crate) fn with_axis(
    xml: &str,
    id: u32,
    title: Option<&str>,
    format: Option<&str>,
) -> Result<String, String> {
    let bad = || "图的 XML 认不出，不能改".to_string();
    let root = parse(xml).ok_or_else(bad)?;
    let cp = root.prefix().to_string();
    let (ap, declare) = match root.prefix_for(A_NS) {
        Some(p) if !p.is_empty() => (p, false),
        _ => ("a:".to_string(), true),
    };
    let area = root.path(&["chart", "plotArea"]).ok_or_else(bad)?;
    let ax = area
        .children
        .iter()
        .filter(|a| a.local().ends_with("Ax"))
        .find(|a| {
            a.child("axId")
                .and_then(|x| x.attr("val"))
                .and_then(|v| v.trim().parse::<u32>().ok())
                == Some(id)
        })
        .ok_or_else(bad)?;
    let mut p = Patches::default();
    if let Some(t) = title {
        let old = ax.child("title");
        if t.is_empty() {
            if let Some(o) = old {
                p.put(o.start, o.end, "");
            }
        } else {
            match old {
                Some(o) if !o.empty => {
                    let tx = build::title_tx(&cp, &ap, declare, t, o.path(&["tx", "rich"]), xml);
                    match o.child("tx") {
                        Some(x) => p.put(x.start, x.end, tx),
                        None => p.put(o.inner, o.inner, tx),
                    }
                }
                _ => {
                    let vertical = ax
                        .child("axPos")
                        .and_then(|x| x.attr("val"))
                        .is_some_and(|v| matches!(v, "l" | "r"));
                    let new = build::titled(&cp, &ap, declare, t, vertical);
                    match old {
                        Some(o) => p.put(o.start, o.end, new),
                        None => {
                            let at = ax.place("title", AX_ORDER);
                            p.put(at, at, new);
                        }
                    }
                }
            }
        }
    }
    if let Some(f) = format {
        let new = if f.is_empty() {
            format!("<{cp}numFmt formatCode=\"General\" sourceLinked=\"1\"/>")
        } else {
            format!(
                "<{cp}numFmt formatCode=\"{}\" sourceLinked=\"0\"/>",
                esc_attr(f)
            )
        };
        match ax.child("numFmt") {
            Some(n) => p.put(n.start, n.end, new),
            None => {
                let at = ax.place("numFmt", AX_ORDER);
                p.put(at, at, new);
            }
        }
    }
    applied(p, xml)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SER: &str = "<c:ser xmlns:c=\"c\" xmlns:a=\"a\"><c:idx val=\"0\"/><c:order val=\"0\"/><c:spPr><a:ln w=\"9\"><a:noFill/></a:ln></c:spPr><c:invertIfNegative val=\"0\"/><c:dLbls><c:dLbl/><c:showVal val=\"1\"/></c:dLbls><c:cat/><c:val/></c:ser>";

    #[test]
    fn labels_replace_the_whole_block_and_write_every_flag() {
        let lab = Lab {
            show: vec!["value".into(), "category".into()],
            pos: Some("outside_end".into()),
            fmt: Some("#,##0".into()),
        };
        let (x, points) = with_labels(SER, "c:", "column", &lab).unwrap();
        assert!(points);
        assert!(x.contains("<c:dLbls><c:numFmt formatCode=\"#,##0\" sourceLinked=\"0\"/><c:dLblPos val=\"outEnd\"/><c:showLegendKey val=\"0\"/><c:showVal val=\"1\"/><c:showCatName val=\"1\"/><c:showSerName val=\"0\"/><c:showPercent val=\"0\"/><c:showBubbleSize val=\"0\"/><c:separator>, </c:separator></c:dLbls><c:cat/>"), "{x}");
        assert_eq!(lab.text(), "值、分类名，外侧，#,##0");
        let (y, gone) = strip_position(&x, "line", false).unwrap();
        assert!(gone && !y.contains("dLblPos"));
    }

    #[test]
    fn colors_go_where_each_kind_draws() {
        let a = Ap {
            ap: "a:",
            declare: false,
        };
        let bar = with_color(SER, "c:", &a, "column", "ED7D31").unwrap();
        assert!(bar.contains("<c:spPr><a:solidFill><a:srgbClr val=\"ED7D31\"/></a:solidFill><a:ln w=\"9\"><a:noFill/></a:ln></c:spPr>"), "{bar}");
        let line = with_color(SER, "c:", &a, "line", "ED7D31").unwrap();
        assert!(
            line.contains(
                "<a:ln w=\"9\"><a:solidFill><a:srgbClr val=\"ED7D31\"/></a:solidFill></a:ln>"
            ),
            "{line}"
        );
        assert_eq!(color("#70ad47").unwrap(), "70AD47");
        assert!(color("red").is_err());
    }
}
