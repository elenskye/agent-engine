//! 增删行列时跟着走的（1.2.0 第 3 期）：停在加的位置上的条件格式、数据验证、名称扩进新行列；分页符、忽略错误的
//! 设置、允许编辑的区域跟着挪；小写的整列引用跟着挪；旧式备注（comments + VML）跟着格子挪，删掉的一起删，删光了
//! 部件也去掉。都走公开入口（写入 + 独立核对），再拿写坏的输出试核对拦不拦得住。
#![cfg(feature = "samples")]

use engine_excel::edit::{AddCols, AddRows, DeleteCols, DeleteRows, Edit, NewSheet, create, edit};
use engine_excel::{Book, Error, Open, samples, verify};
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

/// 换掉（`text` 为 `None` 时去掉）包里的部件，再加上 `extra`。
fn repacked(bytes: &[u8], changes: &[(&str, Option<&str>)], extra: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        let n = f.name().unwrap().to_string();
        match changes.iter().find(|(c, _)| *c == n) {
            Some((_, None)) => continue,
            Some((_, Some(text))) => b = text.as_bytes().to_vec(),
            None => {}
        }
        parts.push((n, b));
    }
    for (n, t) in extra {
        parts.push((n.to_string(), t.as_bytes().to_vec()));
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
    assert!(xml.contains(from), "{name} 里没有 {from}");
    repacked(bytes, &[(name, Some(&xml.replacen(from, to, 1)))], &[])
}

/// 走公开入口，必须过；交回 (新文件, 提醒)。
fn edited(source: &[u8], request: &Edit) -> (Vec<u8>, Vec<String>) {
    let result = edit(source, &open(), request).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    (result.bytes.unwrap(), result.warnings)
}

/// 写坏的输出过不了核对。
fn caught(source: &[u8], bad: &[u8], request: &Edit) {
    assert_eq!(
        verify::compare(source, bad, request, &open()),
        Err(Error::VerifyFailed)
    );
}

/// 一张「表」：A1:C6 是数，第 7 行没东西；`tail` 插在 `</sheetData>` 后，`names` 是工作簿的定义的名称。
fn book(tail: &str, names: &str) -> Vec<u8> {
    let rows: Vec<Vec<String>> = (1..=6)
        .map(|r| (1..=3).map(|c| (r * 10 + c).to_string()).collect())
        .collect();
    let made = create(
        &[NewSheet {
            name: "表".into(),
            rows,
        }],
        None,
    )
    .unwrap()
    .bytes
    .unwrap();
    let sheet = part(&made, "xl/worksheets/sheet1.xml").unwrap();
    let sheet = sheet.replacen("</sheetData>", &format!("</sheetData>{tail}"), 1);
    let wb = part(&made, "xl/workbook.xml").unwrap();
    let wb = if names.is_empty() {
        wb
    } else {
        wb.replacen(
            "</sheets>",
            &format!("</sheets><definedNames>{names}</definedNames>"),
            1,
        )
    };
    repacked(
        &made,
        &[
            ("xl/worksheets/sheet1.xml", Some(&sheet)),
            ("xl/workbook.xml", Some(&wb)),
        ],
        &[],
    )
}

fn add_rows(after: u32, n: usize) -> AddRows {
    AddRows {
        sheet: "表".into(),
        after,
        rows: vec![vec!["1".to_string()]; n],
    }
}

fn delete_rows(rows: &[u32]) -> DeleteRows {
    DeleteRows {
        sheet: "表".into(),
        rows: rows.to_vec(),
    }
}

