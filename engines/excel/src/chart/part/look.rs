//! 照写的样子排好要改什么（毛病一次列全），再一样一样改进 XML。新建和改已有的走同一条路，规矩只有一份。
use super::labels::{self, Want};
use super::{KINDS, LABEL, Look, dress, unknown_kind};
use crate::chart::combo::{self, Target};
use crate::chart::model::{self, ChartDoc};
use crate::chart::rework::{self, Plain, Styles, Which, bad};
use crate::chart::style::{self, Ap, Font, Paint};
use crate::chart::{MAX_SERIES, build};
use crate::xml::patch::{El, Patches, parse};

/// 标题比正文大两磅。
const TITLE_UP: u32 = 200;

/// 排好的改动。
#[derive(Debug, Default)]
pub(super) struct Plan {
    /// 改完以后每个系列的 (图型, 走不走次坐标轴)。
    pub targets: Vec<Target>,
    /// (第几个系列, 颜色)，`None` 是恢复默认。
    colors: Vec<(usize, Option<Paint>)>,
    /// (第几个系列, 标签)。
    labels: Vec<(usize, Want)>,
    axes: Vec<(Which, Option<String>, Option<String>)>,
    /// `Some(None)` 去掉图例。
    pub legend: Option<Option<&'static str>>,
    pub title: Option<String>,
    pub notes: Vec<String>,
}

/// 系列颜色：主题色名或 `#RRGGBB`；空的是恢复默认。
fn paint(s: &str) -> Result<Option<Paint>, String> {
    let name = match s.trim() {
        "" => return Ok(None),
        "accent1" => "accent1",
        "accent2" => "accent2",
        "accent3" => "accent3",
        "accent4" => "accent4",
        "accent5" => "accent5",
        "accent6" => "accent6",
        "text1" => "tx1",
        "text2" => "tx2",
        "bg1" => "bg1",
        "bg2" => "bg2",
        other => {
            return style::color(other)
                .map(|hex| Some(Paint::Rgb(hex)))
                .map_err(|_| {
                    format!(
                        "颜色写 accent1–accent6、text1、text2、bg1、bg2 或 #RRGGBB（写的是「{other}」）"
                    )
                });
        }
    };
    Ok(Some(Paint::Scheme(name, None)))
}

/// 按名字找系列：名字原样一样的只有一个就是它；重名的、没名字的写 `#几`。
fn pick(names: &[String], want: &str) -> Result<usize, String> {
    let want = want.trim();
    let hits: Vec<usize> = (0..names.len())
        .filter(|&k| !want.is_empty() && names[k].trim() == want)
        .collect();
    if let [one] = hits.as_slice() {
        return Ok(*one);
    }
    if hits.len() > 1 {
        return Err(format!(
            "有 {} 个系列叫「{want}」：改写 {}",
            hits.len(),
            hits.iter()
                .map(|k| format!("#{}", k + 1))
                .collect::<Vec<_>>()
                .join(" 或 ")
        ));
    }
    if let Some(n) = want
        .strip_prefix('#')
        .and_then(|n| n.trim().parse::<usize>().ok())
        && (1..=names.len()).contains(&n)
    {
        return Ok(n - 1);
    }
    let have: Vec<String> = names
        .iter()
        .take(20)
        .enumerate()
        .map(|(k, n)| {
            if n.trim().is_empty() {
                format!("#{}", k + 1)
            } else {
                format!("「{n}」")
            }
        })
        .collect();
    Err(format!("没有叫「{want}」的系列（有：{}）", have.join("、")))
}

/// 换整张图型的限制。
fn retype(doc: &ChartDoc, count: usize, kind: &str) -> Result<(), String> {
    let now: Vec<&str> = doc.plots.iter().map(|p| p.kind.as_str()).collect();
    if !KINDS.contains(&kind) {
        return Err(unknown_kind(kind));
    }
    let was_scatter = now.contains(&"scatter");
    if was_scatter != (kind == "scatter") {
        return Err(if was_scatter {
            "散点图不能换成别的图型（它的分类是 x 值）：要换就整张重做（replace）"
        } else {
            "别的图型不能换成散点图（散点图的分类要是 x 值）：要换就整张重做（replace）"
        }
        .into());
    }
    if kind == "pie" && now != ["pie"] {
        if now.len() > 1 {
            return Err("组合图不能直接换成饼图".into());
        }
        if count != 1 || doc.hidden > 0 {
            return Err(format!(
                "饼图只能有一个系列（这张图有 {} 个）",
                count + doc.hidden
            ));
        }
    }
    Ok(())
}

