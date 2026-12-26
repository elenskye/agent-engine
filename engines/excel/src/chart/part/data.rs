//! 认一份数据：首行系列名、首列分类（散点图是 x），都是字；空串是缺值。毛病一次列全，说第几行第几格。
use super::sheet::Grid;
use super::{KINDS, MAX_COLS, MAX_ROWS, ex, unknown_kind};
use crate::chart::build::{Cat, Series};

/// 一次最多列这么多处毛病，多的只说还有几处。
const MAX_PROBLEMS: usize = 20;

fn cropped(mut bad: Vec<String>) -> Vec<String> {
    let more = bad.len().saturating_sub(MAX_PROBLEMS);
    if more > 0 {
        bad.truncate(MAX_PROBLEMS);
        bad.push(format!("还有 {more} 处"));
    }
    bad
}

/// 校验过的一份数据。
#[derive(Debug, Clone, PartialEq)]
pub struct Data {
    /// 左上角那格：分类的名字，可以是空的。
    pub(super) corner: String,
    pub(super) names: Vec<String>,
    /// 分类的原字（散点图是 x 的原字）；空串是没有分类名。
    pub(super) cats: Vec<String>,
    /// 每个系列的值，和 `cats` 一样长。
    pub(super) vals: Vec<Vec<Option<f64>>>,
    /// 第一列之后还有的分类列（旭日图、树状图的下级），一级一列：(表头, 每行的字)。
    pub(super) more: Vec<(String, Vec<String>)>,
    /// 没有分类列（直方图、箱线图）：`cats` 全是空的，只用来数点。
    pub(super) bare: bool,
}

/// 一个数：可以带正负号、小数、科学记数；千分位、单位、百分号都不收。
pub(super) fn number(s: &str) -> Option<f64> {
    let ok = s.chars().any(|c| c.is_ascii_digit())
        && s.chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E'));
    ok.then(|| s.parse::<f64>().ok())
        .flatten()
        .filter(|x| x.is_finite())
        // -0 写进缓存是「-0」，Excel 里是 0
        .map(|x| if x == 0.0 { 0.0 } else { x })
}

impl Data {
    /// `kind` 是图型（组合图写主要的那种，或者 `combo`）：饼图只能一个系列，散点图的 x 要全是数。
    pub fn parse(rows: &[Vec<String>], kind: &str) -> Result<Data, Vec<String>> {
        let kind = kind.trim();
        if super::is_extended(kind) {
            return Data::parse_extended(rows, kind);
        }
        let mut bad: Vec<String> = vec![];
        if !KINDS.contains(&kind) && kind != "combo" {
            bad.push(unknown_kind(kind));
        }
        let width = rows.first().map_or(0, Vec::len);
        if rows.len() < 2 || width < 2 {
            bad.push(
                "data 至少要两行两列：第一行是系列名，第一列是分类（左上角那格留空或写分类的名字）"
                    .into(),
            );
            return Err(bad);
        }
        if rows.len() > MAX_ROWS {
            bad.push(format!(
                "data 有 {} 行，最多 {MAX_ROWS} 行（算上系列名那行）",
                rows.len()
            ));
        }
        if width > MAX_COLS {
            bad.push(format!(
                "data 有 {width} 列，最多 {MAX_COLS} 列（算上分类那列）"
            ));
        }
        if !bad.is_empty() {
            return Err(bad);
        }
        let mut out = Data {
            corner: String::new(),
            names: vec![],
            cats: vec![],
            vals: vec![vec![]; width - 1],
            more: vec![],
            bare: false,
        };
        let mut any = false;
        for (r, row) in rows.iter().enumerate() {
            if row.len() != width {
                bad.push(format!(
                    "第 {} 行有 {} 格，第 1 行有 {width} 格：每行要一样多，缺值写空字符串",
                    r + 1,
                    row.len()
                ));
                continue;
            }
            for (c, cell) in row.iter().enumerate() {
                let here = format!("第 {} 行第 {} 格", r + 1, c + 1);
                let text = cell.trim().replace("\r\n", "\n").replace('\r', "\n");
                if let Err(why) = crate::xml::text_ok(&text) {
                    bad.push(format!("{here}{why}"));
                    continue;
                }
                match (r, c) {
                    (0, 0) => out.corner = text,
                    (0, _) if text.is_empty() => bad.push(format!("{here}是空的：系列要有名字")),
                    (0, _) => out.names.push(text),
                    (_, 0) => out.cats.push(text),
                    (_, _) if text.is_empty() => out.vals[c - 1].push(None),
                    (_, _) => match number(&text) {
                        Some(x) => {
                            any = true;
                            out.vals[c - 1].push(Some(x));
                        }
                        None => bad.push(format!("{here}『{text}』不是数字")),
                    },
                }
            }
        }
        if bad.is_empty() && !any {
            bad.push("data 里一个数都没有".into());
        }
        if bad.is_empty() {
            out.fits(kind)?;
            return Ok(out);
        }
        Err(cropped(bad))
    }

