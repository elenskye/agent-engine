use super::*;
use crate::{
    Error, Result,
    pkg::{Package, Rel},
    xml::El,
};

fn cache(root: &El, pkg: &mut Package, complete: &mut bool) -> Result<Vec<Option<String>>> {
    let Some(c) = root.descendants().find(|n| {
        matches!(
            n.name.as_str(),
            "c:numCache" | "c:strCache" | "c:numLit" | "c:strLit" | "c:multiLvlStrCache"
        )
    }) else {
        return Ok(vec![]);
    };
    let actual = c
        .descendants()
        .filter(|n| n.name == "c:pt")
        .filter_map(|n| n.val::<usize>("idx"))
        .max()
        .map_or(0, |n| n.saturating_add(1));
    let count = c
        .child("c:ptCount")
        .and_then(|n| n.val::<usize>("val"))
        .unwrap_or(0)
        .max(actual);
    if count > 100_000 {
        *complete = false;
    }
    let count = count.min(100_000);
    pkg.chart_budget(count * std::mem::size_of::<Option<String>>())?;
    let mut out = vec![None; count];
    let levels: Vec<_> = c.kids("c:lvl").collect();
    if levels.is_empty() {
        for pt in c.kids("c:pt") {
            if let Some(v) = pt.val::<usize>("idx").and_then(|i| out.get_mut(i))
                && let Some(n) = pt.child("c:v")
            {
                pkg.chart_budget(n.text.len())?;
                *v = Some(n.text.clone());
            }
        }
    } else {
        // 缓存的第一级是最细的类别；上级的标签持续到下一个索引。
        for (level_idx, level) in levels.iter().enumerate().rev() {
            let mut points: Vec<_> = level
                .kids("c:pt")
                .filter_map(|p| Some((p.val::<usize>("idx")?, p.child("c:v")?.text.as_str())))
                .collect();
            points.sort_by_key(|p| p.0);
            pkg.chart_budget(count)?;
            let mut points = points.into_iter().peekable();
            let mut current = None;
            for (i, v) in out.iter_mut().enumerate() {
                if level_idx == 0 {
                    current = None;
                }
                while points.peek().is_some_and(|p| p.0 <= i) {
                    let Some((idx, label)) = points.next() else {
                        break;
                    };
                    if level_idx != 0 || idx == i {
                        current = Some(label);
                    }
                }
                if let Some(s) = current {
                    pkg.chart_budget(s.len().saturating_add(3))?;
                    match v {
                        Some(v) => {
                            v.push_str(" / ");
                            v.push_str(s);
                        }
                        None => *v = Some(s.into()),
                    }
                } else if level_idx == 0 {
                    *v = None;
                }
            }
        }
    }
    Ok(out)
}
fn rich(n: &El, pkg: &mut Package, complete: &mut bool) -> Result<String> {
    let p: Vec<_> = n
        .descendants()
        .filter(|e| e.name == "a:p")
        .map(|n| {
            n.descendants()
                .filter(|n| n.name == "a:t")
                .map(|n| n.text.as_str())
                .collect::<String>()
        })
        .collect();
    if p.is_empty() {
        Ok(cache(n, pkg, complete)?
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" "))
    } else {
        Ok(p.join("\n"))
    }
}

