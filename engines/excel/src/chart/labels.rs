//! 数据标签：只改写了的字段，没写的（显示什么、位置、字体、底色、逐点的设置）照旧。
use super::part::LabelLook;
use super::rework::LABEL;
use crate::chart::build::ser_order;
use crate::chart::model::{self, kind_label};
use crate::chart::rework::{Plain, bad};
use crate::chart::style::{self, Lab};
use crate::xml::esc_attr;
use crate::xml::patch::{El, Patches, chart_fragment, parse};

/// 校验过的写法；`None` 是没写。
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Want {
    show: Option<Vec<String>>,
    /// 空的是默认的位置。
    pos: Option<String>,
    /// 空的是跟着数据。
    fmt: Option<String>,
}

const SHOWS: [(&str, &str); 4] = [
    ("value", "showVal"),
    ("category", "showCatName"),
    ("series_name", "showSerName"),
    ("percent", "showPercent"),
];

/// `c:dLbls`、`c:dLbl` 里子元素的先后（两个合在一起写，各有各的几样）。
const ORDER: &[&str] = &[
    "idx",
    "dLbl",
    "delete",
    "layout",
    "tx",
    "numFmt",
    "spPr",
    "txPr",
    "dLblPos",
    "showLegendKey",
    "showVal",
    "showCatName",
    "showSerName",
    "showPercent",
    "showBubbleSize",
    "separator",
    "showLeaderLines",
    "leaderLines",
    "extLst",
];

impl Want {
    pub(super) fn of(l: &LabelLook) -> Result<Want, String> {
        let show = match &l.show {
            None => None,
            Some(all) => {
                let mut out: Vec<String> = vec![];
                for s in all.iter().map(|s| s.trim()) {
                    if !SHOWS.iter().any(|(n, _)| *n == s) {
                        return Err(format!(
                            "show 只能是 value、category、series_name、percent（写的是「{s}」）"
                        ));
                    }
                    if !out.iter().any(|x| x == s) {
                        out.push(s.to_string());
                    }
                }
                Some(out)
            }
        };
        let pos = l.position.as_ref().map(|p| p.trim().to_string());
        if let Some(p) = pos.as_deref().filter(|p| !p.is_empty())
            && style::position_code(p).is_none()
        {
            return Err(format!("position 没有「{p}」这种"));
        }
        if let Some(f) = &l.number_format {
            crate::xml::text_ok(f).map_err(|why| format!("数字格式{why}"))?;
        }
        Ok(Want {
            show,
            pos,
            fmt: l.number_format.as_ref().map(|f| f.trim().to_string()),
        })
    }

    /// 叠上个别系列写了的字段。
    pub(super) fn with(&self, own: &Want) -> Want {
        Want {
            show: own.show.clone().or(self.show.clone()),
            pos: own.pos.clone().or(self.pos.clone()),
            fmt: own.fmt.clone().or(self.fmt.clone()),
        }
    }

    /// 这种图能这样写吗。
    pub(super) fn fits(&self, kind: &str, stacked: bool) -> Result<(), String> {
        if kind != "pie" && self.shows("percent") {
            return Err("只有饼图的标签能显示 percent".into());
        }
        let Some(p) = self.pos.as_deref().filter(|p| !p.is_empty()) else {
            return Ok(());
        };
        let ok = style::label_positions(kind, stacked);
        if ok.contains(&p) {
            return Ok(());
        }
        let name = if stacked && matches!(kind, "column" | "bar") {
            format!("堆积{}", kind_label(kind))
        } else {
            kind_label(kind)
        };
        Err(if ok.is_empty() {
            format!("{name}的标签不能设位置")
        } else {
            format!("{name}的标签位置只能是 {}（写的是「{p}」）", ok.join("、"))
        })
    }

    fn shows(&self, what: &str) -> bool {
        self.show
            .as_ref()
            .is_some_and(|s| s.iter().any(|x| x == what))
    }
}

fn on(e: &El, local: &str) -> bool {
    e.child(local)
        .is_some_and(|x| !matches!(x.attr("val"), Some("0" | "false")))
}

