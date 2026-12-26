//! 表格（`docs/decisions.md`「表格、图片、题注」）：`table_edit::apply` 在合成样本上的每种改动。
//! 样本 `build_tables`：5 段「以下是虚构表格。」+ 表题「表 i 示例」+ 表格 + 「表格说明。」，表格依次是
//! 合并格（表格 1）、线画在格子上的三线表（2）、线在表格样式里的三线表（3）、套表（4 外、5 内）、全框线（6）。
//! 另有几份自己拼的：大合并表、页眉表、文本框里的表、有修订的表。
#![cfg(feature = "samples")]

use engine_core::Cancel;
use engine_word::caption;
use engine_word::package::Package;
use engine_word::read::{ReadOptions, Reading};
use engine_word::table_edit::{self, TableApplied, TableOp};
use engine_word::{Document, Error, samples};
use roxmltree::Node;

mod common;
use common::main_xml;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn open(pkg: &Package) -> Document {
    Document::open(&pkg.write().unwrap()).unwrap()
}

fn sample() -> Document {
    open(&samples::build_tables())
}

fn ops(v: serde_json::Value) -> Vec<TableOp> {
    serde_json::from_value(v).unwrap()
}

fn run(doc: &Document, v: serde_json::Value) -> TableApplied {
    table_edit::apply(doc, &ops(v), &Cancel::new()).unwrap()
}

fn run_err(doc: &Document, v: serde_json::Value) -> Error {
    table_edit::apply(doc, &ops(v), &Cancel::new()).unwrap_err()
}

/// 全做成了，交回新文件
fn ok(out: &TableApplied) -> Document {
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    assert!(!out.bytes.is_empty());
    Document::open(&out.bytes).unwrap()
}

fn read(doc: &Document) -> Reading {
    doc.read(&ReadOptions::ALL).unwrap()
}

fn is(n: &Node, name: &str) -> bool {
    n.is_element() && n.tag_name().namespace() == Some(W) && n.tag_name().name() == name
}

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| is(c, name))
}

fn nearest<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.ancestors().skip(1).find(|a| is(a, name))
}

