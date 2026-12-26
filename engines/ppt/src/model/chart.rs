use super::*;
use crate::{
    Error, Result,
    pkg::{Package, Rel},
    xml::El,
};

/// Office 画面上只显示 15 位有效数字，文件里却写满 17 位（2.2 写成 2.2000000000000002）。照看得见的读。
pub(crate) fn shown(v: f64) -> f64 {
    format!("{v:.14e}").parse().unwrap_or(v)
}

pub(crate) fn canonical_number(text: &str) -> String {
    match text.trim().parse::<f64>() {
        Ok(v) if v.is_finite() => {
            let v = shown(v);
            if v == 0.0 {
                "0".into()
            } else if (1e-5..1e15).contains(&v.abs()) {
                v.to_string()
            } else {
                format!("{v:E}")
            }
        }
        _ => text.to_owned(),
    }
}

// 读表时保留文件内可见的尾零；规范树与残项另用同一个数值表示。
fn number(text: &str) -> String {
    let digits = text
        .split(['e', 'E'])
        .next()
        .unwrap_or_default()
        .bytes()
        .filter(u8::is_ascii_digit)
        .count();
    if digits > 15 {
        canonical_number(text)
    } else {
        text.to_owned()
    }
}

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
                *v = Some(if c.name.starts_with("c:num") {
                    number(&n.text)
                } else {
                    n.text.clone()
                });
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
pub(crate) fn rich_text(n: &El) -> Option<String> {
    let mut paragraphs = n.kids("a:p").peekable();
    paragraphs.peek()?;
    let mut text = String::new();
    for (i, p) in paragraphs.enumerate() {
        if i != 0 {
            text.push('\n');
        }
        for child in &p.children {
            match child.name.as_str() {
                "a:br" => text.push('\n'),
                "a:r" | "a:fld" => {
                    if let Some(t) = child.child("a:t") {
                        text.push_str(&t.text);
                    }
                }
                _ => {}
            }
        }
    }
    Some(text)
}

fn rich(n: &El, pkg: &mut Package, complete: &mut bool) -> Result<String> {
    let tx = n.child("c:tx").or_else(|| n.child("cx:tx")).unwrap_or(n);
    if let Some(v) = tx.path(&["cx:txData", "cx:v"]).or_else(|| tx.child("c:v")) {
        return Ok(v.text.clone());
    }
    if let Some(text) = tx
        .child("c:rich")
        .or_else(|| tx.child("cx:rich"))
        .and_then(rich_text)
    {
        return Ok(text);
    }
    Ok(cache(tx, pkg, complete)?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" "))
}