/// 这一段（整个系列的，或一个点的）显示着什么没有。
fn visible(e: &El) -> bool {
    !on(e, "delete") && (e.child("tx").is_some() || SHOWS.iter().any(|(_, x)| on(e, x)))
}

/// 换掉（`Some`）或去掉（`None`）几个直属子元素，照 [`ORDER`] 放；别的原样。
fn with_kids(xml: &str, el: &El, set: &[(&str, Option<String>)]) -> String {
    let rank = |l: &str| ORDER.iter().position(|o| *o == l);
    let mut kids: Vec<(usize, String)> = vec![];
    let mut last = 0;
    for c in &el.children {
        // 认不出的跟在它前面那个后面。
        last = rank(c.local()).unwrap_or(last);
        if !set.iter().any(|(l, _)| *l == c.local()) {
            kids.push((last, c.raw(xml).to_string()));
        }
    }
    for (l, new) in set {
        if let (Some(r), Some(x)) = (rank(l), new) {
            kids.push((r, x.clone()));
        }
    }
    kids.sort_by_key(|(r, _)| *r);
    let open = if el.empty {
        format!("{}>", el.tag(xml).trim_end_matches("/>").trim_end())
    } else {
        el.tag(xml).to_string()
    };
    let body: String = kids.into_iter().map(|(_, x)| x).collect();
    format!("{open}{body}</{}>", el.name)
}

fn num_fmt(cp: &str, f: &str) -> String {
    if f.is_empty() {
        format!("<{cp}numFmt formatCode=\"General\" sourceLinked=\"1\"/>")
    } else {
        format!(
            "<{cp}numFmt formatCode=\"{}\" sourceLinked=\"0\"/>",
            esc_attr(f)
        )
    }
}

/// 一段标签照 `want` 改。
fn changed(xml: &str, el: &El, cp: &str, want: &Want) -> String {
    let mut set: Vec<(&str, Option<String>)> = vec![];
    if let Some(f) = &want.fmt {
        set.push(("numFmt", Some(num_fmt(cp, f))));
    }
    if let Some(p) = &want.pos {
        set.push((
            "dLblPos",
            style::position_code(p).map(|c| format!("<{cp}dLblPos val=\"{c}\"/>")),
        ));
    }
    if let Some(show) = &want.show {
        // 每个开关都写明：少写的 PowerPoint 当成显示。
        for (name, local) in SHOWS {
            set.push((
                local,
                Some(format!(
                    "<{cp}{local} val=\"{}\"/>",
                    u8::from(show.iter().any(|s| s == name))
                )),
            ));
        }
        for local in ["showLegendKey", "showBubbleSize"] {
            if el.child(local).is_none() {
                set.push((local, Some(format!("<{cp}{local} val=\"0\"/>"))));
            }
        }
        if show.len() > 1 && el.child("separator").is_none() {
            set.push((
                "separator",
                Some(format!("<{cp}separator>, </{cp}separator>")),
            ));
        }
    }
    with_kids(xml, el, &set)
}

/// 改好的系列，和要不要说一声：没写 `show` 时照值显示了、丢了逐点的设置。
struct Labelled {
    ser: String,
    assumed: bool,
    points_gone: bool,
}

