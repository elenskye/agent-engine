//! 新式图表走的那条路：[`create`](super::create)、[`edit`](super::edit)、[`set_data`](super::set_data) 分过来。
//! XML 怎么写在 [`ex`]，内嵌工作簿照旧归 [`sheet`]。
use super::data::Data;
use super::ex::look::{self, Host};
use super::ex::{self, Facts, build, read, renew};
use super::sheet::{self, Grid, REPLACE, Refs};
use super::{Done, Look, MAX_CHART_XML, Part, Stop, Style};
use crate::{Cancel, Error, verify};

fn names(doc: &read::Doc) -> Vec<String> {
    doc.series.iter().map(|s| s.name.clone()).collect()
}

fn spots(doc: &read::Doc) -> Vec<usize> {
    doc.series.iter().map(|s| s.at).collect()
}

/// 读懂，挡下改不了的。
fn editable(xml: &str) -> Done<read::Doc> {
    let doc = read::doc(xml, &|_| None)?;
    match &doc.why {
        Some(why) => Err(why.clone().into()),
        None => Ok(doc),
    }
}

/// 交出去之前的核对。
fn checked(
    before: Option<&str>,
    xml: &str,
    workbook: Option<&[u8]>,
    cancel: Option<&Cancel>,
) -> Done<()> {
    crate::cancel::check(cancel)?;
    if xml.len() > MAX_CHART_XML {
        return Err(Error::too_large(MAX_CHART_XML as u64).into());
    }
    // 原来就有的毛病别怪这次改动。
    if before.is_none_or(|b| verify::chart_xml(b, true).is_ok()) {
        verify::chart_xml(xml, true)?;
    }
    if workbook.is_some() {
        verify::chart_series(xml, workbook, cancel)?;
    }
    Ok(())
}

pub(super) fn create(
    kind: &str,
    data: &Data,
    look: &Look,
    style: &Style,
    cancel: Option<&Cancel>,
) -> Done<Part> {
    data.fits(kind)?;
    data.check_size(0, cancel)?;
    let grid = Grid {
        levels: data.levels().len() as u32,
        ..Grid::fresh()
    };
    let feed = data.feed(&grid);
    let facts = Facts {
        kind,
        names: &data.names,
        values: feed.series.first().map(|s| s.values.as_slice()),
        grouped: feed.cats.is_some(),
    };
    let plan = ex::plan(&facts, look, &|n| super::look::pick(&data.names, n))?;
    let host = Host {
        rich: true,
        size: Some(style.size),
    };
    // 新图的系列名就在 data 的表头里，改名没有意义。
    if plan.series.iter().any(|s| s.rename.is_some()) {
        return Err(Stop::from(
            "新建时不用 rename：系列名直接写在 data 的表头里".to_string(),
        ));
    }
    let base = build::chart_xml(kind, &feed);
    let spots: Vec<usize> = (0..data.names.len()).collect();
    let xml = look::applied(&base, kind, &spots, &plan, host, true)?;
    let xml = look::dressed(&xml, kind, host)?;
    let workbook = sheet::new_workbook(data, None, &[], false, cancel)?;
    checked(None, &xml, Some(&workbook), cancel)?;
    verify::chart_ex::created(&xml, kind, &asked(look))?;
    Ok(Part {
        xml,
        workbook: Some(workbook),
        notes: vec![],
    })
}

pub(super) fn edit(
    xml: &str,
    workbook: Option<&[u8]>,
    kind: Option<&str>,
    look: &Look,
    cancel: Option<&Cancel>,
) -> Done<Part> {
    let doc = editable(xml)?;
    if let Some(k) = kind.map(str::trim).filter(|k| *k != doc.kind) {
        return Err(format!(
            "{}不能改成别的图型（写的是「{k}」）：{REPLACE}",
            crate::chart::model::kind_label(&doc.kind)
        )
        .into());
    }
    let names = names(&doc);
    let first = doc.series.first();
    let facts = Facts {
        kind: &doc.kind,
        names: &names,
        values: first.filter(|s| s.cached).map(|s| s.values.as_slice()),
        grouped: doc.grouped,
    };
    let plan = ex::plan(&facts, look, &|n| super::look::pick(&names, n))?;
    let host = Host::of(xml)?;
    let out = look::applied(xml, &doc.kind, &spots(&doc), &plan, host, true)?;
    let out = look::restore_ink(&out)?;
    let mut heads = vec![];
    for s in &plan.series {
        if let (Some(new), Some(at)) = (&s.rename, &doc.series[s.at].name_ref) {
            heads.push((at.clone(), new.clone()));
        }
    }
    let book = match (workbook, heads.is_empty()) {
        (Some(bytes), false) => Some(sheet::rename(bytes, &heads, cancel)?),
        (None, false) => {
            return Err("系列名来自内嵌工作簿，却读不到它，不能改名"
                .to_string()
                .into());
        }
        _ => None,
    };
    checked(Some(xml), &out, book.as_deref(), cancel)?;
    verify::chart_ex::edited(xml, &out, &asked(look))?;
    Ok(Part {
        xml: out,
        workbook: book,
        notes: vec![],
    })
}

