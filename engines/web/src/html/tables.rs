//! 转 Markdown 前整理表格（v0.4 Phase 5）。dom_query 的写法：所有 `<th>` 都进表头，每行只数 `<td>`，
//! 行里的格子数不一样就不当表、把字连成一串。所以先把表整理成方方正正的：
//!
//! - 跨行跨列（`rowspan`、`colspan`）展开成格子：表头里跨列的每格都写一遍（「GDP / 2020」「GDP / 2021」），
//!   正文里跨列的只写在第一格、后面留空，跨行的每行都写一遍（每行单读也看得懂）。
//! - 开头几行全是 `<th>` 的是表头，几行并成一行（同一列从上到下用「 / 」连，重复的只留一个）；
//!   没有表头的，第一行当表头（不然转出来是一行空格子）。正文行里的 `<th>`（行头）当普通格子。
//! - 一个字都没有的行（只放图的：地图、头像那一排）去掉，图挪到表前（`images` 照样有）。
//! - `<caption>`（表的标题）挪到表前成一段：dom_query 不写它。
//! - 只剩一行的拆成几段，只剩一格的成一段。
//!
//! 排版用的表不动：套着表的、只有一行的、有一格超过 300 字的、标了 `role="presentation"` 的。
//! 规整的表（表头只在第一行、没有跨格、没有空行、没有标题）也原样不动。
//! 没有 `<th>` 的表：第一行有跨行的格子，跨到的那几行一起当表头（统计表常这样写）。

use super::name_of;
use dom_query::{NodeRef, Selection};

/// 跨格的上限：网页写错的大数（`colspan="1000"`）不展开那么多。
const MAX_SPAN: usize = 100;

/// 一格超过这么多字的是排版用的表（整篇文章放在格子里），不动。
const MAX_CELL_CHARS: usize = 300;

/// 整理 `root` 下的表，交回改没改。
pub(super) fn normalize(root: &NodeRef) -> bool {
    let tables: Vec<NodeRef> = Selection::from(*root).select("table").nodes().to_vec();
    let mut changed = false;
    for table in tables {
        if Selection::from(table).select("table").exists() {
            continue;
        }
        if let Some(html) = rebuild(&table) {
            table.replace_with_html(html);
            changed = true;
        }
    }
    changed
}

/// 表的行（`<thead>`、`<tbody>`、`<tfoot>` 里的也算，套着的小表不算）。
pub(super) fn rows<'a>(table: &NodeRef<'a>) -> Vec<NodeRef<'a>> {
    let mut out = Vec::new();
    for child in table.element_children() {
        match name_of(&child).as_str() {
            "tr" => out.push(child),
            "thead" | "tbody" | "tfoot" => out.extend(
                child
                    .element_children()
                    .into_iter()
                    .filter(|c| name_of(c) == "tr"),
            ),
            _ => {}
        }
    }
    out
}

pub(super) fn cells<'a>(row: &NodeRef<'a>) -> Vec<NodeRef<'a>> {
    row.element_children()
        .into_iter()
        .filter(|c| matches!(name_of(c).as_str(), "th" | "td"))
        .collect()
}

#[derive(Clone)]
struct Cell {
    html: String,
    text: String,
    head: bool,
    /// 跨列展开出来的（不是第一格）。
    spanned: bool,
    /// 往下跨几行（第一格上记）。
    down: usize,
}

fn span(cell: &NodeRef, name: &str) -> usize {
    cell.attr(name)
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(1)
        .min(MAX_SPAN)
}