fn chart_kind(n: &El) -> Option<(&str, bool)> {
    let key = n.name.strip_prefix("c:")?.strip_suffix("Chart")?;
    let three = key.ends_with("3D");
    let kind = match key.trim_end_matches("3D") {
        "bar" => {
            if n.child("c:barDir").and_then(|n| n.attr("val")) == Some("bar") {
                "bar"
            } else {
                "column"
            }
        }
        k @ ("line" | "area" | "pie" | "doughnut" | "scatter" | "bubble" | "radar" | "stock"
        | "surface") => k,
        "ofPie" => "pie",
        _ => return None,
    };
    Some((kind, three))
}
pub(crate) fn read(
    rel: Option<&Rel>,
    pkg: &mut Package,
    warnings: &mut Vec<String>,
    eval: &super::element::Eval<'_>,
) -> Result<Chart> {
    let mut chart = Chart {
        part: None,
        types: vec![],
        three_d: false,
        title: None,
        complete: true,
        categories: vec![],
        series: vec![],
        workbook: None,
        external: rel.is_some_and(|r| r.external),
    };
    let Some(rel) = rel.filter(|r| !r.external) else {
        if rel.is_none() {
            warnings.push("图表缺关系".into());
        }
        chart.complete = false;
        return Ok(chart);
    };
    let root = match pkg.xml(&rel.target) {
        Ok(root) => root,
        Err(Error::TooLarge) => return Err(Error::TooLarge),
        Err(_) => {
            warnings.push("图表部件读不了".into());
            chart.complete = false;
            return Ok(chart);
        }
    };
    match decode(&root, rel, pkg, warnings, eval) {
        Ok(decoded) => chart = decoded,
        Err(e @ (Error::Cancelled | Error::TooLarge)) => return Err(e),
        Err(_) => {
            chart.complete = false;
            warnings.push("图表缓存无效".into());
            return Ok(chart);
        }
    }
    if !chart.complete {
        warnings.push(format!(
            "图表部件 {} 的缓存只读了前 100000 个点",
            rel.target
        ));
    }
    let strings = |v: &[Option<String>]| {
        v.iter()
            .map(|s| s.as_ref().map_or(0, String::len) + std::mem::size_of::<Option<String>>())
            .sum::<usize>()
    };
    let categories = |v: &[String]| {
        v.iter()
            .map(|s| s.len() + std::mem::size_of::<String>())
            .sum::<usize>()
    };
    eval.text_context().reserve(
        chart.part.as_ref().map_or(0, String::len)
            + chart.title.as_ref().map_or(0, String::len)
            + chart.workbook.as_ref().map_or(0, String::len)
            + categories(&chart.types)
            + categories(&chart.categories)
            + chart
                .series
                .iter()
                .map(|s| {
                    std::mem::size_of::<Series>()
                        + s.name.len()
                        + s.kind.len()
                        + s.categories.as_ref().map_or(0, |v| categories(v))
                        + strings(&s.x)
                        + strings(&s.values)
                })
                .sum::<usize>(),
    )?;
    Ok(chart)
}
fn decode(
    root: &El,
    rel: &Rel,
    pkg: &mut Package,
    warnings: &mut Vec<String>,
    eval: &super::element::Eval<'_>,
) -> Result<Chart> {
    let mut chart = Chart {
        part: Some(rel.target.clone()),
        types: vec![],
        three_d: false,
        title: None,
        complete: true,
        categories: vec![],
        series: vec![],
        workbook: None,
        external: false,
    };
    if let Ok(rels) = pkg.rels(&rel.target)
        && let Some(r) = rels
            .iter()
            .find(|r| matches!(r.kind.as_str(), "package" | "oleObject" | "externalLink"))
    {
        chart.external = r.external;
        if !r.external {
            if pkg.has(&r.target) {
                chart.workbook = Some(r.target.clone());
            } else {
                warnings.push("图表缺内嵌工作簿".into());
            }
        }
    }
    if root.name == "cx:chartSpace" {
        chart.title = root
            .descendants()
            .find(|n| n.name == "cx:title")
            .map(|n| rich(n, pkg, &mut chart.complete))
            .transpose()?;
        for ser in root.descendants().filter(|n| n.name == "cx:series") {
            eval.check_cancel()?;
            let kind = format!("cx:{}", ser.attr("layoutId").unwrap_or(""));
            if !chart.types.contains(&kind) {
                chart.types.push(kind.clone());
            }
            let name = ser
                .child("cx:tx")
                .map(|n| {
                    n.descendants()
                        .filter(|n| matches!(n.name.as_str(), "cx:v" | "a:t"))
                        .map(|n| n.text.as_str())
                        .collect()
                })
                .unwrap_or_default();
            let data_id = ser.child("cx:dataId").and_then(|n| n.attr("val"));
            let data = root
                .descendants()
                .find(|n| n.name == "cx:data" && n.attr("id") == data_id);
            let mut values = vec![];
            let mut categories = vec![];
            if let Some(d) = data {
                for dim in &d.children {
                    let pts: Vec<_> = dim.descendants().filter(|n| n.name == "cx:pt").collect();
                    let count = pts
                        .iter()
                        .filter_map(|n| n.val::<usize>("idx"))
                        .max()
                        .map_or(0, |n| n.saturating_add(1))
                        .max(
                            dim.descendants()
                                .filter_map(|n| n.val::<usize>("ptCount"))
                                .max()
                                .unwrap_or(0),
                        );
                    if count > 100_000 {
                        chart.complete = false;
                    }
                    let count = count.min(100_000);
                    pkg.chart_budget(count * std::mem::size_of::<Option<String>>())?;
                    let mut v = vec![None; count];
                    // 旭日图、树状图的分类有几级，一级一个 `cx:lvl`，第一个最细：拼成「上级 / 下级」。
                    for p in dim
                        .children
                        .iter()
                        .rev()
                        .flat_map(|l| l.children.iter().filter(|n| n.name == "cx:pt"))
                    {
                        if let Some(x) = p.val::<usize>("idx").and_then(|i| v.get_mut(i)) {
                            let text = match x.take() {
                                Some(above) => format!("{above} / {}", p.text),
                                None => p.text.clone(),
                            };
                            pkg.chart_budget(text.len())?;
                            *x = Some(text);
                        }
                    }
                    if dim.name == "cx:numDim" {
                        values = v;
                    } else {
                        categories = v.into_iter().map(Option::unwrap_or_default).collect();
                    }
                }
            }
            let categories = series_categories(&mut chart.categories, categories);
            chart.series.push(Series {
                name,
                kind,
                secondary: false,
                categories,
                x: vec![],
                values,
            });
        }
        return Ok(chart);
    }
    let Some(main) = root.child("c:chart") else {
        return Err(Error::Damaged("图表根部件无效".into()));
    };
    chart.title = main
        .child("c:title")
        .map(|n| rich(n, pkg, &mut chart.complete))
        .transpose()?;
    let Some(plot) = main.child("c:plotArea") else {
        return Err(Error::Damaged("图表缺绘图区".into()));
    };
    let axes: Vec<_> = plot
        .children
        .iter()
        .filter(|n| {
            matches!(
                n.name.as_str(),
                "c:catAx" | "c:dateAx" | "c:valAx" | "c:serAx"
            )
        })
        .collect();
    let axis_id = |n: &El| n.child("c:axId").and_then(|n| n.val::<u32>("val"));
    // 先按图型引用的轴及其 crossAx 分组；散点的两个 valAx 属于同一组。
    let group = |n: &El| {
        let mut ids: Vec<_> = n
            .kids("c:axId")
            .filter_map(|n| n.val::<u32>("val"))
            .collect();
        let referenced = ids.clone();
        for axis in &axes {
            if axis_id(axis).is_some_and(|id| referenced.contains(&id))
                && let Some(id) = axis.child("c:crossAx").and_then(|n| n.val::<u32>("val"))
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
        ids.sort_unstable();
        ids.dedup();
        ids
    };
    let mut groups = Vec::new();
    for n in plot.children.iter().filter(|n| chart_kind(n).is_some()) {
        let ids = group(n);
        if !ids.is_empty() && !groups.contains(&ids) {
            groups.push(ids);
        }
    }
    // 第二组通常在上/右侧或 crosses=max；没有这些线索时按轴声明顺序。
    let primary = groups.iter().min_by_key(|ids| {
        let members: Vec<_> = axes
            .iter()
            .enumerate()
            .filter(|(_, a)| axis_id(a).is_some_and(|id| ids.contains(&id)))
            .collect();
        let crosses = members
            .iter()
            .filter(|(_, a)| a.child("c:crosses").and_then(|n| n.attr("val")) == Some("max"))
            .count();
        let upper = members
            .iter()
            .filter(|(_, a)| {
                matches!(
                    a.child("c:axPos").and_then(|n| n.attr("val")),
                    Some("t" | "r")
                )
            })
            .count();
        (
            crosses,
            upper,
            members.first().map_or(usize::MAX, |(i, _)| *i),
        )
    });
    for n in &plot.children {
        let Some((kind, three)) = chart_kind(n) else {
            continue;
        };
        if !chart.types.iter().any(|t| t == kind) {
            chart.types.push(kind.into());
        }
        chart.three_d |= three;
        let ids = group(n);
        let sec = !ids.is_empty() && primary.is_some_and(|p| p != &ids);
        for s in n.kids("c:ser") {
            eval.check_cancel()?;
            let name = match s.child("c:tx") {
                Some(tx) => match tx.child("c:v") {
                    Some(v) => v.text.clone(),
                    None => rich(tx, pkg, &mut chart.complete)?,
                },
                None => String::new(),
            };
            let categories = s
                .child("c:cat")
                .map(|n| cache(n, pkg, &mut chart.complete))
                .transpose()?
                .unwrap_or_default()
                .into_iter()
                .map(Option::unwrap_or_default)
                .collect();
            let categories = series_categories(&mut chart.categories, categories);
            chart.series.push(Series {
                name,
                kind: kind.into(),
                secondary: sec,
                categories,
                x: s.child("c:xVal")
                    .map(|n| cache(n, pkg, &mut chart.complete))
                    .transpose()?
                    .unwrap_or_default(),
                values: s
                    .child("c:val")
                    .or_else(|| s.child("c:yVal"))
                    .map(|n| cache(n, pkg, &mut chart.complete))
                    .transpose()?
                    .unwrap_or_default(),
            });
        }
    }
    Ok(chart)
}

fn series_categories(shared: &mut Vec<String>, categories: Vec<String>) -> Option<Vec<String>> {
    if shared.is_empty() {
        *shared = categories;
        None
    } else if categories.is_empty() || categories == *shared {
        None
    } else {
        Some(categories)
    }
}