/// 排好要改的。`names` 是每个系列的名字；`adding` 是新建。
pub(super) fn plan(
    doc: &ChartDoc,
    names: &[String],
    kind: Option<&str>,
    look: &Look,
    adding: bool,
) -> Result<Plan, Vec<String>> {
    let count = names.len();
    let mut bad: Vec<String> = vec![];
    let mut out = Plan::default();
    let kind = kind.map(str::trim);
    if let Some(k) = kind
        && let Err(why) = retype(doc, count, k)
    {
        bad.push(why);
    }
    if look.series.len() > MAX_SERIES as usize || look.labels.len() > MAX_SERIES as usize + 1 {
        return Err(vec!["series、labels 写得太多了".into()]);
    }

    // 系列：点名、图型、次坐标轴、颜色。
    let kinds_ok = bad.is_empty();
    let mut picked: Vec<usize> = vec![];
    let mut moves: Vec<combo::Move<'_>> = vec![];
    let mut moves_ok = true;
    for (n, s) in look.series.iter().enumerate() {
        let at = format!("series 第 {} 条：", n + 1);
        let k = match pick(names, &s.name) {
            Ok(k) => k,
            Err(why) => {
                bad.push(format!("{at}{why}"));
                continue;
            }
        };
        if picked.contains(&k) {
            bad.push(format!("{at}系列「{}」写了两条", s.name.trim()));
            continue;
        }
        picked.push(k);
        let t = s.kind.as_deref().map(str::trim);
        if let Some(t) = t
            && !matches!(t, "column" | "bar" | "line" | "area")
        {
            bad.push(format!(
                "{at}type 只能是 column、bar、line、area（写的是「{t}」）"
            ));
            moves_ok = false;
            continue;
        }
        let alone = matches!(kind.unwrap_or(&doc.kind), "pie" | "scatter");
        moves.push((
            k,
            t,
            // 饼图、散点图本来就没有次坐标轴：写 false 等于没写。
            s.secondary.filter(|on| *on || !alone),
        ));
        if let Some(c) = &s.color {
            match paint(c) {
                Ok(p) => out.colors.push((k, p)),
                Err(why) => bad.push(format!("{at}{why}")),
            }
        }
    }
    out.targets = combo::current(doc);
    if kinds_ok && moves_ok {
        match combo::resolve(doc, count, kind, &moves) {
            Ok(t) => out.targets = t,
            Err(why) => bad.push(why),
        }
    }
    let slots = combo::layout(&doc.plots, &out.targets);
    let stacked = |k: usize| {
        slots
            .iter()
            .find(|s| s.members.contains(&k))
            .is_some_and(combo::Slot::stacked)
    };
    let pie = out.targets.iter().all(|t| t.0 == "pie");
    let scatter = out.targets.iter().all(|t| t.0 == "scatter");
    if pie && !out.colors.is_empty() {
        bad.push("饼图每块一种颜色，不能设系列颜色".into());
    }

    // 标签：整张图的一条铺到每个系列，再叠上个别系列写了的字段；位置按改完以后的图型和堆积逐个对。
    let mut whole: Option<Want> = None;
    let mut own: Vec<Option<Want>> = vec![None; count];
    let mut labels_ok = true;
    for (n, l) in look.labels.iter().enumerate() {
        let at = format!("labels 第 {} 条：", n + 1);
        let want = match Want::of(l) {
            Ok(w) => w,
            Err(why) => {
                bad.push(format!("{at}{why}"));
                labels_ok = false;
                continue;
            }
        };
        let slot = match l.series.as_deref() {
            None => &mut whole,
            Some(name) => match pick(names, name) {
                Ok(k) => &mut own[k],
                Err(why) => {
                    bad.push(format!("{at}{why}"));
                    labels_ok = false;
                    continue;
                }
            },
        };
        if slot.is_some() {
            bad.push(match l.series.as_deref() {
                None => format!("{at}整张图的标签写了两条"),
                Some(s) => format!("{at}系列「{}」的标签写了两条", s.trim()),
            });
            labels_ok = false;
            continue;
        }
        *slot = Some(want);
    }
    if labels_ok {
        for (k, mine) in own.iter().enumerate() {
            let want = match (&whole, mine) {
                (None, None) => continue,
                (Some(w), None) | (None, Some(w)) => w.clone(),
                (Some(w), Some(m)) => w.with(m),
            };
            if let Err(why) = want.fits(&out.targets[k].0, stacked(k)) {
                bad.push(if count > 1 {
                    format!("系列「{}」：{why}", names[k])
                } else {
                    why
                });
                continue;
            }
            out.labels.push((k, want));
        }
    }

    // 坐标轴。
    let mut seen: Vec<Which> = vec![];
    for (n, a) in look.axes.iter().enumerate() {
        let at = format!("axes 第 {} 条：", n + 1);
        let which = match a.axis.trim() {
            "category" => Which::Category,
            "value" => Which::Value,
            "secondary" => Which::Secondary,
            x => {
                bad.push(format!(
                    "{at}axis 只能是 category、value、secondary（写的是「{x}」）"
                ));
                continue;
            }
        };
        if seen.contains(&which) {
            bad.push(format!("{at}{} 写了两条", a.axis.trim()));
            continue;
        }
        seen.push(which);
        if pie {
            bad.push(format!("{at}饼图没有坐标轴"));
            continue;
        }
        if which == Which::Secondary && !out.targets.iter().any(|t| t.1) {
            bad.push(format!("{at}没有系列走次坐标轴，不能设 secondary"));
            continue;
        }
        for (what, text) in [("标题", &a.title), ("数字格式", &a.number_format)] {
            if let Some(Err(why)) = text.as_deref().map(crate::xml::text_ok) {
                bad.push(format!("{at}{what}{why}"));
            }
        }
        if which == Which::Category
            && !scatter
            && adding
            && a.number_format
                .as_deref()
                .is_some_and(|f| !f.trim().is_empty())
        {
            out.notes
                .push("分类都存成字，分类轴的数字格式不起作用".into());
        }
        if a.title.is_some() || a.number_format.is_some() {
            let tidy = |t: &Option<String>| t.as_ref().map(|t| t.trim().to_string());
            out.axes
                .push((which, tidy(&a.title), tidy(&a.number_format)));
        }
    }
    if let Some(l) = &look.legend {
        match style::legend_code(l) {
            Ok(code) => out.legend = Some(code),
            Err(why) => bad.push(why),
        }
    }
    if let Some(t) = &look.title {
        match crate::xml::text_ok(t) {
            Ok(()) => out.title = Some(t.trim().to_string()),
            Err(why) => bad.push(format!("标题{why}")),
        }
    }
    if bad.is_empty() { Ok(out) } else { Err(bad) }
}

