//! 新图的样子：投影上看得清，颜色、字体都跟着主题走，不写死 RGB。照 Office 现在新建图的样子收拾过：柱子宽一点、
//! 只留浅的横向网格线、轴线淡、没有刻度线。改图时新冒出来的绘图元素、坐标轴也用这里的。
use super::data::Data;
use super::{LABEL, Style};
use crate::chart::combo::Target;
use crate::chart::model;
use crate::chart::rework::{Plain, bad};
use crate::chart::style::{self, Ap, accent, drawing_prefix, sp, with_points};
use crate::pkg::A_NS;
use crate::xml::patch::{El, Patches, parse};

/// `c:chartSpace` 里子元素的先后。
const SPACE_ORDER: &[&str] = &[
    "date1904",
    "lang",
    "roundedCorners",
    "AlternateContent",
    "style",
    "clrMapOvr",
    "pivotSource",
    "protection",
    "chart",
    "spPr",
    "txPr",
    "externalData",
    "printSettings",
    "userShapes",
    "extLst",
];

/// 淡的线：`tx1` 的中间灰再透一点。只调深浅的话，深色底的主题（`tx1` 是白）上会是纯白的线；带上透明度两边都淡。
fn faint(ap: &str, alpha: u32) -> String {
    format!(
        "<{ap}ln w=\"9525\" cap=\"flat\"><{ap}solidFill><{ap}schemeClr val=\"tx1\"><{ap}lumMod val=\"50000\"/><{ap}lumOff val=\"50000\"/><{ap}alpha val=\"{alpha}\"/></{ap}schemeClr></{ap}solidFill><{ap}round/></{ap}ln>"
    )
}

/// 一张刚按 `build` 写出来的图：补上绘图元素、坐标轴、系列颜色和整张图的字。
pub(super) fn new_chart(xml: &str, style: &Style, data: &Data) -> Plain<String> {
    let xml = plots(xml, &|_| true)?;
    let xml = axes(
        &xml,
        &[],
        data.vals.iter().flatten().flatten().any(|v| *v < 0.0),
    )?;
    let xml = series(&xml)?;
    let root = parse(&xml).ok_or_else(|| bad(LABEL))?;
    let (cp, (ap, declare)) = (root.prefix().to_string(), drawing_prefix(&root));
    let mut p = Patches::default();
    let none = format!("<{ap}noFill/><{ap}ln><{ap}noFill/></{ap}ln>");
    let ns = if declare {
        format!(" xmlns:{}=\"{A_NS}\"", ap.trim_end_matches(':'))
    } else {
        String::new()
    };
    let at = root.place("spPr", SPACE_ORDER);
    p.put(
        at,
        at,
        format!(
            "{}<{cp}txPr{ns}><{ap}bodyPr/><{ap}lstStyle/><{ap}p><{ap}pPr><{ap}defRPr sz=\"{}\"><{ap}solidFill><{ap}schemeClr val=\"tx1\"/></{ap}solidFill><{ap}latin typeface=\"+mn-lt\"/><{ap}ea typeface=\"+mn-ea\"/><{ap}cs typeface=\"+mn-cs\"/></{ap}defRPr></{ap}pPr><{ap}endParaRPr lang=\"zh-CN\"/></{ap}p></{cp}txPr>",
            sp(&cp, &ap, declare, &none),
            style.size
        ),
    );
    p.apply(&xml).ok_or_else(|| bad(LABEL))
}

/// 柱、条的间距：一组柱子之间留 70%，同组的挨着再叠一点点。`wanted` 挑哪些绘图元素要改。
pub(super) fn plots(xml: &str, wanted: &dyn Fn(&model::PlotMeta) -> bool) -> Plain<String> {
    let root = parse(xml).ok_or_else(|| bad(LABEL))?;
    let cp = root.prefix().to_string();
    let chart = root.child("chart").ok_or_else(|| bad(LABEL))?;
    let all = model::plots(chart);
    let mut p = Patches::default();
    for (el, m) in all.iter().zip(model::metas(chart, &all)) {
        if !matches!(m.kind.as_str(), "column" | "bar") || !wanted(&m) {
            continue;
        }
        if let Some(g) = el.child("gapWidth") {
            let overlap = if !m.stacked() && el.kids("ser").count() > 1 {
                format!("<{cp}overlap val=\"-5\"/>")
            } else {
                String::new()
            };
            p.put(
                g.start,
                g.end,
                format!("<{cp}gapWidth val=\"70\"/>{overlap}"),
            );
        }
    }
    p.apply(xml).ok_or_else(|| bad(LABEL))
}

