//! 改 ChartEx 的样子：每样一步，重新解析、按位置打补丁，别的字节不动。
use super::super::{Binning, Bound, BoxLook};
use super::read::{axes, axis_names, sers};
use super::{Plan, Tag, num};
use crate::chart::build;
use crate::chart::rework::{LABEL, Plain, Which, bad};
use crate::chart::style::{self, Ap, Paint, insert};
use crate::pkg::A_NS;
use crate::xml::patch::{El, Patches, parse};
use crate::xml::{esc, esc_attr, with_attr};

const SPACE_ORDER: &[&str] = &[
    "chartData",
    "chart",
    "spPr",
    "txPr",
    "clrMapOvr",
    "fmtOvrs",
    "printSettings",
    "extLst",
];
const CHART_ORDER: &[&str] = &["title", "plotArea", "legend", "extLst"];
const LEGEND_ORDER: &[&str] = &["spPr", "txPr", "extLst"];
const AXIS_ORDER: &[&str] = &[
    "catScaling",
    "valScaling",
    "title",
    "units",
    "majorGridlines",
    "minorGridlines",
    "majorTickMarks",
    "minorTickMarks",
    "tickLabels",
    "numFmt",
    "spPr",
    "txPr",
    "extLst",
];
const SERIES_ORDER: &[&str] = &[
    "tx",
    "spPr",
    "valueColors",
    "valueColorPositions",
    "dataPt",
    "dataLabels",
    "dataId",
    "layoutPr",
    "axisId",
    "extLst",
];
const LABELS_ORDER: &[&str] = &[
    "numFmt",
    "spPr",
    "txPr",
    "visibility",
    "separator",
    "dataLabel",
    "dataLabelHidden",
    "extLst",
];
const LAYOUT_ORDER: &[&str] = &[
    "parentLabelLayout",
    "regionLabelLayout",
    "visibility",
    "aggregation",
    "binning",
    "geography",
    "statistics",
    "subtotals",
    "extLst",
];
/// 标题比正文大两磅。
const TITLE_UP: u32 = 200;
const BODY: &str = "spcFirstLastPara=\"1\" vertOverflow=\"ellipsis\" horzOverflow=\"overflow\" wrap=\"square\" lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\" anchor=\"ctr\" anchorCtr=\"1\"";

/// 图放在哪家：PowerPoint 的标题写成富文本、字号写死；Excel 的字号跟着样式部件。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Host {
    pub rich: bool,
    pub size: Option<u32>,
}

impl Host {
    /// 已有的图：连着内嵌工作簿的是 PowerPoint 的；字号照坐标轴、图例写死的。
    pub fn of(xml: &str) -> Plain<Host> {
        let root = parse(xml).ok_or_else(|| bad(LABEL))?;
        let mut holders = axes(&root);
        holders.extend(root.path(&["chart", "legend"]));
        let size = holders.iter().find_map(|h| {
            let mut runs = vec![];
            for l in ["defRPr", "endParaRPr", "rPr"] {
                h.child("txPr")?.all(l, &mut runs);
            }
            runs.iter().find_map(|r| r.attr("sz")?.parse().ok())
        });
        Ok(Host {
            rich: root.path(&["chartData", "externalData"]).is_some(),
            size,
        })
    }
}

/// 解析、排补丁、打上。
fn patched(xml: &str, f: impl FnOnce(&El, &mut Patches) -> Plain<()>) -> Plain<String> {
    let root = parse(xml).ok_or_else(|| bad(LABEL))?;
    let mut p = Patches::default();
    f(&root, &mut p)?;
    p.apply(xml).ok_or_else(|| bad(LABEL))
}

/// 直属元素 `local` 换成 `new`（空串去掉）；没有就照先后插进去。
fn set(p: &mut Patches, el: &El, xml: &str, local: &str, order: &[&str], new: &str) {
    match el.child(local) {
        Some(old) => p.put(old.start, old.end, new),
        None if new.is_empty() => {}
        None => insert(p, el, xml, el.place(local, order), new),
    }
}