fn one(
    ser: &str,
    scope: &El,
    cp: &str,
    kind: &str,
    whole: Option<&str>,
    want: &Want,
) -> Plain<Labelled> {
    let root = chart_fragment(ser, scope).ok_or_else(|| bad(LABEL))?;
    let own = root.child("dLbls");
    let mut p = Patches::default();
    let mut out = Labelled {
        ser: String::new(),
        assumed: false,
        points_gone: false,
    };
    let mut put = |new: String| match own {
        Some(d) => p.put(d.start, d.end, new),
        None => {
            let at = root.place("dLbls", ser_order(kind));
            p.put(at, at, new);
        }
    };
    let off = want.show.as_ref().is_some_and(Vec::is_empty);
    if off {
        out.points_gone = own.is_some_and(|d| d.kids("dLbl").any(visible));
        if own.is_some() || whole.is_some() {
            let none = Lab {
                show: vec![],
                pos: None,
                fmt: None,
            };
            put(style::labels_xml(cp, kind, &none));
        }
    } else {
        // 系列自己没写的，画面上照绘图元素那一份。
        let base: Option<&str> = own.map(|d| d.raw(ser)).or(whole);
        let block = base.and_then(|text| chart_fragment(text, &root));
        let shown = block
            .as_ref()
            .is_some_and(|b| visible(b) || b.kids("dLbl").any(visible));
        match (base, block) {
            (Some(text), Some(b)) if shown || (want.show.is_some() && !on(&b, "delete")) => {
                // 先改一个个点的：保留自定义文字，藏掉的不碰。
                let mut inner = Patches::default();
                for d in b.kids("dLbl") {
                    if on(d, "delete") || (d.child("tx").is_some() && want.show.is_some()) {
                        continue;
                    }
                    inner.put(d.start, d.end, changed(text, d, cp, want));
                }
                let text = inner.apply(text).ok_or_else(|| bad(LABEL))?;
                let b = chart_fragment(&text, &root).ok_or_else(|| bad(LABEL))?;
                // 没指定 show 时，只改所写的格式、位置，系列原来的显示开关照旧。
                put(changed(&text, &b, cp, want));
            }
            _ => {
                out.assumed = want.show.is_none();
                let lab = Lab {
                    show: want.show.clone().unwrap_or_else(|| vec!["value".into()]),
                    pos: want.pos.clone().filter(|p| !p.is_empty()),
                    fmt: want.fmt.clone(),
                };
                put(style::labels_xml(cp, kind, &lab));
            }
        }
    }
    out.ser = p.apply(ser).ok_or_else(|| bad(LABEL))?;
    Ok(out)
}

/// 每个系列的标签。
pub(super) fn labelled(
    xml: &str,
    all: &[(usize, Want)],
    names: &[String],
    notes: &mut Vec<String>,
) -> Plain<String> {
    if all.is_empty() {
        return Ok(xml.to_string());
    }
    let normalized = super::rework::stable_prefixes(xml).ok_or_else(|| bad(LABEL))?;
    let xml = normalized.as_str();
    let root = parse(xml).ok_or_else(|| bad(LABEL))?;
    let cp = root.prefix().to_string();
    let chart = root.child("chart").ok_or_else(|| bad(LABEL))?;
    let plots = model::plots(chart);
    let metas = model::metas(chart, &plots);
    let sers = model::ordered(&plots);
    let mut p = Patches::default();
    let (mut assumed, mut gone) = (false, vec![]);
    for (k, want) in all {
        let (plot, ser) = sers.get(*k).ok_or_else(|| bad(LABEL))?;
        let whole = plots[*plot].child("dLbls").map(|d| d.raw(xml));
        let done = one(ser.raw(xml), ser, &cp, &metas[*plot].kind, whole, want)?;
        assumed |= done.assumed;
        if done.points_gone {
            gone.push(format!("「{}」", names[*k]));
        }
        p.put(ser.start, ser.end, done.ser);
    }
    if assumed {
        notes.push("标签没写 show，又没有原来的，照显示值（value）加上了".into());
    }
    if !gone.is_empty() {
        notes.push(format!("系列{}单个点的标签设置去掉了", gone.join("、")));
    }
    p.apply(xml).ok_or_else(|| bad(LABEL))
}

/// 写在绘图元素上的标签（管着它下面没自己写标签的系列）搬进各个系列，画面一样。换图型会重建绘图元素，不先搬，
/// 标签就丢了。
pub(super) fn sunk(xml: &str, points_only: bool) -> Plain<String> {
    let root = parse(xml).ok_or_else(|| bad(LABEL))?;
    let chart = root.child("chart").ok_or_else(|| bad(LABEL))?;
    let plots = model::plots(chart);
    let metas = model::metas(chart, &plots);
    let mut p = Patches::default();
    for (plot, meta) in plots.iter().zip(&metas) {
        let Some(d) = plot.child("dLbls") else {
            continue;
        };
        if points_only && d.child("dLbl").is_none() {
            continue;
        }
        for ser in plot
            .kids("ser")
            .chain(model::hidden_of(plot))
            .filter(|s| s.child("dLbls").is_none())
        {
            let at = ser.place("dLbls", ser_order(&meta.kind));
            p.put(at, at, d.raw(xml));
        }
        if points_only {
            // 换数据时绘图元素的通用标签样式仍留在原处；逐点标签各自跟系列的分类走。
            for point in d.kids("dLbl") {
                p.put(point.start, point.end, "");
            }
        } else {
            p.put(d.start, d.end, "");
        }
    }
    p.apply(xml).ok_or_else(|| bad(LABEL))
}

