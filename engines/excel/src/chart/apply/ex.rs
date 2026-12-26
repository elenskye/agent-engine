//! 新式图表的规划：从格子排出数据，把请求换成 [`ex`] 认的写法，出新的部件 XML 和预览。锚点、关系、样式配色
//! 两个部件的落包在上一层 `write` 里。
use super::*;
use crate::chart::part::ex::{self, Cats, Facts, Feed, Vals, build as make, look, read, renew};
use crate::chart::part::{AxisLook, LabelLook, Look, SeriesLook};
use crate::chart::{Binning, Bound};

/// 请求里和样子有关的几样（新建、修改一样）。
#[derive(Clone, Copy)]
pub(super) struct Wish<'a> {
    pub title: Option<&'a str>,
    pub legend: Option<&'a str>,
    pub axes: Option<&'a Axes>,
    pub series: &'a [SeriesSet],
    pub labels: Option<&'a Labels>,
    pub subtotals: Option<&'a Vec<u32>>,
    pub binning: Option<&'a Binning>,
}

impl<'a> From<&'a AddChart> for Wish<'a> {
    fn from(a: &'a AddChart) -> Self {
        Wish {
            title: a.title.as_deref(),
            legend: a.legend.as_deref(),
            axes: a.axes.as_ref(),
            series: &a.series,
            labels: a.data_labels.as_ref(),
            subtotals: a.subtotals.as_ref(),
            binning: a.binning.as_ref(),
        }
    }
}

impl<'a> From<&'a EditChart> for Wish<'a> {
    fn from(e: &'a EditChart) -> Self {
        Wish {
            title: e.title.as_deref(),
            legend: e.legend.as_deref(),
            axes: e.axes.as_ref(),
            series: &e.series,
            labels: e.data_labels.as_ref(),
            subtotals: e.subtotals.as_ref(),
            binning: e.binning.as_ref(),
        }
    }
}

impl Wish<'_> {
    /// 只有新式图表认的几样；写了哪样，给普通图时说出来。
    pub fn only_extended(&self) -> Option<&'static str> {
        if self.subtotals.is_some() {
            Some("subtotals 只有瀑布图能设")
        } else if self.binning.is_some() {
            Some("binning 只有直方图、排列图能设")
        } else if self.series.iter().any(|s| s.rename.is_some()) {
            Some("rename 只有新式图表能用：别的图改表头那一格")
        } else if self.series.iter().any(|s| s.box_whisker.is_some()) {
            Some("box_whisker 只有箱线图能设")
        } else {
            None
        }
    }
}

/// 写好的一张：XML、系列名、预览的几段、提醒。
pub(super) struct Drawn {
    pub xml: String,
    pub names: Vec<String>,
    pub what: Vec<String>,
    pub warnings: Vec<String>,
}

/// 按数据区域排出一份数据：前几列是分类（几列由图型定），后面每列一个系列。
pub(super) fn feed(cells: &mut Cells<'_>, d: &Data, kind: &str) -> Result<Plain<Feed>> {
    let a = d.area;
    let (rows, cols) = (a.last_row - a.first_row, a.last_col - a.first_col);
    let (width, points) = if d.by_rows {
        (rows + 1, cols)
    } else {
        (cols + 1, rows)
    };
    if points == 0 {
        return Ok(Err(format!(
            "数据区域 {a} 只有一{}：第一格是名字，后面才是数",
            if d.by_rows { "列" } else { "行" }
        )));
    }
    if width > MAX_SERIES {
        return Ok(Err(format!("系列太多（最多 {MAX_SERIES} 个）")));
    }
    if points > MAX_POINTS {
        return Ok(Err(format!("每个系列的点太多（最多 {MAX_POINTS} 个）")));
    }
    let s = cells.sheet(&d.sheet)?;
    let at = |line: u32, pos: u32| {
        if d.by_rows {
            (a.first_col + pos, a.first_row + line)
        } else {
            (a.first_col + line, a.first_row + pos)
        }
    };
    let text = |(c, r): (u32, u32)| s.cell(c, r).map(|x| x.display()).filter(|t| !t.is_empty());
    let value = |(c, r): (u32, u32)| s.cell(c, r).and_then(|x| number(&x.value));
    let wordy = (1..=points).any(|p| text(at(0, p)).is_some() && value(at(0, p)).is_none());
    let levels = match ex::shape(kind, width as usize, wordy) {
        Ok(n) => n as u32,
        Err(why) => return Ok(Err(why)),
    };
    let span = |from: u32, to: u32| {
        let ((c1, r1), (c2, r2)) = (at(from, 1), at(to, points));
        abs_ref(&d.sheet, c1, r1, c2, r2)
    };
    let feed = Feed {
        cats: (levels > 0).then(|| Cats {
            reference: span(0, levels - 1),
            by_rows: d.by_rows,
            levels: (0..levels)
                .map(|l| (1..=points).map(|p| text(at(l, p))).collect())
                .collect(),
        }),
        series: (levels..width)
            .map(|l| {
                let (c, r) = at(l, 0);
                Vals {
                    name_ref: Some(abs_ref(&d.sheet, c, r, c, r)),
                    name: text((c, r)).unwrap_or_default(),
                    reference: span(l, l),
                    by_rows: d.by_rows,
                    values: (1..=points).map(|p| value(at(l, p))).collect(),
                    format: None,
                }
            })
            .collect(),
    };
    let names: Vec<String> = feed.series.iter().map(|v| v.name.clone()).collect();
    let vals: Vec<_> = feed.series.iter().map(|v| v.values.clone()).collect();
    let bad = ex::values_ok(kind, &names, &vals);
    Ok(if bad.is_empty() {
        Ok(feed)
    } else {
        Err(bad.join("；"))
    })
}

