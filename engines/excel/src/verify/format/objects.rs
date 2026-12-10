//! 设格式之后表上对象的核对：合并格、条件格式、数据验证、筛选（藏了哪些行）、工作簿里的筛选范围名称。
//! 预期从请求和原文件自己算（不借写入器 `format::write`），新文件用概况的读法（`objects.rs`、`xml::el`）另读一遍比。
//! 筛选按哪些行符合，用的是请求的读法（`format::filter_tests`，和 `excel_read` 的 `where` 同一套）；藏哪些行、
//! 原来因筛选藏的行怎么认、写成什么条件都在这里另算。

use super::{SheetXml, Styles};
use crate::addr::{Area, cell_name};
use crate::error::{Error, Result};
use crate::format::{Conditional, FilterWhere, FormatRequest, Validation, filter_tests, op_name};
use crate::objects::{AutoFilter, CfRule, DataCheck, Dxf, FilterColumn, FilterCond, SheetObjects};
use crate::verify::req::{areas as areas_of, to_last_row as filter_area};
use crate::xml::el::El;
use crate::{Book, Op, Row};
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::{BTreeMap, BTreeSet, HashMap};

fn fail() -> Error {
    Error::VerifyFailed
}

/// `extLst` 里除了条件格式那几个 `ext`（直属子元素有 `conditionalFormattings` 的）以外的原文，按先后连起来。
/// 改条件格式时这些一个字节都不该动。
fn ext_rest(raw: Option<&String>) -> Result<String> {
    let Some(raw) = raw else {
        return Ok(String::new());
    };
    let mut r = Reader::from_str(raw);
    let mut out = String::new();
    let mut depth = 0usize;
    // 当前这个 ext 从哪开始、里面有没有条件格式。
    let mut current: Option<(usize, bool)> = None;
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event().map_err(|_| fail())? {
            Event::Start(e) => {
                depth += 1;
                let local = e.local_name();
                match (depth, local.as_ref()) {
                    (2, "ext") => current = Some((at, false)),
                    (3, "conditionalFormattings") => {
                        if let Some(c) = current.as_mut() {
                            c.1 = true;
                        }
                    }
                    _ => {}
                }
            }
            Event::Empty(e) => {
                if depth == 1 && e.local_name().as_ref() == "ext" {
                    out.push_str(&raw[at..r.buffer_position() as usize]);
                }
            }
            Event::End(_) => {
                if depth == 2
                    && let Some((start, cf)) = current.take()
                    && !cf
                {
                    out.push_str(&raw[start..r.buffer_position() as usize]);
                }
                depth = depth.saturating_sub(1);
            }
            Event::Eof => return Ok(out),
            _ => {}
        }
    }
}

/// 表尾对象的读法（概况那一套）。
fn objects_of(tail: &BTreeMap<String, String>) -> Result<SheetObjects> {
    let mut o = SheetObjects::default();
    for (name, raw) in tail {
        if !matches!(
            name.as_str(),
            "conditionalFormatting" | "dataValidations" | "autoFilter" | "extLst"
        ) {
            continue;
        }
        // 同名的几个连起来了：包一层再拆开读
        let wrapped = El::parse(&format!("<w>{raw}</w>")).ok_or_else(fail)?;
        for el in &wrapped.kids {
            o.take(el);
        }
    }
    Ok(o)
}

fn dxfs_of(styles: Option<&Styles>) -> Vec<Dxf> {
    styles
        .and_then(|s| s.items.get("dxfs"))
        .map(|items| {
            items
                .iter()
                .map(|raw| El::parse(raw).map(|e| Dxf::from_el(&e)).unwrap_or_default())
                .collect()
        })
        .unwrap_or_default()
}

/// 公式比较用的写法：大写、去掉 `_xlfn.`、去掉开头的 `=`。
fn norm(f: &str) -> String {
    let t = f.trim();
    let t = t.strip_prefix('=').unwrap_or(t).trim();
    t.to_uppercase().replace("_XLFN.", "")
}

/// 文件里 `sqref` 的几块（整列、整行也认）；有认不出的一块就核对不过，不悄悄丢掉。
fn pieces(sqref: &str) -> Vec<Area> {
    crate::verify::req::sqref(sqref).unwrap_or_else(|| {
        vec![Area {
            first_col: 0,
            first_row: 0,
            last_col: 0,
            last_row: 0,
        }]
    })
}

/// `a` 去掉 `b` 剩下的（先按列切成左中右，中间那段再按行切成上下）。
fn cut(a: Area, b: &Area) -> Vec<Area> {
    if b.first_col > a.last_col
        || b.last_col < a.first_col
        || b.first_row > a.last_row
        || b.last_row < a.first_row
    {
        return vec![a];
    }
    let mut out = vec![];
    if a.first_col < b.first_col {
        out.push(Area {
            last_col: b.first_col - 1,
            ..a
        });
    }
    if a.last_col > b.last_col {
        out.push(Area {
            first_col: b.last_col + 1,
            ..a
        });
    }
    let mid = Area {
        first_col: a.first_col.max(b.first_col),
        last_col: a.last_col.min(b.last_col),
        ..a
    };
    if mid.first_row < b.first_row {
        out.push(Area {
            last_row: b.first_row - 1,
            ..mid
        });
    }
    if mid.last_row > b.last_row {
        out.push(Area {
            first_row: b.last_row + 1,
            ..mid
        });
    }
    out
}

