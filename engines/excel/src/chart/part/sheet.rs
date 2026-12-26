//! 内嵌工作簿：新建一份只有这些数据的；或者在原来那份里只换图用的那一块，别的表、公式、说明原样留着。
use super::data::Data;
use super::{Done, SHEET, Stop};
use crate::addr::Area;
use crate::chart::rework::abs_ref;
use crate::edit::ooxml::{Block, BlockCell, Put, put_cells, recalc_on_open, write_block};
use crate::edit::{self, NewSheet};
use crate::format::{self, CellFormat, FormatRequest};
use crate::pkg::{Package, Repack, SheetKind, damaged, repack};
use crate::table::objects;
use crate::tables::parse_table;
use crate::xml::ooxml_escape;
use crate::{Cancel, Error, Format, Limits, Open, sniff, verify};
use std::collections::{HashMap, HashSet};

/// 内嵌工作簿换不了时的出路。
pub(super) const REPLACE: &str = "可以用 replace 整张重做（换成只有这份数据的新工作簿）";

/// 图用的那一块：系列名在第 `head` 行、分类在第 `cat` 列，系列挨着分类往右排，点挨着系列名往下排；
/// `by_rows` 是横过来的（系列名在第 `cat` 列、分类在第 `head` 行）。
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Grid {
    pub sheet: String,
    pub by_rows: bool,
    /// 左上角那格的行、列。
    pub head: u32,
    pub cat: u32,
    /// 前几条是分类：普通图一条；旭日图这类一级一条；直方图没有。
    pub levels: u32,
}

impl Grid {
    pub(super) fn fresh() -> Grid {
        Grid {
            sheet: SHEET.into(),
            by_rows: false,
            head: 1,
            cat: 1,
            levels: 1,
        }
    }

    /// 第 `line` 条（先是分类，再是系列）、第 `pos` 个（0 是名字，点从 1 起）是哪一格：(列, 行)。
    pub(super) fn at(&self, line: u32, pos: u32) -> (u32, u32) {
        if self.by_rows {
            (self.cat + pos, self.head + line)
        } else {
            (self.cat + line, self.head + pos)
        }
    }

    fn span(&self, line: u32, from: u32, to: u32) -> String {
        let ((c1, r1), (c2, r2)) = (self.at(line, from), self.at(line, to));
        abs_ref(&self.sheet, c1, r1, c2, r2)
    }

    pub(super) fn name(&self, k: u32) -> String {
        self.span(self.levels + k, 0, 0)
    }

    pub(super) fn cats(&self, n: u32) -> String {
        let ((c1, r1), (c2, r2)) = (self.at(0, 1), self.at(self.levels.max(1) - 1, n));
        abs_ref(&self.sheet, c1, r1, c2, r2)
    }

    pub(super) fn values(&self, k: u32, n: u32) -> String {
        self.span(self.levels + k, 1, n)
    }

    pub(super) fn area(&self, series: usize, points: usize) -> Area {
        let (c, r) = self.at(self.levels + series as u32 - 1, points as u32);
        Area {
            first_col: self.cat,
            first_row: self.head,
            last_col: c,
            last_row: r,
        }
    }
}

/// 一个系列原来的引用。
pub(super) struct Refs {
    pub name: Option<String>,
    pub cats: Option<String>,
    pub values: Option<String>,
}

/// 原来那一块：排法、几个系列、几个点、每个系列在第几条。
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Place {
    pub grid: Grid,
    pub points: usize,
    /// 图上第 k 个系列在这一块的第几条（从 0 数）。
    pub lines: Vec<u32>,
}

/// `表!区域`：表名和区域；别的写法（几块、名称、函数）交 `None`。
fn reference(text: &str) -> Option<(String, Area)> {
    let (sheet, range) = crate::formula::split_sheet(text.trim())?;
    Some((sheet, Area::parse(range)?)).filter(|(s, _)| !s.is_empty())
}