/// 把请求换成 [`Look`]：系列一律写成 `#几`，标签逐个系列写全。`names` 是改完以后的系列名。
fn wished(w: &Wish<'_>, names: &[String]) -> Plain<Look> {
    let picked = picked(names, w.series)?;
    let mut out = Look {
        title: w.title.map(String::from),
        legend: w.legend.map(String::from),
        subtotals: w.subtotals.cloned(),
        binning: w.binning.cloned(),
        ..Look::default()
    };
    if let Some(a) = w.axes {
        for (name, set) in [
            ("category", &a.category),
            ("value", &a.value),
            ("secondary", &a.secondary),
        ] {
            if let Some(s) = set {
                out.axes.push(AxisLook {
                    axis: name.into(),
                    title: s.title.clone(),
                    number_format: s.number_format.clone(),
                });
            }
        }
    }
    for k in 0..names.len() {
        let sets: Vec<&SeriesSet> = picked
            .iter()
            .zip(w.series)
            .filter(|(p, _)| **p == k)
            .map(|(_, s)| s)
            .collect();
        let name = format!("#{}", k + 1);
        let one = SeriesLook {
            name: name.clone(),
            kind: sets.iter().find_map(|s| s.kind.clone()),
            secondary: sets.iter().find_map(|s| s.secondary),
            color: sets.iter().find_map(|s| s.color.clone()),
            rename: sets.iter().find_map(|s| s.rename.clone()),
            box_whisker: sets.iter().find_map(|s| s.box_whisker.clone()),
        };
        if one
            != (SeriesLook {
                name: name.clone(),
                ..SeriesLook::default()
            })
        {
            out.series.push(one);
        }
        // 系列自己写了的只照它的；没给 `show` 照显示值。
        if let Some(l) = sets
            .iter()
            .find_map(|s| s.data_labels.as_ref())
            .or(w.labels)
        {
            out.labels.push(LabelLook {
                series: Some(name),
                show: Some(l.show.clone().unwrap_or_else(|| vec!["value".into()])),
                position: l.position.clone().filter(|p| !p.trim().is_empty()),
                number_format: l.number_format.clone(),
            });
        }
    }
    Ok(out)
}

/// 只认 `#几` 的点名（上面都换成了它）。
fn nth(name: &str) -> Plain<usize> {
    name.strip_prefix('#')
        .and_then(|n| n.parse::<usize>().ok())
        .map(|n| n - 1)
        .ok_or_else(|| "系列点名认不出".into())
}

fn bound(b: &Bound) -> String {
    match b {
        Bound::At(x) => ex::num(*x),
        Bound::Word(_) => "自动".into(),
    }
}