fn left(x: &[Area], cuts: &[Area]) -> Vec<Area> {
    let mut rest = x.to_vec();
    for c in cuts {
        rest = rest.into_iter().flat_map(|a| cut(a, c)).collect();
    }
    rest
}

/// 两组范围盖住的格子一样。
fn same_cover(a: &[Area], b: &[Area]) -> bool {
    left(a, b).is_empty() && left(b, a).is_empty()
}

fn hex(c: &str) -> Option<String> {
    let t = c.trim();
    let t = t.strip_prefix('#').unwrap_or(t);
    (!t.is_empty()).then(|| format!("#{}", t.to_uppercase()))
}

/// sheetPr 的属性（除 filterMode）、有没有 filterMode、子元素。
type PrParts = (Vec<(String, String)>, bool, Vec<El>);

/// 核对表上对象要的东西：新旧样式表的差异格式，读的一侧打开的原文件（筛选、日期要）。
pub(super) struct Ctx<'a> {
    before: &'a [u8],
    open: &'a crate::Open<'a>,
    old_dxfs: Vec<Dxf>,
    new_dxfs: Vec<Dxf>,
    book: Option<Book>,
    /// 筛选动过的表：(第几张, 新的范围；`None` 是去掉)。
    filters: Vec<(usize, Option<Area>)>,
}