/// 坐标轴（轴号在 `skip` 里的不碰）：分类轴一根淡线，数值轴只留浅网格线，都不画刻度线。`negative` 时分类轴的字
/// 放到最下面（左边），不压着往下长的柱子。改图时新冒出来的次数值轴照主数值轴的字来。
pub(super) fn axes(xml: &str, skip: &[u32], negative: bool) -> Plain<String> {
    let root = parse(xml).ok_or_else(|| bad(LABEL))?;
    let (cp, (ap, declare)) = (root.prefix().to_string(), drawing_prefix(&root));
    let area = root
        .path(&["chart", "plotArea"])
        .ok_or_else(|| bad(LABEL))?;
    let scatter = area.child("scatterChart").is_some();
    let id_of = |a: &El| -> Option<u32> { a.child("axId")?.attr("val")?.trim().parse().ok() };
    // 原来的轴自己写了字的大小、颜色：新的照样。
    let font = area
        .children
        .iter()
        .filter(|a| a.local() == "valAx" && id_of(a).is_some_and(|i| skip.contains(&i)))
        .find_map(|a| a.child("txPr"))
        .map_or(String::new(), |t| t.raw(xml).to_string());
    let mut p = Patches::default();
    for a in area.children.iter().filter(|a| a.local().ends_with("Ax")) {
        if id_of(a).is_some_and(|i| skip.contains(&i)) {
            continue;
        }
        // 散点图两根都是数值轴：横着的那根当分类轴画。
        let flat = scatter && a.child("axPos").and_then(|x| x.attr("val")) == Some("b");
        let line = if a.local() == "catAx" || flat {
            faint(&ap, 60_000)
        } else {
            format!("<{ap}ln><{ap}noFill/></{ap}ln>")
        };
        if let Some(g) = a.child("majorGridlines") {
            p.put(
                g.start,
                g.end,
                format!(
                    "<{cp}majorGridlines>{}</{cp}majorGridlines>",
                    sp(&cp, &ap, declare, &faint(&ap, 30_000))
                ),
            );
        }
        if let Some(t) = a.child("majorTickMark") {
            p.put(t.start, t.end, format!("<{cp}majorTickMark val=\"none\"/>"));
        }
        if let Some(t) = a.child("tickLblPos") {
            let pos = if negative && (a.local() == "catAx" || scatter) {
                "low"
            } else {
                "nextTo"
            };
            p.put(
                t.start,
                t.end,
                format!(
                    "<{cp}tickLblPos val=\"{pos}\"/>{}{font}",
                    sp(&cp, &ap, declare, &line)
                ),
            );
        }
    }
    p.apply(xml).ok_or_else(|| bad(LABEL))
}

/// 每个系列写明颜色：不写的话 PowerPoint 按位置给，换了先后颜色就跟着跑。折线里左右都缺值的孤点加标记，不然画不出来。
fn series(xml: &str) -> Plain<String> {
    let root = parse(xml).ok_or_else(|| bad(LABEL))?;
    let (cp, (ap, declare)) = (root.prefix().to_string(), drawing_prefix(&root));
    let a = Ap { ap: &ap, declare };
    let chart = root.child("chart").ok_or_else(|| bad(LABEL))?;
    let all = model::plots(chart);
    let metas = model::metas(chart, &all);
    let mut p = Patches::default();
    for (k, (plot, ser)) in model::ordered(&all).into_iter().enumerate() {
        let kind = metas[plot].kind.as_str();
        let mut x = ser.raw(xml).to_string();
        match kind {
            "pie" => x = with_points(&x, ser, &cp, &a)?,
            "line" if alone(ser) => {
                x = x.replacen(
                    &format!("<{cp}symbol val=\"none\"/>"),
                    &format!("<{cp}symbol val=\"circle\"/><{cp}size val=\"7\"/>"),
                    1,
                );
                x = style::with_color(&x, ser, &cp, &a, kind, &accent(k))?;
            }
            _ => {
                x = x.replacen(
                    &format!("<{cp}size val=\"5\"/>"),
                    &format!("<{cp}size val=\"7\"/>"),
                    1,
                );
                x = style::with_color(&x, ser, &cp, &a, kind, &accent(k))?;
            }
        }
        p.put(ser.start, ser.end, x);
    }
    p.apply(xml).ok_or_else(|| bad(LABEL))
}

/// 有没有左右两边都缺值的点（折线靠两点连线，孤点没有线可画）。
fn alone(ser: &El) -> bool {
    let cache = ser.path(&["val", "numRef", "numCache"]);
    let have: Vec<u32> = cache
        .iter()
        .flat_map(|c| c.kids("pt"))
        .filter_map(|p| p.attr("idx")?.parse().ok())
        .collect();
    have.iter()
        .any(|i| !have.contains(&(i + 1)) && (*i == 0 || !have.contains(&(i - 1))))
}

/// 画出来可能和想的不一样的，提醒一句。
pub(super) fn notes(targets: &[Target], data: &Data, notes: &mut Vec<String>) {
    let has = |k: &str| targets.iter().any(|t| t.0 == k);
    if data.points() == 1 && has("area") {
        notes.push("只有一个分类，面积图画不出面：换成 column".into());
    }
    if targets.iter().filter(|t| t.0 == "area").count() > 1 {
        notes.push("面积图里后面的系列会盖住前面的：大的写前面，或者换成 line".into());
    }
    if has("bar") && data.points() > 1 {
        notes.push(
            "条形图的第一个分类在最下面（PowerPoint 的规矩）；要它在最上面，把数据倒过来写".into(),
        );
    }
    if has("pie") && data.vals.iter().flatten().flatten().any(|v| *v < 0.0) {
        notes.push("饼图里有负数，PowerPoint 按绝对值画".into());
    }
}