/// 这格、这块引用是不是在 `sheet` 的 `area` 里。
pub(super) fn inside(text: &str, sheet: &str, area: &Area) -> bool {
    reference(text).is_some_and(|(s, a)| {
        s.to_lowercase() == sheet.to_lowercase() && area.contains(a.first_col, a.first_row)
    })
}

/// 从系列的引用认出那一块。要连成一片：系列名一行、分类一列（或者横过来），系列一条挨一条。`extended` 是新式图表：
/// 分类能有几级（几列），也能没有。
pub(super) fn locate(all: &[Refs], extended: bool) -> Result<Place, String> {
    let odd = || format!("图表的数据引用不是连成一块的，内嵌工作簿改不了：{REPLACE}");
    let mut found: Vec<(Area, Option<Area>, Area)> = vec![];
    let mut sheet: Option<String> = None;
    for r in all {
        let mut one = |t: &Option<String>| -> Result<Area, String> {
            let t = t.as_deref().ok_or_else(|| {
                format!("图表里有写死的值或缺了引用，内嵌工作簿改不了：{REPLACE}")
            })?;
            let (s, a) = reference(t)
                .ok_or_else(|| format!("图表的数据引用认不出，内嵌工作簿改不了：{REPLACE}"))?;
            match &sheet {
                Some(x) if x.to_lowercase() != s.to_lowercase() => {
                    Err(format!("图表的数据在几张表上，内嵌工作簿改不了：{REPLACE}"))
                }
                Some(_) => Ok(a),
                None => {
                    sheet = Some(s);
                    Ok(a)
                }
            }
        };
        let cats = match &r.cats {
            None if extended => None,
            c => Some(one(c)?),
        };
        let refs = (one(&r.name)?, cats, one(&r.values)?);
        let big = |a: Area, several: bool| {
            let rows = a.last_row - a.first_row + 1;
            let cols = a.last_col - a.first_col + 1;
            (rows > 1 && cols > 1 && !several) || rows.max(cols) > 100_000
        };
        if big(refs.0, false) || big(refs.2, false) || cats.is_some_and(|c| big(c, extended)) {
            return Err(odd());
        }
        found.push(refs);
    }
    let (Some((name, cats, vals)), Some(sheet)) = (found.first().copied(), sheet) else {
        return Err(odd());
    };
    let by_rows = if name.first_col == vals.first_col && name.first_row + 1 == vals.first_row {
        false
    } else if name.first_row == vals.first_row && name.first_col + 1 == vals.first_col {
        true
    } else {
        return Err(odd());
    };
    // 横过来的先转正，下面只想竖着的一种。
    let turn = |a: Area| {
        if by_rows {
            (a.first_row, a.first_col, a.last_row, a.last_col)
        } else {
            a.bounds()
        }
    };
    let (_, first, _, last) = turn(vals);
    let head = first - 1;
    // 分类那几条；没有分类时从第一个系列算起。
    let (cat, levels) = match cats.map(turn) {
        Some((a, _, b, _)) => (a, b - a + 1),
        None => (found.iter().map(|f| turn(f.2).0).min().unwrap_or(1), 0),
    };
    let mut lines = vec![];
    for (n, c, v) in &found {
        let (n, c, v) = (turn(*n), c.map(turn), turn(*v));
        let fits = n == (v.0, head, v.0, head)
            && c == (levels > 0).then(|| (cat, first, cat + levels - 1, last))
            && v == (v.0, first, v.0, last)
            && v.0 >= cat + levels;
        if !fits {
            return Err(odd());
        }
        lines.push(v.0 - cat - levels);
    }
    let mut sorted = lines.clone();
    sorted.sort_unstable();
    if sorted.iter().enumerate().any(|(i, l)| i as u32 != *l) {
        return Err(odd());
    }
    Ok(Place {
        grid: if by_rows {
            Grid {
                sheet,
                by_rows,
                head: cat,
                cat: head,
                levels,
            }
        } else {
            Grid {
                sheet,
                by_rows,
                head,
                cat,
                levels,
            }
        },
        points: (last - first + 1) as usize,
        lines,
    })
}

