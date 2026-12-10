//! 增删行列后表尾跟着行列走的东西：条件格式、数据验证、允许编辑的区域、忽略错误的设置的范围（`sqref`），
//! 超链接的格子（`ref`）和位置（`location`），分页符。calamine 读不出这些，这里自己解压、自己读新旧两份工作表
//! XML，按整批的行列去向（`Rows`）算出每条该变成什么，逐条比。整段落空的那几段去掉，一段不剩的整条去掉
//! （照 Excel）；条件格式、数据验证停在加行（列）位置上的那几段扩进新行（列），和格子里的合计同一条规则
//! （`span`）。分页符跟着它下面那一行（右边那一列）走，那一行删了分页符就没了。不调用写入器的函数。

use super::pkg::Zip;
use super::{At, Line, Plan, Rows, Where, moved, span};
use crate::addr::{Area, MAX_COL, MAX_ROW};
use crate::error::{Error, Result};
use crate::xml::attr;
use quick_xml::Reader;
use quick_xml::events::Event;

/// 一条：哪一种、范围的每一段（列, 行, 列, 行）、超链接的位置。
type Rule = (String, Vec<(u32, u32, u32, u32)>, Option<String>);

/// 每张表的名字和工作表部件（图表页这类没有）。
fn sheets(z: &Zip<'_>) -> Result<Vec<(String, Option<String>)>> {
    Ok(z.sheets()?
        .into_iter()
        .map(|(name, rel)| {
            let part = rel.filter(|r| r.kind == "worksheet").map(|r| r.target);
            (name, part)
        })
        .collect())
}

/// 一张表上的条件格式、数据验证、超链接，按文件里的先后。
fn rules(xml: &str) -> Result<Vec<Rule>> {
    let mut out = vec![];
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) => {
                let name = e.local_name().as_ref().to_string();
                let key = match name.as_str() {
                    "conditionalFormatting"
                    | "dataValidation"
                    | "protectedRange"
                    | "ignoredError" => "sqref",
                    "hyperlink" => "ref",
                    _ => continue,
                };
                let Some(range) = attr(&e, key) else { continue };
                let pieces = range
                    .split_whitespace()
                    .map(|p| Area::parse(p).map(|a| a.bounds()))
                    .collect::<Option<Vec<_>>>()
                    .ok_or(Error::VerifyFailed)?;
                let location = (key == "ref").then(|| attr(&e, "location")).flatten();
                out.push((name, pieces, location));
            }
            Ok(Event::Eof) => return Ok(out),
            Err(_) => return Err(Error::VerifyFailed),
            _ => {}
        }
    }
}

/// 一张表上的模拟运算表（`<f t="dataTable">`）：(范围, 输入格 `r1`、`r2` 的 (列, 行))，按文件里的先后。
type DataTable = ((u32, u32, u32, u32), Vec<(String, u32, u32)>);

fn data_tables(xml: &str) -> Result<Vec<DataTable>> {
    let mut out = vec![];
    if !xml.contains("dataTable") {
        return Ok(out);
    }
    let mut r = Reader::from_str(xml);
    r.config_mut().check_end_names = false;
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e))
                if e.local_name().as_ref() == "f"
                    && attr(&e, "t").as_deref() == Some("dataTable") =>
            {
                let area = attr(&e, "ref")
                    .and_then(|a| Area::parse(&a))
                    .ok_or(Error::VerifyFailed)?
                    .bounds();
                let mut inputs = vec![];
                for (key, del) in [("r1", "del1"), ("r2", "del2")] {
                    if matches!(attr(&e, del).as_deref(), Some("1" | "true")) {
                        continue;
                    }
                    if let Some(at) = attr(&e, key) {
                        let (c, r) = crate::addr::parse_cell(&at.replace('$', ""))
                            .ok_or(Error::VerifyFailed)?;
                        inputs.push((key.to_string(), c, r));
                    }
                }
                out.push((area, inputs));
            }
            Ok(Event::Eof) => return Ok(out),
            Err(_) => return Err(Error::VerifyFailed),
            _ => {}
        }
    }
}

/// 模拟运算表的范围和输入格都照整批的行列去向挪（输入格不跟着挪，Excel 重算时会拿别的格子当输入）。
fn data_tables_follow(
    old: &str,
    new: &str,
    rows: Option<&Rows>,
    cols: Option<&Rows>,
) -> Result<()> {
    let one = |lines: Option<&Rows>, n: u32| ends(lines, n, n, false).map(|(x, _)| x);
    let mut want = vec![];
    for ((c1, r1, c2, r2), inputs) in data_tables(old)? {
        // 整块删光的不再有；输入格被删的写入器该拒绝
        let (Some((r1, r2)), Some((c1, c2))) =
            (ends(rows, r1, r2, false), ends(cols, c1, c2, false))
        else {
            continue;
        };
        let inputs = inputs
            .into_iter()
            .map(|(k, c, r)| Some((k, one(cols, c)?, one(rows, r)?)))
            .collect::<Option<Vec<_>>>()
            .ok_or(Error::VerifyFailed)?;
        want.push(((c1, r1, c2, r2), inputs));
    }
    let mut got = data_tables(new)?;
    want.sort();
    got.sort();
    if want != got {
        return Err(Error::VerifyFailed);
    }
    Ok(())
}