/// 正文里的表格（全文第几个，套着的也算）：每行每格的字（段之间 `\n`，不算套着的表格）
fn grids(doc: &Document) -> Vec<Vec<Vec<String>>> {
    let xml = main_xml(doc);
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let body = tree.descendants().find(|n| is(n, "body")).unwrap();
    body.descendants()
        .filter(|n| is(n, "tbl"))
        .map(|t| {
            t.children()
                .filter(|r| is(r, "tr"))
                .map(|tr| {
                    tr.children()
                        .filter(|c| is(c, "tc"))
                        .map(|tc| {
                            tc.descendants()
                                .filter(|p| {
                                    is(p, "p") && nearest(*p, "tc").map(|x| x.id()) == Some(tc.id())
                                })
                                .map(|p| {
                                    p.descendants()
                                        .filter(|x| {
                                            is(x, "t")
                                                && nearest(*x, "p").map(|y| y.id()) == Some(p.id())
                                        })
                                        .filter_map(|x| x.text())
                                        .collect::<String>()
                                })
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .collect()
                })
                .collect()
        })
        .collect()
}

/// 第 `t` 张表格第 `r` 行各格某一边的线（val, sz）
fn borders(doc: &Document, t: usize, r: usize, side: &str) -> Vec<Option<(String, String)>> {
    let xml = main_xml(doc);
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let body = tree.descendants().find(|n| is(n, "body")).unwrap();
    let tbl = body
        .descendants()
        .filter(|n| is(n, "tbl"))
        .nth(t - 1)
        .unwrap();
    let tr = tbl.children().filter(|n| is(n, "tr")).nth(r - 1).unwrap();
    tr.children()
        .filter(|c| is(c, "tc"))
        .map(|tc| {
            let s = child(tc, "tcPr")
                .and_then(|p| child(p, "tcBorders"))
                .and_then(|b| child(b, side))?;
            let val = s.attribute((W, "val")).unwrap_or("").to_string();
            if val == "nil" || val == "none" {
                return None;
            }
            Some((val, s.attribute((W, "sz")).unwrap_or("").to_string()))
        })
        .collect()
}

/// 第 `t` 张表格各行有没有 `tblHeader`
fn header_rows(doc: &Document, t: usize) -> Vec<bool> {
    let xml = main_xml(doc);
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let body = tree.descendants().find(|n| is(n, "body")).unwrap();
    let tbl = body
        .descendants()
        .filter(|n| is(n, "tbl"))
        .nth(t - 1)
        .unwrap();
    tbl.children()
        .filter(|n| is(n, "tr"))
        .map(|tr| {
            child(tr, "trPr")
                .and_then(|p| child(p, "tblHeader"))
                .is_some()
        })
        .collect()
}

/// 第 `t` 张表格的列宽表
fn grid_cols(doc: &Document, t: usize) -> Vec<i64> {
    let xml = main_xml(doc);
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let body = tree.descendants().find(|n| is(n, "body")).unwrap();
    let tbl = body
        .descendants()
        .filter(|n| is(n, "tbl"))
        .nth(t - 1)
        .unwrap();
    child(tbl, "tblGrid")
        .unwrap()
        .children()
        .filter(|c| is(c, "gridCol"))
        .map(|c| c.attribute((W, "w")).unwrap().parse().unwrap())
        .collect()
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

fn texts(rows: &[&[&str]]) -> Vec<Vec<String>> {
    rows.iter().map(|r| s(r)).collect()
}

/// 表外的段一字不差：新文件里去掉表格里的段，和原来的一样（除了 `skip` 里新加、删掉的段）
fn outside(doc: &Document) -> Vec<String> {
    read(doc)
        .paras
        .iter()
        .filter(|p| !p.label.contains("表格"))
        .map(|p| p.plain.clone())
        .collect()
}

// ---------- 自己拼的文档 ----------

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn para(text: &str) -> String {
    format!(
        r#"<w:p><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
        esc(text)
    )
}

fn tc(text: &str, tcpr: &str) -> String {
    format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="0" w:type="auto"/>{tcpr}</w:tcPr><w:p><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p></w:tc>"#,
        esc(text)
    )
}

fn tr(cells: &[String]) -> String {
    format!("<w:tr>{}</w:tr>", cells.concat())
}

fn tbl(cols: usize, rows: &[String], props: &str) -> String {
    format!(
        r#"<w:tbl><w:tblPr>{props}<w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid>{}</w:tblGrid>{}</w:tbl>"#,
        r#"<w:gridCol w:w="2000"/>"#.repeat(cols),
        rows.concat()
    )
}

/// 正文换成这些（样式表来自 `build_tables`）
fn pkg(body: &[String]) -> Package {
    let mut pkg = samples::build_tables();
    let xml = pkg.get_str("word/document.xml").unwrap();
    let (head, rest) = xml.split_once("<w:body>").unwrap();
    let sect = &rest[rest.find("<w:sectPr").unwrap()..rest.find("</w:body>").unwrap()];
    pkg.set(
        "word/document.xml",
        format!(
            "{head}<w:body>{}{sect}</w:body></w:document>",
            body.concat()
        )
        .into_bytes(),
    );
    pkg
}

fn custom(body: &[String]) -> Document {
    open(&pkg(body))
}

/// 4×4 的表：第 1 行 1–2 格横并（「横」），第 2–3 行第 3 列竖并（「竖」）
fn merged() -> Document {
    let span = r#"<w:gridSpan w:val="2"/>"#;
    let rows = vec![
        tr(&[tc("横", span), tc("a3", ""), tc("a4", "")]),
        tr(&[
            tc("b1", ""),
            tc("b2", ""),
            tc("竖", r#"<w:vMerge w:val="restart"/>"#),
            tc("b4", ""),
        ]),
        tr(&[
            tc("c1", ""),
            tc("c2", ""),
            tc("", "<w:vMerge/>"),
            tc("c4", ""),
        ]),
        tr(&[tc("d1", ""), tc("d2", ""), tc("d3", ""), tc("d4", "")]),
    ];
    custom(&[para("前文。"), tbl(4, &rows, ""), para("后文。")])
}

// ---------- 加行 ----------

#[test]
fn insert_rows_on_a_three_line_table_with_lines_on_cells() {
    let doc = sample();
    let before = outside(&doc);
    // 表格 2：第 1 行（表头）顶线 12、底线 6，第 2 行底线 12。加在最后
    let out = run(
        &doc,
        serde_json::json!([{"op": "insert_rows", "table": 2, "after_row": 2, "rows": [["丙", "三"]]}]),
    );
    let new = ok(&out);
    assert_eq!(out.changed.len(), 1);
    assert!(
        out.changed[0].label.contains("表格 2 加了 1 行"),
        "{}",
        out.changed[0].label
    );
    assert_eq!(
        grids(&new)[1],
        texts(&[&["项目", "数值"], &["甲", "一"], &["丙", "三"]])
    );
    let thick = Some(("single".to_string(), "12".to_string()));
    assert!(borders(&new, 2, 3, "bottom").iter().all(|b| *b == thick));
    assert!(
        borders(&new, 2, 2, "bottom").iter().all(|b| *b != thick),
        "{:?}",
        borders(&new, 2, 2, "bottom")
    );
    // 段：第 14 段后加了 2 段
    assert_eq!(out.shifts.iter().map(|s| s.by).sum::<i64>(), 2);
    assert!(out.shifts.iter().all(|s| s.after == 14));
    assert_eq!(read(&new).total, read(&doc).total + 2);
    assert_eq!(outside(&new), before);
    assert_eq!(out.tables.len(), 1);
    assert_eq!(
        (
            out.tables[0].table,
            out.tables[0].rows,
            out.tables[0].cols,
            out.tables[0].was
        ),
        (2, 3, 2, Some(2))
    );
}

#[test]
fn insert_rows_at_the_top_moves_the_top_line_and_keeps_header_repeat() {
    let doc = sample();
    let out = run(
        &doc,
        serde_json::json!([{"op": "insert_rows", "table": 2, "after_row": 0, "rows": [["新头", "新值"]]}]),
    );
    let new = ok(&out);
    assert_eq!(grids(&new)[1][0], s(&["新头", "新值"]));
    let thick = Some(("single".to_string(), "12".to_string()));
    assert!(borders(&new, 2, 1, "top").iter().all(|b| *b == thick));
    assert!(borders(&new, 2, 2, "top").iter().all(|b| *b != thick));
    // 照第 1 行（表头）抄：两行都重复
    assert_eq!(header_rows(&new, 2), vec![true, true, false]);
}

#[test]
fn insert_rows_in_the_middle_of_a_styled_and_a_grid_table() {
    let doc = sample();
    let out = run(
        &doc,
        serde_json::json!([
            {"op": "insert_rows", "table": 3, "after_row": 1, "rows": [["中", "间"], ["再", ""]]},
            {"op": "insert_rows", "table": 6, "after_row": 1, "rows": [["全框丙"]]}
        ]),
    );
    let new = ok(&out);
    let g = grids(&new);
    assert_eq!(
        g[2],
        texts(&[&["项目", "数值"], &["中", "间"], &["再", ""], &["乙", "二"]])
    );
    assert_eq!(g[5], texts(&[&["全框甲", "全框乙"], &["全框丙", ""]]));
    // 表头之后加的行不重复表头
    assert_eq!(header_rows(&new, 3), vec![true, false, false, false]);
    assert_eq!(out.changed.len(), 2);
}

#[test]
fn insert_rows_below_a_vertical_merge_does_not_cut_it() {
    let doc = merged();
    // 第 2–3 行竖并：插在第 2 行后面会切开，拒绝；插在第 3 行后面可以
    let out = run(
        &doc,
        serde_json::json!([
            {"op": "insert_rows", "table": 1, "after_row": 2, "rows": [["x"]]},
            {"op": "insert_rows", "table": 1, "after_row": 3, "rows": [["e1", "e2", "e3", "e4"]]}
        ]),
    );
    assert_eq!(out.rejected.len(), 1);
    assert_eq!(out.rejected[0].op, 0);
    assert_eq!(out.rejected[0].kind, "not_editable");
    let new = Document::open(&out.bytes).unwrap();
    assert_eq!(grids(&new)[0][3], s(&["e1", "e2", "e3", "e4"]));
    assert_eq!(grids(&new)[0].len(), 5);
}

#[test]
fn insert_rows_in_the_merged_sample_copies_the_row_shape() {
    let doc = sample();
    // 表格 1：第 1 行横并（表头），第 2–3 行第 1 列竖并。加在最后
    let out = run(
        &doc,
        serde_json::json!([{"op": "insert_rows", "table": 1, "after_row": 3, "rows": [["三", "四"]]}]),
    );
    let new = ok(&out);
    assert_eq!(grids(&new)[0][3], s(&["三", "四"]));
    let xml = main_xml(&new);
    // 新行不带竖并
    assert_eq!(
        xml.matches("<w:vMerge").count(),
        main_xml(&doc).matches("<w:vMerge").count()
    );
}

#[test]
fn too_many_cells_in_a_new_row_is_refused() {
    let doc = sample();
    let out = run(
        &doc,
        serde_json::json!([{"op": "insert_rows", "table": 2, "after_row": 1, "rows": [["a", "b", "c"]]}]),
    );
    assert!(out.bytes.is_empty());
    assert_eq!(out.rejected[0].kind, "bad_range");
}

// ---------- 删行 ----------

/// 两行的三线表，顶线、表头下线、底线一样粗：加在最后、加在中间、删第 2 行，底线都跟着最后一行
#[test]
fn two_row_three_line_table_with_equal_lines() {
    let line = r#"<w:tcBorders><w:top w:val="single" w:sz="12" w:color="auto"/><w:bottom w:val="single" w:sz="12" w:color="auto"/></w:tcBorders>"#;
    let low = r#"<w:tcBorders><w:bottom w:val="single" w:sz="12" w:color="auto"/></w:tcBorders>"#;
    let doc = custom(&[
        para("前文。"),
        tbl(
            2,
            &[
                tr(&[tc("头1", line), tc("头2", line)]),
                tr(&[tc("甲", low), tc("一", low)]),
            ],
            "",
        ),
        para("后文。"),
    ]);
    let thick = Some(("single".to_string(), "12".to_string()));
    // 加在最后
    let new = ok(&run(
        &doc,
        serde_json::json!([{"op": "insert_rows", "table": 1, "after_row": 2, "rows": [["乙", "二"]]}]),
    ));
    assert_eq!(grids(&new)[0].len(), 3);
    assert!(borders(&new, 1, 3, "bottom").iter().all(|b| *b == thick));
    assert!(
        borders(&new, 1, 2, "bottom").iter().all(|b| *b != thick),
        "{:?}",
        borders(&new, 1, 2, "bottom")
    );
    assert!(borders(&new, 1, 1, "bottom").iter().all(|b| *b == thick));
    // 加在中间：原第 2 行还是最后一行，留着底线；新行没有底线
    let new = ok(&run(
        &doc,
        serde_json::json!([{"op": "insert_rows", "table": 1, "after_row": 1, "rows": [["乙", "二"]]}]),
    ));
    assert_eq!(grids(&new)[0][1], s(&["乙", "二"]));
    assert!(borders(&new, 1, 1, "bottom").iter().all(|b| *b == thick));
    assert!(borders(&new, 1, 2, "bottom").iter().all(|b| *b != thick));
    assert!(borders(&new, 1, 3, "bottom").iter().all(|b| *b == thick));
    // 删第 2 行：表头那行自己有底线
    let new = ok(&run(
        &doc,
        serde_json::json!([{"op": "delete_rows", "table": 1, "which": [2]}]),
    ));
    assert_eq!(grids(&new)[0].len(), 1);
    assert!(borders(&new, 1, 1, "bottom").iter().all(|b| *b == thick));
}

#[test]
fn delete_the_last_row_of_a_three_line_table_moves_the_bottom_line() {
    let doc = custom(&[
        para("前文。"),
        tbl(
            2,
            &[
                tr(&[
                    tc(
                        "头1",
                        r#"<w:tcBorders><w:top w:val="single" w:sz="12" w:color="auto"/><w:bottom w:val="single" w:sz="6" w:color="auto"/></w:tcBorders>"#,
                    ),
                    tc(
                        "头2",
                        r#"<w:tcBorders><w:top w:val="single" w:sz="12" w:color="auto"/><w:bottom w:val="single" w:sz="6" w:color="auto"/></w:tcBorders>"#,
                    ),
                ]),
                tr(&[tc("甲", ""), tc("一", "")]),
                tr(&[
                    tc(
                        "乙",
                        r#"<w:tcBorders><w:bottom w:val="single" w:sz="12" w:color="auto"/></w:tcBorders>"#,
                    ),
                    tc(
                        "二",
                        r#"<w:tcBorders><w:bottom w:val="single" w:sz="12" w:color="auto"/></w:tcBorders>"#,
                    ),
                ]),
            ],
            "",
        ),
        para("后文。"),
    ]);
    let out = run(
        &doc,
        serde_json::json!([{"op": "delete_rows", "table": 1, "which": [3]}]),
    );
    let new = ok(&out);
    assert_eq!(grids(&new)[0], texts(&[&["头1", "头2"], &["甲", "一"]]));
    let thick = Some(("single".to_string(), "12".to_string()));
    assert!(
        borders(&new, 1, 2, "bottom").iter().all(|b| *b == thick),
        "{:?}",
        borders(&new, 1, 2, "bottom")
    );
    assert_eq!(out.shifts.iter().map(|s| s.by).sum::<i64>(), -2);
    assert_eq!(read(&new).total, read(&doc).total - 2);

    // 删第一行：顶线挪到新的第一行
    let out = run(
        &doc,
        serde_json::json!([{"op": "delete_rows", "table": 1, "which": [1]}]),
    );
    let new = ok(&out);
    assert_eq!(grids(&new)[0][0], s(&["甲", "一"]));
    assert!(borders(&new, 1, 1, "top").iter().all(|b| *b == thick));
}

#[test]
fn delete_rows_in_styled_grid_and_merged_tables() {
    let doc = sample();
    let out = run(
        &doc,
        serde_json::json!([
            {"op": "delete_rows", "table": 3, "which": [2]},
            {"op": "delete_rows", "table": 1, "which": [2]}
        ]),
    );
    // 表格 1 第 2 行是竖并的开头：删了切开，拒绝
    assert_eq!(out.rejected.len(), 1);
    assert_eq!(
        (out.rejected[0].op, out.rejected[0].kind),
        (1, "not_editable")
    );
    let new = Document::open(&out.bytes).unwrap();
    assert_eq!(grids(&new)[2], texts(&[&["项目", "数值"]]));

    // 整块一起删可以
    let out = run(
        &doc,
        serde_json::json!([{"op": "delete_rows", "table": 1, "which": [2, 3]}]),
    );
    let new = ok(&out);
    assert_eq!(grids(&new)[0], texts(&[&["横向合并"]]));
}

#[test]
fn delete_every_row_is_refused() {
    let doc = sample();
    let out = run(
        &doc,
        serde_json::json!([{"op": "delete_rows", "table": 6, "which": [1]}]),
    );
    assert!(out.bytes.is_empty());
    assert_eq!(out.rejected[0].kind, "bad_range");
    assert!(
        out.rejected[0].why.contains("delete"),
        "{}",
        out.rejected[0].why
    );
}

// ---------- 加删列 ----------

#[test]
fn insert_a_column_keeps_the_total_width() {
    let doc = sample();
    let out = run(
        &doc,
        serde_json::json!([{"op": "insert_columns", "table": 2, "after_col": 2, "texts": ["单位", "元"]}]),
    );
    let new = ok(&out);
    assert_eq!(
        grids(&new)[1],
        texts(&[&["项目", "数值", "单位"], &["甲", "一", "元"]])
    );
    let w = grid_cols(&new, 2);
    assert_eq!(w.len(), 3);
    assert!((w.iter().sum::<i64>() - 6000).abs() <= 3, "{w:?}");
    // 新列照第 2 列：表头的顶线、末行的底线都有
    let thick = Some(("single".to_string(), "12".to_string()));
    assert_eq!(borders(&new, 2, 1, "top")[2], thick);
    assert_eq!(borders(&new, 2, 2, "bottom")[2], thick);
    assert_eq!(out.shifts.iter().map(|s| s.by).sum::<i64>(), 2);
}

#[test]
fn insert_a_column_at_the_left_with_a_width() {
    let doc = sample();
    let out = run(
        &doc,
        serde_json::json!([{"op": "insert_columns", "table": 6, "after_col": 0, "texts": ["序"], "width_cm": 1.0}]),
    );
    let new = ok(&out);
    assert_eq!(grids(&new)[5], texts(&[&["序", "全框甲", "全框乙"]]));
    let w = grid_cols(&new, 6);
    assert!((w[0] - 567).abs() <= 2, "{w:?}");
}

#[test]
fn columns_across_merged_cells() {
    let doc = merged();
    // 第 1 列和第 2 列之间：第 1 行横并被切开，拒绝；第 3 列后面可以；第 4 列删得了
    let out = run(
        &doc,
        serde_json::json!([
            {"op": "insert_columns", "table": 1, "after_col": 1},
            {"op": "insert_columns", "table": 1, "after_col": 3, "texts": ["n1", "n2", "n3", "n4"]},
            {"op": "delete_columns", "table": 1, "which": [4]}
        ]),
    );
    assert_eq!(out.rejected.len(), 1, "{:#?}", out.rejected);
    assert_eq!(
        (out.rejected[0].op, out.rejected[0].kind),
        (0, "not_editable")
    );
    let new = Document::open(&out.bytes).unwrap();
    let g = grids(&new);
    assert_eq!(g[0][0], s(&["横", "a3", "n1"]));
    assert_eq!(g[0][3], s(&["d1", "d2", "d3", "n4"]));
    // 竖并跨着第 3 列：新列在它右边，竖并还在
    assert!(main_xml(&new).contains(r#"<w:vMerge w:val="restart"/>"#));
}

#[test]
fn delete_columns_cutting_a_merge_is_refused_whole_merge_works() {
    let doc = merged();
    let out = run(
        &doc,
        serde_json::json!([{"op": "delete_columns", "table": 1, "which": [1]}]),
    );
    assert!(out.bytes.is_empty());
    assert_eq!(out.rejected[0].kind, "not_editable");
    let out = run(
        &doc,
        serde_json::json!([{"op": "delete_columns", "table": 1, "which": [1, 2]}]),
    );
    let new = ok(&out);
    assert_eq!(
        grids(&new)[0],
        texts(&[&["a3", "a4"], &["竖", "b4"], &["", "c4"], &["d3", "d4"]])
    );
    assert_eq!(grid_cols(&new, 1).len(), 2);
}

#[test]
fn delete_a_column_of_the_sample_tables() {
    let doc = sample();
    let out = run(
        &doc,
        serde_json::json!([
            {"op": "delete_columns", "table": 2, "which": [2]},
            {"op": "delete_columns", "table": 3, "which": [1]},
            {"op": "delete_columns", "table": 1, "which": [2]}
        ]),
    );
    // 表格 1 第 1 行横跨两列：切开，拒绝
    assert_eq!(out.rejected.len(), 1);
    assert_eq!(out.rejected[0].op, 2);
    let new = Document::open(&out.bytes).unwrap();
    let g = grids(&new);
    assert_eq!(g[1], texts(&[&["项目"], &["甲"]]));
    assert_eq!(g[2], texts(&[&["数值"], &["二"]]));
    assert_eq!(grid_cols(&new, 2), vec![3000]);
}

// ---------- 改格子 ----------

#[test]
fn set_cells_with_and_without_was() {
    let doc = sample();
    let before = outside(&doc);
    let out = run(
        &doc,
        serde_json::json!([
            {"op": "set_cells", "table": 2, "cells": [
                {"row": 2, "col": 1, "text": "丁", "was": "甲"},
                {"row": 2, "col": 2, "text": "第一行\n第二行"}
            ]},
            {"op": "set_cells", "table": 6, "cells": [{"row": 1, "col": 1, "text": "x", "was": "不对"}]}
        ]),
    );
    assert_eq!(out.rejected.len(), 1);
    assert_eq!(
        (out.rejected[0].op, out.rejected[0].kind),
        (1, "para_mismatch")
    );
    let new = Document::open(&out.bytes).unwrap();
    assert_eq!(grids(&new)[1][1], s(&["丁", "第一行\n第二行"]));
    // 一格变成两段
    assert_eq!(out.shifts.iter().map(|s| s.by).sum::<i64>(), 1);
    assert_eq!(outside(&new), before);
    // 格子的线、格式照旧
    let thick = Some(("single".to_string(), "12".to_string()));
    assert!(borders(&new, 2, 2, "bottom").iter().all(|b| *b == thick));
}

#[test]
fn set_cells_inside_a_merge_and_in_nested_tables() {
    let doc = sample();
    // 表格 1 第 3 行第 1 格是竖并的下半截：拒绝；第 2 行第 1 格是开头：可以。表格 5 是套在里面的
    let out = run(
        &doc,
        serde_json::json!([
            {"op": "set_cells", "table": 1, "cells": [{"row": 3, "col": 1, "text": "不行"}]},
            {"op": "set_cells", "table": 1, "cells": [{"row": 2, "col": 1, "text": "竖并开头"}]},
            {"op": "set_cells", "table": 5, "cells": [{"row": 1, "col": 1, "text": "里面改了"}]}
        ]),
    );
    assert_eq!(out.rejected.len(), 1, "{:#?}", out.rejected);
    assert_eq!(out.rejected[0].op, 0);
    let new = Document::open(&out.bytes).unwrap();
    let g = grids(&new);
    assert_eq!(g[0][1][0], "竖并开头");
    assert_eq!(g[4][0][0], "里面改了");
    // 外层的格子里套着表格：外层第 1 格不能整格换字
    let out = run(
        &doc,
        serde_json::json!([{"op": "set_cells", "table": 4, "cells": [{"row": 1, "col": 1, "text": "x"}]}]),
    );
    assert!(out.bytes.is_empty());
    assert_eq!(out.rejected[0].kind, "not_editable");
    // 外层的第 2 格可以
    let out = run(
        &doc,
        serde_json::json!([{"op": "set_cells", "table": 4, "cells": [{"row": 1, "col": 2, "text": "外格改了"}]}]),
    );
    let new = ok(&out);
    assert_eq!(grids(&new)[3][0][1], "外格改了");
}

#[test]
fn nested_and_outer_table_in_one_call_is_bad_range() {
    let doc = sample();
    let e = run_err(
        &doc,
        serde_json::json!([
            {"op": "set_cells", "table": 4, "cells": [{"row": 1, "col": 2, "text": "外"}]},
            {"op": "set_cells", "table": 5, "cells": [{"row": 1, "col": 1, "text": "内"}]}
        ]),
    );
    assert!(matches!(e, Error::BadRange(_)), "{e:?}");
}

#[test]
fn insert_rows_into_a_nested_table() {
    let doc = sample();
    let out = run(
        &doc,
        serde_json::json!([{"op": "insert_rows", "table": 5, "after_row": 1, "rows": [["里面第二行"]]}]),
    );
    let new = ok(&out);
    assert_eq!(grids(&new)[4], texts(&[&["内部"], &["里面第二行"]]));
    // 外层的格子数没变
    assert_eq!(grids(&new)[3].len(), 1);
}

// ---------- 新表格 ----------

#[test]
fn create_three_line_with_a_plain_text_caption() {
    let doc = sample();
    let r = read(&doc);
    let n = r.total;
    // 最后一段「表格说明。」后面：表 6
    let out = run(
        &doc,
        serde_json::json!([{"op": "create", "para": n, "starts_with": "表格说明", "head": ["名称", "数量"], "rows": [["苹果", "3"], ["梨", "5"]], "caption": "水果"}]),
    );
    let new = ok(&out);
    let g = grids(&new);
    assert_eq!(g.len(), 7);
    assert_eq!(
        g[6],
        texts(&[&["名称", "数量"], &["苹果", "3"], &["梨", "5"]])
    );
    let r2 = read(&new);
    // 表题照原来的普通字写：「表 6 水果」
    assert_eq!(r2.paras[n].plain, "表 6 水果");
    let caps = caption::scan(&new).unwrap();
    assert!(
        caps.iter()
            .any(|c| c.plain == "表 6 水果" && c.seq_field.is_none())
    );
    // 三线：顶底 1.5 磅、表头下 0.75 磅；居中、占满版心
    let xml = main_xml(&new);
    let at = xml.rfind("<w:tbl>").unwrap();
    let t = &xml[at..];
    assert!(t.contains(r#"<w:top w:val="single" w:sz="12""#), "{t}");
    assert!(t.contains(r#"<w:bottom w:val="single" w:sz="12""#));
    assert!(t.contains(r#"<w:jc w:val="center"/>"#));
    assert_eq!(
        borders(&new, 7, 1, "bottom")[0],
        Some(("single".into(), "6".into()))
    );
    assert_eq!(header_rows(&new, 7), vec![true, false, false]);
    // 表格后面得有一段（文档最后不能是表格）
    let tail = &xml[xml.rfind("</w:tbl>").unwrap()..];
    assert!(tail.contains("<w:p"), "{tail}");
    assert_eq!(out.tables.len(), 1);
    assert_eq!((out.tables[0].table, out.tables[0].was), (7, None));
    assert!(
        out.changed[0].label.contains("表题「表 6 水果」"),
        "{}",
        out.changed[0].label
    );
    assert!(out.shifts.iter().all(|s| s.after == n));
}

#[test]
fn create_with_a_seq_caption_when_the_document_has_none() {
    let doc = custom(&[para("第一段。"), para("第二段。")]);
    let out = run(
        &doc,
        serde_json::json!([{"op": "create", "para": 1, "starts_with": "第一段", "rows": [["a", "b"]], "look": "grid", "caption": "数据"}]),
    );
    let new = ok(&out);
    let xml = main_xml(&new);
    assert!(xml.contains("SEQ 表"), "{xml}");
    let r = read(&new);
    assert_eq!(r.paras[1].plain, "表 1 数据");
    assert_eq!(r.paras.last().unwrap().plain, "第二段。");
    // 全框线
    let t = &xml[xml.find("<w:tbl>").unwrap()..];
    for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        assert!(
            t.contains(&format!(r#"<w:{side} w:val="single" w:sz="4""#)),
            "{side}"
        );
    }
}

#[test]
fn create_plain_and_with_a_table_style() {
    let doc = sample();
    let out = run(
        &doc,
        serde_json::json!([
            {"op": "create", "para": 1, "starts_with": "以下是", "rows": [["无线"]], "look": "plain"},
            {"op": "create", "para": 8, "starts_with": "表格说明", "head": ["甲", "乙"], "look": "Three Line"},
            {"op": "create", "para": 15, "starts_with": "表格说明", "rows": [["x"]], "look": "没有这个样式"}
        ]),
    );
    assert_eq!(out.rejected.len(), 1);
    assert_eq!((out.rejected[0].op, out.rejected[0].kind), (2, "bad_range"));
    let new = Document::open(&out.bytes).unwrap();
    let g = grids(&new);
    assert_eq!(g.len(), 8);
    assert_eq!(g[0], texts(&[&["无线"]]));
    assert_eq!(g[2], texts(&[&["甲", "乙"]]));
    let xml = main_xml(&new);
    assert_eq!(xml.matches(r#"<w:tblStyle w:val="ThreeLine"/>"#).count(), 2);
    // 新表格按位置编号：第 1 段后的是表格 1、第 8 段后的是表格 3
    let made: Vec<usize> = out.changed.iter().map(|c| c.table).collect();
    assert_eq!(made, vec![1, 3]);
}

#[test]
fn create_after_a_table_and_widths() {
    let doc = sample();
    // 第 14 段在表格 2 里：新表格放在表格 2 后面，中间隔一个空段
    let out = run(
        &doc,
        serde_json::json!([{"op": "create", "para": 14, "starts_with": "一", "rows": [["p", "q"]], "widths_cm": [2, 4]}]),
    );
    let new = ok(&out);
    let g = grids(&new);
    assert_eq!(g[2], texts(&[&["p", "q"]]));
    let w = grid_cols(&new, 3);
    assert!(
        (w[0] - 1134).abs() <= 2 && (w[1] - 2268).abs() <= 2,
        "{w:?}"
    );
    let r = read(&new);
    // 表格 2 后面：空段、新表格、「表格说明。」
    let p = r.paras.iter().position(|p| p.plain == "p").unwrap();
    assert_eq!(r.paras[p - 1].plain, "");
    assert!(!r.paras[p - 1].label.contains("表格"));
}

#[test]
fn two_creates_with_seq_captions_number_on() {
    let doc = custom(&[para("一。"), para("二。"), para("三。")]);
    let out = run(
        &doc,
        serde_json::json!([
            {"op": "create", "para": 3, "starts_with": "三", "rows": [["c"]], "caption": "后"},
            {"op": "create", "para": 1, "starts_with": "一", "rows": [["a"]], "caption": "前"}
        ]),
    );
    let new = ok(&out);
    let caps: Vec<String> = caption::scan(&new)
        .unwrap()
        .into_iter()
        .map(|c| c.plain)
        .collect();
    assert_eq!(caps, s(&["表 1 前", "表 2 后"]));
}

#[test]
fn create_in_a_middle_numbers_on_and_warns() {
    let doc = sample();
    let out = run(
        &doc,
        serde_json::json!([{"op": "create", "para": 8, "starts_with": "表格说明", "rows": [["中"]], "caption": "插进来的"}]),
    );
    let new = ok(&out);
    let r = read(&new);
    assert_eq!(r.paras[8].plain, "表 2 插进来的");
    assert!(
        out.warnings.iter().any(|w| w.contains("word_edit")),
        "{:?}",
        out.warnings
    );
}

/// 带 SEQ 域的表题，`bm` 给了就用书签包着「表 n」
fn seq_cap(n: u32, title: &str, bm: Option<(u32, &str)>) -> String {
    let label = format!(
        r#"<w:r><w:t xml:space="preserve">表 </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> SEQ 表 \* ARABIC </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{n}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
    );
    let label = match bm {
        Some((id, name)) => format!(
            r#"<w:bookmarkStart w:id="{id}" w:name="{name}"/>{label}<w:bookmarkEnd w:id="{id}"/>"#
        ),
        None => label,
    };
    format!(
        r#"<w:p><w:pPr><w:pStyle w:val="a5"/></w:pPr>{label}<w:r><w:t xml:space="preserve"> {}</w:t></w:r></w:p>"#,
        esc(title)
    )
}

#[test]
fn create_in_the_middle_renumbers_seq_captions_and_references() {
    let one = tbl(1, &[tr(&[tc("x", "")])], "");
    let doc = custom(&[
        para("正文。"),
        seq_cap(1, "甲", Some((1, "_Ref000000101"))),
        one.clone(),
        para("中间。"),
        seq_cap(2, "乙", Some((2, "_Ref000000102"))),
        one,
        para_ref("_Ref000000102", "表 2"),
    ]);
    let out = run(
        &doc,
        serde_json::json!([{"op": "create", "para": 1, "starts_with": "正文", "rows": [["中"]], "caption": "新"}]),
    );
    let new = ok(&out);
    let r = read(&new);
    let plains: Vec<&str> = r.paras.iter().map(|p| p.plain.as_str()).collect();
    assert!(plains.contains(&"表 1 新"), "{plains:?}");
    assert!(plains.contains(&"表 2 甲"), "{plains:?}");
    assert!(plains.contains(&"表 3 乙"), "{plains:?}");
    assert_eq!(*plains.last().unwrap(), "见表 3。");
    assert!(
        out.warnings
            .iter()
            .any(|w| w.starts_with("后面的编号和引用都已改好")),
        "{:?}",
        out.warnings
    );
    assert!(
        !out.warnings.iter().any(|w| w.contains("F9")),
        "{:?}",
        out.warnings
    );
    assert_eq!(out.fields.len(), 3, "{:?}", out.fields);
}

#[test]
fn delete_in_the_middle_renumbers_seq_captions() {
    let one = tbl(1, &[tr(&[tc("x", "")])], "");
    let doc = custom(&[
        para("正文。"),
        seq_cap(1, "甲", None),
        one.clone(),
        para("中间。"),
        seq_cap(2, "乙", Some((2, "_Ref000000102"))),
        one,
        para_ref("_Ref000000102", "表 2"),
    ]);
    let out = run(
        &doc,
        serde_json::json!([{"op": "delete", "table": 1, "was": "表 1"}]),
    );
    let new = ok(&out);
    let r = read(&new);
    let plains: Vec<&str> = r.paras.iter().map(|p| p.plain.as_str()).collect();
    assert!(plains.contains(&"表 1 乙"), "{plains:?}");
    assert_eq!(*plains.last().unwrap(), "见表 1。");
    assert!(
        !out.warnings.iter().any(|w| w.contains("F9")),
        "{:?}",
        out.warnings
    );
}

/// 「见{REF}。」
fn para_ref(name: &str, result: &str) -> String {
    format!(
        r#"<w:p><w:r><w:t xml:space="preserve">见</w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> REF {name} \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t xml:space="preserve">{}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>。</w:t></w:r></w:p>"#,
        esc(result)
    )
}

#[test]
fn create_with_wrong_starts_with_is_para_mismatch() {
    let doc = sample();
    let out = run(
        &doc,
        serde_json::json!([{"op": "create", "para": 1, "starts_with": "不对", "rows": [["a"]]}]),
    );
    assert!(out.bytes.is_empty());
    assert_eq!(out.rejected[0].kind, "para_mismatch");
}

// ---------- 删表 ----------

#[test]
fn delete_a_table_with_its_caption() {
    let doc = sample();
    let n = read(&doc).total;
    let out = run(
        &doc,
        serde_json::json!([{"op": "delete", "table": 2, "was": "表 2"}]),
    );
    let new = ok(&out);
    let g = grids(&new);
    assert_eq!(g.len(), 5);
    assert_eq!(g[1][0], s(&["项目", "数值"]));
    let r = read(&new);
    // 表题 1 段 + 4 格
    assert_eq!(r.total, n - 5);
    assert!(!r.paras.iter().any(|p| p.plain == "表 2 示例"));
    assert_eq!(r.paras[8].plain, "以下是虚构表格。");
    assert_eq!(out.shifts.iter().map(|s| s.by).sum::<i64>(), -5);
    assert!(
        out.warnings.iter().any(|w| w.contains("后面的 3 个表题")),
        "{:?}",
        out.warnings
    );
    assert!(out.changed[0].label.contains("连表题"));
}

#[test]
fn delete_needs_the_right_was_and_works_on_first_cell() {
    let doc = sample();
    let out = run(
        &doc,
        serde_json::json!([{"op": "delete", "table": 6, "was": "不对"}]),
    );
    assert!(out.bytes.is_empty());
    assert_eq!(out.rejected[0].kind, "para_mismatch");
    let out = run(
        &doc,
        serde_json::json!([{"op": "delete", "table": 6, "was": "全框甲"}]),
    );
    let new = ok(&out);
    assert_eq!(grids(&new).len(), 5);
}

#[test]
fn delete_the_outer_table_takes_the_inner_with_it() {
    let doc = sample();
    let out = run(
        &doc,
        serde_json::json!([{"op": "delete", "table": 4, "was": "表 4"}]),
    );
    let new = ok(&out);
    let g = grids(&new);
    assert_eq!(g.len(), 4);
    assert_eq!(g[3], texts(&[&["全框甲", "全框乙"]]));
}

#[test]
fn delete_between_two_tables_leaves_a_paragraph() {
    let t = |x: &str| tbl(1, &[tr(&[tc(x, "")])], "");
    let doc = custom(&[para("前。"), t("一"), t("二"), t("三"), para("后。")]);
    let out = run(
        &doc,
        serde_json::json!([{"op": "delete", "table": 2, "was": "二"}]),
    );
    let new = ok(&out);
    assert_eq!(grids(&new), vec![texts(&[&["一"]]), texts(&[&["三"]])]);
    let xml = main_xml(&new);
    assert!(xml.contains("</w:tbl><w:p/><w:tbl>"), "{xml}");
}

// ---------- 打架、不能改的 ----------

#[test]
fn conflicting_ops_are_bad_range_for_the_whole_call() {
    let doc = sample();
    for v in [
        serde_json::json!([
            {"op": "delete_rows", "table": 2, "which": [2]},
            {"op": "insert_rows", "table": 2, "after_row": 2, "rows": [["x"]]}
        ]),
        serde_json::json!([
            {"op": "delete", "table": 3, "was": "表 3"},
            {"op": "set_cells", "table": 3, "cells": [{"row": 1, "col": 1, "text": "x"}]}
        ]),
        serde_json::json!([
            {"op": "set_cells", "table": 2, "cells": [{"row": 1, "col": 1, "text": "x"}]},
            {"op": "set_cells", "table": 2, "cells": [{"row": 1, "col": 1, "text": "y"}]}
        ]),
        serde_json::json!([
            {"op": "delete_rows", "table": 2, "which": [2]},
            {"op": "set_cells", "table": 2, "cells": [{"row": 2, "col": 1, "text": "y"}]}
        ]),
        serde_json::json!([
            {"op": "delete_columns", "table": 2, "which": [2]},
            {"op": "insert_columns", "table": 2, "after_col": 2}
        ]),
        serde_json::json!([
            {"op": "delete", "table": 2, "was": "表 2"},
            {"op": "create", "para": 10, "starts_with": "表 2", "rows": [["x"]]}
        ]),
    ] {
        let e = run_err(&doc, v.clone());
        assert!(matches!(e, Error::BadRange(_)), "{v}: {e:?}");
    }
}

#[test]
fn several_ops_on_one_table_go_together() {
    let doc = sample();
    let out = run(
        &doc,
        serde_json::json!([
            {"op": "insert_rows", "table": 2, "after_row": 1, "rows": [["新", "行"]]},
            {"op": "insert_columns", "table": 2, "after_col": 1, "texts": ["中1", "中2"]},
            {"op": "set_cells", "table": 2, "cells": [{"row": 2, "col": 2, "text": "改"}]}
        ]),
    );
    let new = ok(&out);
    assert_eq!(
        grids(&new)[1],
        texts(&[
            &["项目", "中1", "数值"],
            &["新", "行", ""],
            &["甲", "中2", "改"]
        ])
    );
    assert_eq!(out.changed.len(), 3);
}

#[test]
fn tables_in_textboxes_can_change_but_not_with_revisions() {
    let boxed = tbl(1, &[tr(&[tc("框里", "")])], "");
    let textbox = format!(
        r#"<w:p><w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml"><v:textbox><w:txbxContent>{boxed}<w:p/></w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>"#
    );
    let revised = tbl(
        1,
        &[
            tr(&[tc("旧", "")]),
            r#"<w:tr><w:trPr><w:ins w:id="9" w:author="A" w:date="2026-01-01T00:00:00Z"/></w:trPr><w:tc><w:p><w:r><w:t>新加</w:t></w:r></w:p></w:tc></w:tr>"#.to_string(),
        ],
        "",
    );
    let doc = custom(&[para("前。"), textbox, para("中。"), revised, para("后。")]);
    let r = read(&doc);
    // 文本框里的表格也占一个号（「读」不列它）：有修订的是表格 2
    assert_eq!(r.tables.last().map(|t| t.index), Some(2), "{:?}", r.tables);
    let out = run(
        &doc,
        serde_json::json!([
            {"op": "set_cells", "table": 1, "cells": [{"row": 1, "col": 1, "text": "x"}]},
            {"op": "insert_rows", "table": 2, "after_row": 1, "rows": [["y"]]},
            {"op": "delete", "table": 2, "was": "旧"}
        ]),
    );
    assert_eq!(out.changed.len(), 1);
    assert!(common::part(&out.bytes, "word/document.xml").contains(">x<"));
    assert_eq!(out.rejected.len(), 2);
    assert!(
        out.rejected.iter().all(|r| r.kind == "not_editable"),
        "{:#?}",
        out.rejected
    );
}

#[test]
fn header_tables_are_not_counted() {
    let mut p = samples::build_tables();
    // 页眉里放一张表：「表格 N」只数正文的
    let rels = p.get_str("word/_rels/document.xml.rels").unwrap();
    if rels.contains("header") {
        let doc = open(&p);
        let n = read(&doc).tables.len();
        let out = run(
            &doc,
            serde_json::json!([{"op": "set_cells", "table": n + 1, "cells": [{"row": 1, "col": 1, "text": "x"}]}]),
        );
        assert_eq!(out.rejected[0].kind, "bad_range");
        return;
    }
    p.set(
        "word/header1.xml",
        format!(
            r#"<w:hdr xmlns:w="{W}">{}<w:p/></w:hdr>"#,
            tbl(1, &[tr(&[tc("页眉表", "")])], "")
        )
        .into_bytes(),
    );
    let doc = open(&p);
    let n = read(&doc).tables.len();
    assert_eq!(n, 6);
    let out = run(
        &doc,
        serde_json::json!([{"op": "set_cells", "table": 7, "cells": [{"row": 1, "col": 1, "text": "x"}]}]),
    );
    assert_eq!(out.rejected[0].kind, "bad_range");
}

#[test]
fn unknown_table_and_rows_are_bad_range() {
    let doc = sample();
    let out = run(
        &doc,
        serde_json::json!([
            {"op": "delete_rows", "table": 9, "which": [1]},
            {"op": "delete_rows", "table": 2, "which": [5]},
            {"op": "set_cells", "table": 2, "cells": [{"row": 1, "col": 3, "text": "x"}]},
            {"op": "insert_columns", "table": 2, "after_col": 3}
        ]),
    );
    assert!(out.bytes.is_empty());
    assert_eq!(out.rejected.len(), 4);
    assert!(
        out.rejected.iter().all(|r| r.kind == "bad_range"),
        "{:#?}",
        out.rejected
    );
}

#[test]
fn bad_args_are_refused_before_reading() {
    let doc = sample();
    let e = run_err(
        &doc,
        serde_json::json!([{"op": "delete_rows", "table": 0, "which": [1]}]),
    );
    assert!(matches!(e, Error::BadRange(_)));
}

#[test]
fn delete_with_an_empty_first_cell_takes_the_read_first_row() {
    let doc = custom(&[
        para("前。"),
        tbl(2, &[tr(&[tc("", ""), tc("右上", "")])], ""),
        para("后。"),
    ]);
    // word_read 的 first_row 是「| 右上」这样：前面的竖线、空格不算
    for was in ["右上", "| 右上"] {
        let out = run(
            &doc,
            serde_json::json!([{"op": "delete", "table": 1, "was": was}]),
        );
        assert!(grids(&ok(&out)).is_empty(), "{was}");
    }
    let out = run(
        &doc,
        serde_json::json!([{"op": "delete", "table": 1, "was": "|"}]),
    );
    assert_eq!(out.rejected[0].kind, "para_mismatch");
}