/// 分类当数写时的 (每个数, 格式码)。
pub(super) type CatNumbers = (Vec<Option<f64>>, Option<String>);

fn limits() -> Limits {
    Limits::default()
}

/// 新工作簿：一张 `Sheet1`，从 A1 起。`cats` 是分类当数写的（散点图的 x、日期轴），别的一律是字；`formats` 是每个系列
/// 的格式码，要和图里缓存的一样，不然点一下「编辑数据」标签和坐标轴的数字就换了样子。
pub(super) fn new_workbook(
    data: &Data,
    cats: Option<&CatNumbers>,
    formats: &[Option<String>],
    date1904: bool,
    cancel: Option<&Cancel>,
) -> Done<Vec<u8>> {
    // 先给新建器留出表头样式和列宽，实际的字一律走 Put::Text。
    let seed = |text: &str| {
        if text.is_empty() {
            String::new()
        } else {
            format!("'{}", text.chars().take(60).collect::<String>())
        }
    };
    let levels = data.levels();
    let heads = data.heads();
    let mut rows: Vec<Vec<String>> = vec![heads.iter().map(|n| seed(n)).collect()];
    let mut cells = Vec::new();
    for (k, text) in heads.iter().enumerate() {
        if !text.is_empty() {
            cells.push((
                SHEET.to_string(),
                k as u32 + 1,
                1,
                Put::Text(text.to_string()),
            ));
        }
    }
    for i in 0..data.points() {
        crate::cancel::check(cancel)?;
        let row = i as u32 + 2;
        let mut line = vec![String::new(); heads.len()];
        for (l, (_, texts)) in levels.iter().enumerate() {
            let put = match cats {
                Some((xs, _)) => xs[i].map_or(Put::Empty, Put::Number),
                None => {
                    line[l] = seed(&texts[i]);
                    words(&texts[i])
                }
            };
            cells.push((SHEET.to_string(), l as u32 + 1, row, put));
        }
        rows.push(line);
        for (k, vals) in data.vals.iter().enumerate() {
            if let Some(x) = vals[i] {
                let col = (levels.len() + k) as u32 + 1;
                cells.push((SHEET.to_string(), col, row, Put::Number(x)));
            }
        }
    }
    let lim = limits();
    let made = edit::ooxml::create(
        &[NewSheet {
            name: SHEET.into(),
            rows,
        }],
        &lim,
        cancel,
    )?;
    let Some(bytes) = made.bytes else {
        return Err(Stop::Refused(
            made.rejected.iter().map(|r| r.to_string()).collect(),
        ));
    };
    let mut parts = put_cells(&bytes, lim.max_part, cancel, cells)?;
    if date1904 {
        let pkg = Package::open(&bytes, lim.max_part)?;
        let path = pkg.workbook_path()?;
        let xml = pkg.read(&path)?.ok_or_else(damaged)?;
        parts.insert(
            path,
            xml.replacen("<sheets>", "<workbookPr date1904=\"1\"/><sheets>", 1),
        );
    }
    let bytes = repack(
        &bytes,
        Repack {
            replaced: parts,
            ..Repack::default()
        },
        cancel,
    )?;
    let last = data.points() + 1;
    let one = |col: usize, code: &Option<String>| {
        let code = code
            .as_deref()
            .filter(|c| !c.is_empty() && *c != "General")?;
        let c = crate::addr::col_name(col as u32);
        Some(CellFormat {
            sheet: SHEET.into(),
            range: format!("{c}2:{c}{last}"),
            number_format: Some(code.into()),
            ..CellFormat::default()
        })
    };
    let cells: Vec<CellFormat> = std::iter::once(one(1, &cats.and_then(|c| c.1.clone())))
        .chain(
            formats
                .iter()
                .enumerate()
                .map(|(k, f)| one(levels.len() + k + 1, f)),
        )
        .flatten()
        .collect();
    if cells.is_empty() {
        return Ok(bytes);
    }
    let mut open = Open::new("图表.xlsx");
    open.cancel = cancel;
    let done = format::format(
        &bytes,
        &open,
        &FormatRequest {
            cells,
            ..FormatRequest::default()
        },
    )?;
    // 格式码是原来的图里的，设不上（写法太怪）就让格子照常规，值照样对。
    Ok(done.bytes.unwrap_or(bytes))
}