fn text_of(node: &NodeRef) -> String {
    node.text().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 整理好的表（连同挪到表前的图和标题）；规整的、或者一行都没有的交 `None`。
fn rebuild(table: &NodeRef) -> Option<String> {
    let rows = rows(table);
    let role = table.attr("role").map(|r| r.to_ascii_lowercase());
    if rows.len() < 2 || matches!(role.as_deref(), Some("presentation" | "none")) {
        return None;
    }
    let long = rows
        .iter()
        .flat_map(cells)
        .any(|c| text_of(&c).chars().count() > MAX_CELL_CHARS);
    if long {
        return None;
    }
    let caption = Selection::from(*table)
        .select("caption")
        .nodes()
        .first()
        .map(|c| (c.inner_html().to_string(), text_of(c)))
        .filter(|(_, text)| !text.is_empty());

    let mut irregular = caption.is_some();
    // 展开跨格：pending[列] = (还要往下占几行, 那一格)
    let mut grid: Vec<Vec<Cell>> = Vec::new();
    let mut pending: Vec<Option<(usize, Cell)>> = Vec::new();
    let mut pictures = String::new();
    for row in &rows {
        let mut line: Vec<Cell> = Vec::new();
        let take_pending = |line: &mut Vec<Cell>, pending: &mut Vec<Option<(usize, Cell)>>| {
            while let Some(Some((left, cell))) = pending.get_mut(line.len()) {
                line.push(cell.clone());
                *left -= 1;
                if *left == 0 {
                    pending[line.len() - 1] = None;
                }
            }
        };
        for cell in cells(row) {
            take_pending(&mut line, &mut pending);
            let cols = span(&cell, "colspan");
            let down = span(&cell, "rowspan");
            if cols > 1 || down > 1 {
                irregular = true;
            }
            let first = Cell {
                html: cell.inner_html().to_string(),
                text: text_of(&cell),
                head: name_of(&cell) == "th",
                spanned: false,
                down,
            };
            for i in 0..cols {
                let mut c = first.clone();
                c.spanned = i > 0;
                if down > 1 {
                    let col = line.len();
                    if pending.len() <= col {
                        pending.resize(col + 1, None);
                    }
                    pending[col] = Some((down - 1, c.clone()));
                }
                line.push(c);
            }
        }
        take_pending(&mut line, &mut pending);
        // 后面没有格子了、上面跨下来的还占着的列也补上
        while pending.iter().skip(line.len()).any(Option::is_some) {
            match pending.get_mut(line.len()) {
                Some(Some((left, cell))) => {
                    line.push(cell.clone());
                    *left -= 1;
                    if *left == 0 {
                        pending[line.len() - 1] = None;
                    }
                }
                _ => line.push(Cell {
                    html: String::new(),
                    text: String::new(),
                    head: false,
                    spanned: true,
                    down: 1,
                }),
            }
        }
        if line.iter().all(|c| c.text.is_empty()) {
            // 只放图的行：图挪到表前
            for img in Selection::from(*row).select("img").nodes() {
                pictures += &img.html();
            }
            irregular = true;
            continue;
        }
        grid.push(line);
    }
    if grid.is_empty() {
        return Some(prefix(&caption, &pictures));
    }
    let width = grid.iter().map(Vec::len).max().unwrap_or(0);
    if grid.iter().any(|r| r.len() != width) {
        irregular = true;
    }
    for row in &mut grid {
        while row.len() < width {
            row.push(Cell {
                html: String::new(),
                text: String::new(),
                head: false,
                spanned: true,
                down: 1,
            });
        }
    }
    // 开头全是 <th> 的几行是表头；第二行起，一格占满整行的是正文里的小标题（「Growth」），不算表头
    let mut heads = grid
        .iter()
        .enumerate()
        .take_while(|(i, r)| {
            r.iter().all(|c| c.head) && (*i == 0 || r.iter().filter(|c| !c.spanned).count() > 1)
        })
        .count();
    let no_th = grid.iter().all(|r| r.iter().all(|c| !c.head));
    if no_th {
        // 第一行跨下去的那几行一起当表头，至少留一行正文
        let down = grid[0].iter().map(|c| c.down).max().unwrap_or(1);
        if down > 1 {
            heads = down.min(grid.len() - 1);
        }
    }
    let body_heads = grid.iter().skip(heads).any(|r| r.iter().any(|c| c.head));
    if heads != 1 || body_heads {
        irregular = true;
    }
    let promoted = heads == 0;
    if !irregular {
        return None;
    }

    let mut out = prefix(&caption, &pictures);
    if grid.len() == 1 {
        // 只剩一行：一格一段
        for cell in &grid[0] {
            if !cell.spanned && !cell.text.is_empty() {
                out += &format!("<p>{}</p>", cell.html);
            }
        }
        return Some(out);
    }
    let (head, body): (Vec<String>, &[Vec<Cell>]) = if promoted {
        (
            grid[0]
                .iter()
                .map(|c| {
                    if c.spanned {
                        String::new()
                    } else {
                        c.html.clone()
                    }
                })
                .collect(),
            &grid[1..],
        )
    } else {
        (
            (0..width).map(|j| merged(&grid[..heads], j)).collect(),
            &grid[heads..],
        )
    };
    out += "<table><tr>";
    for h in &head {
        out += &format!("<th>{h}</th>");
    }
    out += "</tr>";
    for row in body {
        out += "<tr>";
        for cell in row {
            if cell.spanned {
                out += "<td></td>";
            } else {
                out += &format!("<td>{}</td>", cell.html);
            }
        }
        out += "</tr>";
    }
    out += "</table>";
    Some(out)
}

/// 几行表头并成一格：从上到下用「 / 」连，和上一行一样的（跨行展开的）只留一个。
fn merged(heads: &[Vec<Cell>], col: usize) -> String {
    let mut parts: Vec<&Cell> = Vec::new();
    for row in heads {
        let cell = &row[col];
        if cell.text.is_empty() || parts.last().is_some_and(|p| p.text == cell.text) {
            continue;
        }
        parts.push(cell);
    }
    parts
        .iter()
        .map(|c| c.html.as_str())
        .collect::<Vec<_>>()
        .join(" / ")
}

fn prefix(caption: &Option<(String, String)>, pictures: &str) -> String {
    let mut out = String::new();
    if let Some((html, _)) = caption {
        out += &format!("<p>{html}</p>");
    }
    if !pictures.is_empty() {
        out += &format!("<p>{pictures}</p>");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use dom_query::Document;

    fn md(table: &str) -> String {
        let doc = Document::from(format!("<html><body>{table}</body></html>").as_str());
        let body = doc.select("body");
        let root = *body.nodes().first().unwrap();
        normalize(&root);
        root.md(None).to_string().trim().replace("\\.", ".")
    }

    #[test]
    fn header_spans_become_one_header_row() {
        let out = md(
            r#"<table><thead><tr><th rowspan="2">Country</th><th colspan="2">GDP</th></tr><tr><th>2020</th><th>2021</th></tr></thead>
            <tbody><tr><td>China</td><td>14.7</td><td>17.7</td></tr></tbody></table>"#,
        );
        assert!(
            out.starts_with("| Country | GDP / 2020 | GDP / 2021 |"),
            "{out}"
        );
        assert!(out.contains("| China | 14.7 | 17.7 |"), "{out}");
    }

    #[test]
    fn body_rowspan_repeats_and_row_headers_stay_in_their_row() {
        let out = md(
            r#"<table><tr><th>Region</th><th>City</th></tr><tr><th rowspan="2">North</th><td>Oslo</td></tr><tr><td>Bergen</td></tr></table>"#,
        );
        assert!(out.contains("| North | Oslo |"), "{out}");
        assert!(out.contains("| North | Bergen |"), "{out}");
        assert!(out.starts_with("| Region | City |"), "{out}");
    }

    #[test]
    fn tables_without_header_use_the_first_row() {
        let out = md(
            "<table><tr><td>Name</td><td>Value</td></tr><tr><td>Alpha</td><td>1</td></tr></table>",
        );
        assert!(out.starts_with("| Name | Value |"), "{out}");
    }

    #[test]
    fn td_headers_with_rowspan_are_headers() {
        let out = md(
            r#"<table><tr><td rowspan="2">分组</td><td colspan="2">营业收入</td></tr><tr><td>金额</td><td>增长</td></tr><tr><td>总计</td><td>1184</td><td>6.7</td></tr></table>"#,
        );
        assert!(
            out.starts_with("| 分组 | 营业收入 / 金额 | 营业收入 / 增长 |"),
            "{out}"
        );
        assert!(out.contains("| 总计 | 1184 | 6.7 |"), "{out}");
    }

    #[test]
    fn body_colspan_fills_the_first_cell_only() {
        let out = md(
            r#"<table><tr><th>Item</th><th>Note</th></tr><tr><th colspan="2">Growth</th></tr><tr><td>GDP</td><td>up</td></tr></table>"#,
        );
        assert!(out.starts_with("| Item | Note |"), "{out}");
        assert!(out.contains("| Growth |  |"), "{out}");
    }

    #[test]
    fn picture_rows_and_captions_move_before_the_table() {
        let out = md(
            r#"<table><caption>Table 1. Exports</caption><tr><td><img src="a.png"></td><td><img src="b.png"></td></tr><tr><th>Year</th><th>Value</th></tr><tr><td>2020</td><td>5</td></tr></table>"#,
        );
        assert!(out.starts_with("Table 1. Exports"), "{out}");
        assert!(out.contains("| Year | Value |"), "{out}");
        assert!(
            out.find("a.png").unwrap() < out.find("| Year").unwrap(),
            "{out}"
        );
    }

    #[test]
    fn regular_and_layout_tables_are_left_alone() {
        let regular = "<table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>";
        let doc = Document::from(regular);
        assert!(!normalize(&doc.root()));

        // 套着表的：外面那张不动（里面那张照常整理）
        let nested = "<table><tr><td><table><tr><td>x</td><td>y</td></tr><tr><td>1</td><td>2</td></tr></table></td></tr></table>";
        let doc = Document::from(nested);
        normalize(&doc.root());
        assert!(doc.select("table table th").exists(), "{}", doc.html());
        // 只有一行的、格子很长的、标了 presentation 的
        let long = "x".repeat(400);
        for layout in [
            r#"<table><tr><td colspan="2">x</td></tr></table>"#.to_string(),
            format!("<table><tr><td>{long}</td><td>y</td></tr><tr><td>1</td></tr></table>"),
            r#"<table role="presentation"><tr><td colspan="2">x</td></tr><tr><td>1</td><td>2</td></tr></table>"#.to_string(),
        ] {
            let doc = Document::from(layout.as_str());
            let before = doc.html().to_string();
            normalize(&doc.root());
            let outer = doc.select("table").nodes().first().map(|t| t.html().to_string());
            assert!(outer.is_some_and(|o| before.contains(o.as_str())), "{layout}");
        }
    }
}