/// 一个方向上 `a..=b` 这一段的去向；整段删光交 `None`。停在最后一行（列）的末端不动。`grow` 时停在加行
/// （列）位置上的扩进新行（列）。
pub(super) fn ends(lines: Option<&Rows>, a: u32, b: u32, grow: bool) -> Option<(u32, u32)> {
    let Some(lines) = lines else {
        return Some((a, b));
    };
    let line = Line {
        lines,
        own: None,
        at: None,
    };
    span(line, grow, false, a, b)
}

/// 分页符：(有没有这个元素, `count`, `manualBreakCount`, 每个的 (`id`, 是不是手动的))。
type Breaks = (bool, Option<u32>, Option<u32>, Vec<(u32, bool)>);

/// 一张表的行分页符、列分页符。
fn breaks(xml: &str) -> Result<[Breaks; 2]> {
    let mut out: [Breaks; 2] = Default::default();
    let mut current: Option<usize> = None;
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) => {
                let which = match e.local_name().as_ref() {
                    "rowBreaks" => Some(0),
                    "colBreaks" => Some(1),
                    "brk" => {
                        if let Some(k) = current {
                            let id = attr(&e, "id").and_then(|v| v.parse().ok()).unwrap_or(0);
                            let man = matches!(attr(&e, "man").as_deref(), Some("1" | "true"));
                            out[k].3.push((id, man));
                        }
                        None
                    }
                    _ => None,
                };
                if let Some(k) = which {
                    let num = |key: &str| attr(&e, key).and_then(|v| v.parse().ok());
                    out[k].0 = true;
                    out[k].1 = num("count");
                    out[k].2 = num("manualBreakCount");
                    current = Some(k);
                }
            }
            Ok(Event::End(e)) if matches!(e.local_name().as_ref(), "rowBreaks" | "colBreaks") => {
                current = None
            }
            Ok(Event::Eof) => return Ok(out),
            Err(_) => return Err(Error::VerifyFailed),
            _ => {}
        }
    }
}

/// 改完后的分页符该是什么样：`id` 是上面那一行（左边那一列）的号，跟着下面那一行走。
fn breaks_follow(was: &Breaks, got: &Breaks, lines: Option<&Rows>) -> Result<()> {
    let Some(lines) = lines else {
        return if was == got {
            Ok(())
        } else {
            Err(Error::VerifyFailed)
        };
    };
    let want: Vec<(u32, bool)> = was
        .3
        .iter()
        .filter_map(|&(id, man)| {
            let below = lines.place(At::Old(id + 1))?;
            (below <= lines.max).then_some((below - 1, man))
        })
        .collect();
    let ok = if want.is_empty() {
        !got.0
    } else {
        let manual = want.iter().filter(|b| b.1).count() as u32;
        got.0
            && got.3 == want
            && was.1.is_none_or(|_| got.1 == Some(want.len() as u32))
            && was.2.is_none_or(|_| got.2 == Some(manual))
    };
    if ok { Ok(()) } else { Err(Error::VerifyFailed) }
}

/// 请求里的表名是不是这张表（只有一张表时可以不写，大小写不同也认）。
pub(super) fn named(asked: &str, name: &str, count: usize) -> bool {
    let asked = asked.trim();
    (asked.is_empty() && count == 1) || asked.to_lowercase() == name.to_lowercase()
}

/// 工作表里 `sheetData` 后面的那一段（照最后一次出现的 `sheetData` 那个标签之后算）。
fn after_cells(xml: &[u8]) -> Option<&[u8]> {
    let at = memchr::memmem::rfind(xml, b"sheetData")?;
    let gt = memchr::memchr(b'>', &xml[at..])?;
    Some(&xml[at + gt + 1..])
}

/// `sheetData` 后面、根元素结束标签前面的那一段：条件格式、数据验证、超链接、分页符、扩展都只在这里，大表
/// 不用把格子再扫几遍（`docs/decisions.md`「大表」）。找不到 `sheetData` 的交整份。
fn tail_part(xml: &str) -> &str {
    let Some(rest) = after_cells(xml.as_bytes()) else {
        return xml;
    };
    let start = xml.len() - rest.len();
    let end = xml.rfind("</").filter(|&e| e >= start).unwrap_or(xml.len());
    &xml[start..end]
}