fn binning_text(b: &Binning) -> String {
    let mut parts = vec![];
    if let Some(x) = b.size {
        parts.push(format!("每箱宽 {}", ex::num(x)));
    }
    if let Some(n) = b.count {
        parts.push(format!("分 {n} 箱"));
    }
    if b.auto == Some(true) {
        parts.push("自动".into());
    }
    if let Some(c) = &b.closed {
        let side = if c.trim() == "left" {
            "左闭"
        } else {
            "右闭"
        };
        parts.push(side.into());
    }
    if let Some(x) = &b.underflow {
        parts.push(format!("下溢 {}", bound(x)));
    }
    if let Some(x) = &b.overflow {
        parts.push(format!("上溢 {}", bound(x)));
    }
    format!("分箱：{}", parts.join("、"))
}

/// 预览的几段。标题由调用处写。
fn told(plan: &ex::Plan, look: &Look, names: &[String]) -> Vec<String> {
    let mut what = vec![];
    for s in &plan.series {
        let mut parts = vec![];
        if let Some(n) = &s.rename {
            parts.push(format!("改名「{n}」"));
        }
        if let Some(l) = look.series.iter().find(|l| nth(&l.name) == Ok(s.at)) {
            if let Some(c) = &l.color {
                let c = c.trim();
                parts.push(format!(
                    "颜色 {}",
                    if c.is_empty() { "恢复默认" } else { c }
                ));
            }
            if l.box_whisker.is_some() {
                parts.push("箱线画法".into());
            }
        }
        what.push(format!(
            "系列 {}「{}」{}",
            s.at + 1,
            names[s.at],
            parts.join("、")
        ));
    }
    if !plan.labels.is_empty() {
        let off = plan
            .labels
            .iter()
            .all(|(_, t)| t.show.as_ref().is_some_and(Vec::is_empty));
        what.push(
            if off {
                "关掉数据标签"
            } else {
                "设数据标签"
            }
            .into(),
        );
    }
    if let Some(l) = plan.legend {
        what.push(format!("图例{}", style::legend_name(l)));
    }
    for (which, title, format) in &plan.axes {
        let name = match which {
            Which::Category => "分类轴",
            Which::Value => "数值轴",
            Which::Secondary => "次数值轴",
        };
        match title.as_deref() {
            Some("") => what.push(format!("去掉{name}标题")),
            Some(t) => what.push(format!("{name}标题「{t}」")),
            None => {}
        }
        match format.as_deref() {
            Some("") => what.push(format!("{name}格式跟着格子")),
            Some(f) => what.push(format!("{name}格式 {f}")),
            None => {}
        }
    }
    if let Some(all) = &plan.subtotals {
        let list: Vec<String> = all.iter().map(|i| (i + 1).to_string()).collect();
        what.push(if list.is_empty() {
            "去掉小计".into()
        } else {
            format!("第 {} 个点是小计", list.join("、"))
        });
    }
    if let Some(b) = &plan.binning {
        what.push(binning_text(b));
    }
    what
}

/// 照数据新写一张。
pub(super) fn create(kind: &str, feed: &Feed, w: &Wish<'_>) -> Plain<Drawn> {
    let names: Vec<String> = feed.series.iter().map(|v| v.name.clone()).collect();
    let look = wished(w, &names)?;
    let plan = ex::plan(
        &Facts {
            kind,
            names: &names,
            values: feed.series.first().map(|v| v.values.as_slice()),
            grouped: feed.cats.is_some(),
        },
        &look,
        &nth,
    )
    .map_err(|all| all.join("；"))?;
    let spots: Vec<usize> = (0..names.len()).collect();
    let xml = look::applied(
        &make::chart_xml(kind, feed),
        kind,
        &spots,
        &plan,
        look::Host::default(),
        false,
    )?;
    let xml = look::dressed(&xml, kind, look::Host::default())?;
    Ok(Drawn {
        what: told(&plan, &look, &names),
        warnings: renamed_note(&plan, false),
        names,
        xml,
    })
}

fn renamed_note(plan: &ex::Plan, linked: bool) -> Vec<String> {
    let any = linked && plan.series.iter().any(|s| s.rename.is_some());
    any.then(|| "系列名原来跟着格子走，改成了写死的字".to_string())
        .into_iter()
        .collect()
}