/// 整张图的字号（`c:chartSpace` 的 `c:txPr`）；没写是 PowerPoint 的默认 18 磅，这里当 12 磅：新加的标题不该比
/// 页面正文还大。
pub(super) fn title_size(xml: &str) -> u32 {
    parse(xml)
        .and_then(|r| {
            r.path(&["txPr", "p", "pPr", "defRPr"])?
                .attr("sz")?
                .parse()
                .ok()
        })
        .unwrap_or(1200)
}

/// 标题、系列颜色、标签、坐标轴、图例，一样一样改进去。`size` 是整张图的字号。
pub(super) fn applied(
    xml: &str,
    plan: &Plan,
    names: &[String],
    size: u32,
    notes: &mut Vec<String>,
) -> Plain<String> {
    let font = Some(Font {
        size: size + TITLE_UP,
    });
    let mut xml = xml.to_string();
    if let Some(t) = &plan.title {
        if !t.is_empty() {
            xml = literal_titles(&xml, &|axis, _| axis.is_none())?;
        }
        xml = rework::titled(&xml, t, font, LABEL)?;
    }
    xml = colored(&xml, &plan.colors)?;
    xml = labels::labelled(&xml, &plan.labels, names, notes)?;
    if !plan.axes.is_empty() {
        let root = parse(&xml).ok_or_else(|| bad(LABEL))?;
        let chart = root.child("chart").ok_or_else(|| bad(LABEL))?;
        let metas = model::metas(&model::plots(chart));
        let pair = |second: bool| metas.iter().find(|m| m.secondary == second)?.ax;
        for (which, title, _) in &plan.axes {
            let id = match which {
                Which::Category => pair(false).map(|p| p.0),
                Which::Value => pair(false).map(|p| p.1),
                Which::Secondary => pair(true).map(|p| p.1),
            }
            .ok_or_else(|| bad(LABEL))?;
            if title.as_deref().is_some_and(|t| !t.is_empty()) {
                xml = literal_titles(&xml, &|axis, _| axis == Some(id))?;
            }
            let root = parse(&xml).ok_or_else(|| bad(LABEL))?;
            if axis_of(&root, id)
                .and_then(|a| a.child("delete")?.attr("val"))
                .is_some_and(|v| matches!(v, "1" | "true"))
            {
                notes.push("有一根坐标轴原来是藏着的，改了它的标题和格式也看不到".into());
            }
        }
    }
    let styles = Styles {
        legend: plan.legend,
        axes: plan.axes.clone(),
        looks: vec![],
        // 轴标题和正文一样大。
        font: Some(Font { size }),
    };
    let (xml, more) = rework::styled(&xml, &styles, names, LABEL)?;
    notes.extend(more);
    Ok(xml)
}

