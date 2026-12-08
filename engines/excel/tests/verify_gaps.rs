//! 核对补盲点（1.2.0 第 6 期块 3，`docs/decisions/0017`「核对补盲点」）：列宽、条件格式和数据验证里的公式、
//! 扩展里的公式、图表里引用以外的东西（系列颜色、缓存、轴、绘图区的设置），增删行列、改表名、改图以后都要
//! 被独立核对查到。每处先走公开入口（写入 + 核对）过一遍，再拿写坏的输出证明核对会失败。没动过的表跳过
//! 逐格比的前提（共享字符串、样式只往后加）也试一遍。
#![cfg(feature = "samples")]

use engine_excel::chart::{ChartRequest, chart};
use engine_excel::edit::{
    AddCols, AddRows, Change, DeleteCols, DeleteRows, Edit, NewSheet, create, edit,
};
use engine_excel::sheets::{CopySheet, RenameSheet, SheetEdit};
use engine_excel::{Error, Open, samples, verify};
use std::io::Read;

fn open() -> Open<'static> {
    Open::new("表.xlsx")
}

fn part(bytes: &[u8], name: &str) -> Option<String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut f = zip.by_name(name).ok()?;
    let mut s = String::new();
    f.read_to_string(&mut s).unwrap();
    Some(s)
}

/// 换掉包里的部件（别的照抄）。
fn repacked(bytes: &[u8], changes: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        let n = f.name().unwrap().to_string();
        if let Some((_, text)) = changes.iter().find(|(c, _)| *c == n) {
            b = text.as_bytes().to_vec();
        }
        parts.push((n, b));
    }
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    samples::zipped(&refs)
}

/// 把一个部件里的一段字换掉（只换第一处）。
fn tampered(bytes: &[u8], name: &str, from: &str, to: &str) -> Vec<u8> {
    let xml = part(bytes, name).unwrap();
    assert!(xml.contains(from), "{name} 里没有 {from}：{xml}");
    repacked(bytes, &[(name, &xml.replacen(from, to, 1))])
}

fn edited(source: &[u8], request: &Edit) -> Vec<u8> {
    let result = edit(source, &open(), request).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    result.bytes.unwrap()
}

fn caught(source: &[u8], bad: &[u8], request: &Edit) {
    assert_eq!(
        verify::compare(source, bad, request, &open()),
        Err(Error::VerifyFailed)
    );
}