/// 比每张表的条件格式、数据验证、超链接；改了超链接的表另比（`links`），排过序的表不该还有排序状态，
/// 备注在 `notes`。没有增删、也没改超链接、备注、排序时不用比。
pub(super) fn compare_tails(
    before: &[u8],
    after: &[u8],
    plan: &Plan<'_>,
    request: &crate::edit::Edit,
    max: u64,
    cancel: Option<&crate::Cancel>,
) -> Result<()> {
    let old = Zip::open(before, max)?;
    let new = Zip::open(after, max)?;
    let (old_sheets, new_sheets) = (sheets(&old)?, sheets(&new)?);
    if old_sheets.len() != new_sheets.len() {
        return Err(Error::VerifyFailed);
    }
    // 改列名时超链接位置里的结构化引用跟着改，表尾不再一字不变
    let cells_only = plan.sheets.is_empty()
        && plan.cols.is_empty()
        && plan.renames.is_empty()
        && request.links.is_empty()
        && request.notes.is_empty()
        && request.sort.is_empty();
    // 列宽：改过的表都比（只读 `sheetData` 前面那段）；原样复制的部件不用读。只改格子时，`sheetData` 后面的
    // （条件格式、数据验证、超链接……）一字不变。
    for ((name, a), (_, b)) in old_sheets.iter().zip(&new_sheets) {
        if let Some(c) = cancel {
            c.check()?;
        }
        let (Some(a), Some(b)) = (a, b) else { continue };
        if a == b && new.same_raw(&old, a) {
            continue;
        }
        let (old_head, new_head) = (
            old.head(a)?.ok_or(Error::VerifyFailed)?,
            new.head(b)?.ok_or(Error::VerifyFailed)?,
        );
        super::columns::follow(&old_head, &new_head, plan.cols(name))?;
        if cells_only {
            let (x, y) = (
                old.bytes(a)?.ok_or(Error::VerifyFailed)?,
                new.bytes(b)?.ok_or(Error::VerifyFailed)?,
            );
            if after_cells(&x) != after_cells(&y) {
                return Err(Error::VerifyFailed);
            }
        }
    }
    if cells_only {
        return Ok(());
    }
    for ((name, a), (_, b)) in old_sheets.iter().zip(&new_sheets) {
        if let Some(c) = cancel {
            c.check()?;
        }
        let (Some(a), Some(b)) = (a, b) else { continue };
        let (old_xml, new_xml) = (
            old.text(a)?.ok_or(Error::VerifyFailed)?,
            new.text(b)?.ok_or(Error::VerifyFailed)?,
        );
        let (old_tail, new_tail) = (tail_part(&old_xml), tail_part(&new_xml));
        let count = old_sheets.len();
        let links: Vec<&crate::edit::LinkEdit> = request
            .links
            .iter()
            .filter(|l| named(&l.sheet, name, count))
            .collect();
        if request.sort.iter().any(|s| named(&s.sheet, name, count)) {
            super::links::no_sort_state(&new_xml)?;
        }
        let (mut was, mut got) = (rules(old_tail)?, rules(new_tail)?);
        if !links.is_empty() {
            super::links::well_formed(&new_xml)?;
            super::links::check(&old, &new, (name, a, b), &links, plan)?;
            was.retain(|r| r.0 != "hyperlink");
            got.retain(|r| r.0 != "hyperlink");
        }
        let (was_breaks, got_breaks) = (breaks(old_tail)?, breaks(new_tail)?);
        let (rows, cols) = (plan.rows(name), plan.cols(name));
        let here = Where {
            here: Some(name),
            at: None,
            at_col: None,
            own: None,
            own_col: None,
            grow: false,
        };
        let want: Vec<Rule> = was
            .into_iter()
            .filter_map(|(kind, pieces, location)| {
                let grow = matches!(kind.as_str(), "conditionalFormatting" | "dataValidation");
                let pieces: Vec<_> = pieces
                    .into_iter()
                    .filter_map(|(c1, r1, c2, r2)| {
                        let (r1, r2) = ends(rows, r1, r2, grow)?;
                        let (c1, c2) = ends(cols, c1, c2, grow)?;
                        Some((c1, r1, c2, r2))
                    })
                    .collect();
                let location =
                    location.map(|l| plan.renamed(moved(&l, plan, &here), Some(name), None));
                (!pieces.is_empty()).then_some((kind, pieces, location))
            })
            .collect();
        if want != got
            || got
                .iter()
                .flat_map(|r| &r.1)
                .any(|p| p.2 > MAX_COL || p.3 > MAX_ROW)
        {
            return Err(Error::VerifyFailed);
        }
        breaks_follow(&was_breaks[0], &got_breaks[0], rows)?;
        breaks_follow(&was_breaks[1], &got_breaks[1], cols)?;
        // 规则里的公式：还在的规则（和上面 `want` 同一条去留）照新的左上角平移、再跟着行列走。
        let kept = |pieces: &[(u32, u32, u32, u32)]| {
            pieces.is_empty()
                || pieces.iter().any(|&(c1, r1, c2, r2)| {
                    ends(rows, r1, r2, true).is_some() && ends(cols, c1, c2, true).is_some()
                })
        };
        super::rules::follow(old_tail, new_tail, name, plan, &kept)?;
        data_tables_follow(&old_xml, &new_xml, rows, cols)?;
    }
    let both: Vec<_> = old_sheets
        .into_iter()
        .zip(new_sheets)
        .map(|((name, a), (_, b))| (name, a, b))
        .collect();
    super::notes::compare_notes(&old, &new, &both, plan, request)
}
