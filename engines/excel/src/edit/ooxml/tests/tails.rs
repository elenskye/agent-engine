//! 增删行列时表尾和表头跟着走的：条件格式、数据验证的相对公式和范围（落空的去掉），超链接的位置，`cfvo` 的公式，
//! 冻结窗格和选中，整列写法只认大写。都走公开入口（写入 + 独立核对）。
use super::*;
use crate::edit::{AddCols, AddRows, DeleteCols, DeleteRows};

fn public(data: &[u8], request: &Edit) -> EditResult {
    let result = edit(data, request, None).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    assert!(result.bytes.is_some());
    result
}

fn sheet(result: &EditResult, i: usize) -> String {
    part(
        result.bytes.as_ref().unwrap(),
        &format!("xl/worksheets/sheet{i}.xml"),
    )
    .unwrap()
    .unwrap()
}

fn delete_rows(rows: &[u32]) -> Edit {
    Edit {
        delete_rows: vec![DeleteRows {
            sheet: "S".into(),
            rows: rows.to_vec(),
        }],
        ..Edit::default()
    }
}

fn delete_cols(cols: &[&str]) -> Edit {
    Edit {
        delete_cols: vec![DeleteCols {
            sheet: "S".into(),
            cols: cols.iter().map(|c| c.to_string()).collect(),
        }],
        ..Edit::default()
    }
}

fn add_rows(after: u32) -> Edit {
    Edit {
        add_rows: vec![AddRows {
            sheet: "S".into(),
            after,
            rows: vec![vec!["x".into()]],
        }],
        ..Edit::default()
    }
}

fn add_cols(after: &str) -> Edit {
    Edit {
        add_cols: vec![AddCols {
            sheet: "S".into(),
            after: after.into(),
            from_row: 1,
            cols: vec![vec!["x".into()]],
        }],
        ..Edit::default()
    }
}