    /// 新式图表的数据：前几列是分类由图型定（[`ex::shape`]），后面每列一个系列。
    fn parse_extended(rows: &[Vec<String>], kind: &str) -> Result<Data, Vec<String>> {
        let width = rows.first().map_or(0, Vec::len);
        if rows.len() < 2 || width == 0 {
            return Err(vec!["data 至少要两行：第一行是表头，下面是数据".into()]);
        }
        if rows.len() > MAX_ROWS || width > MAX_COLS {
            return Err(vec![format!(
                "data 有 {} 行 {width} 列，最多 {MAX_ROWS} 行（算上表头）、{MAX_COLS} 列",
                rows.len()
            )]);
        }
        let mut bad = vec![];
        let mut cells: Vec<Vec<String>> = vec![];
        for (r, row) in rows.iter().enumerate() {
            if row.len() != width {
                bad.push(format!(
                    "第 {} 行有 {} 格，第 1 行有 {width} 格：每行要一样多，缺值写空字符串",
                    r + 1,
                    row.len()
                ));
                continue;
            }
            cells.push(
                row.iter()
                    .enumerate()
                    .map(|(c, cell)| {
                        let text = cell.trim().replace("\r\n", "\n").replace('\r', "\n");
                        if let Err(why) = crate::xml::text_ok(&text) {
                            bad.push(format!("第 {} 行第 {} 格{why}", r + 1, c + 1));
                        }
                        text
                    })
                    .collect(),
            );
        }
        if !bad.is_empty() {
            return Err(cropped(bad));
        }
        let wordy = cells[1..]
            .iter()
            .any(|row| !row[0].is_empty() && number(&row[0]).is_none());
        let levels = ex::shape(kind, width, wordy).map_err(|why| vec![why])?;
        let column =
            |c: usize| -> Vec<String> { cells[1..].iter().map(|r| r[c].clone()).collect() };
        let mut out = Data {
            corner: String::new(),
            names: vec![],
            cats: vec![String::new(); cells.len() - 1],
            vals: vec![],
            more: vec![],
            bare: levels == 0,
        };
        for c in 0..levels {
            if c == 0 {
                out.corner = cells[0][0].clone();
                out.cats = column(0);
            } else {
                out.more.push((cells[0][c].clone(), column(c)));
            }
        }
        for c in levels..width {
            if cells[0][c].is_empty() {
                bad.push(format!("第 1 行第 {} 格是空的：每列数要有表头", c + 1));
            }
            out.names.push(cells[0][c].clone());
            let mut vals = vec![];
            for (r, row) in cells.iter().enumerate().skip(1) {
                let text = row[c].as_str();
                let value = number(text);
                if value.is_none() && !text.is_empty() {
                    bad.push(format!("第 {} 行第 {} 格『{text}』不是数字", r + 1, c + 1));
                }
                vals.push(value);
            }
            out.vals.push(vals);
        }
        if bad.is_empty() {
            bad.extend(ex::values_ok(kind, &out.names, &out.vals));
        }
        if bad.is_empty() {
            Ok(out)
        } else {
            Err(cropped(bad))
        }
    }

    /// 分类列：(表头, 每行的字)，上级在前。
    pub(super) fn levels(&self) -> Vec<(&str, &[String])> {
        if self.bare {
            return vec![];
        }
        std::iter::once((self.corner.as_str(), self.cats.as_slice()))
            .chain(self.more.iter().map(|(h, c)| (h.as_str(), c.as_slice())))
            .collect()
    }

    /// 表头那一行：分类的，再是系列的。
    pub(super) fn heads(&self) -> Vec<&str> {
        self.levels()
            .iter()
            .map(|l| l.0)
            .chain(self.names.iter().map(String::as_str))
            .collect()
    }

    /// 新式图表要的一份数据：引用按 `grid`。
    pub(super) fn feed(&self, grid: &Grid) -> ex::Feed {
        let n = self.points() as u32;
        let levels = self.levels();
        ex::Feed {
            cats: (!levels.is_empty()).then(|| ex::Cats {
                reference: grid.cats(n),
                by_rows: grid.by_rows,
                levels: levels
                    .iter()
                    .map(|(_, c)| {
                        c.iter()
                            .map(|t| Some(t.clone()).filter(|t| !t.is_empty()))
                            .collect()
                    })
                    .collect(),
            }),
            series: (0..self.names.len())
                .map(|k| ex::Vals {
                    name_ref: Some(grid.name(k as u32)),
                    name: self.names[k].clone(),
                    reference: grid.values(k as u32, n),
                    by_rows: grid.by_rows,
                    values: self.vals[k].clone(),
                    format: None,
                })
                .collect(),
        }
    }

    /// 有几个系列。
    pub fn series_count(&self) -> usize {
        self.names.len()
    }