/// DrawingML 的前缀，和要写在新元素上的声明。
fn drawing(root: &El) -> (String, String) {
    let (ap, declare) = style::drawing_prefix(root);
    let ns = if declare {
        format!(" xmlns:{}=\"{A_NS}\"", ap.trim_end_matches(':'))
    } else {
        String::new()
    };
    (ap, ns)
}

fn paras(ap: &str, text: &str, ppr: &str, rpr: &str) -> String {
    text.split('\n')
        .map(|line| {
            format!(
                "<{ap}p>{ppr}<{ap}r>{rpr}<{ap}t>{}</{ap}t></{ap}r></{ap}p>",
                esc(line)
            )
        })
        .collect()
}

/// 新标题的 `cx:tx`（和 `cx:txPr`）。
fn new_title(cp: &str, (ap, ns): (&str, &str), text: &str, host: Host) -> String {
    let sz = host
        .size
        .map_or(String::new(), |s| format!(" sz=\"{}\"", s + TITLE_UP));
    let ppr = format!("<{ap}pPr algn=\"ctr\" rtl=\"0\"><{ap}defRPr{sz}/></{ap}pPr>");
    let body = format!(
        "<{ap}bodyPr {BODY}/><{ap}lstStyle/>{}",
        paras(ap, text, &ppr, &format!("<{ap}rPr lang=\"zh-CN\"{sz}/>"))
    );
    if host.rich {
        format!("<{cp}tx><{cp}rich{ns}>{body}</{cp}rich></{cp}tx>")
    } else {
        format!(
            "<{cp}tx><{cp}txData><{cp}v>{}</{cp}v></{cp}txData></{cp}tx><{cp}txPr{ns}>{body}</{cp}txPr>",
            esc(text)
        )
    }
}

/// `holder`（整张图或一根轴）的标题：空的去掉；已有的只换字，字体、位置照旧。
#[allow(clippy::too_many_arguments)]
fn title(
    p: &mut Patches,
    holder: &El,
    xml: &str,
    order: &[&str],
    open: &str,
    ns: (&str, &str),
    text: &str,
    host: Host,
) {
    let cp = holder.prefix();
    let Some(t) = holder.child("title").filter(|_| !text.is_empty()) else {
        let new = if text.is_empty() {
            String::new()
        } else {
            format!(
                "<{cp}title{open}>{}</{cp}title>",
                new_title(cp, ns, text, host)
            )
        };
        return set(p, holder, xml, "title", order, &new);
    };
    if let Some(rich) = t.path(&["tx", "rich"])
        && let Some(tx) = t.child("tx")
    {
        let new = build::title_tx(cp, ns.0, !ns.1.is_empty(), text, Some(rich), xml);
        return p.put(tx.start, tx.end, new);
    }
    let plain = format!(
        "<{cp}tx><{cp}txData><{cp}v>{}</{cp}v></{cp}txData></{cp}tx>",
        esc(text)
    );
    match t.child("tx") {
        Some(tx) => p.put(tx.start, tx.end, plain),
        // 自动标题：位置、字体照旧，只把字写上。
        None if t.children.is_empty() => {
            return insert(p, t, xml, t.inner, &new_title(cp, ns, text, host));
        }
        None => p.put(t.inner, t.inner, plain),
    }
    // Excel 把字在 `txPr` 里又写了一遍，两处要一样。
    let Some(first) = t.path(&["txPr", "p"]) else {
        return;
    };
    let ap = first.prefix();
    let raw = |e: Option<&El>| e.map_or(String::new(), |e| e.raw(xml).to_string());
    let rpr = match (first.path(&["r", "rPr"]), first.child("endParaRPr")) {
        (None, Some(e)) => raw(Some(e)).replace("endParaRPr", "rPr"),
        (r, _) => raw(r),
    };
    let all: Vec<&El> = t.child("txPr").map_or(vec![], |b| b.kids("p").collect());
    p.put(
        first.start,
        all.last().map_or(first.end, |l| l.end),
        paras(ap, text, &raw(first.child("pPr")), &rpr),
    );
}