impl<'a> Ctx<'a> {
    pub(super) fn new(
        before: &'a [u8],
        open: &'a crate::Open<'a>,
        old: &Option<Styles>,
        new: &Styles,
    ) -> Result<Ctx<'a>> {
        Ok(Ctx {
            before,
            open,
            old_dxfs: dxfs_of(old.as_ref()),
            new_dxfs: dxfs_of(Some(new)),
            book: None,
            filters: vec![],
        })
    }

    fn book(&mut self) -> Result<&Book> {
        if self.book.is_none() {
            self.book = Some(Book::open(self.before, self.open).map_err(|_| fail())?);
        }
        Ok(self.book.as_ref().expect("刚打开"))
    }

    /// 一张表上的对象。交回这张表改完该隐藏的行。
    pub(super) fn sheet(
        &mut self,
        name: &str,
        i: usize,
        a: &SheetXml,
        b: &SheetXml,
        request: &FormatRequest,
        on_this: &dyn Fn(&str) -> bool,
    ) -> Result<BTreeSet<u32>> {
        let hidden: BTreeSet<u32> = a
            .rows
            .iter()
            .filter(|(_, r)| {
                r.other
                    .get("hidden")
                    .is_some_and(|v| v == "1" || v == "true")
            })
            .map(|(&n, _)| n)
            .collect();
        let same = |k: &str| a.tail.get(k) == b.tail.get(k);
        // 改过的合并格、数据验证：`count` 写了就要等于实际的条数。
        for (outer, inner) in [
            ("mergeCells", "mergeCell"),
            ("dataValidations", "dataValidation"),
        ] {
            if !same(outer)
                && let Some(raw) = b.tail.get(outer)
            {
                let el = El::parse(raw).ok_or_else(fail)?;
                if let Some(n) = el.attr("count")
                    && n.trim().parse::<usize>().ok() != Some(el.all(inner).count())
                {
                    return Err(fail());
                }
            }
        }
        let merges: Vec<&crate::format::MergeRange> = request
            .merge
            .iter()
            .chain(&request.unmerge)
            .filter(|m| on_this(&m.sheet))
            .collect();
        if merges.is_empty() {
            if !same("mergeCells") {
                return Err(fail());
            }
        } else {
            self.merges(a, b, request, on_this)?;
        }
        let cf: Vec<&Conditional> = request
            .conditional
            .iter()
            .filter(|c| on_this(&c.sheet))
            .collect();
        let old_objects = objects_of(&a.tail)?;
        let new_objects = objects_of(&b.tail)?;
        if cf.is_empty() {
            if !same("conditionalFormatting") || !same("extLst") {
                return Err(fail());
            }
        } else {
            let date1904 = self.book()?.date1904;
            self.conditional(&old_objects, &new_objects, &cf, date1904)?;
            if ext_rest(a.tail.get("extLst"))? != ext_rest(b.tail.get("extLst"))? {
                return Err(fail());
            }
        }
        let dv: Vec<&Validation> = request
            .validation
            .iter()
            .filter(|v| on_this(&v.sheet))
            .collect();
        if dv.is_empty() {
            if !same("dataValidations") {
                return Err(fail());
            }
        } else {
            let date1904 = self.book()?.date1904;
            validation(&old_objects, &new_objects, &dv, date1904)?;
        }
        match request.filter.iter().find(|f| on_this(&f.sheet)) {
            None => {
                if !same("autoFilter") || !same("sheetPr") {
                    return Err(fail());
                }
                Ok(hidden)
            }
            Some(f) => self.filter(name, i, a, b, &old_objects, &new_objects, f, hidden),
        }
    }

    fn merges(
        &self,
        a: &SheetXml,
        b: &SheetXml,
        request: &FormatRequest,
        on_this: &dyn Fn(&str) -> bool,
    ) -> Result<()> {
        let mut want: Vec<Area> = a.merged.clone();
        for u in request.unmerge.iter().filter(|u| on_this(&u.sheet)) {
            let area = crate::verify::req::area(&u.range).ok_or_else(fail)?;
            want.retain(|m| cut(*m, &area) == vec![*m]);
        }
        for m in request.merge.iter().filter(|m| on_this(&m.sheet)) {
            want.push(Area::parse(&m.range).ok_or_else(fail)?);
        }
        let key = |v: &[Area]| {
            let mut k: Vec<String> = v.iter().map(Area::to_string).collect();
            k.sort();
            k
        };
        if key(&want) != key(&b.merged) {
            return Err(fail());
        }
        Ok(())
    }

    /// 条件格式：新加的排在最前（照请求的先后，优先级 1、2……），原有的优先级往后挪；删的没了，改的照请求换。
    fn conditional(
        &self,
        old: &SheetObjects,
        new: &SheetObjects,
        ops: &[&Conditional],
        date1904: bool,
    ) -> Result<()> {
        let k = ops.iter().filter(|c| c.rule.is_none()).count() as i64;
        let canon = |mut r: CfRule, dxfs: &[Dxf]| -> CfRule {
            r.sqref = {
                let mut p: Vec<String> = pieces(&r.sqref).iter().map(Area::to_string).collect();
                p.sort();
                p.join(" ")
            };
            r.formulas = r.formulas.iter().map(|f| norm(f)).collect();
            if r.own_dxf.is_none() {
                r.own_dxf = r.dxf.and_then(|i| dxfs.get(i as usize)).cloned();
            }
            // 空的差异格式（写入时给悬空的号补的 `<dxf/>`）和指着不存在的号一样：没有样子
            if r.own_dxf.as_ref().is_some_and(|d| *d == Dxf::default()) {
                r.own_dxf = None;
            }
            r.dxf = None;
            if matches!(r.kind.as_str(), "colorScale" | "dataBar" | "iconSet") {
                r.own_dxf = None;
            }
            r
        };
        let old_canon: Vec<CfRule> = old
            .conditional
            .iter()
            .map(|r| canon(r.clone(), &self.old_dxfs))
            .collect();
        let mut adds = vec![];
        let mut rest = vec![];
        let mut edits: HashMap<usize, &Conditional> = HashMap::new();
        for c in ops {
            match c.rule {
                None => {
                    let areas = areas_of(c.range.as_deref().ok_or_else(fail)?).ok_or_else(fail)?;
                    adds.push(wanted(
                        c,
                        &areas,
                        Some(adds.len() as i64 + 1),
                        None,
                        false,
                        date1904,
                    )?);
                }
                Some(n) => {
                    edits.insert(n as usize, c);
                }
            }
        }
        for (n, r) in old_canon.into_iter().enumerate() {
            let n = n + 1;
            let priority = r.priority.map(|p| p + k);
            match edits.get(&n) {
                Some(c) if c.delete => {
                    if c.stop.is_some() || c.range.is_some() || c.kind.is_some() {
                        return Err(fail());
                    }
                }
                Some(c) if c.kind.is_some() => {
                    let areas = match &c.range {
                        Some(x) => areas_of(x).ok_or_else(fail)?,
                        None => pieces(&r.sqref),
                    };
                    rest.push(wanted(
                        c,
                        &areas,
                        priority,
                        r.own_dxf.clone(),
                        r.stop,
                        date1904,
                    )?);
                }
                Some(c) => rest.push(edited(r, c, priority, date1904)?),
                None => rest.push(CfRule { priority, ..r }),
            }
        }
        let got: Vec<CfRule> = new
            .conditional
            .iter()
            .map(|r| canon(r.clone(), &self.new_dxfs))
            .collect();
        let adds: Vec<CfRule> = adds.into_iter().map(|r| canon(r, &[])).collect();
        let rest: Vec<CfRule> = rest.into_iter().map(|r| canon(r, &[])).collect();
        if got.len() != adds.len() + rest.len() || got[..adds.len()] != adds[..] {
            return Err(fail());
        }
        let sorted = |v: &[CfRule]| {
            let mut k: Vec<String> = v.iter().map(|r| format!("{r:?}")).collect();
            k.sort();
            k
        };
        if sorted(&got[adds.len()..]) != sorted(&rest) {
            return Err(fail());
        }
        // 和主规则配对的扩展规则：主规则删了、换了种类的跟着没了；换了范围的跟着换；优先级一样往后挪。
        let mut want_partners = vec![];
        for p in &old.partners {
            let main = old
                .conditional
                .iter()
                .position(|r| !r.ext && r.ext_id.is_some() && r.ext_id == p.ext_id)
                .ok_or_else(fail)?;
            let mut p = canon(p.clone(), &self.old_dxfs);
            p.priority = p.priority.map(|x| x + k);
            match edits.get(&(main + 1)) {
                Some(c) if c.delete || c.kind.is_some() => continue,
                Some(c) if c.range.is_some() => {
                    let areas = areas_of(c.range.as_deref().unwrap_or("")).ok_or_else(fail)?;
                    p.sqref = sqref_text(&areas);
                }
                _ => {}
            }
            want_partners.push(canon(p, &[]));
        }
        let got_partners: Vec<CfRule> = new
            .partners
            .iter()
            .map(|r| canon(r.clone(), &self.new_dxfs))
            .collect();
        if sorted(&got_partners) != sorted(&want_partners) {
            return Err(fail());
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn filter(
        &mut self,
        name: &str,
        i: usize,
        a: &SheetXml,
        b: &SheetXml,
        old: &SheetObjects,
        new: &SheetObjects,
        f: &crate::format::Filter,
        hidden: BTreeSet<u32>,
    ) -> Result<BTreeSet<u32>> {
        let old_area = old.filter.as_ref().and_then(|x| Area::parse(&x.range));
        let mine = |r: &u32, area: Option<Area>| {
            area.is_some_and(|x| *r > x.first_row && *r <= x.last_row)
        };
        let by_filter: BTreeSet<u32> = hidden
            .iter()
            .copied()
            .filter(|r| mine(r, old_area))
            .collect();
        let mode = |on: bool| -> Result<()> {
            let attrs = |x: &SheetXml| -> Result<PrParts> {
                match x.tail.get("sheetPr") {
                    None => Ok((vec![], false, vec![])),
                    Some(raw) => {
                        let el = El::parse(raw).ok_or_else(fail)?;
                        let on = el.flag("filterMode").unwrap_or(false);
                        let rest = el
                            .attrs
                            .iter()
                            .filter(|(k, _)| k != "filterMode")
                            .cloned()
                            .collect();
                        Ok((rest, on, el.kids))
                    }
                }
            };
            let (x, _, xk) = attrs(a)?;
            let (y, now, yk) = attrs(b)?;
            if x != y || xk != yk || now != on {
                return Err(fail());
            }
            Ok(())
        };
        if f.range.trim().is_empty() {
            let Some(_) = old_area else {
                if a.tail.get("autoFilter") != b.tail.get("autoFilter")
                    || a.tail.get("sheetPr") != b.tail.get("sheetPr")
                {
                    return Err(fail());
                }
                return Ok(hidden);
            };
            if new.filter.is_some() {
                return Err(fail());
            }
            mode(false)?;
            self.filters.push((i, None));
            return Ok(hidden.difference(&by_filter).copied().collect());
        }
        let book = self.book()?;
        let bi = book.index(name).map_err(|_| fail())?;
        let sheet = book.sheet_at(bi).map_err(|_| fail())?;
        let rows: HashMap<u32, &Row> = sheet.rows.iter().map(|r| (r.row, r)).collect();
        let last = |c1: u32, c2: u32| {
            sheet
                .rows
                .iter()
                .filter(|r| {
                    r.cells
                        .iter()
                        .any(|c| c.col >= c1 && c.col <= c2 && !c.is_blank())
                })
                .map(|r| r.row)
                .max()
                .unwrap_or(0)
        };
        let area = filter_area(&f.range, last).ok_or_else(fail)?;
        let header: Vec<(u32, String)> = rows
            .get(&area.first_row)
            .map(|r| r.header())
            .unwrap_or_default()
            .into_iter()
            .filter(|(c, _)| *c >= area.first_col && *c <= area.last_col)
            .collect();
        let conds = f.conditions.clone().unwrap_or_default();
        let tests = filter_tests(&conds, &header, area).map_err(|_| fail())?;
        let date1904 = self.book()?.date1904;
        // 每列写成什么条件
        let mut by_col: BTreeMap<u32, Vec<&FilterWhere>> = BTreeMap::new();
        for (t, c) in tests.iter().zip(&conds) {
            by_col.entry(t.col).or_default().push(c);
        }
        let want = AutoFilter {
            range: area.to_string(),
            columns: by_col
                .iter()
                .map(|(col, cs)| FilterColumn {
                    col_id: col - area.first_col,
                    cond: expected_cond(cs, date1904),
                })
                .collect(),
        };
        if new.filter.as_ref() != Some(&want) {
            return Err(fail());
        }
        mode(!tests.is_empty())?;
        self.filters.push((i, Some(area)));
        let mut out = hidden.clone();
        for r in &by_filter {
            out.remove(r);
        }
        if tests.is_empty() {
            return Ok(out);
        }
        for r in area.first_row + 1..=area.last_row {
            let blank = Row {
                row: r,
                hidden: false,
                cells: vec![],
            };
            let row = rows.get(&r).copied().unwrap_or(&blank);
            let ok = tests.iter().all(|t| t.row_ok(row));
            let keep_hidden = hidden.contains(&r) && !by_filter.contains(&r);
            if !ok || keep_hidden {
                out.insert(r);
            } else {
                out.remove(&r);
            }
        }
        Ok(out)
    }

    /// 工作簿：只有筛选范围的名称（`_xlnm._FilterDatabase`）照筛选改了，别的名称和别处一字不变。
    pub(super) fn names(&self, old: &str, new: &str, sheets: &[String]) -> Result<()> {
        let (old_rest, old_names) = defined_names(old).ok_or_else(fail)?;
        let (new_rest, new_names) = defined_names(new).ok_or_else(fail)?;
        if old_rest != new_rest {
            return Err(fail());
        }
        let is_db = |n: &(String, Option<String>, bool, String), i: usize| {
            n.0.eq_ignore_ascii_case("_xlnm._FilterDatabase")
                && n.1.as_deref() == Some(&i.to_string())
        };
        let mut want: Vec<(String, Option<String>, bool, String)> = old_names
            .into_iter()
            .filter(|n| !self.filters.iter().any(|(i, _)| is_db(n, *i)))
            .collect();
        for (i, area) in &self.filters {
            if let Some(a) = area {
                want.push((
                    "_xlnm._FilterDatabase".into(),
                    Some(i.to_string()),
                    true,
                    format!("{}!{}", sheets[*i], a),
                ));
            }
        }
        // 筛选范围的指向比表名和范围（引号、`$` 不算）
        let canon = |mut v: Vec<(String, Option<String>, bool, String)>| {
            for n in v.iter_mut() {
                if n.0.eq_ignore_ascii_case("_xlnm._FilterDatabase")
                    && let Some((sheet, at)) = n.3.rsplit_once('!')
                {
                    let sheet = sheet
                        .strip_prefix('\'')
                        .and_then(|s| s.strip_suffix('\''))
                        .map_or(sheet.to_string(), |s| s.replace("''", "'"));
                    let at =
                        Area::parse(&at.replace('$', "")).map_or(at.to_string(), |x| x.to_string());
                    n.0 = "_xlnm._FilterDatabase".into();
                    n.3 = format!("{sheet}!{at}");
                }
            }
            v.sort();
            v
        };
        if canon(want) != canon(new_names) {
            return Err(fail());
        }
        Ok(())
    }
}

/// 请求里一列的条件在文件里该是什么样（概况的读法）。`=` 的值都是文字时是勾值；都是数（百分比、日期按工作簿的
/// 日期系统换成序号）时是一两个「等于」。
fn expected_cond(cs: &[&FilterWhere], date1904: bool) -> FilterCond {
    let escape = |s: &str| {
        let mut out = String::new();
        for ch in s.chars() {
            if matches!(ch, '*' | '?' | '~') {
                out.push('~');
            }
            out.push(ch);
        }
        out
    };
    let number = |s: &str| -> Option<String> {
        let t = s.trim();
        if let Ok(x) = t.parse::<f64>()
            && x.is_finite()
        {
            return Some(t.to_string());
        }
        if let Some(p) = t.strip_suffix('%')
            && let Ok(x) = p.trim().parse::<f64>()
        {
            return Some(crate::value::number_text(x / 100.0));
        }
        let serial = crate::value::parse_date(t)?;
        let serial = if date1904 {
            serial - crate::OFFSET_1904
        } else {
            serial
        };
        Some(crate::value::number_text(serial))
    };
    let value = |s: &str| -> String { number(s).unwrap_or_else(|| escape(s.trim())) };
    if let [one] = cs {
        match one.op {
            Op::Eq => {
                let values: Vec<String> = if one.values.is_empty() {
                    vec![one.value.trim().to_string()]
                } else {
                    one.values.iter().map(|v| v.trim().to_string()).collect()
                };
                let numbers: Vec<String> = values.iter().filter_map(|v| number(v)).collect();
                if numbers.is_empty() {
                    return FilterCond::Values {
                        values,
                        blank: false,
                        dates: false,
                    };
                }
                return FilterCond::Custom {
                    and: false,
                    items: numbers
                        .into_iter()
                        .map(|n| ("equal".to_string(), n))
                        .collect(),
                };
            }
            Op::Empty => {
                return FilterCond::Values {
                    values: vec![],
                    blank: true,
                    dates: false,
                };
            }
            _ => {}
        }
    }
    FilterCond::Custom {
        and: cs.len() == 2,
        items: cs
            .iter()
            .map(|c| {
                let v = c.values.first().map_or(c.value.as_str(), String::as_str);
                let (op, val) = match c.op {
                    Op::Eq => ("equal", value(v)),
                    Op::Ne => ("notEqual", value(v)),
                    Op::Gt => ("greaterThan", value(v)),
                    Op::Ge => ("greaterThanOrEqual", value(v)),
                    Op::Lt => ("lessThan", value(v)),
                    Op::Le => ("lessThanOrEqual", value(v)),
                    Op::Contains => ("equal", format!("*{}*", escape(v.trim()))),
                    Op::Empty => ("equal", String::new()),
                    Op::NotEmpty => ("notEqual", " ".into()),
                };
                (op.to_string(), val)
            })
            .collect(),
    }
}

/// 工作簿里 `definedNames` 以外的原文，和每个名称：(名字, 局部的表号, 隐藏, 指向)。
#[allow(clippy::type_complexity)]
fn defined_names(xml: &str) -> Option<(String, Vec<(String, Option<String>, bool, String)>)> {
    let mut r = Reader::from_str(xml);
    let mut span = None;
    let mut out = vec![];
    let mut depth = 0usize;
    let mut start = 0usize;
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event().ok()? {
            Event::Start(e) => {
                depth += 1;
                match e.local_name().as_ref() {
                    "definedNames" if depth == 2 => start = at,
                    "definedName" => {
                        let e = e.into_owned();
                        let el = crate::xml::el::capture(&mut r, &e).ok()?;
                        depth -= 1;
                        out.push((
                            el.attr("name")?.to_string(),
                            el.attr("localSheetId").map(str::to_string),
                            el.flag("hidden").unwrap_or(false),
                            el.text.clone(),
                        ));
                    }
                    _ => {}
                }
            }
            Event::Empty(e) if depth == 1 && e.local_name().as_ref() == "definedNames" => {
                span = Some((at, r.buffer_position() as usize));
            }
            Event::End(e) => {
                if depth == 2 && e.local_name().as_ref() == "definedNames" {
                    span = Some((start, r.buffer_position() as usize));
                }
                depth = depth.saturating_sub(1);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let rest = match span {
        Some((s, e)) => format!("{}{}", &xml[..s], &xml[e..]),
        None => xml.to_string(),
    };
    Some((rest, out))
}

/// 条件格式的值：`=…` 是公式，像数的写成数，像日期的是工作簿日期系统里的序号，别的是带引号的字。
fn value_formula(v: &str, date1904: bool) -> String {
    let t = v.trim();
    if t.starts_with('=') {
        return norm(t);
    }
    if t.parse::<f64>().is_ok_and(f64::is_finite) {
        return t.to_string();
    }
    if let Some(s) = crate::value::parse_date(t) {
        return crate::value::number_text(if date1904 { s - crate::OFFSET_1904 } else { s });
    }
    format!("\"{}\"", t.replace('"', "\"\""))
}

fn contains(text: &str, areas: &[Area]) -> String {
    let tl = areas
        .first()
        .map_or_else(|| "A1".to_string(), |a| cell_name(a.first_col, a.first_row));
    norm(&format!(
        "NOT(ISERROR(SEARCH(\"{}\",{tl})))",
        text.replace('"', "\"\"")
    ))
}

fn styled_dxf(base: Option<Dxf>, c: &Conditional) -> Option<Dxf> {
    if c.fill.is_none() && c.font_color.is_none() && c.bold.is_none() {
        return base;
    }
    let mut d = base.unwrap_or_default();
    if let Some(f) = &c.fill {
        d.fill = hex(f);
    }
    if let Some(f) = &c.font_color {
        d.font_color = hex(f);
    }
    if let Some(b) = c.bold {
        d.bold = b;
    }
    Some(d)
}

fn sqref_text(areas: &[Area]) -> String {
    areas
        .iter()
        .map(Area::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

/// 新写的色阶的取值点：最小、[第 50 百分位]、最大。
fn scale_points(n: usize) -> Vec<(String, Option<String>)> {
    let mut v = vec![("min".to_string(), None)];
    if n == 3 {
        v.push(("percentile".into(), Some("50".into())));
    }
    v.push(("max".into(), None));
    v
}

/// 照请求整条新写的规则该是什么样。
fn wanted(
    c: &Conditional,
    areas: &[Area],
    priority: Option<i64>,
    base: Option<Dxf>,
    stop: bool,
    date1904: bool,
) -> Result<CfRule> {
    let kind = c.kind.as_deref().ok_or_else(fail)?.trim();
    let mut r = CfRule {
        sqref: sqref_text(areas),
        priority,
        stop: c.stop.unwrap_or(stop),
        above: true,
        ..CfRule::default()
    };
    match kind {
        "cell" => {
            r.kind = "cellIs".into();
            r.operator = Some(
                op_name(c.operator.as_deref().ok_or_else(fail)?)
                    .ok_or_else(fail)?
                    .into(),
            );
            r.formulas.push(value_formula(
                c.value.as_deref().ok_or_else(fail)?,
                date1904,
            ));
            if let Some(v) = &c.value2 {
                r.formulas.push(value_formula(v, date1904));
            }
        }
        "text" => {
            let t = c.text.clone().ok_or_else(fail)?;
            r.kind = "containsText".into();
            r.operator = Some("containsText".into());
            r.formulas.push(contains(&t, areas));
            r.text = Some(t);
        }
        "formula" => {
            r.kind = "expression".into();
            r.formulas
                .push(norm(c.formula.as_deref().ok_or_else(fail)?));
        }
        "duplicate" => r.kind = "duplicateValues".into(),
        "unique" => r.kind = "uniqueValues".into(),
        "top" | "bottom" => {
            r.kind = "top10".into();
            r.rank = Some(c.count.unwrap_or(10));
            r.percent = c.percent == Some(true);
            r.bottom = kind == "bottom";
        }
        "color_scale" => {
            r.kind = "colorScale".into();
            r.colors = c
                .colors
                .as_ref()
                .ok_or_else(fail)?
                .iter()
                .map(|x| hex(x).ok_or_else(fail))
                .collect::<Result<_>>()?;
            r.cfvo = scale_points(r.colors.len());
        }
        "data_bar" => {
            r.kind = "dataBar".into();
            r.colors = vec![hex(c.color.as_deref().ok_or_else(fail)?).ok_or_else(fail)?];
            r.cfvo = vec![("min".into(), None), ("max".into(), None)];
        }
        _ => return Err(fail()),
    }
    r.own_dxf = styled_dxf(base, c);
    Ok(r)
}

/// 没给 `type` 的改：给了的字段换掉，别的照旧。
fn edited(mut r: CfRule, c: &Conditional, priority: Option<i64>, date1904: bool) -> Result<CfRule> {
    r.priority = priority;
    let old_areas = pieces(&r.sqref);
    let areas = match &c.range {
        Some(x) => areas_of(x).ok_or_else(fail)?,
        None => old_areas.clone(),
    };
    let moved = sqref_text(&areas) != sqref_text(&old_areas);
    r.sqref = sqref_text(&areas);
    match r.kind.as_str() {
        "cellIs" if c.operator.is_some() || c.value.is_some() || c.value2.is_some() => {
            if let Some(op) = &c.operator {
                r.operator = Some(op_name(op).ok_or_else(fail)?.into());
            }
            let two = matches!(r.operator.as_deref(), Some("between" | "notBetween"));
            let first = match &c.value {
                Some(v) => value_formula(v, date1904),
                None => r.formulas.first().cloned().ok_or_else(fail)?,
            };
            let mut fs = vec![first];
            if two {
                fs.push(match &c.value2 {
                    Some(v) => value_formula(v, date1904),
                    None => r.formulas.get(1).cloned().ok_or_else(fail)?,
                });
            }
            r.formulas = fs;
        }
        "containsText"
            if r.operator.as_deref().unwrap_or("containsText") == "containsText"
                && (c.text.is_some() || moved) =>
        {
            let t = c
                .text
                .clone()
                .or_else(|| r.text.clone())
                .unwrap_or_default();
            r.formulas = vec![contains(&t, &areas)];
            r.text = Some(t);
        }
        "beginsWith" | "endsWith" | "notContainsText" if moved => {
            let t = r.text.clone().filter(|t| !t.is_empty()).ok_or_else(fail)?;
            let tl = areas
                .first()
                .map_or_else(|| "A1".to_string(), |a| cell_name(a.first_col, a.first_row));
            let q = format!("\"{}\"", t.replace('"', "\"\""));
            let f = match r.kind.as_str() {
                "notContainsText" => format!("ISERROR(SEARCH({q},{tl}))"),
                "beginsWith" => format!("LEFT({tl},LEN({q}))={q}"),
                _ => format!("RIGHT({tl},LEN({q}))={q}"),
            };
            r.formulas = vec![norm(&f)];
        }
        "expression" if c.formula.is_some() => {
            r.formulas = vec![norm(c.formula.as_deref().unwrap_or(""))];
        }
        "top10" => {
            if let Some(n) = c.count {
                r.rank = Some(n);
            }
            if let Some(p) = c.percent {
                r.percent = p;
            }
        }
        "colorScale" if c.colors.is_some() => {
            let colors: Vec<String> = c
                .colors
                .as_ref()
                .unwrap_or(&vec![])
                .iter()
                .map(|x| hex(x).ok_or_else(fail))
                .collect::<Result<_>>()?;
            // 颜色个数变了才换成最小、[50%]、最大；没变的取值点照旧。
            if colors.len() != r.colors.len() {
                r.cfvo = scale_points(colors.len());
            }
            r.colors = colors;
        }
        "dataBar" if c.color.is_some() => {
            r.colors = vec![hex(c.color.as_deref().unwrap_or("")).ok_or_else(fail)?];
        }
        _ => {}
    }
    r.own_dxf = styled_dxf(r.own_dxf.take(), c);
    if let Some(s) = c.stop {
        r.stop = s;
    }
    Ok(r)
}

/// 数据验证：照请求的先后，新的盖掉旧的（旧的去掉这几格，空了整条去掉），去掉的去掉；扩展里的不动。
fn validation(
    old: &SheetObjects,
    new: &SheetObjects,
    ops: &[&Validation],
    date1904: bool,
) -> Result<()> {
    let canon = |mut d: DataCheck| -> DataCheck {
        let f = |x: Option<String>| {
            x.map(|v| match v.trim().parse::<f64>() {
                Ok(n) if n.is_finite() => crate::value::number_text(n),
                _ => norm(&v),
            })
        };
        d.formula1 = f(d.formula1.take());
        d.formula2 = f(d.formula2.take());
        if d.operator.as_deref() == Some("between") {
            d.operator = None;
        }
        d.sqref = String::new();
        d
    };
    let mut want: Vec<(Vec<Area>, DataCheck)> = old
        .validations
        .iter()
        .filter(|d| !d.ext)
        .map(|d| (pieces(&d.sqref), canon(d.clone())))
        .collect();
    for v in ops {
        let areas = areas_of(&v.range).ok_or_else(fail)?;
        for (p, _) in want.iter_mut() {
            *p = left(p, &areas);
        }
        want.retain(|(p, _)| !p.is_empty());
        if !v.delete {
            want.push((areas, canon(expected_check(v, date1904)?)));
        } else if v.kind.is_some()
            || v.list.is_some()
            || v.source.is_some()
            || v.operator.is_some()
            || v.value.is_some()
            || v.value2.is_some()
            || v.formula.is_some()
            || v.allow_blank == Some(false)
            || v.prompt.is_some()
            || v.error.is_some()
            || v.strict == Some(false)
        {
            // 删的时候多给字段，写入器该拒绝。
            return Err(fail());
        }
    }
    let got: Vec<(Vec<Area>, DataCheck)> = new
        .validations
        .iter()
        .filter(|d| !d.ext)
        .map(|d| (pieces(&d.sqref), canon(d.clone())))
        .collect();
    let ext = |o: &SheetObjects| -> Vec<DataCheck> {
        o.validations.iter().filter(|d| d.ext).cloned().collect()
    };
    if got.len() != want.len() || ext(old) != ext(new) {
        return Err(fail());
    }
    for ((ga, gd), (wa, wd)) in got.iter().zip(&want) {
        if gd != wd || !same_cover(ga, wa) {
            return Err(fail());
        }
    }
    Ok(())
}

fn expected_check(v: &Validation, date1904: bool) -> Result<DataCheck> {
    let kind = v.kind.as_deref().ok_or_else(fail)?.trim();
    let mut d = DataCheck {
        kind: match kind {
            "text_length" => "textLength".into(),
            k => k.to_string(),
        },
        allow_blank: v.allow_blank != Some(false),
        show_input: true,
        show_error: true,
        error_style: (v.strict == Some(false)).then(|| "warning".into()),
        prompt: v.prompt.clone(),
        error: v.error.clone(),
        ..DataCheck::default()
    };
    let bound = |x: &str| -> Result<String> {
        let t = x.trim();
        if t.starts_with('=') {
            return Ok(norm(t));
        }
        if kind == "date" {
            let s = crate::value::parse_date(t).ok_or_else(fail)?;
            let s = if date1904 { s - crate::OFFSET_1904 } else { s };
            return Ok(crate::value::number_text(s));
        }
        Ok(t.to_string())
    };
    match kind {
        "list" => {
            d.formula1 = Some(match (&v.list, &v.source) {
                (Some(items), _) => format!("\"{}\"", items.join(",").replace('"', "\"\"")),
                (None, Some(src)) => norm(src),
                _ => return Err(fail()),
            });
        }
        "custom" => d.formula1 = Some(norm(v.formula.as_deref().ok_or_else(fail)?)),
        _ => {
            let op = op_name(v.operator.as_deref().unwrap_or("between")).ok_or_else(fail)?;
            d.operator = Some(op.to_string());
            d.formula1 = Some(bound(v.value.as_deref().ok_or_else(fail)?)?);
            if matches!(op, "between" | "notBetween") {
                d.formula2 = Some(bound(v.value2.as_deref().ok_or_else(fail)?)?);
            }
        }
    }
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_compares_cells_not_pieces() {
        let a = vec![Area::parse("B2:F10").unwrap()];
        let b: Vec<Area> = ["B2:F3", "B4:B6", "C4:F10", "B7:B10"]
            .iter()
            .map(|s| Area::parse(s).unwrap())
            .collect();
        assert!(same_cover(&a, &b));
        assert!(!same_cover(&a, &b[..3]));
        assert_eq!(left(&a, &[Area::parse("A1:Z99").unwrap()]), vec![]);
    }
}