fn axis_of(root: &El, id: u32) -> Option<&El> {
    root.path(&["chart", "plotArea"])?
        .children
        .iter()
        .filter(|a| a.local().ends_with("Ax"))
        .find(|a| {
            a.child("axId")
                .and_then(|x| x.attr("val"))
                .and_then(|v| v.trim().parse::<u32>().ok())
                == Some(id)
        })
}

/// 跟着格子走的、自动生成的标题换成写死的字，样子（`c:txPr`）搬进去，字先照现在的。`wanted` 挑哪些：
/// 图标题是 `(None, 引用)`，轴标题是 `(Some(轴号), 引用)`。
/// 不先搬的话，换字时会丢掉它的字体和大小。
pub(super) fn literal_titles(
    xml: &str,
    wanted: &dyn Fn(Option<u32>, Option<&str>) -> bool,
) -> Plain<String> {
    let root = parse(xml).ok_or_else(|| bad(LABEL))?;
    let chart = root.child("chart").ok_or_else(|| bad(LABEL))?;
    let (cp, (ap, declare)) = (root.prefix().to_string(), dress::drawing_prefix(&root));
    let axes = chart.child("plotArea").into_iter().flat_map(|a| {
        a.children
            .iter()
            .filter(|x| x.local().ends_with("Ax"))
            .map(|x| {
                let id = x
                    .child("axId")
                    .and_then(|i| i.attr("val")?.trim().parse::<u32>().ok());
                (id, x)
            })
    });
    let mut p = Patches::default();
    for (id, holder) in std::iter::once((None, chart)).chain(axes) {
        let Some(t) = holder.child("title").filter(|t| !t.empty) else {
            continue;
        };
        if t.path(&["tx", "rich"]).is_some() {
            continue;
        }
        let linked = t.path(&["tx", "strRef"]);
        let reference = linked.and_then(|r| r.child("f")).map(|f| f.text(xml));
        if !wanted(id, reference.as_deref()) {
            continue;
        }
        let now = linked
            .map(|r| {
                let mut v = vec![];
                r.all("v", &mut v);
                v.first().map_or(String::new(), |v| v.text(xml))
            })
            .unwrap_or_default();
        let tx = match t.child("txPr").filter(|x| !x.empty) {
            Some(look) => {
                // `c:txPr` 和 `c:rich` 里面一样，只是前者没有字。
                let q = look
                    .child("bodyPr")
                    .map_or(ap.clone(), |b| b.prefix().to_string());
                let raw = |l: &str| {
                    look.child(l)
                        .map_or(String::new(), |e| e.raw(xml).to_string())
                };
                let ppr = look
                    .path(&["p", "pPr"])
                    .map_or(String::new(), |e| e.raw(xml).to_string());
                p.put(look.start, look.end, "");
                format!(
                    "<{cp}tx>{}{}{}<{q}p>{ppr}<{q}r><{q}t>{}</{q}t></{q}r></{q}p></{cp}rich></{cp}tx>",
                    look.tag(xml).replacen("txPr", "rich", 1),
                    raw("bodyPr"),
                    raw("lstStyle"),
                    crate::xml::esc(&now)
                )
            }
            None => build::title_tx(&cp, &ap, declare, &now, None, xml),
        };
        match t.child("tx") {
            Some(old) => p.put(old.start, old.end, tx),
            None => p.put(t.inner, t.inner, tx),
        }
    }
    p.apply(xml).ok_or_else(|| bad(LABEL))
}

