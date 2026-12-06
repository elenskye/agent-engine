//! 增删行列时图表跟着移：所有 chart 部件里点到这张表的 `f` 照公式的规则挪；这张表 drawing 里的锚点（图、图片、
//! 形状）跟着挪。删掉的行列盖住了某个图用到的整段数据、或盖住了表上整个东西时拒绝。
use super::*;
use crate::xml::esc;
use crate::xml::patch::{El, Patches, parse};

/// 读进来的 chart 部件和每张表的 drawing，改过的记着新内容。
pub(super) struct Follow {
    /// (部件, XML, 改过没有)。
    charts: Vec<(String, String, bool)>,
    /// 表名 → (drawing 部件, XML, 改过没有)。
    drawings: HashMap<String, (String, String, bool)>,
}

fn rels_target(rels: &str, base: &str, kind: &str) -> Option<String> {
    let root = parse(rels)?;
    root.kids("Relationship")
        .find(|r| {
            r.attr("Type").is_some_and(|t| t.ends_with(kind))
                && r.attr("TargetMode") != Some("External")
        })
        .and_then(|r| r.attr("Target"))
        .map(|t| match t.strip_prefix('/') {
            Some(abs) => abs.to_string(),
            None => {
                let mut parts: Vec<&str> = base.split('/').filter(|s| !s.is_empty()).collect();
                for p in t.split('/') {
                    match p {
                        ".." => {
                            parts.pop();
                        }
                        "." | "" => {}
                        p => parts.push(p),
                    }
                }
                parts.join("/")
            }
        })
}

impl Follow {
    pub(super) fn read(
        data: &[u8],
        book: &Workbook,
        max: u64,
        cancel: Option<&Cancel>,
    ) -> Result<Follow, Fail> {
        let mut charts = vec![];
        let names: Vec<String> = zip::ZipArchive::new(std::io::Cursor::new(data))
            .map_err(|_| bad())?
            .file_names()
            .filter_map(|n| n.ok().map(|n| n.into_owned()))
            .collect();
        for name in names {
            check_cancel(cancel)?;
            if name.starts_with("xl/charts/") && name.ends_with(".xml") && !name.contains("/_rels/")
            {
                let xml = read_part(data, &name, max)?.unwrap_or_default();
                if xml.contains("f>") {
                    charts.push((name, xml, false));
                }
            }
        }
        let mut drawings = HashMap::new();
        for s in &book.sheets {
            check_cancel(cancel)?;
            let (dir, file) = s.part.rsplit_once('/').unwrap_or(("", &s.part));
            let Some(rels) = read_part(data, &format!("{dir}/_rels/{file}.rels"), max)? else {
                continue;
            };
            let Some(part) = rels_target(&rels, dir, "/drawing") else {
                continue;
            };
            if let Some(xml) = read_part(data, &part, max)? {
                drawings.insert(s.name.to_lowercase(), (part, xml, false));
            }
        }
        Ok(Follow { charts, drawings })
    }

    /// 这张表做了一步增删以后，挪图表的引用和这张表上的锚点。
    pub(super) fn moved(&mut self, sheet: &str, m: Shift) -> Result<(), String> {
        let unit = m.axis().unit();
        for (_, xml, changed) in &mut self.charts {
            let root = parse(xml).ok_or_else(bad)?;
            let mut fs = vec![];
            root.all("f", &mut fs);
            let mut p = Patches::default();
            for f in fs {
                let text = f.text(xml);
                if !refers_to(&text, sheet) {
                    continue;
                }
                let new = shift_formula(&text, "", sheet, m)
                    .map_err(|e| format!("图表的数据范围 {text}：{e}"))?;
                if new.contains("#REF!") && !text.contains("#REF!") {
                    return Err(format!(
                        "要删的{unit}盖住了图表用到的整段数据（{text}）：先用 excel_chart 改这张图的数据范围或删图，再删{unit}"
                    ));
                }
                if new != text {
                    p.put(f.inner, f.inner_end, esc(&new));
                }
            }
            if !p.is_empty() {
                *xml = p.apply(xml).ok_or_else(bad)?;
                *changed = true;
            }
        }
        if let Some((_, xml, changed)) = self.drawings.get_mut(&sheet.to_lowercase()) {
            let root = parse(xml).ok_or_else(bad)?;
            let mut p = Patches::default();
            anchors_moved(&root, xml, m, sheet, &mut p)?;
            if !p.is_empty() {
                *xml = p.apply(xml).ok_or_else(bad)?;
                *changed = true;
            }
        }
        Ok(())
    }

    /// 改过的部件的新内容。
    pub(super) fn part(&self, name: &str) -> Option<String> {
        self.charts
            .iter()
            .chain(self.drawings.values())
            .find(|(n, _, changed)| *changed && n == name)
            .map(|(_, x, _)| x.clone())
    }
}