#[test]
fn rules_and_names_ending_where_rows_go_grow_into_them() {
    let source = book(
        r#"<conditionalFormatting sqref="B2:B6 C3"><cfRule type="expression" priority="1" dxfId="0"><formula>B2&gt;15</formula></cfRule></conditionalFormatting><dataValidations count="1"><dataValidation type="whole" sqref="A2:A6"><formula1>0</formula1></dataValidation></dataValidations>"#,
        r#"<definedName name="数">表!$A$2:$C$6</definedName><definedName name="_xlnm.Print_Area" localSheetId="0">表!$A$1:$C$6</definedName>"#,
    );
    let request = Edit {
        add_rows: vec![add_rows(6, 2)],
        ..Edit::default()
    };
    let (out, warnings) = edited(&source, &request);
    assert_eq!(
        warnings,
        [
            "定义的名称「数」（表!$A$2:$C$6）的范围扩进了新行",
            "表「表」B2:B6 C3 的条件格式扩进了新行",
            "表「表」A2:A6 的数据验证扩进了新行",
        ]
    );
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap();
    assert!(xml.contains(r#"sqref="B2:B8 C3""#), "{xml}");
    assert!(xml.contains(r#"sqref="A2:A8""#));
    let wb = part(&out, "xl/workbook.xml").unwrap();
    assert!(
        wb.contains(">表!$A$2:$C$8<") && wb.contains(">表!$A$1:$C$6<"),
        "{wb}"
    );
    // 没扩、多扩都拦得住
    caught(
        &source,
        &tampered(&out, "xl/worksheets/sheet1.xml", "B2:B8", "B2:B6"),
        &request,
    );
    caught(
        &source,
        &tampered(&out, "xl/worksheets/sheet1.xml", "A2:A8", "A2:A9"),
        &request,
    );
    caught(
        &source,
        &tampered(&out, "xl/workbook.xml", "$A$2:$C$8", "$A$2:$C$6"),
        &request,
    );
    caught(
        &source,
        &tampered(&out, "xl/workbook.xml", "$A$1:$C$6", "$A$1:$C$8"),
        &request,
    );

    // 列同理：停在 C 列的扩进 C 后面加的列
    let request = Edit {
        add_cols: vec![AddCols {
            sheet: "表".into(),
            after: "C".into(),
            from_row: 1,
            cols: vec![vec!["x".into()]],
        }],
        ..Edit::default()
    };
    let (out, warnings) = edited(&source, &request);
    assert!(warnings.contains(&"定义的名称「数」（表!$A$2:$C$6）的范围扩进了新列".to_string()));
    assert!(
        part(&out, "xl/workbook.xml")
            .unwrap()
            .contains(">表!$A$2:$D$6<")
    );
}

#[test]
fn rows_and_columns_in_one_batch_move_rules_and_names_both_ways() {
    // 0017：同一批既加行又加列，名称、条件格式、数据验证两个方向都扩；没扩、扩错拦得住
    let source = book(
        r#"<conditionalFormatting sqref="B2:C6"><cfRule type="expression" priority="1" dxfId="0"><formula>B2&gt;15</formula></cfRule></conditionalFormatting><dataValidations count="1"><dataValidation type="whole" sqref="A2:A6"><formula1>0</formula1></dataValidation></dataValidations>"#,
        r#"<definedName name="数">表!$A$2:$C$6</definedName>"#,
    );
    let request = Edit {
        add_rows: vec![add_rows(6, 1)],
        add_cols: vec![AddCols {
            sheet: "表".into(),
            after: "C".into(),
            from_row: 1,
            cols: vec![vec!["x".into()]],
        }],
        ..Edit::default()
    };
    let (out, warnings) = edited(&source, &request);
    assert!(warnings.contains(&"定义的名称「数」（表!$A$2:$C$6）的范围扩进了新行".to_string()));
    assert!(warnings.contains(&"定义的名称「数」（表!$A$2:$C$6）的范围扩进了新列".to_string()));
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap();
    assert!(xml.contains(r#"sqref="B2:D7""#), "{xml}");
    assert!(xml.contains(r#"sqref="A2:A7""#), "{xml}");
    assert!(
        part(&out, "xl/workbook.xml")
            .unwrap()
            .contains(">表!$A$2:$D$7<")
    );
    caught(
        &source,
        &tampered(&out, "xl/workbook.xml", "$A$2:$D$7", "$A$2:$D$6"),
        &request,
    );
    caught(
        &source,
        &tampered(&out, "xl/worksheets/sheet1.xml", "B2:D7", "B2:C7"),
        &request,
    );

    // 加列又删行：删的行在范围里，范围缩；列照样扩
    let request = Edit {
        add_cols: vec![AddCols {
            sheet: "表".into(),
            after: "C".into(),
            from_row: 1,
            cols: vec![vec!["x".into()]],
        }],
        delete_rows: vec![delete_rows(&[3])],
        ..Edit::default()
    };
    let (out, _) = edited(&source, &request);
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap();
    assert!(xml.contains(r#"sqref="B2:D5""#), "{xml}");
    assert!(
        part(&out, "xl/workbook.xml")
            .unwrap()
            .contains(">表!$A$2:$D$5<")
    );
}

#[test]
fn page_breaks_follow_the_row_below_them() {
    let source = book(
        r#"<rowBreaks count="3" manualBreakCount="3"><brk id="2" max="16383" man="1"/><brk id="3" max="16383" man="1"/><brk id="5" max="16383" man="1"/></rowBreaks><colBreaks count="1" manualBreakCount="1"><brk id="1" max="1048575" man="1"/></colBreaks>"#,
        "",
    );
    // 第 2 行后加 2 行：分页符在第 2 行下面，新行在它上面（跟着第 3 行走）；删第 4 行，它上面那个分页符没了
    let request = Edit {
        add_rows: vec![add_rows(2, 2)],
        delete_rows: vec![delete_rows(&[4])],
        ..Edit::default()
    };
    let (out, _) = edited(&source, &request);
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap();
    assert!(
        xml.contains(r#"<rowBreaks count="2" manualBreakCount="2"><brk id="4" max="16383" man="1"/><brk id="6" max="16383" man="1"/></rowBreaks><colBreaks count="1" manualBreakCount="1"><brk id="1" max="1048575" man="1"/></colBreaks>"#),
        "{xml}"
    );
    caught(
        &source,
        &tampered(
            &out,
            "xl/worksheets/sheet1.xml",
            r#"brk id="6""#,
            r#"brk id="7""#,
        ),
        &request,
    );
    caught(
        &source,
        &tampered(
            &out,
            "xl/worksheets/sheet1.xml",
            r#"count="2" manualBreakCount="2""#,
            r#"count="3" manualBreakCount="2""#,
        ),
        &request,
    );

    // 删光：整个 rowBreaks 去掉；列分页符跟着删列走
    let request = Edit {
        delete_rows: vec![delete_rows(&[3, 4, 6])],
        ..Edit::default()
    };
    let (out, _) = edited(&source, &request);
    assert!(
        !part(&out, "xl/worksheets/sheet1.xml")
            .unwrap()
            .contains("rowBreaks")
    );
    let request = Edit {
        delete_cols: vec![DeleteCols {
            sheet: "表".into(),
            cols: vec!["A".into()],
        }],
        ..Edit::default()
    };
    let (out, _) = edited(&source, &request);
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap();
    assert!(xml.contains(r#"<colBreaks count="1" manualBreakCount="1"><brk id="0" max="1048575" man="1"/></colBreaks>"#), "{xml}");
}

#[test]
fn ignored_errors_and_protected_ranges_move() {
    let source = book(
        r#"<protectedRanges><protectedRange name="可改" sqref="B2:B3 B5"/><protectedRange name="一格" sqref="C4"/></protectedRanges><ignoredErrors><ignoredError sqref="A4:C6" numberStoredAsText="1"/><ignoredError sqref="A4" formula="1"/></ignoredErrors>"#,
        "",
    );
    let request = Edit {
        add_rows: vec![add_rows(1, 1)],
        delete_rows: vec![delete_rows(&[4])],
        ..Edit::default()
    };
    let (out, warnings) = edited(&source, &request);
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap();
    assert!(
        xml.contains(r#"<protectedRanges><protectedRange name="可改" sqref="B3:B4 B5"/></protectedRanges><ignoredErrors><ignoredError sqref="A5:C6" numberStoredAsText="1"/></ignoredErrors>"#),
        "{xml}"
    );
    // 允许编辑的区域删光了提醒，忽略错误的设置不提醒
    assert_eq!(warnings, ["表「表」C4 的允许编辑的区域随行删掉了"]);
    caught(
        &source,
        &tampered(
            &out,
            "xl/worksheets/sheet1.xml",
            r#"sqref="A5:C6""#,
            r#"sqref="A4:C6""#,
        ),
        &request,
    );
    caught(
        &source,
        &tampered(
            &out,
            "xl/worksheets/sheet1.xml",
            r#"sqref="B3:B4 B5""#,
            r#"sqref="B3:B4 B6""#,
        ),
        &request,
    );
}

#[test]
fn lowercase_whole_columns_move_like_capitals() {
    let source = book(
        r#"<conditionalFormatting sqref="B2:B6"><cfRule type="expression" priority="1" dxfId="0"><formula>COUNTIF(c:c,B2)&gt;1</formula></cfRule></conditionalFormatting>"#,
        r#"<definedName name="后两列">表!$c:$d</definedName><definedName name="b">表!$C$1</definedName>"#,
    );
    // 名单里有叫 b 的名称：`b:c` 当名称，`sum(c:c)` 照整列挪
    let sheet = part(&source, "xl/worksheets/sheet1.xml").unwrap();
    let sheet = sheet.replacen(
        "</row></sheetData>",
        r#"<c r="D6"><f>sum(c:c)+SUM(b:c)</f></c></row></sheetData>"#,
        1,
    );
    let source = repacked(&source, &[("xl/worksheets/sheet1.xml", Some(&sheet))], &[]);
    let request = Edit {
        delete_cols: vec![DeleteCols {
            sheet: "表".into(),
            cols: vec!["A".into()],
        }],
        ..Edit::default()
    };
    let (out, _) = edited(&source, &request);
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap();
    assert!(xml.contains("<f>sum(B:B)+SUM(b:c)</f>"), "{xml}");
    assert!(
        xml.contains(r#"sqref="A2:A6""#) && xml.contains("COUNTIF(B:B,A2)&gt;1"),
        "{xml}"
    );
    let wb = part(&out, "xl/workbook.xml").unwrap();
    assert!(
        wb.contains(">表!$B:$C<") && wb.contains(">表!$B$1<"),
        "{wb}"
    );
    caught(
        &source,
        &tampered(&out, "xl/workbook.xml", "表!$B:$C", "表!$c:$d"),
        &request,
    );
}

/// `objects.xlsx` 的「名单」：A2「组长」、B5「兼职」两条备注。
fn roster() -> Vec<u8> {
    samples::objects_xlsx()
}

const SHEET: &str = "xl/worksheets/sheet1.xml";
const COMMENTS: &str = "xl/comments1.xml";
const VML: &str = "xl/drawings/vmlDrawing1.vml";

fn on_roster(add: Option<(u32, usize)>, delete: &[u32]) -> Edit {
    Edit {
        add_rows: add
            .map(|(after, n)| AddRows {
                sheet: "名单".into(),
                after,
                rows: vec![vec!["新".to_string()]; n],
            })
            .into_iter()
            .collect(),
        delete_rows: if delete.is_empty() {
            vec![]
        } else {
            vec![DeleteRows {
                sheet: "名单".into(),
                rows: delete.to_vec(),
            }]
        },
        ..Edit::default()
    }
}

#[test]
fn notes_move_with_their_cells() {
    let source = roster();
    let request = on_roster(Some((1, 2)), &[]);
    let (out, _) = edited(&source, &request);
    let comments = part(&out, COMMENTS).unwrap();
    assert!(comments.contains(r#"<comment ref="A4""#) && comments.contains(r#"<comment ref="B7""#));
    let vml = part(&out, VML).unwrap();
    // A2 的框（行 1，锚点上行 0、下行 4）挪下 2 行；B5（行 4）同样
    assert!(vml.contains("<x:Anchor>1, 15, 2, 10, 3, 15, 6, 4</x:Anchor><x:AutoFill>False</x:AutoFill><x:Row>3</x:Row><x:Column>0</x:Column>"), "{vml}");
    assert!(vml.contains("<x:Anchor>2, 15, 5, 10, 4, 15, 9, 4</x:Anchor><x:AutoFill>False</x:AutoFill><x:Row>6</x:Row>"));
    let book = Book::open(&out, &open()).unwrap();
    let text = book.outline_sheet("名单").unwrap().text();
    assert!(
        text.contains("备注：A4「组长」（编者）；B7「兼职」（编者）"),
        "{text}"
    );
    caught(
        &source,
        &tampered(&out, COMMENTS, r#"ref="B7""#, r#"ref="B5""#),
        &request,
    );
    caught(
        &source,
        &tampered(&out, VML, "<x:Row>6</x:Row>", "<x:Row>4</x:Row>"),
        &request,
    );
    caught(
        &source,
        &tampered(
            &out,
            VML,
            "1, 15, 2, 10, 3, 15, 6, 4",
            "1, 15, 0, 10, 3, 15, 4, 4",
        ),
        &request,
    );
}

#[test]
fn notes_on_deleted_cells_go_with_them() {
    let source = roster();
    let request = on_roster(None, &[3, 5]);
    let result = edit(&source, &open(), &request).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    assert!(
        result
            .warnings
            .contains(&"表「名单」B5 的备注随行删掉了（地址按改之前的号）".to_string()),
        "{:?}",
        result.warnings
    );
    let out = result.bytes.unwrap();
    let comments = part(&out, COMMENTS).unwrap();
    assert!(comments.contains(r#"<comment ref="A2""#) && !comments.contains("兼职"));
    let vml = part(&out, VML).unwrap();
    assert_eq!(vml.matches("<v:shape ").count(), 1);
    // 删掉的那条又冒出来、留下的那条被删，都拦得住
    caught(&source, &source, &request);
    caught(
        &source,
        &tampered(
            &out,
            COMMENTS,
            r#"<comment ref="A2""#,
            r#"<comment ref="B4""#,
        ),
        &request,
    );
}

#[test]
fn the_last_note_takes_its_parts_away() {
    let source = roster();
    // 删第 2、5 行：两条备注都没了
    let request = on_roster(None, &[2, 5]);
    let (out, warnings) = edited(&source, &request);
    assert!(
        warnings.contains(&"表「名单」A2、B5 的备注随行删掉了（地址按改之前的号）".to_string())
    );
    assert!(part(&out, COMMENTS).is_none() && part(&out, VML).is_none());
    let xml = part(&out, SHEET).unwrap();
    assert!(!xml.contains("legacyDrawing"), "{xml}");
    let rels = part(&out, "xl/worksheets/_rels/sheet1.xml.rels").unwrap();
    // E2 的超链接也随第 2 行删了，它的关系一起去掉
    assert!(
        !rels.contains("comments") && !rels.contains("vmlDrawing"),
        "{rels}"
    );
    let types = part(&out, "[Content_Types].xml").unwrap();
    assert!(!types.contains("/xl/comments1.xml") && types.contains("/xl/comments2.xml"));
    // 另一张表（扩展）的备注部件原样
    assert_eq!(
        part(&out, "xl/comments2.xml"),
        part(&source, "xl/comments2.xml")
    );
    let book = Book::open(&out, &open()).unwrap();
    assert!(
        !book
            .outline_sheet("名单")
            .unwrap()
            .text()
            .contains("备注：")
    );
    // 部件还留着就拦下
    let kept = repacked(&out, &[], &[(VML, &part(&source, VML).unwrap())]);
    caught(&source, &kept, &request);
}

#[test]
fn notes_move_with_columns_too() {
    let source = roster();
    let request = Edit {
        delete_cols: vec![DeleteCols {
            sheet: "名单".into(),
            cols: vec!["A".into()],
        }],
        ..Edit::default()
    };
    let (out, warnings) = edited(&source, &request);
    assert!(warnings.contains(&"表「名单」A2 的备注随列删掉了（地址按改之前的号）".to_string()));
    let comments = part(&out, COMMENTS).unwrap();
    assert!(comments.contains(r#"<comment ref="A5""#) && !comments.contains("组长"));
    let vml = part(&out, VML).unwrap();
    assert!(vml.contains("<x:Anchor>1, 15, 3, 10, 3, 15, 7, 4</x:Anchor><x:AutoFill>False</x:AutoFill><x:Row>4</x:Row><x:Column>0</x:Column>"), "{vml}");
    caught(
        &source,
        &tampered(
            &out,
            VML,
            "<x:Column>0</x:Column>",
            "<x:Column>1</x:Column>",
        ),
        &request,
    );
}

#[test]
fn form_controls_and_threaded_comments_still_hold_rows() {
    let source = roster();
    let vml =
        part(&source, VML)
            .unwrap()
            .replacen(r#"ObjectType="Note""#, r#"ObjectType="Checkbox""#, 1);
    let controls = repacked(&source, &[(VML, Some(&vml))], &[]);
    // 概况也说这张表不能增删行列（只有备注的不算）
    let fixed = |bytes: &[u8]| {
        Book::open(bytes, &open())
            .unwrap()
            .sheet_at(0)
            .unwrap()
            .fixed
    };
    assert_eq!(fixed(&source), vec![]);
    assert_eq!(fixed(&controls), vec![engine_excel::Fixed::FormControl]);
    assert!(
        Book::open(&controls, &open())
            .unwrap()
            .outline()
            .unwrap()
            .text()
            .contains("表单控件")
    );
    let result = edit(&controls, &open(), &on_roster(Some((1, 1)), &[])).unwrap();
    assert!(result.bytes.is_none());
    assert_eq!(
        result.rejected,
        ["表「名单」有表单控件，加行删行会错位：只能改格子"]
    );
    let result = edit(
        &source,
        &open(),
        &Edit {
            add_rows: vec![AddRows {
                sheet: "扩展".into(),
                after: 4,
                rows: vec![vec!["4".into()]],
            }],
            ..Edit::default()
        },
    )
    .unwrap();
    assert!(result.rejected[0].contains("新式批注") && result.rejected[0].contains("只能改格子"));
}