    /// 每个系列有几个点。
    pub fn points(&self) -> usize {
        self.cats.len()
    }

    /// 核对写出来的系列名、数值和分类个数与这份已校验的数据一致。
    /// 分类可能按原图的日期或数字格式显示，其实际引用、缓存和工作簿另用 chart_part 核对。
    pub fn matches_series(&self, info: &super::Info) -> bool {
        info.complete
            && info.series.len() == self.series_count()
            && info
                .series
                .iter()
                .zip(self.names.iter().zip(&self.vals))
                .all(|(s, (name, values))| {
                    &s.name == name
                        && &s.values == values
                        && s.categories.len() == if self.bare { 0 } else { self.points() }
                })
    }

    /// 能画成这种图吗。
    pub(super) fn fits(&self, kind: &str) -> Result<(), Vec<String>> {
        let mut bad = vec![];
        let levels = self.levels().len();
        if super::is_extended(kind) {
            let want =
                ex::shape(kind, levels + self.names.len(), !self.bare).map_err(|why| vec![why])?;
            if want != levels {
                return Err(vec![format!(
                    "data 的分类列数不合{}",
                    crate::chart::model::kind_label(kind)
                )]);
            }
            let bad = ex::values_ok(kind, &self.names, &self.vals);
            return if bad.is_empty() { Ok(()) } else { Err(bad) };
        }
        if levels != 1 {
            return Err(vec!["这种图的分类只能有一列".into()]);
        }
        if kind == "pie" && self.names.len() != 1 {
            bad.push(format!(
                "饼图只能有一个系列（data 里有 {} 个）",
                self.names.len()
            ));
        }
        if kind == "scatter" {
            for (i, x) in self.cats.iter().enumerate() {
                if number(x).is_none() {
                    bad.push(if x.is_empty() {
                        format!("第 {} 行第 1 格是空的：散点图的 x 每行都要有", i + 2)
                    } else {
                        format!("第 {} 行第 1 格『{x}』不是数字：散点图的 x 要全是数", i + 2)
                    });
                }
            }
        }
        if bad.is_empty() { Ok(()) } else { Err(bad) }
    }

    /// 缓存会为每个系列重复分类；扩展 XML 前先限制预计的部件大小。
    pub(super) fn check_size(
        &self,
        original: usize,
        cancel: Option<&crate::Cancel>,
    ) -> Result<(), crate::Error> {
        let escaped = |s: &str| {
            s.bytes()
                .map(|b| match b {
                    b'&' => 5,
                    b'<' | b'>' => 4,
                    _ => 1,
                })
                .sum::<usize>()
        };
        let cats = self
            .cats
            .iter()
            .chain(self.more.iter().flat_map(|(_, c)| c))
            .map(|c| escaped(c) + 128)
            .sum::<usize>();
        let mut bytes = original + 16 * 1024;
        for name in &self.names {
            crate::cancel::check(cancel)?;
            bytes += escaped(name) + cats + self.points() * 400 + 4096;
            if bytes > super::MAX_CHART_XML {
                return Err(crate::Error::too_large(super::MAX_CHART_XML as u64));
            }
        }
        Ok(())
    }

    /// 写成 `grid` 那一块的系列：引用、缓存。`cats` 是分类当数写时的 (数, 格式码)，没有就写成字。
    pub(super) fn series_at(
        &self,
        grid: &Grid,
        cats: Option<(Vec<Option<f64>>, Option<String>)>,
        cancel: Option<&crate::Cancel>,
    ) -> crate::Result<Vec<Series>> {
        let n = self.points() as u32;
        let (nums, format) = match cats {
            Some((x, f)) => (Some(x), f),
            None => (None, None),
        };
        let cat = Cat {
            reference: grid.cats(n),
            nums,
            texts: self
                .cats
                .iter()
                .map(|t| Some(t.clone()).filter(|t| !t.is_empty()))
                .collect(),
            format,
        };
        (0..self.names.len())
            .map(|k| {
                crate::cancel::check(cancel)?;
                Ok(Series {
                    name_ref: grid.name(k as u32),
                    name: self.names[k].clone(),
                    cat: Some(cat.clone()),
                    val_ref: grid.values(k as u32, n),
                    vals: self.vals[k].clone(),
                    format: None,
                })
            })
            .collect()
    }

    /// 新建时的系列：在 [`SHEET`](super::SHEET) 上从 A1 起；散点图的 x 是数，别的分类一律是字。
    pub(super) fn series(
        &self,
        kind: &str,
        cancel: Option<&crate::Cancel>,
    ) -> crate::Result<Vec<Series>> {
        let xs = (kind == "scatter").then(|| (self.xs(), None));
        self.series_at(&Grid::fresh(), xs, cancel)
    }

    /// 散点图的 x（`fits` 过了的都是数）。
    pub(super) fn xs(&self) -> Vec<Option<f64>> {
        self.cats.iter().map(|t| number(t)).collect()
    }
}
