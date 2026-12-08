//! 审核（1.1.1）查出的几处：新行、新列、新建里公式用到自己拒绝；拒绝原因带位置；删行列新冒出 `#REF!`、
//! 加在范围末尾扩进去的名称和规则进提醒；超链接随行删掉后它的关系也去掉。都走公开入口。
use super::*;
use crate::edit::{AddCols, AddRows, Change, DeleteRows};

fn add_rows(sheet: &str, after: u32, rows: &[&[&str]]) -> AddRows {
    AddRows {
        sheet: sheet.into(),
        after,
        rows: rows
            .iter()
            .map(|r| r.iter().map(|v| v.to_string()).collect())
            .collect(),
    }
}

fn add_cols(sheet: &str, after: &str, from_row: u32, cols: &[&[&str]]) -> AddCols {
    AddCols {
        sheet: sheet.into(),
        after: after.into(),
        from_row,
        cols: cols
            .iter()
            .map(|c| c.iter().map(|v| v.to_string()).collect())
            .collect(),
    }
}

fn delete_rows(sheet: &str, rows: &[u32]) -> DeleteRows {
    DeleteRows {
        sheet: sheet.into(),
        rows: rows.to_vec(),
    }
}

/// 「数据」A1:B5（第 5 行合计），「汇总」引用它。
fn two_sheets(data_tail: &str, sum_tail: &str, workbook_tail: &str) -> Vec<u8> {
    let data = format!(
        r#"<sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>月</t></is></c><c r="B1" t="inlineStr"><is><t>钱</t></is></c></row><row r="2"><c r="A2"><v>1</v></c><c r="B2"><v>10</v></c></row><row r="3"><c r="A3"><v>2</v></c><c r="B3"><v>20</v></c></row><row r="4"><c r="A4"><v>3</v></c><c r="B4"><v>30</v></c></row><row r="5"><c r="B5"><f>SUM(B2:B4)</f></c></row></sheetData>{data_tail}"#
    );
    let sum = format!(
        r#"<sheetData><row r="1"><c r="A1"><f>数据!B3</f></c><c r="B1"><f>数据!B4*2</f></c></row><row r="2"><c r="A2"><f>数据!B5</f></c></row></sheetData>{sum_tail}"#
    );
    book_of(&[("数据", &data), ("汇总", &sum)], &[], workbook_tail)
}

#[test]
fn formulas_in_new_rows_and_columns_may_not_name_themselves() {
    let data = two_sheets("", "", "");
    let refused = |request: Edit| {
        let result = edit(&data, &request, None).unwrap();
        assert!(result.bytes.is_none());
        assert_eq!(result.rejected.len(), 1, "{:?}", result.rejected);
        result.rejected[0].clone()
    };
    // 第 2 行后加的第二行是第 4 行：B4 写 =B4+1 是它自己
    let why = refused(Edit {
        add_rows: vec![add_rows("数据", 2, &[&["x"], &["y", "=B4+1"]])],
        ..Edit::default()
    });
    assert!(
        why.starts_with("表「数据」第 2 行后加的行：写进 B4 的公式用到了 B4 自己（循环引用）"),
        "{why}"
    );
    assert!(why.contains("占第 3–4 行"), "{why}");
    // 范围盖住自己也算
    let why = refused(Edit {
        add_rows: vec![add_rows("数据", 4, &[&["", "=SUM(B2:B5)"]])],
        ..Edit::default()
    });
    assert!(why.contains("写进 B5 的公式用到了 B5 自己"), "{why}");
    // B 列后加的列是 C，从第 2 行起写：第二个值落在 C3
    let why = refused(Edit {
        add_cols: vec![add_cols("数据", "B", 2, &[&["1", "=C3*2"]])],
        ..Edit::default()
    });
    assert!(
        why.starts_with("表「数据」B 列后加的列：写进 C3 的公式用到了 C3 自己"),
        "{why}"
    );
    let ok = edit(
        &data,
        &Edit {
            add_rows: vec![add_rows("汇总", 2, &[&["=A3"]])],
            ..Edit::default()
        },
        None,
    )
    .unwrap();
    assert_eq!(
        ok.rejected,
        [
            "表「汇总」第 2 行后加的行：写进 A3 的公式用到了 A3 自己（循环引用）：新行按「只做完这一条」占第 3 行，原来第 2 行下面的行往下挪；合计这类范围写入时会自己扩进新行"
        ]
    );
    // 别的表上的同一格、上面一行都不算自己
    let ok = edit(
        &data,
        &Edit {
            add_rows: vec![add_rows("数据", 3, &[&["4", "=汇总!B4+B3"]])],
            ..Edit::default()
        },
        None,
    )
    .unwrap();
    assert!(ok.rejected.is_empty(), "{:?}", ok.rejected);
}