/// 在原来的工作簿里换这一块。`from` 是新的第几个系列照原来的第几个（`None` 是新加的，照 `sibling` 那个的样式）。
pub(super) fn rewrite(
    bytes: &[u8],
    place: &Place,
    data: &Data,
    cats: Option<&CatNumbers>,
    from: &[Option<usize>],
    cancel: Option<&Cancel>,
) -> Done<Vec<u8>> {
    let grid = &place.grid;
    let fresh = Grid {
        levels: data.levels().len() as u32,
        ..grid.clone()
    };
    let old = grid.area(place.lines.len(), place.points);
    let new = fresh.area(data.names.len(), data.points());
    // 要写的格子：先把原来的清空，再写新的。
    let mut cells: Vec<BlockCell> = vec![];
    let mut texts: HashMap<(u32, u32), String> = HashMap::new();
    let heads = data.heads();
    let levels = data.levels();
    let (lines, points) = (
        (grid.levels as usize + place.lines.len()).max(heads.len()) as u32,
        place.points.max(data.points()) as u32,
    );
    if u64::from(lines) * u64::from(points + 1) > 100_000 {
        return Err(refused("图表的数据区域太大（最多 100000 格）".into()));
    }
    for line in 0..lines {
        for pos in 0..=points {
            let at = grid.at(line, pos);
            if (line, pos) == (0, 0) && !levels.is_empty() && grid.levels > 0 {
                // 左上角没写就照旧（PowerPoint 自己建的是一个空格）。
                if !data.corner.is_empty() {
                    texts.insert(at, data.corner.clone());
                    cells.push(BlockCell {
                        at,
                        put: Put::Text(data.corner.clone()),
                        like: None,
                    });
                }
                continue;
            }
            let live = (line as usize) < heads.len() && pos as usize <= data.points();
            if !live {
                if old.contains(at.0, at.1) {
                    cells.push(BlockCell {
                        at,
                        put: Put::Empty,
                        like: None,
                    });
                }
                continue;
            }
            let put = match (line as usize, pos as usize) {
                (l, 0) => words(heads[l]),
                (l, p) if l < levels.len() => match cats {
                    Some((xs, _)) => xs[p - 1].map_or(Put::Empty, Put::Number),
                    None => words(&levels[l].1[p - 1]),
                },
                (l, p) => data.vals[l - levels.len()][p - 1].map_or(Put::Empty, Put::Number),
            };
            if let Put::Text(t) = &put {
                texts.insert(at, t.clone());
            }
            // 样式照原来同一个系列、同一个（再往后就照最后一个）点的格子。
            let src_line = match (line as usize).checked_sub(levels.len()) {
                None => line.min(grid.levels.max(1) - 1),
                Some(k) => from[k]
                    .or_else(|| from.iter().flatten().next().copied())
                    .map_or(grid.levels, |k| place.lines[k] + grid.levels),
            };
            cells.push(BlockCell {
                at,
                put,
                like: Some(grid.at(src_line, pos.min(place.points as u32))),
            });
        }
    }
    put_block(bytes, &grid.sheet, (old, new), cells, &texts, cancel)
}

fn refused(why: String) -> Stop {
    Stop::from(format!("内嵌工作簿改不了：{why}；{REPLACE}"))
}

