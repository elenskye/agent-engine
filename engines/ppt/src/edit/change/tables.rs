//! 表格的字段和数据：同位置的格子保留原格式，新增的沿用邻近行列。
use super::fields::{Xml, format_text, local_frame, local_frame_scale};
use super::*;
use crate::edit::{
    patch::{copy, kids},
    retext::{Ask, Style, retext},
    table::{Grid, TableSpec, split},
};
use crate::model::{Frame, Table};
const A16: &str = "http://schemas.microsoft.com/office/drawing/2014/main";

fn table_node<'a, 'i>(n: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    kid(n, A, "graphic")
        .and_then(|n| kid(n, A, "graphicData"))
        .and_then(|n| kid(n, A, "tbl"))
}

fn new_identity(x: &mut Xml<'_>, n: Node<'_, '_>, name: &str, id: u32) {
    if let Some(old) = n.descendants().find(|n| n.has_tag_name((A16, name))) {
        x.attr(old, "val", Some(&id.to_string()));
    } else {
        let uri = if name == "rowId" {
            "{0D108BD9-81ED-4DB2-BD59-A6C34878D82A}"
        } else {
            "{9D8B030D-6E8A-4147-A177-3AD203B41FA5}"
        };
        let ext = format!(
            "<a:ext xmlns:a=\"{A}\" uri=\"{uri}\"><a16:{name} xmlns:a16=\"{A16}\" val=\"{id}\"/></a:ext>"
        );
        if let Some(list) = kid(n, A, "extLst") {
            x.child(list, None, ext);
        } else {
            x.child(
                n,
                None,
                format!("<a:extLst xmlns:a=\"{A}\">{ext}</a:extLst>"),
            );
        }
    }
}
fn old_text(t: &Table, r: usize, c: usize) -> String {
    t.rows[r].cells[c].text.plain().replace('\u{b}', "<br>")
}
fn reword(
    text: &str,
    n: Node<'_, '_>,
    cell: &crate::model::Cell,
    new: &str,
    i: usize,
) -> Result<crate::edit::retext::Retext, Reason> {
    if n.descendants()
        .any(|n| matches!(n.tag_name().name(), "blip" | "oMath" | "oMathPara"))
        && new != cell.text.plain()
    {
        return Err(refused("格子有图片或公式，只能原样保留"));
    }
    let b = kid(n, A, "txBody").ok_or_else(missing)?;
    retext(
        text,
        b,
        &cell.text,
        Style {
            cell: true,
            ..Default::default()
        },
        &[(i, Ask::All(new))],
    )
    .map_err(|list| refused(list[0].1.clone()))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply(
    s: &mut Session,
    page: usize,
    i: usize,
    e: &Element,
    n: Node<'_, '_>,
    t: &Table,
    o: &Object,
    raw: &Map<String, Value>,
    x: &mut Xml<'_>,
    frame: &mut Frame,
) -> Result<Option<Frame>, Reason> {
    if o.table.is_none()
        && o.font_size.is_none()
        && o.color.is_none()
        && o.align.is_none()
        && o.area.is_none()
        && o.grid.is_none()
        && o.box_.is_none()
        && (o.rotate.is_none() || e.id.0.len() == 1)
    {
        return Ok(None);
    }
    let tbl = table_node(n).ok_or_else(missing)?;
    let pr = kid(tbl, A, "tblPr").ok_or_else(missing)?;
    let grid = kid(tbl, A, "tblGrid").ok_or_else(missing)?;
    let rows: Vec<_> = kids(tbl, A, "tr").collect();
    let cols: Vec<_> = kids(grid, A, "gridCol").collect();
    let (nr, nc) = (rows.len(), cols.len());
    if nr == 0
        || nc == 0
        || t.rows.len() != nr
        || t.columns.len() != nc
        || t.rows.iter().any(|r| r.cells.len() != nc)
    {
        return Err(refused("表格行列读不准"));
    }
    let spec = o.table.as_ref();
    let data = raw.get("table").and_then(|t| t.get("rows")).is_some();
    let merge_set = raw.get("table").and_then(|t| t.get("merge")).is_some();
    let format = o.font_size.is_some() || o.align.is_some() || o.color.is_some();
    let header = spec.and_then(|t| t.header);
    if let Some(header) = header {
        x.attr(pr, "firstRow", Some(if header { "1" } else { "0" }));
        let id = e.id.clone();
        let part = s.source.deck().pages[page].part.clone();
        s.check_object_xml(
            &part,
            Box::new(move |text| {
                let doc = parse(text).map_err(|e| e.detail)?;
                let actual = node(&doc, &id)
                    .ok()
                    .and_then(table_node)
                    .and_then(|n| kid(n, A, "tblPr"))
                    .and_then(|n| n.attribute("firstRow"))
                    .is_some_and(|v| matches!(v, "1" | "true"));
                if actual == header {
                    Ok(())
                } else {
                    Err(format!("[{id}] 的表头设置不对"))
                }
            }),
        );
    }
    if !data
        && !merge_set
        && spec.is_none_or(|t| t.widths.is_none())
        && o.box_.is_none()
        && o.area.is_none()
        && o.grid.is_none()
        && o.font_size.is_none()
        && (o.rotate.is_none() || e.id.0.len() == 1)
    {
        if format {
            for cell in rows.iter().flat_map(|r| kids(*r, A, "tc")) {
                format_text(x, kid(cell, A, "txBody").ok_or_else(missing)?, o)?;
            }
        }
        return Ok(None);
    }
    let mut given = if data {
        spec.unwrap().rows.clone()
    } else {
        (0..nr)
            .map(|r| (0..nc).map(|c| old_text(t, r, c)).collect())
            .collect()
    };
    let (newr, newc) = (given.len(), given.iter().map(Vec::len).max().unwrap_or(0));
    if newr == 0 || newc == 0 || newr > 100 || newc > 30 {
        return Err(bad("rows 要有 1–100 行、1–30 列"));
    }
    for row in &mut given {
        row.resize(newc, String::new());
    }
    let resized = newr != nr || newc != nc;
    let footer = given[newr - 1][0].trim();
    let same_footer = newr != nr && !footer.is_empty() && footer == old_text(t, nr - 1, 0).trim();
    let last = same_footer
        || newr != nr
            && pr
                .attribute("lastRow")
                .is_some_and(|v| matches!(v, "1" | "true"));
    let body_rows = nr - usize::from(last);
    let original_row = |r: usize| {
        if last && r == newr - 1 {
            Some(nr - 1)
        } else {
            (r < body_rows).then_some(r)
        }
    };
    let row_for = |r: usize| original_row(r).unwrap_or(body_rows.saturating_sub(1));
    if resized {
        for (r, row) in t.rows.iter().enumerate() {
            for (c, cell) in row.cells.iter().enumerate() {
                if cell.covered || cell.row_span > 1 || cell.col_span > 1 {
                    let retained = (0..newr).any(|j| original_row(j) == Some(r)) && c < newc;
                    let extends_row = newr > nr && row_for(nr.saturating_sub(1)) == r;
                    let extends_col = newc > nc && c == nc - 1;
                    if !retained || extends_row || extends_col || last && r >= nr.saturating_sub(2)
                    {
                        return Err(refused(
                            "要增减的行列碰到合并，请先用 edit 的 merge: [] 拆开",
                        ));
                    }
                }
            }
        }
    }
    let mut shares: Vec<f64> = (0..newc).map(|c| t.columns[c.min(nc - 1)] as f64).collect();
    if let Some(widths) = spec.and_then(|t| t.widths.as_ref()) {
        if widths.len() != newc || widths.iter().any(|w| *w <= 0. || !w.is_finite()) {
            return Err(bad("widths 要每列一个大于 0 的比例"));
        }
        shares = widths.clone();
    }
    let mut width_changed = newc != nc
        || spec.is_some_and(|t| t.widths.is_some())
        || o.area.is_some()
        || o.grid.is_some()
        || o.box_.is_some();
    let source = s.source.clone();
    let page_model = &source.deck().pages[page];
    let (mut local, height_scale) = local_frame_scale(page_model, n.document(), &e.id, *frame)?;
    let old_local = e
        .own_frame
        .or_else(|| e.frame.as_ref().map(|f| f.value))
        .ok_or_else(missing)?;
    let ratio = |total: i64, extent: i64| {
        if extent > 0 && total > 0 {
            total as f64 / extent as f64
        } else {
            1.
        }
    };
    let width_ratio = ratio(t.columns.iter().sum(), old_local.width);
    let height_ratio = ratio(t.rows.iter().map(|r| r.height).sum(), old_local.height);
    let positioned = o.area.is_some() || o.grid.is_some() || o.box_.is_some();
    let rotated = o.rotate.is_some() && e.id.0.len() > 1;
    width_changed |= rotated && local.width != old_local.width;
    let height_changed = positioned || rotated && local.height != old_local.height;
    if !width_changed {
        local.width = old_local.width;
    }
    if !height_changed {
        local.height = old_local.height;
    }
    // PowerPoint 画表格只看列宽、行高之和，不看外框：说好了多大，列宽之和就得是多大。
    let total = |extent: i64, ratio: f64| {
        if positioned {
            extent
        } else {
            (extent as f64 * ratio).round() as i64
        }
    };
    let grid_width = total(local.width, width_ratio);
    let columns = if width_changed {
        split(grid_width, &shares)
    } else {
        t.columns.clone()
    };
    if columns.iter().any(|w| *w <= 0) {
        return Err(bad("表格列太窄"));
    }
    let mut merges = Vec::new();
    if merge_set {
        merges = spec.unwrap().merge.clone();
    } else {
        for (r, row) in t.rows.iter().enumerate() {
            for (c, cell) in row.cells.iter().enumerate() {
                if !cell.covered && (cell.col_span > 1 || cell.row_span > 1) {
                    let rr = (0..newr)
                        .find(|j| original_row(*j) == Some(r))
                        .ok_or_else(|| refused("合并的格子不能删"))?;
                    let addr = crate::read::render::cell_address;
                    merges.push(format!(
                        "{}:{}",
                        addr(rr + 1, c),
                        addr(rr + cell.row_span as usize, c + cell.col_span as usize - 1)
                    ));
                }
            }
        }
    }
    // 用新建的同一套合并校验和量字逻辑算新尺寸。
    let master = &source.deck().masters[page_model.layout.master];
    let font = o.font_size.filter(|f| *f > 0.).unwrap_or_else(|| {
        t.rows
            .iter()
            .flat_map(|r| &r.cells)
            .flat_map(|c| &c.text.paras)
            .flat_map(|p| &p.spans)
            .map(|s| f64::from(s.props.size.value) / 100.)
            .fold(1., f64::max)
    });
    let resize_height =
        data || width_changed || height_changed || o.font_size.is_some() || merge_set;
    let plan = Grid::plan(
        &TableSpec {
            rows: given.clone(),
            header: header.or(Some(matches!(pr.attribute("firstRow"), Some("1" | "true")))),
            widths: Some(columns.iter().map(|w| *w as f64).collect()),
            merge: merges,
        },
        (columns.iter().sum(), 0),
        font,
        &master.theme.minor,
    )
    .map_err(|v| bad(v.join("；")))?;
    if data
        && plan.cells.iter().zip(&given).any(|(cells, row)| {
            cells
                .iter()
                .zip(row)
                .any(|(cell, text)| (cell.covered.0 || cell.covered.1) && !text.is_empty())
        })
    {
        return Err(bad("合并盖住的格子要给空字符串"));
    }
    let seed = s.seed(i);
    for (c, col) in cols.iter().enumerate() {
        if c >= newc {
            x.replace(*col, String::new());
        } else if width_changed {
            x.attr(*col, "w", Some(&columns[c].to_string()));
        }
    }
    for (c, w) in columns.iter().enumerate().skip(nc) {
        let col = cols[nc - 1];
        let mut copyx = Xml::new(x.text);
        copyx.attr(col, "w", Some(&w.to_string()));
        new_identity(
            &mut copyx,
            col,
            "colId",
            seed.with(&format!("列 {c}")).number(),
        );
        x.child(
            grid,
            kid(grid, A, "extLst"),
            copy(x.text, col, grid, None, copyx.finish()),
        );
    }
    let before_footer = if last {
        Some(rows[nr - 1])
    } else {
        kid(tbl, A, "extLst")
    };
    let mut heights = Vec::new();
    let original_heights: Vec<_> = (0..newr).map(|r| t.rows[row_for(r)].height).collect();
    let scaled = if height_changed {
        split(
            total(local.height, height_ratio),
            &original_heights
                .iter()
                .map(|h| *h as f64)
                .collect::<Vec<_>>(),
        )
    } else {
        original_heights
    };
    let mut retained = BTreeSet::new();
    // 每格该是什么字：没动的照原来的（末尾的空段也在），换过的照换字那一步说的。
    let mut words: Vec<Vec<String>> = Vec::new();
    for r in 0..newr {
        s.cancel.check().map_err(Refused::from)?;
        let oldr = row_for(r);
        let row = rows[oldr];
        let orig = original_row(r);
        if let Some(orig) = orig {
            retained.insert(orig);
        }
        let row_height = if resize_height {
            scaled[r].max(plan.heights[r])
        } else {
            t.rows[oldr].height
        };
        heights.push(row_height);
        let mut rowx = Xml::new(x.text);
        if resize_height {
            rowx.attr(row, "h", Some(&row_height.to_string()));
        }
        let cells: Vec<_> = kids(row, A, "tc").collect();
        words.push(Vec::new());
        for (c, value) in given[r].iter().enumerate() {
            let oldc = c.min(nc - 1);
            let cell = cells.get(oldc).copied().ok_or_else(missing)?;
            let original = orig.is_some() && c < nc;
            let mut cellx = Xml::new(x.text);
            if merge_set || !original {
                let cv = &plan.cells[r][c];
                let (wide, tall) = match cv.covered {
                    (false, false) => cv.span,
                    (true, false) => (1, plan.origin(r, c).1),
                    (false, true) => (plan.origin(r, c).0, 1),
                    (true, true) => (1, 1),
                };
                for (k, v) in [("gridSpan", wide), ("rowSpan", tall)] {
                    cellx.attr(cell, k, (v > 1).then(|| v.to_string()).as_deref());
                }
                for (k, v) in [("hMerge", cv.covered.0), ("vMerge", cv.covered.1)] {
                    cellx.attr(cell, k, v.then_some("1"));
                }
            }
            // 换字本来就把格子首尾空白视作同一段字。
            let keep_footer_text = same_footer && r == newr - 1 && c == 0;
            let mut now = t.rows[oldr].cells[oldc].text.plain();
            if data && !keep_footer_text && (*value != old_text(t, oldr, oldc) || !original) {
                let mut result = reword(x.text, cell, &t.rows[oldr].cells[oldc], value, i)?;
                let lines: Vec<_> = result.want.iter().map(|w| w.text.as_str()).collect();
                now = lines.join("\n");
                cellx.patches.append(&mut result.patches);
                if original {
                    s.anchors_hold(page, &e.id)?;
                    if format {
                        for w in &mut result.want {
                            w.same = None;
                        }
                    }
                    let spot = Touch::Text {
                        id: e.id.clone(),
                        cell: Some((oldr, c)),
                    };
                    if r == oldr {
                        s.put_text(i, page, spot, result)?;
                    } else {
                        s.put_moved_cell_text(i, page, spot, result)?;
                    }
                }
            }
            words[r].push(now);
            if format {
                // 先在原格子内完成换字，再改各段格式，避免补丁打到已删的 run。
                let updated = patch(x.text, cellx.finish());
                let doc = parse(&updated)?;
                let pos = cell.range().start;
                let inner = doc
                    .descendants()
                    .find(|n| n.has_tag_name((A, "tc")) && n.range().start == pos)
                    .ok_or_else(missing)?;
                let mut fmt = Xml::new(&updated);
                format_text(&mut fmt, kid(inner, A, "txBody").ok_or_else(missing)?, o)?;
                let rel = fmt
                    .finish()
                    .into_iter()
                    .map(|(r, v)| {
                        (
                            r.start - inner.range().start..r.end - inner.range().start,
                            v,
                        )
                    })
                    .collect();
                let xml = patch(&updated[inner.range()], rel);
                if c < nc {
                    rowx.replace(cell, xml);
                } else {
                    rowx.child(row, kid(row, A, "extLst"), xml);
                }
            } else if c < nc {
                rowx.patches.extend(cellx.finish());
            } else {
                rowx.child(
                    row,
                    kid(row, A, "extLst"),
                    copy(x.text, cell, row, None, cellx.finish()),
                );
            }
        }
        for cell in cells.iter().skip(newc) {
            rowx.replace(*cell, String::new());
        }
        if orig.is_none() {
            new_identity(
                &mut rowx,
                row,
                "rowId",
                seed.with(&format!("行 {r}")).number(),
            );
        }
        if orig.is_some() {
            x.patches.extend(rowx.finish());
        } else {
            x.child(
                tbl,
                before_footer,
                copy(x.text, row, tbl, None, rowx.finish()),
            );
        }
    }
    for (r, row) in rows.iter().enumerate() {
        if !retained.contains(&r) {
            x.replace(*row, String::new());
        }
    }
    if resized {
        use crate::model::Anchor;
        let lost: Vec<_> = page_model
            .comments
            .iter()
            .filter(|c| {
                if let Anchor::Text {
                    id,
                    cell: Some(cell),
                    ..
                } = &c.anchor
                {
                    if id != &e.id {
                        return false;
                    }
                    return (0..nr).any(|r| {
                        (0..nc).any(|c| {
                            crate::read::render::cell_address(r + 1, c) == *cell
                                && (!retained.contains(&r) || c >= newc)
                        })
                    });
                }
                false
            })
            .map(|c| c.id.clone())
            .collect();
        if !lost.is_empty() {
            s.warnings.push(format!(
                "第 {} 页 [{}] 被删格子上的批注保留。",
                page + 1,
                e.id
            ));
            s.detached_comments(page, &lost)?;
        }
    }
    if resize_height {
        let h = heights.iter().sum::<i64>();
        frame.height = (h as f64 / height_scale).round() as i64;
        let w = local.width;
        local = local_frame(page_model, n.document(), &e.id, *frame)?;
        local.width = w;
        local.height = h;
    }
    let id = e.id.clone();
    s.check(Box::new(move |deck, place| {
        let Some(e) = deck.pages[place(page).unwrap()].find(&id) else {
            return Err(format!("[{id}] 表格不见了"));
        };
        let Kind::Table(t) = &e.kind else {
            return Err(format!("[{id}] 表格不见了"));
        };
        let f = e
            .own_frame
            .or_else(|| e.frame.as_ref().map(|f| f.value))
            .ok_or_else(|| format!("[{id}] 表格没有位置"))?;
        if positioned && t.columns.iter().sum::<i64>().abs_diff(f.width) > 1
            || resize_height
                && t.rows
                    .iter()
                    .map(|r| r.height)
                    .sum::<i64>()
                    .abs_diff(f.height)
                    > 1
            || t.columns != columns
            || t.rows.len() != newr
            || t.rows.iter().map(|r| r.height).ne(heights)
        {
            return Err(format!("[{id}] 表格尺寸不对"));
        }
        for (r, row) in t.rows.iter().enumerate() {
            for (c, cell) in row.cells.iter().enumerate() {
                let p = &plan.cells[r][c];
                if cell.covered != (p.covered.0 || p.covered.1)
                    || !cell.covered && (cell.col_span as usize, cell.row_span as usize) != p.span
                    || cell.text.plain() != words[r][c]
                {
                    return Err(format!(
                        "[{id}] 表格 {} 的字或合并不对",
                        crate::read::render::cell_address(r + 1, c)
                    ));
                }
            }
        }
        Ok(())
    }));
    Ok(resize_height.then_some(local))
}