#[test]
fn new_workbooks_refuse_formulas_naming_their_own_cell() {
    let sheets = |rows: Vec<Vec<&str>>| {
        vec![NewSheet {
            name: "甲".into(),
            rows: rows
                .into_iter()
                .map(|r| r.into_iter().map(String::from).collect())
                .collect(),
        }]
    };
    let result = create(&sheets(vec![vec!["a", "b"], vec!["1", "=B2"]]), None).unwrap();
    assert!(result.bytes.is_none());
    assert_eq!(
        result.rejected,
        ["表「甲」B2：公式用到了 B2 自己（循环引用）"]
    );
    let result = create(&sheets(vec![vec!["a"], vec!["=SUM(("]]), None).unwrap();
    assert_eq!(result.rejected, ["表「甲」A2：公式的括号或引号对不上"]);
    let result = create(&sheets(vec![vec!["a", "b"], vec!["1", "=A2+甲!A1"]]), None).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
}

#[test]
fn every_refusal_says_where() {
    let data = two_sheets(
        "",
        r#"<mergeCells count="1"><mergeCell ref="A4:B4"/></mergeCells>"#,
        "",
    );
    let request = Edit {
        changes: vec![
            Change {
                sheet: "数据".into(),
                cell: "b2".into(),
                value: "=SUM((".into(),
            },
            Change {
                sheet: "汇总".into(),
                cell: "B4".into(),
                value: "x".into(),
            },
            Change {
                sheet: "没有".into(),
                cell: "A1".into(),
                value: "x".into(),
            },
        ],
        add_rows: vec![add_rows("汇总", 1, &[&["=1+("]])],
        add_cols: vec![add_cols("数据", "c", 1, &[&["=LET(x,1,x)"]])],
        ..Edit::default()
    };
    let result = edit(&data, &request, None).unwrap();
    assert_eq!(
        result.rejected,
        [
            "表「数据」B2：公式的括号或引号对不上",
            "表「汇总」B4 合并在别的格子里：改左上角的 A4",
            "A1：没有叫「没有」的表（有：数据、汇总）",
            "表「汇总」第 1 行后加的行：公式的括号或引号对不上（写进 A2）",
            "表「数据」C 列后加的列：LET 这种函数写不了（会占好几格或要另写参数名），换成普通公式（写进 D1）",
        ]
    );
}

#[test]
fn deleting_cells_others_use_warns_about_ref_errors() {
    let data = two_sheets(
        "",
        r#"<hyperlinks><hyperlink ref="A2" location="数据!A3" display="x"/><hyperlink ref="B2" location="数据!A2" display="y"/></hyperlinks>"#,
        "",
    );
    let request = Edit {
        delete_rows: vec![delete_rows("数据", &[3, 4])],
        ..Edit::default()
    };
    let result = edit(&data, &request, None).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    assert_eq!(
        result.warnings,
        [
            "表「汇总」A1、B1 的公式用到的格子被删掉，会变成 #REF!（地址按改之前的号）",
            "表「汇总」A2（指向 数据!A3） 的超链接指向的格子被删掉，会变成 #REF!（地址按改之前的号）",
        ]
    );
    // 合计 SUM(B2:B4) 只是缩小，汇总!A2 跟着挪，都不提醒；新文件里确实是 #REF!
    let out = result.bytes.unwrap();
    assert_eq!(formula_of_cell(&out, "汇总", "A1"), "数据!#REF!");
    assert_eq!(formula_of_cell(&out, "数据", "B3"), "SUM(B2:B2)");
    // 改成的公式也查
    let request = Edit {
        changes: vec![Change {
            sheet: "数据".into(),
            cell: "A5".into(),
            value: "=B4".into(),
        }],
        delete_rows: vec![delete_rows("数据", &[4])],
        ..Edit::default()
    };
    let result = edit(&data, &request, None).unwrap();
    assert!(
        result.warnings.contains(
            &"表「数据」A5 的公式用到的格子被删掉，会变成 #REF!（地址按改之前的号）".to_string()
        ),
        "{:?}",
        result.warnings
    );
}