/// 两张表「表」「参数」：A1:C6 是数。`head` 换掉「表」新建时的 `<cols>`（空的就去掉），`tail` 插在它的
/// `</sheetData>` 后，`other` 插在「参数」的 `</sheetData>` 后。
fn book(head: &str, tail: &str, other: &str) -> Vec<u8> {
    let rows: Vec<Vec<String>> = (1..=6)
        .map(|r| (1..=3).map(|c| (r * 10 + c).to_string()).collect())
        .collect();
    let made = create(
        &[
            NewSheet {
                name: "表".into(),
                rows: rows.clone(),
            },
            NewSheet {
                name: "参数".into(),
                rows,
            },
        ],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    let one = part(&made, "xl/worksheets/sheet1.xml").unwrap();
    let (a, b) = (
        one.find("<cols>").unwrap(),
        one.find("</cols>").unwrap() + "</cols>".len(),
    );
    let one = format!("{}{head}{}", &one[..a], &one[b..]).replacen(
        "</sheetData>",
        &format!("</sheetData>{tail}"),
        1,
    );
    let two = part(&made, "xl/worksheets/sheet2.xml").unwrap().replacen(
        "</sheetData>",
        &format!("</sheetData>{other}"),
        1,
    );
    repacked(
        &made,
        &[
            ("xl/worksheets/sheet1.xml", &one),
            ("xl/worksheets/sheet2.xml", &two),
        ],
    )
}

const SHEET: &str = "xl/worksheets/sheet1.xml";
const OTHER: &str = "xl/worksheets/sheet2.xml";
const COLS: &str = r#"<cols><col min="1" max="1" width="20" customWidth="1"/><col min="2" max="3" width="9" customWidth="1"/><col min="5" max="16384" width="7" customWidth="1"/></cols>"#;

#[test]
fn column_widths_follow_added_and_deleted_columns() {
    let source = book(COLS, "", "");
    let request = Edit {
        add_cols: vec![AddCols {
            sheet: "表".into(),
            after: "C".into(),
            from_row: 1,
            cols: vec![vec!["x".into()]],
        }],
        delete_cols: vec![DeleteCols {
            sheet: "表".into(),
            cols: vec!["A".into()],
        }],
        ..Edit::default()
    };
    let out = edited(&source, &request);
    let xml = part(&out, SHEET).unwrap();
    // 删 A、C 后加一列：原来的 B、C 到 A、B，新列（现在的 C）照原来的 C 宽 9；原来 E 起的那段还从 E 起、
    // 一直到最后。
    assert!(xml.contains(r#"<col min="1" max="3" width="9""#), "{xml}");
    assert!(
        xml.contains(r#"<col min="5" max="16384" width="7""#),
        "{xml}"
    );
    // 宽度没跟着走、新列没照左边、最后一段没写到底，都拦得住。
    caught(
        &source,
        &tampered(&out, SHEET, r#"max="3" width="9""#, r#"max="2" width="9""#),
        &request,
    );
    caught(
        &source,
        &tampered(&out, SHEET, r#"width="9""#, r#"width="12""#),
        &request,
    );
    caught(
        &source,
        &tampered(&out, SHEET, r#"max="16384""#, r#"max="16383""#),
        &request,
    );
}

#[test]
fn column_widths_stay_put_when_only_cells_or_rows_change() {
    let source = book(COLS, "", "");
    for request in [
        Edit {
            changes: vec![Change {
                sheet: "表".into(),
                cell: "B2".into(),
                value: "5".into(),
            }],
            ..Edit::default()
        },
        Edit {
            delete_rows: vec![DeleteRows {
                sheet: "表".into(),
                rows: vec![3],
            }],
            ..Edit::default()
        },
    ] {
        let out = edited(&source, &request);
        caught(
            &source,
            &tampered(&out, SHEET, r#"width="20""#, r#"width="21""#),
            &request,
        );
        caught(
            &source,
            &tampered(
                &out,
                SHEET,
                r#"customWidth="1"/></cols>"#,
                r#"customWidth="1" hidden="1"/></cols>"#,
            ),
            &request,
        );
    }
}

#[test]
fn rule_formulas_follow_the_rows_and_a_new_top_left() {
    // 条件格式 A2:A5 的公式照左上角 A2 写；删掉第 2 行后左上角是原来的 A3（现在的 A2），公式还是 `A2>10`。
    // 数据验证点到 C6，加行以后跟到 C7。
    let source = book(
        "",
        r#"<conditionalFormatting sqref="A2:A5"><cfRule type="expression" priority="1" dxfId="0"><formula>A2&gt;10</formula></cfRule><cfRule type="colorScale" priority="2"><colorScale><cfvo type="formula" val="$B$6"/><cfvo type="max"/><color rgb="FFFF0000"/><color rgb="FF00FF00"/></colorScale></cfRule></conditionalFormatting><dataValidations count="1"><dataValidation type="whole" operator="lessThan" sqref="B2:B5"><formula1>$C$6</formula1></dataValidation></dataValidations>"#,
        "",
    );
    let request = Edit {
        delete_rows: vec![DeleteRows {
            sheet: "表".into(),
            rows: vec![2],
        }],
        add_rows: vec![AddRows {
            sheet: "表".into(),
            after: 4,
            rows: vec![vec!["1".into()]],
        }],
        ..Edit::default()
    };
    let out = edited(&source, &request);
    let xml = part(&out, SHEET).unwrap();
    assert!(xml.contains("<formula>A2&gt;10</formula>"), "{xml}");
    assert!(xml.contains(r#"val="$B$6""#), "{xml}");
    assert!(xml.contains("<formula1>$C$6</formula1>"), "{xml}");
    // 没跟左上角平移、没跟着挪、点错一格都拦得住。
    caught(
        &source,
        &tampered(&out, SHEET, "A2&gt;10", "A3&gt;10"),
        &request,
    );
    caught(
        &source,
        &tampered(&out, SHEET, r#"val="$B$6""#, r#"val="$B$5""#),
        &request,
    );
    caught(
        &source,
        &tampered(&out, SHEET, "<formula1>$C$6", "<formula1>$C$5"),
        &request,
    );
}

#[test]
fn rule_formulas_stay_put_when_only_cells_change() {
    let source = book(
        "",
        r#"<conditionalFormatting sqref="A2:A5"><cfRule type="expression" priority="1" dxfId="0"><formula>A2&gt;10</formula></cfRule></conditionalFormatting>"#,
        "",
    );
    let request = Edit {
        changes: vec![Change {
            sheet: "表".into(),
            cell: "B2".into(),
            value: "5".into(),
        }],
        ..Edit::default()
    };
    let out = edited(&source, &request);
    caught(
        &source,
        &tampered(&out, SHEET, "A2&gt;10", "A3&gt;10"),
        &request,
    );
    caught(
        &source,
        &tampered(&out, SHEET, r#"sqref="A2:A5""#, r#"sqref="A2:A6""#),
        &request,
    );
}

#[test]
fn rule_formulas_on_other_sheets_and_extensions_are_checked() {
    let x14 = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
    let xm = "http://schemas.microsoft.com/office/excel/2006/main";
    let other = format!(
        r#"<dataValidations count="1"><dataValidation type="list" sqref="D1"><formula1>表!$A$2:$A$6</formula1></dataValidation></dataValidations><extLst><ext uri="{{78C0D931-6437-407d-A8EE-F0AAD7539E65}}" xmlns:x14="{x14}"><x14:conditionalFormattings><x14:conditionalFormatting xmlns:xm="{xm}"><x14:cfRule type="expression" priority="1" id="{{00000000-0000-0000-0000-000000000001}}"><xm:f>$A$1&gt;5</xm:f></x14:cfRule><xm:sqref>B2:B6</xm:sqref></x14:conditionalFormatting></x14:conditionalFormattings></ext></extLst>"#
    );
    let source = book("", "", &other);
    let request = Edit {
        delete_rows: vec![DeleteRows {
            sheet: "表".into(),
            rows: vec![3],
        }],
        ..Edit::default()
    };
    let out = edited(&source, &request);
    let xml = part(&out, OTHER).unwrap();
    assert!(xml.contains("<formula1>表!$A$2:$A$5</formula1>"), "{xml}");
    caught(
        &source,
        &tampered(&out, OTHER, "表!$A$2:$A$5", "表!$A$2:$A$6"),
        &request,
    );
    caught(
        &source,
        &tampered(&out, OTHER, "$A$1&gt;5", "$A$1&gt;6"),
        &request,
    );
    caught(
        &source,
        &tampered(&out, OTHER, "<xm:sqref>B2:B6", "<xm:sqref>B2:B5"),
        &request,
    );
}

fn chart_req(v: serde_json::Value) -> ChartRequest {
    serde_json::from_value(v).unwrap()
}

#[test]
fn charts_keep_everything_but_their_refs_when_rows_move() {
    let source = samples::charts_xlsx();
    let request = Edit {
        add_rows: vec![AddRows {
            sheet: "销售".into(),
            after: 6,
            rows: vec![vec!["新".into(), "1".into(), "2".into()]],
        }],
        ..Edit::default()
    };
    let out = edited(&source, &request);
    let chart1 = "xl/charts/chart1.xml";
    // 系列颜色、轴、缓存的数、引用都查得出。
    caught(
        &source,
        &tampered(&out, chart1, "4472C4", "FF0000"),
        &request,
    );
    caught(
        &source,
        &tampered(
            &out,
            chart1,
            r#"<c:axPos val="l"/>"#,
            r#"<c:axPos val="r"/>"#,
        ),
        &request,
    );
    caught(
        &source,
        &tampered(&out, chart1, "<c:v>收入</c:v>", "<c:v>进账</c:v>"),
        &request,
    );
    caught(
        &source,
        &tampered(&out, chart1, "$B$2:$B$14", "$B$2:$B$13"),
        &request,
    );
}

#[test]
fn charts_keep_everything_but_their_refs_when_a_sheet_is_renamed() {
    let source = samples::charts_xlsx();
    let request = SheetEdit {
        rename: vec![RenameSheet {
            sheet: "销售".into(),
            to: "收支".into(),
        }],
        ..SheetEdit::default()
    };
    let result = engine_excel::sheets::edit(&source, &open(), &request).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let out = result.bytes.unwrap();
    let chart1 = "xl/charts/chart1.xml";
    let xml = part(&out, chart1).unwrap();
    assert!(xml.contains("收支!$B$2:$B$13"), "{xml}");
    for bad in [
        tampered(&out, chart1, "ED7D31", "000000"),
        tampered(
            &out,
            chart1,
            r#"<c:gapWidth val="150"/>"#,
            r#"<c:gapWidth val="50"/>"#,
        ),
    ] {
        assert_eq!(
            verify::compare_sheets(&source, &bad, &request, &open()),
            Err(Error::VerifyFailed)
        );
    }
}

#[test]
fn chart_edits_keep_axes_and_plot_settings_they_did_not_name() {
    let source = samples::charts_xlsx();
    let r = chart_req(serde_json::json!({
        "edit": [{ "sheet": "销售", "chart": 1, "series": [{ "name": "收入", "color": "00B050" }] }]
    }));
    let result = chart(&source, &open(), &r).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let out = result.bytes.unwrap();
    assert!(verify::charts(&source, &out, &r, &open()).is_ok());
    let chart1 = "xl/charts/chart1.xml";
    for bad in [
        tampered(
            &out,
            chart1,
            r#"<c:majorTickMark val="out"/>"#,
            r#"<c:majorTickMark val="cross"/>"#,
        ),
        tampered(&out, chart1, "<c:majorGridlines/>", ""),
        tampered(
            &out,
            chart1,
            r#"<c:gapWidth val="150"/>"#,
            r#"<c:gapWidth val="80"/>"#,
        ),
        tampered(
            &out,
            chart1,
            "<c:layout/>",
            r#"<c:layout><c:manualLayout><c:x val="0.1"/></c:manualLayout></c:layout>"#,
        ),
    ] {
        assert!(
            verify::charts(&source, &bad, &r, &open()).is_err(),
            "没查出来"
        );
    }
}

#[test]
fn untouched_sheets_are_skipped_only_while_their_parts_and_strings_hold() {
    // 改「预算 表」的一格；「引用」的部件原样复制，逐格比跳过它。它自己的部件被动了，或者共享字符串里只有它
    // 用到的那条被改了（不是只往后加），就不能跳过，核对查得出。
    let base = samples::budget_xlsx();
    let sst = part(&base, "xl/sharedStrings.xml").unwrap().replacen(
        "</sst>",
        "<si><t>只在引用</t></si></sst>",
        1,
    );
    let other = part(&base, OTHER).unwrap().replacen(
        r#"<c r="C1"><v>7</v></c>"#,
        r#"<c r="C1"><v>7</v></c><c r="D1" t="s"><v>11</v></c>"#,
        1,
    );
    let source = repacked(&base, &[("xl/sharedStrings.xml", &sst), (OTHER, &other)]);
    let request = Edit {
        changes: vec![Change {
            sheet: "预算 表".into(),
            cell: "C2".into(),
            value: "新的字".into(),
        }],
        ..Edit::default()
    };
    let out = edited(&source, &request);
    assert_eq!(part(&out, OTHER), part(&source, OTHER));
    assert!(verify::compare(&source, &out, &request, &open()).is_ok());
    caught(
        &source,
        &tampered(&out, OTHER, "<v>7</v>", "<v>8</v>"),
        &request,
    );
    caught(
        &source,
        &tampered(&out, "xl/sharedStrings.xml", "只在引用", "变了"),
        &request,
    );
}

/// 复制出来的部件里第一份不在原包里的（按名字前缀找）。
fn added_part(before: &[u8], after: &[u8], prefix: &str) -> String {
    let names = |b: &[u8]| {
        let zip = zip::ZipArchive::new(std::io::Cursor::new(b.to_vec())).unwrap();
        zip.file_names()
            .map(|n| n.unwrap().into_owned())
            .collect::<Vec<_>>()
    };
    let old = names(before);
    names(after)
        .into_iter()
        .find(|n| n.starts_with(prefix) && n.ends_with(".xml") && !old.contains(n))
        .unwrap_or_else(|| panic!("没有新的 {prefix}"))
}

fn copy_request(sheet: &str, name: &str) -> SheetEdit {
    SheetEdit {
        copy: vec![CopySheet {
            sheet: sheet.into(),
            name: name.into(),
            after: None,
        }],
        ..SheetEdit::default()
    }
}

fn copied(source: &[u8], request: &SheetEdit) -> Vec<u8> {
    let result = engine_excel::sheets::edit(source, &open(), request).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    result.bytes.unwrap()
}

#[test]
fn copied_sheets_keep_the_source_column_widths() {
    let source = samples::budget_xlsx();
    let request = copy_request("预算 表", "预算 副本");
    let out = copied(&source, &request);
    let sheet = added_part(&source, &out, "xl/worksheets/sheet");
    let xml = part(&out, &sheet).unwrap();
    let col = r#"<col min="1" max="1" width="12" customWidth="1"/>"#;
    assert!(xml.contains(col), "{xml}");
    for bad in [
        tampered(
            &out,
            &sheet,
            col,
            r#"<col min="1" max="1" width="30" customWidth="1"/>"#,
        ),
        tampered(&out, &sheet, col, ""),
    ] {
        assert_eq!(
            verify::compare_sheets(&source, &bad, &request, &open()),
            Err(Error::VerifyFailed)
        );
    }
}

#[test]
fn copied_charts_differ_from_the_source_only_in_their_refs() {
    let source = samples::charts_xlsx();
    let request = copy_request("销售", "销售 副本");
    let out = copied(&source, &request);
    let chart = added_part(&source, &out, "xl/charts/chart");
    let xml = part(&out, &chart).unwrap();
    assert!(xml.contains("'销售 副本'!$B$2:$B$13"), "{xml}");
    for bad in [
        tampered(&out, &chart, "ED7D31", "000000"),
        tampered(
            &out,
            &chart,
            r#"<c:gapWidth val="150"/>"#,
            r#"<c:gapWidth val="50"/>"#,
        ),
    ] {
        assert_eq!(
            verify::compare_sheets(&source, &bad, &request, &open()),
            Err(Error::VerifyFailed)
        );
    }
}