/// 图型内 XML 次序是同 order 时的次序。规范树和模型使用同一个映射。
pub(crate) fn series_order(orders: impl IntoIterator<Item = Option<u32>>) -> Vec<usize> {
    let mut ordered: Vec<_> = orders
        .into_iter()
        .enumerate()
        .map(|(i, order)| (order.unwrap_or(u32::MAX), i))
        .collect();
    ordered.sort_unstable();
    ordered.into_iter().map(|(_, i)| i).collect()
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
        legend: None,
        axes: vec![],
        data_warning: None,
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
    let extended = root.name == "cx:chartSpace";
    let bytes = if root.name == "c:chartSpace" || extended {
        pkg.part(&rel.target).ok()
    } else {
        None
    };
    // Excel 的图表读取器按普通命名空间找轴、图例和缓存。
    let bytes = bytes.and_then(|b| {
        if root.strict {
            crate::edit::strict::namespaces(b, false).ok()
        } else {
            Some(b)
        }
    });
    let xml = bytes.as_deref().and_then(|b| crate::xml::decode(b).ok());
    if let Some(xml) = xml.as_deref()
        && let Ok(info) = engine_excel::chart::part::read(xml)
    {
        if !extended
            && info.kind != "other"
            && root
                .path(&["c:chart", "c:title", "c:tx", "c:rich"])
                .is_none()
        {
            chart.title = info.title;
        }
        chart.legend = Some(info.legend);
        chart.axes = info.axes;
        if extended {
            // 图上看得见的系列照先后对；隐藏的、累计线没有样子可读。
            let mut from = 0;
            for style in info.series {
                let Some(at) = (from..chart.series.len()).find(|&i| {
                    let s = &chart.series[i];
                    s.name == style.name
                        && s.values
                            .iter()
                            .map(|v| v.as_deref().and_then(|v| v.trim().parse::<f64>().ok()))
                            .map(|v| v.map(shown))
                            .eq(style.values.iter().map(|v| v.map(shown)))
                }) else {
                    continue;
                };
                let s = &mut chart.series[at];
                s.color = style.color;
                s.shaded = style.shaded;
                s.labels = Some(style.labels);
                s.value_format = style.value_format;
                from = at + 1;
            }
        } else {
            // 系列的顺序照图上的 order；同一个绘图区的 XML 会把同图型的系列集中写。
            // 原先的读法保留了原始缓存的数字文本、多级分类和未识别图型。
            let mut remaining = std::mem::take(&mut chart.series);
            for style in info.series {
                let same = |s: &Series| s.name == style.name && s.kind == style.kind;
                let at = remaining
                    .iter()
                    .position(|s| {
                        same(s)
                            && s.values
                                .iter()
                                .map(|v| v.as_deref().and_then(|v| v.trim().parse::<f64>().ok()))
                                .eq(style.values.iter().map(|v| v.map(shown)))
                    })
                    .or_else(|| {
                        remaining
                            .iter()
                            .position(|s| same(s) && s.secondary == style.secondary)
                    })
                    .or_else(|| remaining.iter().position(same));
                if let Some(at) = at {
                    let mut s = remaining.remove(at);
                    s.secondary = style.secondary;
                    s.color = style.color;
                    s.shaded = style.shaded;
                    s.grouping = style.grouping;
                    s.labels = Some(style.labels);
                    s.value_format = style.value_format;
                    chart.series.push(s);
                }
            }
            chart.series.extend(remaining);
        }
    }
    if (root.name == "c:chartSpace" || extended)
        && let Some(book) = &chart.workbook
    {
        let result = match (xml.as_deref(), pkg.part(book)) {
            (Some(xml), Ok(book)) => engine_excel::verify::chart_data(xml, Some(&book)),
            _ => Err("内嵌工作簿或图表读不出来".into()),
        };
        if let Err(why) = result {
            chart.data_warning = Some(format!(
                "图表缓存与工作簿核对有问题：{why}。画面是缓存，点击编辑数据后可能变样。"
            ));
        }
        // chart_data 只核对标题、标签、可见系列名和四种数据源的首个引用。
        // 逐层按它实际选中的节点计数，避免把误差线、气泡大小或扩展内的引用算进去。
        let mut checked = 0;
        let mut total = 0;
        for n in root.descendants() {
            eval.check_cancel()?;
            match n.name.as_str() {
                "c:multiLvlStrRef" | "c:numRef" | "c:strRef" => total += 1,
                "c:title" | "c:dLbl" | "c:dLbls" => {
                    checked += usize::from(n.path(&["c:tx", "c:strRef"]).is_some())
                }
                _ => {}
            }
        }
        if let Some(area) = root.path(&["c:chart", "c:plotArea"]) {
            for series in area
                .children
                .iter()
                .filter(|n| n.name.ends_with("Chart"))
                .flat_map(|n| n.kids("c:ser"))
            {
                eval.check_cancel()?;
                checked += usize::from(series.path(&["c:tx", "c:strRef"]).is_some());
                for key in ["c:cat", "c:xVal", "c:val", "c:yVal"] {
                    if series.child(key).is_some_and(|source| {
                        source.child("c:numRef").is_some() || source.child("c:strRef").is_some()
                    }) {
                        checked += 1;
                    }
                }
            }
        }
        if total > checked {
            chart
                .data_warning
                .get_or_insert_with(String::new)
                .push_str("部分图表引用无法与内嵌工作簿核对。");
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
            + chart.legend.as_ref().map_or(0, String::len)
            + chart.data_warning.as_ref().map_or(0, String::len)
            + chart
                .axes
                .iter()
                .map(|a| {
                    std::mem::size_of_val(a)
                        + a.axis.len()
                        + a.title.as_ref().map_or(0, String::len)
                        + a.number_format.as_ref().map_or(0, String::len)
                })
                .sum::<usize>()
            + categories(&chart.types)
            + categories(&chart.categories)
            + chart
                .series
                .iter()
                .map(|s| {
                    std::mem::size_of::<Series>()
                        + s.name.len()
                        + s.kind.len()
                        + s.color.as_ref().map_or(0, String::len)
                        + s.grouping.as_ref().map_or(0, String::len)
                        + s.value_format.as_ref().map_or(0, String::len)
                        + s.labels.as_ref().map_or(0, |l| {
                            categories(&l.show)
                                + l.position.as_ref().map_or(0, String::len)
                                + l.number_format.as_ref().map_or(0, String::len)
                        })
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
        legend: None,
        axes: vec![],
        data_warning: None,
        workbook: None,
        external: false,
    };
    let external_id = root
        .descendants()
        .find(|n| matches!(n.name.as_str(), "c:externalData" | "cx:externalData"))
        .and_then(|n| n.attr("r:id"));
    if let Ok(rels) = pkg.rels(&rel.target)
        && let Some(r) = rels.iter().find(|r| external_id == Some(r.id.as_str()))
    {
        chart.external = r.external;
        if !r.external {
            if pkg.has(&r.target) {
                chart.workbook = Some(r.target.clone());
            } else {
                warnings.push("图表缺内嵌工作簿".into());
                chart.data_warning = Some("图表缺内嵌工作簿，画面只显示缓存；请在 PowerPoint 里修复，或用 ppt_chart replace 重建。".into());
            }
        }
    }
    if root.name == "cx:chartSpace" {
        // 只认图自己的；坐标轴的标题也叫 `cx:title`。
        chart.title = root
            .path(&["cx:chart", "cx:title"])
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
                color: None,
                shaded: false,
                grouping: None,
                labels: None,
                value_format: None,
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
    let mut orders = Vec::new();
    let mut shared_numeric = false;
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
            orders.push(s.child("c:order").and_then(|n| n.val::<u32>("val")));
            let name = match s.child("c:tx") {
                Some(tx) => match tx.child("c:v") {
                    Some(v) => v.text.clone(),
                    None => rich(tx, pkg, &mut chart.complete)?,
                },
                None => String::new(),
            };
            let categories: Vec<_> = s
                .child("c:cat")
                .map(|n| cache(n, pkg, &mut chart.complete))
                .transpose()?
                .unwrap_or_default()
                .into_iter()
                .map(Option::unwrap_or_default)
                .collect();
            // 数值和字符串不能共用同一份分类，否则归一数值时会改掉字符串的前导零。
            let numeric = s
                .child("c:cat")
                .is_some_and(|n| n.child("c:numRef").is_some() || n.child("c:numLit").is_some());
            if chart.categories.is_empty() {
                shared_numeric = numeric;
            }
            let categories = if !categories.is_empty() && numeric != shared_numeric {
                Some(categories)
            } else {
                series_categories(&mut chart.categories, categories)
            };
            chart.series.push(Series {
                name,
                kind: kind.into(),
                secondary: sec,
                color: None,
                shaded: false,
                grouping: None,
                labels: None,
                value_format: None,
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
    let mut remaining: Vec<_> = std::mem::take(&mut chart.series)
        .into_iter()
        .map(Some)
        .collect();
    chart.series = series_order(orders)
        .into_iter()
        .filter_map(|i| remaining[i].take())
        .collect();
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

#[cfg(test)]
mod tests {
    use super::number;

    #[test]
    fn numbers_read_as_office_shows_them() {
        for (text, want) in [
            ("2.2000000000000002", "2.2"),
            ("8.200000000000001", "8.2"),
            ("-0.30000000000000004", "-0.3"),
            ("1.1000000000000001E-7", "1.1E-7"),
            ("12345678901234567", "1.23456789012346E16"),
            ("0.333333333333333", "0.333333333333333"),
            ("4.50", "4.50"),
            ("#N/A", "#N/A"),
        ] {
            assert_eq!(number(text), want);
        }
    }
}