pub(crate) fn titled(xml: &str, text: &str, host: Host) -> Plain<String> {
    patched(xml, |root, p| {
        let chart = root.child("chart").ok_or_else(|| bad(LABEL))?;
        let (ap, ns) = drawing(root);
        let open = " pos=\"t\" align=\"ctr\" overlay=\"0\"";
        title(p, chart, xml, CHART_ORDER, open, (&ap, &ns), text, host);
        Ok(())
    })
}

fn small_text(cp: &str, ap: &str, ns: &str, size: u32) -> String {
    format!(
        "<{cp}txPr{ns}><{ap}bodyPr {BODY}/><{ap}lstStyle/><{ap}p><{ap}pPr><{ap}defRPr sz=\"{size}\"/></{ap}pPr><{ap}endParaRPr lang=\"zh-CN\" sz=\"{size}\"/></{ap}p></{cp}txPr>"
    )
}

pub(crate) fn legend(xml: &str, code: Option<&str>, host: Host) -> Plain<String> {
    patched(xml, |root, p| {
        let chart = root.child("chart").ok_or_else(|| bad(LABEL))?;
        let cp = chart.prefix();
        match (chart.child("legend"), code) {
            (Some(l), Some(c)) => {
                let tag = l.tag(xml);
                p.put(l.start, l.start + tag.len(), with_attr(tag, "pos", Some(c)));
            }
            (_, None) => set(p, chart, xml, "legend", CHART_ORDER, ""),
            (None, Some(c)) => {
                let (ap, ns) = drawing(root);
                let open = format!("<{cp}legend pos=\"{c}\" align=\"ctr\" overlay=\"0\"");
                let new = match host.size {
                    None => format!("{open}/>"),
                    Some(s) => format!("{open}>{}</{cp}legend>", small_text(cp, &ap, &ns, s)),
                };
                set(p, chart, xml, "legend", CHART_ORDER, &new);
            }
        }
        Ok(())
    })
}

fn axis(
    xml: &str,
    which: Which,
    text: Option<&str>,
    format: Option<&str>,
    host: Host,
) -> Plain<String> {
    let want = match which {
        Which::Category => "category",
        Which::Value => "value",
        Which::Secondary => "secondary",
    };
    let find = |root: &El, xml: &str| {
        axis_names(root, xml)
            .iter()
            .position(|n| *n == Some(want))
            .ok_or_else(|| format!("图里没有 {want} 这根坐标轴"))
    };
    let mut out = xml.to_string();
    if let Some(t) = text {
        out = patched(xml, |root, p| {
            let k = find(root, xml)?;
            let (ap, ns) = drawing(root);
            title(p, axes(root)[k], xml, AXIS_ORDER, "", (&ap, &ns), t, host);
            Ok(())
        })?;
    }
    let Some(f) = format else { return Ok(out) };
    let xml = out.as_str();
    patched(xml, |root, p| {
        let k = find(root, xml)?;
        let a = axes(root)[k];
        set(p, a, xml, "numFmt", AXIS_ORDER, &num_fmt(a.prefix(), f));
        Ok(())
    })
}

/// 空的是跟着数据：不写。
fn num_fmt(cp: &str, f: &str) -> String {
    if f.is_empty() {
        return String::new();
    }
    format!(
        "<{cp}numFmt formatCode=\"{}\" sourceLinked=\"0\"/>",
        esc_attr(f)
    )
}

/// 第 `at` 个系列（`plotAreaRegion` 里的）。
fn on_series(
    xml: &str,
    at: usize,
    f: impl FnOnce(&El, &mut Patches) -> Plain<()>,
) -> Plain<String> {
    patched(xml, |root, p| {
        f(sers(root).get(at).ok_or_else(|| bad(LABEL))?, p)
    })
}