/// 引用里的格子：每一列（横着数时每一行）从上到下。认不出、太大的交 `None`。
fn block(
    cells: &mut Cells<'_>,
    reference: Option<&String>,
    by_rows: bool,
) -> Result<Option<Vec<Vec<Option<crate::Cell>>>>> {
    let Some((sheet, area)) = reference.and_then(|r| {
        let (s, range) = crate::formula::split_sheet(r)?;
        Some((s, Area::parse(range)?))
    }) else {
        return Ok(None);
    };
    let (rows, cols) = (
        area.first_row..=area.last_row,
        area.first_col..=area.last_col,
    );
    let big = u64::from(area.last_row - area.first_row + 1)
        * u64::from(area.last_col - area.first_col + 1)
        > u64::from(MAX_POINTS) * 16;
    if big {
        return Ok(None);
    }
    let Ok(s) = cells.sheet(&sheet) else {
        return Ok(None);
    };
    let get = |c: u32, r: u32| s.cell(c, r).cloned();
    Ok(Some(if by_rows {
        rows.map(|r| cols.clone().map(|c| get(c, r)).collect())
            .collect()
    } else {
        cols.map(|c| rows.clone().map(|r| get(c, r)).collect())
            .collect()
    }))
}

/// 改一张：先换数据，再改样子。`pairs` 是按名字对系列。
pub(super) fn edit(
    cells: &mut Cells<'_>,
    xml: &str,
    old: &read::Doc,
    feed: Option<&Feed>,
    by_name: bool,
    w: &Wish<'_>,
) -> Result<Plain<Drawn>> {
    let first = &old.series[0];
    let mut warnings = vec![];
    let mut out = xml.to_string();
    let mut now = old.clone();
    let mut values = first.cached.then(|| first.values.clone());
    if let Some(feed) = feed {
        // Excel 自己写的图没有缓存：原来每个点叫什么照格子读。
        let mut paths = match ex::paths(&first.levels) {
            Ok(p) => p,
            Err(why) => return Ok(Err(why)),
        };
        if paths.is_empty()
            && let Some(all) = block(cells, first.cats_ref.as_ref(), first.by_rows)?
        {
            let levels: Vec<Vec<Option<String>>> = all
                .iter()
                .map(|l| {
                    l.iter()
                        .map(|c| c.as_ref().map(|c| c.display()).filter(|t| !t.is_empty()))
                        .collect()
                })
                .collect();
            paths = match ex::paths(&levels) {
                Ok(p) => p,
                Err(why) => return Ok(Err(why)),
            };
        }
        let names: Vec<String> = feed.series.iter().map(|v| v.name.clone()).collect();
        let from = if by_name || !renew::several(&old.kind) {
            let (from, more) = renew::pairs(old, &names, true);
            warnings.extend(more);
            from
        } else {
            (0..names.len())
                .map(|k| (k < old.series.len()).then_some(k))
                .collect()
        };
        out = match renew::refed(
            &out,
            old,
            &paths,
            feed,
            &from,
            w.subtotals.is_some(),
            &mut warnings,
        ) {
            Ok(x) => x,
            Err(why) => return Ok(Err(why)),
        };
        now = match read::doc(&out, &|_| None) {
            Ok(d) => d,
            Err(why) => return Ok(Err(why)),
        };
        values = Some(feed.series[0].values.clone());
    } else if values.is_none()
        && let Some(all) = block(cells, first.vals_ref.as_ref(), first.by_rows)?
        && let [one] = all.as_slice()
    {
        values = Some(
            one.iter()
                .map(|c| c.as_ref().and_then(|c| number(&c.value)))
                .collect(),
        );
    }
    let names: Vec<String> = now.series.iter().map(|s| s.name.clone()).collect();
    Ok((|| {
        let look = wished(w, &names)?;
        let plan = ex::plan(
            &Facts {
                kind: &now.kind,
                names: &names,
                values: values.as_deref(),
                grouped: now.grouped,
            },
            &look,
            &nth,
        )
        .map_err(|all| all.join("；"))?;
        let spots: Vec<usize> = now.series.iter().map(|s| s.at).collect();
        let host = look::Host::of(&out)?;
        warnings.extend(renamed_note(&plan, true));
        Ok(Drawn {
            xml: look::applied(&out, &now.kind, &spots, &plan, host, false)?,
            what: told(&plan, &look, &names),
            names,
            warnings,
        })
    })())
}