/// 改几格系列名：`heads` 是 (哪一格, 新的字)。
pub(super) fn rename(
    bytes: &[u8],
    heads: &[(String, String)],
    cancel: Option<&Cancel>,
) -> Done<Vec<u8>> {
    let mut out = bytes.to_vec();
    for (at, text) in heads {
        let (sheet, area) = reference(at)
            .filter(|(_, a)| (a.first_col, a.first_row) == (a.last_col, a.last_row))
            .ok_or_else(|| refused("系列名的引用不是一格".into()))?;
        let at = (area.first_col, area.first_row);
        let cells = vec![BlockCell {
            at,
            put: Put::Text(text.clone()),
            like: Some(at),
        }];
        let texts = HashMap::from([(at, text.clone())]);
        out = put_block(&out, &sheet, (area, area), cells, &texts, cancel)?;
    }
    Ok(out)
}

/// 把 `cells` 写进 `sheet` 的一块（原来是 `old`、改完是 `new`），那一块上的表格对象跟着改。别的图、透视表也用着
/// 这一块时不动。
fn put_block(
    bytes: &[u8],
    sheet: &str,
    (old, new): (Area, Area),
    cells: Vec<BlockCell>,
    texts: &HashMap<(u32, u32), String>,
    cancel: Option<&Cancel>,
) -> Done<Vec<u8>> {
    let no = refused;
    let lim = limits();
    if bytes.len() as u64 > lim.max_file {
        return Err(Error::too_large(lim.max_file).into());
    }
    match sniff(bytes, "图表.xlsx") {
        Ok(Format::Xlsx | Format::Xlsm) => {}
        Ok(_) => return Err(no("它是旧格式（.xls、.xlsb 这类）".into())),
        Err(Error::Locked) => return Err(no("它加了打开密码".into())),
        Err(_) => return Err(no("读不懂它".into())),
    }
    // 包坏了、读不懂也是拒绝，不是引擎的错；取消、超过上限照实交上去。
    let sort = |e: Error| match e {
        Error::Cancelled | Error::TooLarge { .. } | Error::VerifyFailed => Stop::Engine(e),
        _ => no("读不懂它".into()),
    };
    verify::check_chart_workbook(bytes, cancel).map_err(|e| match e {
        Error::VerifyFailed => no("读不懂它".into()),
        _ => sort(e),
    })?;
    let pkg = Package::open(bytes, lim.max_part).map_err(sort)?.cached();
    let sheets = pkg.sheets(cancel).map_err(sort)?;
    let names: Vec<&str> = sheets.iter().map(|s| s.name.as_str()).collect();
    let Some(i) = crate::book::pick_sheet(names.iter().copied(), sheet)
        .filter(|&i| sheets[i].kind == SheetKind::Work && sheets[i].part.is_some())
    else {
        return Err(no(format!("里面没有图表用的表「{}」", sheet)));
    };
    let part = sheets[i].part.clone().ok_or_else(damaged)?;
    if new.last_col > crate::addr::MAX_COL || new.last_row > crate::addr::MAX_ROW {
        return Err(no("放不下，会超出最后一行或最后一列".into()));
    }
    let shared = |text: &str| {
        let Some((s, range)) = crate::formula::split_sheet(text.trim().trim_start_matches('='))
        else {
            // 名称、表格引用等不能确定区域时，不能保证另一张图不受影响。
            return true;
        };
        if s.starts_with('[') {
            return false;
        }
        let name = s.to_lowercase();
        if !names.iter().any(|n| n.to_lowercase() == name) {
            return true;
        }
        Area::parse(range).is_none_or(|a| {
            name == sheet.to_lowercase() && [old, new].iter().any(|b| a.intersects(b))
        })
    };
    for (part, kind) in pkg.graph().map_err(sort)?.kinds() {
        if kind != "chart" && kind != "chartEx" {
            continue;
        }
        crate::cancel::check(cancel)?;
        let xml = pkg.read(&part).map_err(sort)?.ok_or_else(damaged)?;
        let mut hit = false;
        let mut named_columns = false;
        crate::sheets::scan::visit(crate::sheets::scan::Kind::Chart, &xml, &mut |_, formula| {
            if shared(formula) {
                hit = true;
                named_columns |= !crate::structured::scan(formula).is_empty();
            }
            None
        })
        .map_err(|()| damaged())?;
        if named_columns {
            return Err(no("那一块被另一张图表按列名用着，或其引用无法确定".into()));
        }
        if hit {
            return Err(no(
                "那一块也是工作簿里另一张图表的数据，或其引用无法确定".into()
            ));
        }
    }
    for name in pkg
        .names
        .iter()
        .filter(|n| n.to_lowercase().contains("pivotcachedefinition") && n.ends_with(".xml"))
    {
        let xml = pkg.read(name).map_err(sort)?.unwrap_or_default();
        let source = crate::tables::parse_cache(&xml).source;
        let same_sheet = |s: &str| s.to_lowercase() == sheet.to_lowercase();
        let mut uses = source.sheet.as_deref().is_some_and(same_sheet);
        if let Some(name) = source.name {
            // 名字可能是表格对象，也可能是定义名称。无法确定其范围时不能安全地换数据。
            let book = crate::Book::open(bytes, &Open::new("图.xlsx")).map_err(sort)?;
            let tables = book.tables();
            let table_sheet = |n: &str| {
                tables
                    .iter()
                    .find(|t| t.name.to_lowercase() == n.to_lowercase())
                    .map(|t| t.sheet.as_str())
            };
            let named = book
                .defined_names()
                .iter()
                .filter(|d| d.name.to_lowercase() == name.to_lowercase());
            if let Some(s) = table_sheet(&name) {
                uses |= same_sheet(s);
            } else {
                let mut found = false;
                for d in named {
                    found = true;
                    let f = d.refers_to.trim().trim_start_matches('=');
                    uses |= reference(f)
                        .map(|(s, _)| same_sheet(&s))
                        .or_else(|| table_sheet(f).map(same_sheet))
                        .unwrap_or(true);
                }
                uses |= !found;
            }
        }
        if uses {
            return Err(no("那张表也是透视表的数据源".into()));
        }
    }

    let written = write_block(
        bytes,
        lim.max_part,
        cancel,
        Block {
            sheet: &sheets[i].name,
            old,
            new,
            cells,
        },
    )
    .map_err(sort)?
    .map_err(no)?;
    let mut replaced: HashMap<String, String> = HashMap::new();
    let mut tables: HashSet<String> = HashSet::new();
    for rel in pkg.rels(&part).map_err(sort)? {
        if rel.external || !rel.is("table") {
            continue;
        }
        let xml = pkg
            .read(&rel.target)
            .map_err(sort)?
            .ok_or_else(|| no("读不懂它".into()))?;
        let table = table(&pkg, &xml, old, new, texts, cancel);
        crate::cancel::check(cancel)?;
        if let Some(x) = table.map_err(no)? {
            tables.insert(rel.target.clone());
            replaced.insert(rel.target.clone(), x);
        }
    }
    replaced.insert(written.part, written.xml);
    if written.formulas {
        // 别处的公式可能引用这一块：存着的结果旧了，让 Excel 打开时重算。
        let book = pkg.workbook_path().map_err(sort)?;
        let xml = pkg.read(&book).map_err(sort)?.ok_or_else(damaged)?;
        replaced.insert(book, recalc_on_open(&xml));
    }
    let out = repack(
        bytes,
        Repack {
            replaced,
            ..Repack::default()
        },
        cancel,
    )?;
    verify::chart_workbook(bytes, &out, &sheets[i].name, &[old, new], &tables, cancel)?;
    Ok(out)
}