/// 从饼图换走的系列：百分比别的图显示不了，改成显示值（数字格式跟着数据，`0%` 套在值上会大一百倍）；引导线是
/// 饼图的。交回有没有改成值。
pub(super) fn from_pie(ser: &str, scope: &El) -> Plain<(String, bool)> {
    let root = chart_fragment(ser, scope).ok_or_else(|| bad(LABEL))?;
    let Some(d) = root.child("dLbls") else {
        return Ok((ser.to_string(), false));
    };
    let cp = d.prefix().to_string();
    let mut turned = false;
    let mut fix = |text: &str, e: &El| {
        let mut set: Vec<(&str, Option<String>)> =
            vec![("showLeaderLines", None), ("leaderLines", None)];
        if on(e, "showPercent") {
            set.push(("showPercent", Some(format!("<{cp}showPercent val=\"0\"/>"))));
            if !on(e, "showVal") {
                if !on(e, "showCatName") && !on(e, "showSerName") {
                    turned = true;
                    set.push(("showVal", Some(format!("<{cp}showVal val=\"1\"/>"))));
                }
                set.push(("numFmt", Some(num_fmt(&cp, ""))));
            }
        }
        with_kids(text, e, &set)
    };
    let text = d.raw(ser);
    let block = chart_fragment(text, &root).ok_or_else(|| bad(LABEL))?;
    let mut p = Patches::default();
    for one in block.kids("dLbl").filter(|x| !on(x, "delete")) {
        p.put(one.start, one.end, fix(text, one));
    }
    let text = p.apply(text).ok_or_else(|| bad(LABEL))?;
    let block = chart_fragment(&text, &root).ok_or_else(|| bad(LABEL))?;
    let new = if on(&block, "delete") {
        text.clone()
    } else {
        fix(&text, &block)
    };
    let mut p = Patches::default();
    p.put(d.start, d.end, new);
    Ok((p.apply(ser).ok_or_else(|| bad(LABEL))?, turned))
}

/// 把标签里逐点的设置按 `to(旧的第几个点) → 新的第几个点` 搬家，没去处的去掉。交回新 XML 和去掉了哪几个点的。
pub(super) fn moved_points(
    ser: &str,
    scope: &El,
    to: &dyn Fn(u32) -> Option<u32>,
) -> Plain<(String, Vec<u32>)> {
    let root = chart_fragment(ser, scope).ok_or_else(|| bad(LABEL))?;
    let Some(d) = root.child("dLbls") else {
        return Ok((ser.to_string(), vec![]));
    };
    let mut kept: Vec<(u32, String)> = vec![];
    let mut gone = vec![];
    let mut p = Patches::default();
    for one in d.kids("dLbl") {
        p.put(one.start, one.end, "");
        let Some((i, at)) = one
            .child("idx")
            .and_then(|i| Some((i, i.attr("val")?.trim().parse::<u32>().ok()?)))
        else {
            continue;
        };
        match to(at) {
            Some(new) => {
                let raw = one.raw(ser);
                let (s, e) = (i.start - one.start, i.end - one.start);
                kept.push((
                    new,
                    format!(
                        "{}{}{}",
                        &raw[..s],
                        crate::xml::with_attr(i.raw(ser), "val", Some(&new.to_string())),
                        &raw[e..]
                    ),
                ));
            }
            None => gone.push(at),
        }
    }
    kept.sort_by_key(|(i, _)| *i);
    if let Some(first) = d.kids("dLbl").next() {
        // 换掉第一个的位置上放全部：插在同一处会和上面的「去掉」挨着，次序不乱。
        let all: String = kept.into_iter().map(|(_, x)| x).collect();
        p.put(first.start, first.start, all);
    }
    Ok((p.apply(ser).ok_or_else(|| bad(LABEL))?, gone))
}