/// 核对用的写法。
fn asked(look: &Look) -> verify::chart_ex::Asked<'_> {
    use verify::chart_ex::{Asked, LabelAsk, SeriesAsk};
    Asked {
        title: look.title.as_deref(),
        legend: look.legend.as_deref(),
        axes: look
            .axes
            .iter()
            .map(|a| {
                (
                    a.axis.as_str(),
                    a.title.as_deref(),
                    a.number_format.as_deref(),
                )
            })
            .collect(),
        series: look
            .series
            .iter()
            .map(|s| SeriesAsk {
                name: s.name.clone(),
                color: s.color.as_deref(),
                rename: s.rename.as_deref(),
                boxes: s.box_whisker.as_ref(),
            })
            .collect(),
        labels: look
            .labels
            .iter()
            .map(|l| LabelAsk {
                name: l.series.clone(),
                show: l.show.clone(),
                pos: l.position.clone(),
                format: l.number_format.clone(),
            })
            .collect(),
        merge: true,
        subtotals: look.subtotals.as_deref(),
        binning: look.binning.as_ref(),
    }
}

pub(super) fn set_data(
    xml: &str,
    workbook: Option<&[u8]>,
    data: &Data,
    subtotals: Option<&[u32]>,
    cancel: Option<&Cancel>,
) -> Done<Part> {
    let doc = editable(xml)?;
    data.fits(&doc.kind)?;
    let (from, mut notes) = renew::pairs(&doc, &data.names, false);
    let external = crate::xml::patch::parse(xml)
        .is_some_and(|r| r.path(&["chartData", "externalData"]).is_some());
    if workbook.is_none() && external {
        return Err(format!(
            "图表连着工作簿，却读不到它（外链的文件，或内嵌的丢了），不能只换数据：{REPLACE}"
        )
        .into());
    }
    let place = match workbook {
        None => None,
        Some(_) => {
            let refs: Vec<Refs> = doc
                .series
                .iter()
                .map(|s| Refs {
                    name: s.name_ref.clone(),
                    cats: s.cats_ref.clone(),
                    values: s.vals_ref.clone(),
                })
                .collect();
            Some(sheet::locate(&refs, true)?)
        }
    };
    let grid = Grid {
        levels: data.levels().len() as u32,
        ..place.as_ref().map_or_else(Grid::fresh, |p| p.grid.clone())
    };
    let feed = data.feed(&grid);
    let first = &doc.series[0];
    let mut old = ex::paths(&first.levels)?;
    if old.is_empty()
        && let (Some(bytes), Some(p)) = (workbook, &place)
        && p.grid.levels > 0
    {
        let grid = &p.grid;
        if grid.levels as usize * p.points > super::info::MAX_TOTAL {
            return Err("工作簿分类点数超限".to_string().into());
        }
        let mut open = crate::Open::new("图表.xlsx");
        open.cancel = cancel;
        let sheet = crate::Book::open(bytes, &open)?.sheet(&grid.sheet)?;
        let mut levels = vec![];
        for line in 0..grid.levels {
            let mut level = vec![];
            for pos in 1..=p.points as u32 {
                crate::cancel::check(cancel)?;
                let (c, r) = grid.at(line, pos);
                level.push(
                    sheet
                        .cell(c, r)
                        .map(|cell| cell.display())
                        .filter(|t| !t.is_empty()),
                );
            }
            levels.push(level);
        }
        old = ex::paths(&levels)?;
    }
    let reset = subtotals.is_some();
    let mut out = renew::refed(xml, &doc, &old, &feed, &from, reset, &mut notes)?;
    if let Some(all) = subtotals {
        if doc.kind != "waterfall" || all.iter().any(|n| *n == 0 || *n as usize > data.points()) {
            return Err("小计只用于瀑布图，位置要在新数据里".to_string().into());
        }
        let indexes: Vec<_> = all.iter().map(|n| n - 1).collect();
        out = look::subtotals(&out, first.at, &indexes)?;
    }
    let book = match (workbook, &place) {
        (Some(bytes), Some(p)) => sheet::rewrite(bytes, p, data, None, &from, cancel)?,
        _ => {
            let formats: Vec<Option<String>> = from
                .iter()
                .map(|o| doc.series[o.unwrap_or(0)].format.clone())
                .collect();
            sheet::new_workbook(data, None, &formats, false, cancel)?
        }
    };
    let out = look::restore_ink(&out)?;
    checked(Some(xml), &out, Some(&book), cancel)?;
    verify::chart_ex::renewed(xml, &out, workbook, subtotals)?;
    Ok(Part {
        xml: out,
        workbook: Some(book),
        notes,
    })
}