/// 系列颜色。
fn colored(xml: &str, colors: &[(usize, Option<Paint>)]) -> Plain<String> {
    if colors.is_empty() {
        return Ok(xml.to_string());
    }
    let root = parse(xml).ok_or_else(|| bad(LABEL))?;
    let (cp, (ap, declare)) = (root.prefix().to_string(), dress::drawing_prefix(&root));
    let a = Ap { ap: &ap, declare };
    let chart = root.child("chart").ok_or_else(|| bad(LABEL))?;
    let plots = model::plots(chart);
    let metas = model::metas(&plots);
    let sers = model::ordered(&plots);
    let mut p = Patches::default();
    for (k, color) in colors {
        let (plot, ser) = sers.get(*k).ok_or_else(|| bad(LABEL))?;
        let (kind, raw) = (metas[*plot].kind.as_str(), ser.raw(xml));
        let x = match color {
            Some(c) => style::with_color(raw, &cp, &a, kind, c)?,
            None => style::without_color(raw, kind)?,
        };
        p.put(ser.start, ser.end, x);
    }
    p.apply(xml).ok_or_else(|| bad(LABEL))
}

/// 柱、条、面积一类，折线一类：颜色写在不同的地方（填充、线）。
fn by_line(kind: &str) -> bool {
    matches!(kind, "line" | "scatter")
}

/// 换图型、主次坐标轴。比 `excel_chart` 多做几步，不然换完就变样：系列自己的颜色搬到新图型画颜色的地方；换成
/// 饼图的每块给颜色；新冒出来的绘图元素、坐标轴照新图收拾；从饼图换走的百分比标签改成值。
pub(super) fn retyped(xml: &str, targets: &[Target], notes: &mut Vec<String>) -> Plain<String> {
    let sunk = labels::sunk(xml)?;
    let xml = sunk.as_str();
    let root = parse(xml).ok_or_else(|| bad(LABEL))?;
    let chart = root.child("chart").ok_or_else(|| bad(LABEL))?;
    let plots = model::plots(chart);
    let metas = model::metas(&plots);
    let was: Vec<(String, Option<Paint>)> = model::ordered(&plots)
        .iter()
        .map(|(i, s)| {
            let kind = metas[*i].kind.clone();
            let own = style::own_color(s, &kind);
            (kind, own)
        })
        .collect();
    let old_axes: Vec<u32> = metas
        .iter()
        .filter_map(|m| m.ax)
        .flat_map(|(a, b)| [a, b])
        .collect();
    let old_plots: Vec<(&str, bool)> = metas
        .iter()
        .map(|m| (build::element(&m.kind), m.secondary))
        .collect();
    let done = rework::regrouped(xml, targets, None, LABEL)?;
    let mut lost = done.dropped;
    let to_pie = targets.iter().any(|t| t.0 == "pie");
    // 换成饼图、从饼图换走，逐块的颜色本来就要重新给，不算丢了什么。
    if to_pie || was.iter().any(|w| w.0 == "pie") {
        lost.retain(|d| *d != "单个点的格式");
    }
    if !lost.is_empty() {
        notes.push(format!("换了图型，原来的{}没有带过去", lost.join("、")));
    }
    if done.stripped {
        notes.push("原来的标签位置新图型不支持，改回默认的位置".into());
    }
    let mut xml = done.xml;
    xml = dress::plots(&xml, &|m| {
        !old_plots.contains(&(build::element(&m.kind), m.secondary))
    })?;
    xml = dress::axes(&xml, &old_axes, false)?;

    let root = parse(&xml).ok_or_else(|| bad(LABEL))?;
    let (cp, (ap, declare)) = (root.prefix().to_string(), dress::drawing_prefix(&root));
    let a = Ap { ap: &ap, declare };
    let chart = root.child("chart").ok_or_else(|| bad(LABEL))?;
    let plots = model::plots(chart);
    let metas = model::metas(&plots);
    let mut p = Patches::default();
    for ((plot, ser), (old, color)) in model::ordered(&plots).into_iter().zip(&was) {
        let kind = metas[plot].kind.as_str();
        if kind == old {
            continue;
        }
        let mut x = ser.raw(&xml).to_string();
        if kind == "pie" {
            x = dress::with_points(&x, &cp, &a)?;
        } else if by_line(kind) != by_line(old) {
            x = style::without_shape(&x)?;
            if let Some(c) = color {
                x = style::with_color(&x, &cp, &a, kind, c)?;
            }
        }
        if old == "pie" {
            let (y, changed) = labels::from_pie(&x)?;
            x = y;
            if changed {
                notes.push("百分比标签只有饼图能显示，改成了显示值".into());
            }
        }
        p.put(ser.start, ser.end, x);
    }
    if to_pie && chart.child("legend").is_none() {
        notes.push(
            "饼图现在没有图例，标签里也没写分类名的话看不出哪块是哪个：要图例写 legend".into(),
        );
    }
    let xml = p.apply(&xml).ok_or_else(|| bad(LABEL))?;
    Ok(xml)
}