/// 系列改名。`keep` 时引用留着（名字那格由调用方一起改），不然写死。
pub(crate) fn renamed(xml: &str, at: usize, name: &str, keep: bool) -> Plain<String> {
    on_series(xml, at, |s, p| {
        let cp = s.prefix();
        let f = s
            .path(&["tx", "txData", "f"])
            .filter(|_| keep)
            .map_or("", |f| f.raw(xml));
        let new = format!(
            "<{cp}tx><{cp}txData>{f}<{cp}v>{}</{cp}v></{cp}txData></{cp}tx>",
            esc(name)
        );
        set(p, s, xml, "tx", SERIES_ORDER, &new);
        Ok(())
    })
}

fn colored(xml: &str, at: usize, paint: Option<&Paint>) -> Plain<String> {
    let root = parse(xml).ok_or_else(|| bad(LABEL))?;
    let s = *sers(&root).get(at).ok_or_else(|| bad(LABEL))?;
    let (ap, declare) = style::drawing_prefix(&root);
    let a = Ap { ap: &ap, declare };
    let new = match paint {
        Some(c) => style::with_color(s.raw(xml), &root, s.prefix(), &a, "column", c)?,
        None => style::without_color(s.raw(xml), &root, "column")?,
    };
    let mut p = Patches::default();
    p.put(s.start, s.end, new);
    p.apply(xml).ok_or_else(|| bad(LABEL))
}

fn flag(on: bool) -> &'static str {
    if on { "1" } else { "0" }
}

/// `layoutPr` 里的一样换掉。
fn layout(
    xml: &str,
    at: usize,
    local: &str,
    new: impl Fn(&str, Option<&El>) -> String,
) -> Plain<String> {
    on_series(xml, at, |s, p| {
        let cp = s.prefix();
        match s.child("layoutPr") {
            Some(l) => set(p, l, xml, local, LAYOUT_ORDER, &new(cp, l.child(local))),
            None => {
                let x = format!("<{cp}layoutPr>{}</{cp}layoutPr>", new(cp, None));
                set(p, s, xml, "layoutPr", SERIES_ORDER, &x);
            }
        }
        Ok(())
    })
}

/// 开始标签换几个属性，别的（和里面的内容）照旧。
fn attrs(el: &El, xml: &str, set: &[(&str, Option<String>)]) -> String {
    let mut tag = el.tag(xml).to_string();
    for (k, v) in set {
        tag = with_attr(&tag, k, v.as_deref());
    }
    format!("{tag}{}", &xml[el.start + el.tag(xml).len()..el.end])
}

fn boxed(xml: &str, at: usize, b: &BoxLook) -> Plain<String> {
    let mut out = xml.to_string();
    let flags = [
        ("meanLine", b.mean_line, false),
        ("meanMarker", b.mean_marker, true),
        ("nonoutliers", b.inner_points, false),
        ("outliers", b.outliers, true),
    ];
    if flags.iter().any(|f| f.1.is_some()) {
        out = layout(xml, at, "visibility", |cp, old| {
            let set: Vec<(&str, Option<String>)> = flags
                .iter()
                .filter(|(_, v, _)| v.is_some() || old.is_none())
                .map(|(k, v, usual)| (*k, Some(flag(v.unwrap_or(*usual)).to_string())))
                .collect();
            match old {
                Some(e) => attrs(e, xml, &set),
                None => set.iter().fold(format!("<{cp}visibility/>"), |t, (k, v)| {
                    with_attr(&t, k, v.as_deref())
                }),
            }
        })?;
    }
    let Some(q) = b.quartile.as_deref().map(str::trim) else {
        return Ok(out);
    };
    let xml = out.as_str();
    layout(xml, at, "statistics", |cp, old| match old {
        Some(e) => attrs(e, xml, &[("quartileMethod", Some(q.into()))]),
        None => format!("<{cp}statistics quartileMethod=\"{q}\"/>"),
    })
}