/// A..C 列、1..4 行都是数。
fn grid() -> String {
    let rows: String = (1..=4)
        .map(|r| {
            let cells: String = ["A", "B", "C"]
                .iter()
                .map(|c| format!(r#"<c r="{c}{r}"><v>{r}</v></c>"#))
                .collect();
            format!(r#"<row r="{r}">{cells}</row>"#)
        })
        .collect();
    format!("<sheetData>{rows}</sheetData>")
}

#[test]
fn rules_rewrite_relative_formulas_when_the_top_left_goes() {
    let tail = r#"<conditionalFormatting sqref="A2:C4"><cfRule type="expression" priority="1" dxfId="0"><formula>A2&gt;2</formula></cfRule></conditionalFormatting><dataValidations count="1"><dataValidation type="custom" sqref="B2:C4"><formula1>COUNTIF($B:$B,B2)=1</formula1></dataValidation></dataValidations><hyperlinks><hyperlink ref="A1" location="S!C4" display="x"/></hyperlinks>"#;
    let data = book_of(&[("S", &format!("{}{tail}", grid()))], &[], "");
    // 删第 2 行：新的左上角是原来的第 3 行，公式先下移一行再随删行上移
    let xml = sheet(&public(&data, &delete_rows(&[2])), 1);
    for want in [
        r#"<conditionalFormatting sqref="A2:C3">"#,
        "<formula>A2&gt;2</formula>",
        r#"<dataValidation type="custom" sqref="B2:C3"><formula1>COUNTIF($B:$B,B2)=1</formula1>"#,
        r#"location="S!C3""#,
    ] {
        assert!(xml.contains(want), "{want}\n{xml}");
    }
    // 删 B 列：数据验证剩 C 列，左上角是原来的 C2；整列 $B:$B 删掉变 #REF!
    let xml = sheet(&public(&data, &delete_cols(&["B"])), 1);
    for want in [
        r#"<conditionalFormatting sqref="A2:B4">"#,
        "<formula>A2&gt;2</formula>",
        r#"sqref="B2:B4"><formula1>COUNTIF(#REF!,B2)=1</formula1>"#,
        r#"location="S!B4""#,
    ] {
        assert!(xml.contains(want), "{want}\n{xml}");
    }
    // 几段的范围删光其中一段：左上角是剩下那段的
    let two = r#"<conditionalFormatting sqref="A1:A2 C1:C2"><cfRule type="expression" priority="1" dxfId="0"><formula>A1&gt;0</formula></cfRule></conditionalFormatting>"#;
    let data = book_of(&[("S", &format!("{}{two}", grid()))], &[], "");
    let xml = sheet(&public(&data, &delete_cols(&["A"])), 1);
    assert!(
        xml.contains(r#"<conditionalFormatting sqref="B1:B2"><cfRule type="expression" priority="1" dxfId="0"><formula>B1&gt;0</formula>"#),
        "{xml}"
    );
}

#[test]
fn formula_thresholds_and_link_locations_move_on_every_sheet() {
    let here = r#"<conditionalFormatting sqref="C1:C4"><cfRule type="colorScale" priority="1"><colorScale><cfvo type="min"/><cfvo type="formula" val="$A$4"/><color rgb="FFFF0000"/><color rgb="FF00FF00"/></colorScale></cfRule></conditionalFormatting><hyperlinks><hyperlink ref="B1" location="A4" display="x"/></hyperlinks>"#;
    let other = r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData><conditionalFormatting sqref="A1"><cfRule type="colorScale" priority="1"><colorScale><cfvo type="min"/><cfvo type="formula" val="S!$A$4"/><color rgb="FFFF0000"/><color rgb="FF00FF00"/></colorScale></cfRule></conditionalFormatting><hyperlinks><hyperlink ref="A1" location="S!A4" display="x"/><hyperlink ref="A2" location="A4" display="y"/></hyperlinks>"#;
    let data = book_of(
        &[("S", &format!("{}{here}", grid())), ("O", other)],
        &[],
        "",
    );
    let result = public(&data, &delete_rows(&[2]));
    let (s, o) = (sheet(&result, 1), sheet(&result, 2));
    assert!(s.contains(r#"<cfvo type="formula" val="$A$3"/>"#), "{s}");
    assert!(s.contains(r#"location="A3""#), "{s}");
    assert!(o.contains(r#"<cfvo type="formula" val="S!$A$3"/>"#), "{o}");
    assert!(o.contains(r#"location="S!A3""#), "{o}");
    // 不带表名的位置是 O 自己的格子，不动
    assert!(o.contains(r#"location="A4" display="y""#), "{o}");
}

#[test]
fn rules_that_fall_out_entirely_are_dropped_with_a_warning() {
    let tail = r#"<conditionalFormatting sqref="B3"><cfRule type="expression" priority="1" dxfId="0"><formula>B3&gt;0</formula></cfRule></conditionalFormatting><dataValidations count="2"><dataValidation type="whole" sqref="A3:C3"><formula1>0</formula1></dataValidation><dataValidation type="whole" sqref="A1:A4"><formula1>0</formula1></dataValidation></dataValidations><hyperlinks><hyperlink ref="C3" location="S!A1" display="x"/></hyperlinks>"#;
    let data = book_of(&[("S", &format!("{}{tail}", grid()))], &[], "");
    let result = public(&data, &delete_rows(&[3]));
    assert_eq!(
        result.warnings,
        [
            "表「S」B3 的条件格式随行删掉了",
            "表「S」A3:C3 的数据验证随行删掉了",
            "表「S」C3 的超链接随行删掉了",
        ]
    );
    let xml = sheet(&result, 1);
    assert!(!xml.contains("conditionalFormatting"), "{xml}");
    assert!(!xml.contains("hyperlink"), "{xml}");
    assert!(
        xml.contains(r#"<dataValidations count="1"><dataValidation type="whole" sqref="A1:A3">"#),
        "{xml}"
    );
    // 合并格仍挡删行
    let merged = format!(
        r#"{}<mergeCells count="1"><mergeCell ref="A3:B3"/></mergeCells>"#,
        grid()
    );
    let refused = edit(
        &book_of(&[("S", &merged)], &[], ""),
        &delete_rows(&[3]),
        None,
    )
    .unwrap();
    assert!(refused.bytes.is_none());
    assert!(
        refused.rejected[0].contains("合并"),
        "{:?}",
        refused.rejected
    );
}

#[test]
fn frozen_panes_and_selection_follow_the_lines() {
    let head = r#"<sheetViews><sheetView workbookViewId="0"><pane xSplit="2" ySplit="1" topLeftCell="C2" activePane="bottomRight" state="frozen"/><selection pane="bottomRight" activeCell="D3" sqref="D3"/></sheetView></sheetViews>"#;
    let data = book_of(&[("S", &format!("{head}{}", grid()))], &[], "");
    let views = |request: &Edit| {
        let xml = sheet(&public(&data, request), 1);
        let a = xml.find("<sheetViews>").unwrap();
        let b = xml.find("</sheetViews>").unwrap();
        xml[a..b].to_string()
    };
    let cases: Vec<(Edit, &str)> = vec![
        // 冻结线左边插列：冻结线右移
        (
            add_cols("A"),
            r#"<pane xSplit="3" ySplit="1" topLeftCell="D2" activePane="bottomRight" state="frozen"/><selection pane="bottomRight" activeCell="E3" sqref="E3"/>"#,
        ),
        // 紧挨冻结线右边插列：冻结线不动
        (
            add_cols("B"),
            r#"<pane xSplit="2" ySplit="1" topLeftCell="C2" activePane="bottomRight" state="frozen"/><selection pane="bottomRight" activeCell="E3" sqref="E3"/>"#,
        ),
        (
            delete_cols(&["A"]),
            r#"<pane xSplit="1" ySplit="1" topLeftCell="B2" activePane="bottomRight" state="frozen"/><selection pane="bottomRight" activeCell="C3" sqref="C3"/>"#,
        ),
        (
            add_rows(0),
            r#"<pane xSplit="2" ySplit="2" topLeftCell="C3" activePane="bottomRight" state="frozen"/><selection pane="bottomRight" activeCell="D4" sqref="D4"/>"#,
        ),
        (
            add_rows(3),
            r#"<pane xSplit="2" ySplit="1" topLeftCell="C2" activePane="bottomRight" state="frozen"/><selection pane="bottomRight" activeCell="D3" sqref="D3"/>"#,
        ),
        // 冻住的唯一一行删掉：只剩左右冻结，选中跟着去掉
        (
            delete_rows(&[1]),
            r#"<pane xSplit="2" topLeftCell="C1" activePane="topRight" state="frozen"/>"#,
        ),
        // 选中的格子所在的行删掉：落到下一行
        (
            delete_rows(&[3]),
            r#"<selection pane="bottomRight" activeCell="D3" sqref="D3"/>"#,
        ),
    ];
    for (request, want) in cases {
        let got = views(&request);
        assert!(got.contains(want), "{request:?}\n{want}\n{got}");
    }
    assert!(!views(&delete_rows(&[1])).contains("<selection"));
    // 等号两边有空白的写法（合规的 XML）一样去掉
    let spaced = head.replace(r#"ySplit="1""#, r#"ySplit = "1""#);
    let data = book_of(&[("S", &format!("{spaced}{}", grid()))], &[], "");
    let xml = sheet(&public(&data, &delete_rows(&[1])), 1);
    assert!(
        xml.contains(r#"<pane xSplit="2" topLeftCell="C1" activePane="topRight" state="frozen"/>"#),
        "{xml}"
    );
    // 两个方向的冻结都删光：取消冻结
    let only = r#"<sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/><selection pane="bottomLeft" activeCell="A2" sqref="A2"/></sheetView></sheetViews>"#;
    let data = book_of(&[("S", &format!("{only}{}", grid()))], &[], "");
    let xml = sheet(&public(&data, &delete_rows(&[1])), 1);
    assert!(
        xml.contains(r#"<sheetViews><sheetView workbookViewId="0"></sheetView></sheetViews>"#),
        "{xml}"
    );
}

#[test]
fn lowercase_column_pairs_are_names_not_columns() {
    let body = r#"<sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c><c r="C1"><v>3</v></c><c r="D1"><f>SUM(foo:bar)</f></c><c r="E1"><f>SUM(a1:c1)+SUM(B:C)</f></c></row></sheetData>"#;
    let names = r#"<definedNames><definedName name="foo">S!$A$1</definedName><definedName name="bar">S!$C$1</definedName></definedNames>"#;
    let data = book_of(&[("S", body)], &[], names);
    let out = public(&data, &delete_cols(&["A"])).bytes.unwrap();
    assert_eq!(formula_of_cell(&out, "S", "C1"), "SUM(foo:bar)");
    assert_eq!(formula_of_cell(&out, "S", "D1"), "SUM(A1:B1)+SUM(A:B)");
}