#[test]
fn ranges_ending_where_rows_are_added_grow_into_them() {
    let data = two_sheets(
        r#"<conditionalFormatting sqref="B2:B4"><cfRule type="expression" priority="1" dxfId="0"><formula>B2&gt;15</formula></cfRule></conditionalFormatting><dataValidations count="2"><dataValidation type="whole" sqref="A2:A4"><formula1>0</formula1></dataValidation><dataValidation type="whole" sqref="A2:A5"><formula1>0</formula1></dataValidation></dataValidations>"#,
        "",
        r#"<definedNames><definedName name="钱">数据!$B$2:$B$4</definedName><definedName name="全部">数据!$A$1:$B$5</definedName><definedName name="_xlnm.Print_Area" localSheetId="0">数据!$A$1:$B$4</definedName></definedNames>"#,
    );
    let request = Edit {
        add_rows: vec![add_rows("数据", 4, &[&["4", "40"]])],
        ..Edit::default()
    };
    let result = edit(&data, &request, None).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    // 格子里的合计是跟着改的（进预览），名称、条件格式、数据验证是提醒
    assert_eq!(
        result.preview[1],
        "表「数据」B5（=SUM(B2:B4)）的范围扩进了新行"
    );
    assert_eq!(
        result.warnings,
        [
            "定义的名称「钱」（数据!$B$2:$B$4）的范围扩进了新行",
            "表「数据」B2:B4 的条件格式扩进了新行",
            "表「数据」A2:A4 的数据验证扩进了新行",
        ]
    );
    // 名称、条件格式、数据验证真的扩进去了；跨过插入位置的照常挪，Excel 自己的打印区域不扩
    let out = result.bytes.unwrap();
    let sheet = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
    assert!(sheet.contains(r#"sqref="B2:B5""#), "{sheet}");
    assert!(sheet.contains(r#"sqref="A2:A5""#) && sheet.contains(r#"sqref="A2:A6""#));
    let book = part(&out, "xl/workbook.xml").unwrap().unwrap();
    assert!(book.contains("数据!$B$2:$B$5<"), "{book}");
    assert!(book.contains("数据!$A$1:$B$6<") && book.contains("数据!$A$1:$B$4<"));
    // 中间插的行本来就在范围里，不提醒
    let request = Edit {
        add_rows: vec![add_rows("数据", 3, &[&["4", "40"]])],
        ..Edit::default()
    };
    let result = edit(&data, &request, None).unwrap();
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
}

#[test]
fn links_deleted_with_their_rows_drop_their_relationship() {
    const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let body = format!(
        r#"{}<hyperlinks xmlns:r="{R}"><hyperlink ref="A2" r:id="rId1"/><hyperlink ref="A3" r:id="rId2"/></hyperlinks>"#,
        numbered(4)
    );
    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/a" TargetMode="External"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/b" TargetMode="External"/></Relationships>"#;
    let data = book_of(
        &[("S", &body)],
        &[("xl/worksheets/_rels/sheet1.xml.rels", rels)],
        "",
    );
    let gone = |rows: &[u32]| {
        let result = edit(
            &data,
            &Edit {
                delete_rows: vec![delete_rows("S", rows)],
                ..Edit::default()
            },
            None,
        )
        .unwrap();
        assert!(result.rejected.is_empty(), "{:?}", result.rejected);
        part(
            &result.bytes.unwrap(),
            "xl/worksheets/_rels/sheet1.xml.rels",
        )
        .unwrap()
        .unwrap()
    };
    let one = gone(&[2]);
    assert!(!one.contains("rId1") && one.contains("rId2"), "{one}");
    // 都删了：留一个空的关系部件（同图表那边）
    let both = gone(&[2, 3]);
    assert!(both.ends_with("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"></Relationships>"), "{both}");
    // 不碰超链接的删行：关系部件原样
    assert_eq!(gone(&[4]), rels);
}