fn labelled(xml: &str, at: usize, kind: &str, tag: &Tag) -> Plain<String> {
    if tag.show.as_ref().is_some_and(Vec::is_empty) {
        return on_series(xml, at, |s, p| {
            set(p, s, xml, "dataLabels", SERIES_ORDER, "");
            Ok(())
        });
    }
    let see = |cp: &str, show: &[String]| {
        let has = |n: &str| flag(show.iter().any(|s| s == n));
        format!(
            "<{cp}visibility seriesName=\"{}\" categoryName=\"{}\" value=\"{}\"/>",
            has("series_name"),
            has("category"),
            has("value")
        )
    };
    on_series(xml, at, |s, p| {
        let cp = s.prefix();
        let Some(d) = s.child("dataLabels") else {
            let usual = vec![
                if super::hierarchy(kind) {
                    "category"
                } else {
                    "value"
                }
                .to_string(),
            ];
            let pos = tag
                .pos
                .as_deref()
                .filter(|x| !x.is_empty())
                .map_or(String::new(), |x| format!(" pos=\"{x}\""));
            let new = format!(
                "<{cp}dataLabels{pos}>{}{}</{cp}dataLabels>",
                num_fmt(cp, tag.fmt.as_deref().unwrap_or("")),
                see(cp, tag.show.as_ref().unwrap_or(&usual))
            );
            set(p, s, xml, "dataLabels", SERIES_ORDER, &new);
            return Ok(());
        };
        if let Some(pos) = &tag.pos {
            let t = d.tag(xml);
            let v = Some(pos.as_str()).filter(|v| !v.is_empty());
            p.put(d.start, d.start + t.len(), with_attr(t, "pos", v));
        }
        Ok(())
    })
    .and_then(|x| {
        let Some(f) = &tag.fmt else { return Ok(x) };
        on_series(&x, at, |s, p| {
            if let Some(d) = s.child("dataLabels") {
                set(p, d, &x, "numFmt", LABELS_ORDER, &num_fmt(s.prefix(), f));
            }
            Ok(())
        })
    })
    .and_then(|x| {
        let Some(show) = &tag.show else { return Ok(x) };
        on_series(&x, at, |s, p| {
            if let Some(d) = s.child("dataLabels") {
                let new = see(s.prefix(), show);
                set(p, d, &x, "visibility", LABELS_ORDER, &new);
            }
            Ok(())
        })
    })
}

pub(crate) fn subtotals(xml: &str, at: usize, all: &[u32]) -> Plain<String> {
    layout(xml, at, "subtotals", |cp, _| {
        if all.is_empty() {
            return format!("<{cp}subtotals/>");
        }
        let idx: String = all
            .iter()
            .map(|i| format!("<{cp}idx val=\"{i}\"/>"))
            .collect();
        format!("<{cp}subtotals>{idx}</{cp}subtotals>")
    })
}