fn words(t: &str) -> Put {
    if t.is_empty() {
        Put::Empty
    } else {
        Put::Text(t.to_string())
    }
}

/// 这一块套着的表格对象（PowerPoint 自己建的工作簿都有一个）：和这一块一样大的跟着变大变小，列名跟着表头。
/// 交回改好的部件；没碰到的交 `None`。
fn table(
    pkg: &Package<'_>,
    xml: &str,
    old: Area,
    new: Area,
    texts: &HashMap<(u32, u32), String>,
    cancel: Option<&Cancel>,
) -> Result<Option<String>, String> {
    let odd = || "那一块上的表格对象认不出".to_string();
    let t = parse_table(xml).ok_or_else(odd)?;
    if !t.area.intersects(&old) && !t.area.intersects(&new) {
        return Ok(None);
    }
    let area = if t.area == old {
        new
    } else if [old, new].iter().all(|a| {
        t.area.contains(a.first_col, a.first_row) && t.area.contains(a.last_col, a.last_row)
    }) {
        t.area
    } else {
        return Err("那一块和一个表格对象只重叠一部分".into());
    };
    if t.header != 1
        || t.totals != 0
        || t.kind != "worksheet"
        || t.columns.iter().any(|c| c.formula.is_some())
        || !objects::filter_columns(xml).is_empty()
    {
        return Err("那一块上的表格对象有汇总行、计算列、筛选，或者没有表头".into());
    }
    let olds = objects::column_xmls(xml).ok_or_else(odd)?;
    let mut next = objects::max_column_id(xml);
    let prefix = objects::prefix_of(xml);
    let mut cols = vec![];
    let mut seen = HashSet::new();
    let mut renamed = area != t.area;
    for (k, col) in (area.first_col..=area.last_col).enumerate() {
        let before = t.columns.get(k).map(|c| c.name.as_str());
        let at = (col, area.first_row);
        let name = match (texts.get(&at), before) {
            (Some(x), _) => ooxml_escape(x),
            // 左上角没写、这一块外面的列：照旧。表头里别的格子必须是字，不然 Excel 要修复。
            (None, Some(b))
                if at == (old.first_col, old.first_row) || !new.contains(at.0, at.1) =>
            {
                b.to_string()
            }
            _ => {
                return Err("那一块是表格对象，表头要每格都有字、不能是数".into());
            }
        };
        if name.chars().count() > 255 {
            return Err("那一块是表格对象，列名最多 255 个字".into());
        }
        if !seen.insert(name.to_lowercase()) {
            return Err(format!(
                "那一块是表格对象，列名不能重复（「{}」）",
                name.replace('\n', " ")
            ));
        }
        renamed |= before != Some(name.as_str());
        cols.push(match olds.get(k) {
            Some(c) if before == Some(name.as_str()) => c.clone(),
            Some(c) => objects::column_with(c, &[("name", Some(name))]),
            None => {
                next = next.checked_add(1).ok_or("表格对象的列编号已用完")?;
                objects::new_column(&prefix, next, texts.get(&at).map_or("", |x| x.as_str()))
            }
        });
    }
    if !renamed {
        return Ok(None);
    }
    // 公式里按列名引用这个表格的（`表1[收入]`）改起来牵连别的格子，不动。
    let mut used = false;
    crate::structured::sweep(pkg, &HashMap::new(), cancel, &mut |spot, formula| {
        used |= crate::structured::scan(formula).iter().any(|r| {
            r.table
                .as_ref()
                .map(|(_, name)| name.as_str())
                .or(spot.own.as_deref())
                .is_some_and(|name| name.to_lowercase() == t.name.to_lowercase())
        });
        None
    })
    .map_err(|e| e.to_string())?;
    if used {
        return Err(format!("有公式按列名用着那一块的表格对象「{}」", t.name));
    }
    let to = Some(area.to_string());
    let xml = objects::with_columns(xml, &cols).ok_or_else(odd)?;
    let xml = objects::root_attrs(&xml, &[("ref", to.clone())]).ok_or_else(odd)?;
    let xml = objects::child_attrs(&xml, "autoFilter", &[("ref", to)]).ok_or_else(odd)?;
    // 排序记的是旧范围，数据整个换了也不再是排好的。
    objects::without_child(&xml, "sortState")
        .map(Some)
        .ok_or_else(odd)
}