/// 一个号（从 1 数）在这一步之后的号，和它是不是被删了（被删的落到下面第一行、列上）。
fn slide(m: Shift, n: u32) -> (u32, bool) {
    match m {
        Shift::Insert { after, count } | Shift::InsertCols { after, count } => {
            (if n > after { n + count } else { n }, false)
        }
        Shift::Delete(gone) | Shift::DeleteCols(gone) => (
            n - gone.partition_point(|&d| d < n) as u32,
            gone.binary_search(&n).is_ok(),
        ),
    }
}

/// 第 `t` 行（列，从 1 数）的下边（右边）在这一步之后上面有几行：插在它下面的不算，删掉的不算。
/// `to` 端偏移为 0 时它正是图最后盖住那一行的下边，跟着那一行走：紧贴图下边加行，图不变长。
fn edge(m: Shift, t: u32) -> u32 {
    match m {
        Shift::Insert { after, count } | Shift::InsertCols { after, count } => {
            if after < t {
                t + count
            } else {
                t
            }
        }
        Shift::Delete(gone) | Shift::DeleteCols(gone) => {
            t - gone.partition_point(|&d| d <= t) as u32
        }
    }
}

/// 锚点一端在这个方向上的 (号, 偏移) 和它们的元素。
fn end_of<'a>(e: &'a El, xml: &str, axis: Axis) -> Option<(u32, i64, &'a El, &'a El)> {
    let (n, off) = match axis {
        Axis::Row => ("row", "rowOff"),
        Axis::Col => ("col", "colOff"),
    };
    let n_el = e.child(n)?;
    let off_el = e.child(off)?;
    Some((
        n_el.text(xml).trim().parse().ok()?,
        off_el.text(xml).trim().parse().ok()?,
        n_el,
        off_el,
    ))
}

fn anchors_moved(e: &El, xml: &str, m: Shift, sheet: &str, p: &mut Patches) -> Result<(), String> {
    if !e.local().ends_with("Anchor") {
        for c in &e.children {
            anchors_moved(c, xml, m, sheet, p)?;
        }
        return Ok(());
    }
    if e.local() == "absoluteAnchor" || e.attr("editAs") == Some("absolute") {
        return Ok(());
    }
    let axis = m.axis();
    let unit = axis.unit();
    let bad_anchor = || format!("表「{sheet}」上图片或图表的位置认不出，不能{}", axis.verb());
    let from = e
        .child("from")
        .and_then(|f| end_of(f, xml, axis))
        .ok_or_else(bad_anchor)?;
    let to = match e.child("to") {
        Some(t) => Some(end_of(t, xml, axis).ok_or_else(bad_anchor)?),
        None => None,
    };
    if let (Some((t, t_off, ..)), Shift::Delete(gone) | Shift::DeleteCols(gone)) = (to, m)
        && e.attr("editAs") != Some("oneCell")
        && e.local() == "twoCellAnchor"
    {
        let first = from.0 + 1;
        let last = (if t_off > 0 { t + 1 } else { t }).max(first);
        if (first..=last).all(|n| gone.binary_search(&n).is_ok()) {
            return Err(format!(
                "表「{sheet}」要删的{unit}盖住了表上一整个图表（或图片、形状）：先用 excel_chart 删图或挪开，再删{unit}"
            ));
        }
    }
    let put =
        |p: &mut Patches, (n, off, n_el, off_el): (u32, i64, &El, &El), new: u32, gone: bool| {
            if new != n {
                p.put(n_el.inner, n_el.inner_end, new.to_string());
            }
            if gone && off != 0 {
                p.put(off_el.inner, off_el.inner_end, "0");
            }
        };
    let (nf, gone) = slide(m, from.0 + 1);
    if nf > axis.max() {
        return Err(format!(
            "新增{unit}会把表「{sheet}」上的图挪出 Excel 的{unit}数上限"
        ));
    }
    put(p, from, nf - 1, gone);
    if let Some(t) = to {
        // 号都按从 1 数算：`nt - 1` 是新的 `to`。
        let (nt, t_gone) = if e.attr("editAs") == Some("oneCell") {
            (
                (t.0 as i64 + nf as i64 - 1 - from.0 as i64).max(0) as u32 + 1,
                false,
            )
        } else if t.1 == 0 && t.0 > from.0 {
            // 偏移为 0：`to` 在第 t.0 行（从 1 数）的下边。
            (edge(m, t.0) + 1, false)
        } else {
            slide(m, t.0 + 1)
        };
        if nt > axis.max() {
            return Err(format!(
                "新增{unit}会把表「{sheet}」上的图挪出 Excel 的{unit}数上限"
            ));
        }
        put(p, t, nt - 1, t_gone);
    }
    Ok(())
}