fn binned(xml: &str, at: usize, b: &Binning) -> Plain<String> {
    let reset = b.auto == Some(true);
    let end = |x: &Option<Bound>| match x {
        Some(Bound::At(x)) => Some(Some(num(*x))),
        Some(Bound::Word(_)) => Some(Some("auto".into())),
        None => reset.then_some(None),
    };
    let mut set: Vec<(&str, Option<String>)> = vec![];
    if let Some(c) = &b.closed {
        let c = if c.trim() == "left" { "l" } else { "r" };
        set.push(("intervalClosed", Some(c.into())));
    }
    for (k, v) in [
        ("underflow", end(&b.underflow)),
        ("overflow", end(&b.overflow)),
    ] {
        if let Some(v) = v {
            set.push((k, v));
        }
    }
    let out = layout(xml, at, "binning", |cp, old| {
        let tag = match old {
            Some(e) => e.tag(xml).to_string(),
            None => format!("<{cp}binning intervalClosed=\"r\"/>"),
        };
        let tag = set
            .iter()
            .fold(tag, |t, (k, v)| with_attr(&t, k, v.as_deref()));
        let inside = match (b.size, b.count, reset) {
            (Some(x), ..) => format!("<{cp}binSize val=\"{}\"/>", num(x)),
            (_, Some(n), _) => format!("<{cp}binCount val=\"{n}\"/>"),
            (_, _, true) => String::new(),
            _ => old.map_or(String::new(), |e| xml[e.inner..e.inner_end].to_string()),
        };
        let open = tag.trim_end_matches('>').trim_end_matches('/').trim_end();
        if inside.is_empty() {
            format!("{open}/>")
        } else {
            format!("{open}>{inside}</{cp}binning>")
        }
    })?;
    let root = parse(&out).ok_or_else(|| bad(LABEL))?;
    let e = sers(&root)[at]
        .path(&["layoutPr", "binning"])
        .ok_or_else(|| bad(LABEL))?;
    let at = |k: &str| e.attr(k).and_then(|v| v.trim().parse::<f64>().ok());
    if let (Some(low), Some(high)) = (at("underflow"), at("overflow"))
        && low >= high
    {
        return Err("binning 的 overflow 要大于 underflow（没写的照图上原来的）".into());
    }
    Ok(out)
}

/// 照排好的改。`spots` 是每个系列在 `plotAreaRegion` 里第几个；`keep` 是改名时留着引用。
pub(crate) fn applied(
    xml: &str,
    kind: &str,
    spots: &[usize],
    plan: &Plan,
    host: Host,
    keep: bool,
) -> Plain<String> {
    let mut out = xml.to_string();
    if let Some(t) = &plan.title {
        out = titled(&out, t, host)?;
    }
    if let Some(l) = plan.legend {
        out = legend(&out, l, host)?;
    }
    for (which, title, format) in &plan.axes {
        out = axis(&out, *which, title.as_deref(), format.as_deref(), host)?;
    }
    for s in &plan.series {
        let at = spots[s.at];
        if let Some(n) = &s.rename {
            out = renamed(&out, at, n, keep)?;
        }
        if let Some(c) = &s.color {
            out = colored(&out, at, c.as_ref())?;
        }
        if let Some(b) = &s.boxes {
            out = boxed(&out, at, b)?;
        }
    }
    for (k, tag) in &plan.labels {
        out = labelled(&out, spots[*k], kind, tag)?;
    }
    let first = spots.first().copied().unwrap_or(0);
    if let Some(all) = &plan.subtotals {
        out = subtotals(&out, first, all)?;
    }
    if let Some(b) = &plan.binning {
        out = binned(&out, first, b)?;
    }
    Ok(out)
}

/// 新图的字号写死（PowerPoint 里样式部件的字号太小），底子透明，跟着页的背景走。
pub(crate) fn sized(xml: &str, size: u32) -> Plain<String> {
    patched(xml, |root, p| {
        let (ap, ns) = drawing(root);
        let cp = root.prefix();
        let text = small_text(cp, &ap, &ns, size);
        let holders = axes(root)
            .into_iter()
            .map(|a| (a, AXIS_ORDER))
            .chain(
                root.path(&["chart", "legend"])
                    .into_iter()
                    .map(|l| (l, LEGEND_ORDER)),
            )
            .chain(
                sers(root)
                    .into_iter()
                    .filter_map(|s| Some((s.child("dataLabels")?, LABELS_ORDER))),
            );
        for (e, order) in holders {
            if e.child("txPr").is_none() {
                set(p, e, xml, "txPr", order, &text);
            }
        }
        if root.child("spPr").is_none() {
            let sp =
                format!("<{cp}spPr{ns}><{ap}noFill/><{ap}ln><{ap}noFill/></{ap}ln></{cp}spPr>");
            set(p, root, xml, "spPr", SPACE_ORDER, &sp);
        }
        Ok(())
    })
}
