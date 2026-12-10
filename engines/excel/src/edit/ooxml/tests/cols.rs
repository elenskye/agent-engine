//! 增删列：右边的列和引用怎么移、列宽和样式、合计扩列、别的表跟着、筛选、拒绝、新列公式的列号、小写的引用。
use super::*;

/// 一张月份表：B、C 两个月，D 是每行合计，第 4 行是每月合计；带列宽、筛选、合并、条件格式、数据验证、超链接。
/// 另一张表和定义的名称点到它。
fn months() -> Vec<u8> {
    let sheet = r#"<dimension ref="A1:F4"/><cols><col min="1" max="1" width="20" customWidth="1"/><col min="2" max="3" width="9" style="1" customWidth="1"/><col min="5" max="16384" width="7" customWidth="1"/></cols><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>项目</t></is></c><c r="B1" t="inlineStr"><is><t>一月</t></is></c><c r="C1" t="inlineStr"><is><t>二月</t></is></c><c r="D1" t="inlineStr"><is><t>合计</t></is></c><c r="E1" t="inlineStr"><is><t>备注</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>房租</t></is></c><c r="B2" s="1"><v>3000</v></c><c r="C2" s="1"><v>3100</v></c><c r="D2"><f>SUM(B2:C2)</f><v>6100</v></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>水电</t></is></c><c r="B3" s="1"><v>100</v></c><c r="C3" s="1"><v>120</v></c><c r="D3"><f t="shared" ref="D3:D3" si="0">SUM(B3:C3)</f><v>220</v></c></row><row r="4"><c r="A4" t="inlineStr"><is><t>合计</t></is></c><c r="B4"><f>SUM(B2:B3)</f></c><c r="C4"><f>SUM(C2:C3)</f></c><c r="D4"><f>SUM($B$4:$C$4)+SUM(B:C)</f></c><c r="F4"><f>C2*2</f></c></row></sheetData><autoFilter ref="A1:D3"><filterColumn colId="2"><filters><filter val="3100"/></filters></filterColumn></autoFilter><mergeCells count="1"><mergeCell ref="E1:F1"/></mergeCells><conditionalFormatting sqref="B2:C3"><cfRule type="expression" dxfId="0" priority="1"><formula>C2&gt;B2</formula></cfRule></conditionalFormatting><dataValidations count="1"><dataValidation type="whole" sqref="C2:C3"><formula1>0</formula1></dataValidation></dataValidations>"#;
    let other = r#"<sheetData><row r="1"><c r="A1"><f>SUM(表!B2:C3)+表!D4</f></c><c r="B1"><f>表!A2</f></c></row></sheetData><dataValidations count="1"><dataValidation type="list" sqref="C1"><formula1>表!$C$2:$C$3</formula1></dataValidation></dataValidations>"#;
    let names = r#"<definedNames><definedName name="月份">表!$B$1:$C$1</definedName><definedName name="_xlnm.Print_Titles" localSheetId="0">表!$A:$A</definedName></definedNames>"#;
    restyled(&book_of(&[("表", sheet), ("引用", other)], &[], names))
}

/// 换一份有两种格子样式的 styles.xml（第 1 种是两位小数）。
fn restyled(data: &[u8]) -> Vec<u8> {
    let styles = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><styleSheet xmlns="{MAIN}"><fonts count="1"><font><sz val="11"/></font></fonts><fills count="1"><fill><patternFill patternType="none"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="2" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/></cellXfs></styleSheet>"#
    );
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).unwrap();
    let mut parts = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let name = f.name().unwrap().to_string();
        let mut text = String::new();
        f.read_to_string(&mut text).unwrap();
        parts.push((
            name.clone(),
            if name == STYLES { styles.clone() } else { text },
        ));
    }
    let refs: Vec<(&str, &str)> = parts
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();
    zipped(&refs)
}

fn cols(values: &[&[&str]]) -> Vec<Vec<String>> {
    values
        .iter()
        .map(|c| c.iter().map(|v| v.to_string()).collect())
        .collect()
}

fn add_cols(sheet: &str, after: &str, from_row: u32, values: &[&[&str]]) -> crate::edit::AddCols {
    crate::edit::AddCols {
        sheet: sheet.into(),
        after: after.into(),
        cols: cols(values),
        from_row,
    }
}

fn delete_cols(sheet: &str, letters: &[&str]) -> crate::edit::DeleteCols {
    crate::edit::DeleteCols {
        sheet: sheet.into(),
        cols: letters.iter().map(|c| c.to_string()).collect(),
    }
}

/// 走公开入口（写入 + 独立核对），交回结果。
fn public(data: &[u8], request: &Edit) -> EditResult {
    edit(data, request, None).unwrap()
}

fn written(data: &[u8], request: &Edit) -> Vec<u8> {
    let result = public(data, request);
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    result.bytes.unwrap()
}

#[test]
fn adding_a_column_moves_whats_right() {
    let data = months();
    let b = Workbook::open(&data, None).unwrap();
    let p = b
        .plan_add_cols("表", "B", 1, &cols(&[&["三月", "3200", "130"]]))
        .unwrap();
    assert_eq!(
        (p.label.as_str(), p.after.as_str()),
        ("表「表」B 列后加 1 列", "三月 | 3200 | 130")
    );
    let out = written(
        &data,
        &Edit {
            add_cols: vec![add_cols("表", "B", 1, &[&["三月", "3200", "130"]])],
            ..Edit::default()
        },
    );
    let r = sheet_of(&out, "表");
    assert_eq!(value(&r, 1, 3), Data::String("三月".into()));
    assert_eq!(value(&r, 2, 3), Data::Float(3200.0));
    assert_eq!(value(&r, 1, 4), Data::String("二月".into()));
    assert_eq!(value(&r, 2, 4), Data::Float(3100.0));
    // 插在两个月中间：每行合计、每月合计自己就跨过新列
    assert_eq!(formula_of_cell(&out, "表", "E2"), "SUM(B2:D2)");
    assert_eq!(formula_of_cell(&out, "表", "E3"), "SUM(B3:D3)");
    assert_eq!(formula_of_cell(&out, "表", "D4"), "SUM(D2:D3)");
    assert_eq!(formula_of_cell(&out, "表", "E4"), "SUM($B$4:$D$4)+SUM(B:D)");
    assert_eq!(formula_of_cell(&out, "表", "G4"), "D2*2");
    // 别的表、定义的名称、别的表上的数据验证
    assert_eq!(formula_of_cell(&out, "引用", "A1"), "SUM(表!B2:D3)+表!E4");
    assert_eq!(formula_of_cell(&out, "引用", "B1"), "表!A2");
    let wb = part(&out, WORKBOOK).unwrap().unwrap();
    assert!(
        wb.contains("表!$B$1:$D$1") && wb.contains("表!$A:$A"),
        "{wb}"
    );
    assert!(
        part(&out, "xl/worksheets/sheet2.xml")
            .unwrap()
            .unwrap()
            .contains("<formula1>表!$D$2:$D$3</formula1>")
    );
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
    for want in [
        // 新列抄 B 列的宽度和样式；右边的整段右移，停在 XFD 的不动
        r#"<col min="1" max="1" width="20" customWidth="1"/><col min="2" max="4" width="9" style="1" customWidth="1"/><col min="6" max="16384""#,
        r#"<c r="C2" s="1"><v>3200</v></c>"#,
        r#"<dimension ref="A1:G4"/>"#,
        r#"<autoFilter ref="A1:E3"><filterColumn colId="3">"#,
        r#"<mergeCell ref="F1:G1"/>"#,
        r#"sqref="B2:D3""#,
        "<formula>D2&gt;B2</formula>",
        r#"sqref="D2:D3""#,
    ] {
        assert!(xml.contains(want), "{want}\n{xml}");
    }
    // 没有值、左边那格也没有样式的行不补格子
    assert!(!xml.contains(r#"r="C4""#), "{xml}");
}

#[test]
fn a_column_after_the_last_month_grows_the_row_totals() {
    let data = months();
    let b = Workbook::open(&data, None).unwrap();
    assert_eq!(
        b.ranges_ending_at(Axis::Col, "表", 3, 1)
            .iter()
            .map(|(s, c, old, new)| format!("表「{s}」{c}（{old} → {new}）"))
            .collect::<Vec<_>>(),
        [
            "表「表」D2（=SUM(B2:C2) → =SUM(B2:D2)）",
            "表「表」D3（=SUM(B3:C3) → =SUM(B3:D3)）",
            "表「表」D4（=SUM($B$4:$C$4)+SUM(B:C) → =SUM($B$4:$D$4)+SUM(B:C)）",
            "表「引用」A1（=SUM(表!B2:C3)+表!D4 → =SUM(表!B2:D3)+表!E4）",
        ]
    );
    assert!(b.ranges_ending_at(Axis::Col, "表", 2, 1).is_empty());
    let request = Edit {
        add_cols: vec![add_cols(
            "表",
            "C",
            1,
            &[&["三月", "3200", "130", "=SUM(D2:D3)"]],
        )],
        ..Edit::default()
    };
    let result = public(&data, &request);
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    // 格子里的合计扩进新列是跟着改的（进预览）；名称、条件格式停在 C 列：和合计一样扩进新列，是提醒
    assert_eq!(result.preview.len(), 5, "{:?}", result.preview);
    assert!(result.preview[1].ends_with("的范围扩进了新列"));
    assert!(result.items[1].follow);
    assert_eq!(
        result.warnings,
        [
            "定义的名称「月份」（表!$B$1:$C$1）的范围扩进了新列",
            "表「表」B2:C3 的条件格式扩进了新列"
        ]
    );
    let out = result.bytes.unwrap();
    assert_eq!(formula_of_cell(&out, "表", "E2"), "SUM(B2:D2)");
    assert_eq!(formula_of_cell(&out, "表", "D4"), "SUM(D2:D3)");
    assert_eq!(formula_of_cell(&out, "表", "E4"), "SUM($B$4:$D$4)+SUM(B:C)");
    assert_eq!(formula_of_cell(&out, "引用", "A1"), "SUM(表!B2:D3)+表!E4");
    // 筛选范围停在 D 列，插在 C 后面在范围里：colId 2 指的 C 不动
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
    assert!(
        xml.contains(r#"<autoFilter ref="A1:E3"><filterColumn colId="2">"#),
        "{xml}"
    );
}

#[test]
fn deleting_a_column_moves_whats_right() {
    let data = months();
    let b = Workbook::open(&data, None).unwrap();
    let p = b.plan_delete_col("表", "b").unwrap();
    assert_eq!(
        (p.label.as_str(), p.before.as_str()),
        ("表「表」删 B 列", "1=一月 | 2=3000 | 3=100 | 4==SUM(B2:B3)")
    );
    let out = written(
        &data,
        &Edit {
            delete_cols: vec![delete_cols("表", &["B"])],
            ..Edit::default()
        },
    );
    let r = sheet_of(&out, "表");
    assert_eq!(value(&r, 1, 2), Data::String("二月".into()));
    assert_eq!(formula_of_cell(&out, "表", "C2"), "SUM(B2:B2)");
    assert_eq!(formula_of_cell(&out, "表", "B4"), "SUM(B2:B3)");
    assert_eq!(formula_of_cell(&out, "表", "C4"), "SUM($B$4:$B$4)+SUM(B:B)");
    assert_eq!(formula_of_cell(&out, "表", "E4"), "B2*2");
    assert_eq!(formula_of_cell(&out, "引用", "A1"), "SUM(表!B2:B3)+表!C4");
    assert!(
        part(&out, WORKBOOK)
            .unwrap()
            .unwrap()
            .contains("表!$B$1:$B$1")
    );
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
    for want in [
        r#"<col min="2" max="2" width="9" style="1" customWidth="1"/><col min="4" max="16384""#,
        r#"<autoFilter ref="A1:C3"><filterColumn colId="1">"#,
        r#"<mergeCell ref="D1:E1"/>"#,
        r#"sqref="B2:B3""#,
        // 条件格式按左上角那格写：B 列删掉后新的左上角是原来的 C2，公式先平移一列再随删列左移
        "<formula>C2&gt;B2</formula>",
    ] {
        assert!(xml.contains(want), "{want}\n{xml}");
    }
    // 删到一段 `<col>` 都不剩时整个 `<cols>` 去掉
    let one = r#"<cols><col min="2" max="2" width="9" customWidth="1"/></cols><sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c></row></sheetData>"#;
    let data = book_of(&[("S", one)], &[], "");
    let out = written(
        &data,
        &Edit {
            delete_cols: vec![delete_cols("", &["B"])],
            ..Edit::default()
        },
    );
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
    assert!(!xml.contains("<cols"), "{xml}");
}

#[test]
fn widths_follow_the_columns() {
    let ins = |after, count| Shift::InsertCols { after, count };
    assert_eq!(col_range(2, 3, ins(2, 2)), Some((2, 5))); // 盖住左边那列：扩进新列
    assert_eq!(col_range(1, 1, ins(0, 1)), Some((1, 2))); // A 列前插：抄右边那列
    assert_eq!(col_range(3, 4, ins(0, 1)), Some((4, 5)));
    assert_eq!(col_range(1, 1, ins(2, 1)), Some((1, 1)));
    assert_eq!(col_range(5, MAX_COL, ins(2, 3)), Some((8, MAX_COL)));
    assert_eq!(col_range(MAX_COL, MAX_COL, ins(2, 1)), None);
    assert_eq!(col_range(2, 4, Shift::DeleteCols(&[3])), Some((2, 3)));
    assert_eq!(col_range(3, 3, Shift::DeleteCols(&[3])), None);
}

#[test]
fn a_column_before_a_copies_the_first_column() {
    let sheet = r#"<cols><col min="1" max="1" width="30" style="1" customWidth="1"/></cols><sheetData><row r="1"><c r="A1" s="1"><v>1</v></c><c r="B1"><f>A1*2</f></c></row><row r="2"><c r="A2"><v>2</v></c></row></sheetData>"#;
    let data = restyled(&book_of(&[("S", sheet)], &[], ""));
    let out = written(
        &data,
        &Edit {
            add_cols: vec![add_cols("", "", 2, &[&["新"]])],
            ..Edit::default()
        },
    );
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
    for want in [
        r#"<col min="1" max="2" width="30" style="1" customWidth="1"/>"#,
        // 第 1 行抄 A1 的样式（空的也补）；第 2 行 A2 没样式，按列样式
        r#"<row r="1"><c r="A1" s="1"/><c r="B1" s="1"><v>1</v></c><c r="C1"><f>B1*2</f></c></row>"#,
        r#"<c r="A2" s="1" t="inlineStr"><is><t>新</t></is></c><c r="B2"><v>2</v></c>"#,
    ] {
        assert!(xml.contains(want), "{want}\n{xml}");
    }
}

#[test]
fn formulas_in_new_columns_count_columns_after_their_own_insert() {
    let row: String = (1..=10)
        .map(|c| format!(r#"<c r="{}1"><v>{c}</v></c>"#, col_name(c)))
        .collect();
    let data = book_of(
        &[(
            "S",
            &format!(r#"<sheetData><row r="1">{row}</row></sheetData>"#),
        )],
        &[],
        "",
    );
    let cases: Vec<(Edit, (&str, &str))> = vec![
        (
            Edit {
                add_cols: vec![
                    add_cols("", "C", 1, &[&["x"]]),
                    add_cols("", "A", 1, &[&["=E1"]]),
                ],
                ..Edit::default()
            },
            ("B1", "F1"),
        ),
        (
            Edit {
                add_cols: vec![
                    add_cols("", "D", 1, &[&["=D1*2+I1"]]),
                    add_cols("", "F", 1, &[&["y"]]),
                ],
                delete_cols: vec![delete_cols("", &["B", "G"])],
                ..Edit::default()
            },
            ("D1", "C1*2+H1"),
        ),
        (
            Edit {
                add_cols: vec![add_cols("", "B", 1, &[&["=E1+F1"]])],
                delete_cols: vec![delete_cols("", &["D"])],
                ..Edit::default()
            },
            ("C1", "#REF!+E1"),
        ),
        (
            Edit {
                add_cols: vec![add_cols("", "B", 1, &[&["1"], &["=C1+1"]])],
                ..Edit::default()
            },
            ("D1", "C1+1"),
        ),
    ];
    for (request, (cell, want)) in cases {
        let out = written(&data, &request);
        assert_eq!(formula_of_cell(&out, "S", cell), want, "{request:?}");
    }
}

#[test]
fn columns_are_refused_where_they_would_go_wrong() {
    let data = months();
    let b = Workbook::open(&data, None).unwrap();
    let reason = |r: Result<Planned, String>| r.unwrap_err();
    assert!(reason(b.plan_delete_col("表", "E")).contains("合并"));
    assert!(reason(b.plan_add_cols("表", "E", 1, &cols(&[&["x"]]))).contains("合并的 E1:F1 中间"));
    assert!(reason(b.plan_add_cols("表", "1A", 1, &cols(&[&["x"]]))).contains("不是列字母"));
    assert!(reason(b.plan_delete_col("表", "ZZZZ")).contains("不是列字母"));
    assert!(reason(b.plan_add_cols("表", "XFD", 1, &cols(&[&["x"]]))).contains("列数"));
    assert!(reason(b.plan_add_cols("表", "A", 1, &[])).contains("空的"));
    // 筛选条件所在的列删不了；格子和要删的列撞上；同一张表又加行又加列
    let refused = |request: Edit| {
        let result = public(&data, &request);
        assert!(result.bytes.is_none());
        result.rejected.join("\n")
    };
    // 整条落在要删的列里的数据验证照 Excel 去掉（只剩一条时外壳也去掉），提醒一声；条件格式只缩范围
    let rules = r#"<sheetData><row r="2"><c r="B2"><v>1</v></c><c r="C2"><v>2</v></c></row></sheetData><conditionalFormatting sqref="B2:C3"><cfRule type="expression" dxfId="0" priority="1"><formula>C2&gt;B2</formula></cfRule></conditionalFormatting><dataValidations count="1"><dataValidation type="whole" sqref="C2:C3"><formula1>0</formula1></dataValidation></dataValidations>"#;
    let result = public(
        &book_of(&[("表", rules)], &[], ""),
        &Edit {
            delete_cols: vec![delete_cols("表", &["C"])],
            ..Edit::default()
        },
    );
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    assert_eq!(result.warnings, ["表「表」C2:C3 的数据验证随列删掉了"]);
    let xml = part(&result.bytes.unwrap(), "xl/worksheets/sheet1.xml")
        .unwrap()
        .unwrap();
    assert!(!xml.contains("dataValidation"), "{xml}");
    assert!(
        xml.contains(r#"<conditionalFormatting sqref="B2:B3">"#),
        "{xml}"
    );
    let filtered = r#"<sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c><c r="C1"><v>3</v></c></row></sheetData><autoFilter ref="A1:C1"><filterColumn colId="1"><filters><filter val="2"/></filters></filterColumn></autoFilter>"#;
    let result = public(
        &book_of(&[("S", filtered)], &[], ""),
        &Edit {
            delete_cols: vec![delete_cols("", &["B"])],
            ..Edit::default()
        },
    );
    assert_eq!(
        result.rejected,
        ["表「S」第 B 列有筛选条件，不能删：请先在 Excel 里清除这一列的筛选"]
    );
    assert!(
        refused(Edit {
            changes: vec![crate::edit::Change {
                sheet: "表".into(),
                cell: "B2".into(),
                value: "1".into(),
            }],
            delete_cols: vec![delete_cols("表", &["B"])],
            ..Edit::default()
        })
        .contains("所在列也在删除清单中")
    );
    // 同一张表一批里既加行又删列：新行的值落在要删的列上拒绝（`docs/decisions.md`「改与建」）
    let both = refused(Edit {
        add_rows: vec![crate::edit::AddRows {
            sheet: "表".into(),
            after: 3,
            rows: vec![vec!["其他".into(), "50".into()]],
        }],
        delete_cols: vec![delete_cols("表", &["B"])],
        ..Edit::default()
    });
    assert_eq!(
        both,
        "表「表」第 3 行后加的行：第 2 个值「50」落在这一批要删的 B 列"
    );
    // 不同的表各朝一个方向可以
    let out = written(
        &data,
        &Edit {
            add_rows: vec![crate::edit::AddRows {
                sheet: "引用".into(),
                after: 1,
                rows: vec![vec!["=表!C2".into()]],
            }],
            add_cols: vec![add_cols("表", "B", 1, &[&["x"]])],
            ..Edit::default()
        },
    );
    assert_eq!(formula_of_cell(&out, "引用", "A2"), "表!D2");
    // 数据挪出 XFD 的拒绝
    let result = public(
        &data,
        &Edit {
            changes: vec![crate::edit::Change {
                sheet: "表".into(),
                cell: "XFD9".into(),
                value: "1".into(),
            }],
            add_cols: vec![add_cols("表", "A", 1, &[&["x"]])],
            ..Edit::default()
        },
    );
    assert!(
        result.rejected.iter().any(|r| r.contains("列数上限")),
        "{:?}",
        result.rejected
    );
}

#[test]
fn a_sheet_with_a_drawing_moves_its_anchors_with_columns() {
    let sheet =
        r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData><drawing r:id="rId1"/>"#;
    let drawing = r#"<xdr:wsDr xmlns:xdr="x"><xdr:twoCellAnchor><xdr:from><xdr:col>2</xdr:col><xdr:colOff>5</xdr:colOff><xdr:row>0</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>4</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>3</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to><xdr:sp/></xdr:twoCellAnchor></xdr:wsDr>"#;
    let rels = r#"<Relationships xmlns="p"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/></Relationships>"#;
    let data = book_of(
        &[("图", sheet)],
        &[
            ("xl/worksheets/_rels/sheet1.xml.rels", rels),
            ("xl/drawings/drawing1.xml", drawing),
        ],
        "",
    );
    let b = Workbook::open(&data, None).unwrap();
    let op = b.plan_add_cols("图", "A", 1, &cols(&[&["x"]])).unwrap().op;
    let out = apply(&data, &[op]).unwrap();
    let xml = part(&out, "xl/drawings/drawing1.xml").unwrap().unwrap();
    assert!(
        xml.contains("<xdr:col>3</xdr:col><xdr:colOff>5</xdr:colOff>"),
        "{xml}"
    );
    assert!(xml.contains("<xdr:col>5</xdr:col>"), "{xml}");
    // 删掉图所在的 C、D 两列：整个图没地方放，拒绝。
    let b = Workbook::open(&data, None).unwrap();
    let ops = vec![
        b.plan_delete_col("图", "C").unwrap().op,
        b.plan_delete_col("图", "D").unwrap().op,
    ];
    match apply(&data, &ops) {
        Err(Fail::Reject(r)) => assert!(r.contains("一整个图表"), "{r}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn references_move_across_columns() {
    let ins = Shift::InsertCols { after: 2, count: 2 };
    let del = Shift::DeleteCols(&[2]);
    let f = |s: &str, m| shift_formula(s, "S", "S", m).unwrap();
    assert_eq!(f("B5+C5+$D$7", ins), "B5+E5+$F$7");
    assert_eq!(
        f("SUM(A1:J1)+SUM(C:D)+SUM(3:5)", ins),
        "SUM(A1:L1)+SUM(E:F)+SUM(3:5)"
    );
    assert_eq!(f("B1+C1", del), "#REF!+B1");
    assert_eq!(f("SUM(B1:B9)+SUM(A:B)", del), "SUM(#REF!)+SUM(A:A)");
    assert_eq!(f("SUM(C1:XFD1)", ins), "SUM(E1:XFD1)");
    assert_eq!(f("SUM(A1:XFD1)", del), "SUM(A1:XFD1)");
    assert!(shift_formula("SUM(XFC1:XFC2)", "S", "S", ins).is_err());
    assert_eq!(
        moved_sqref("A1:C3 D9", Shift::DeleteCols(&[2])).unwrap(),
        "A1:B3 C9"
    );
    assert_eq!(moved_sqref("B5", Shift::DeleteCols(&[2])), None);
    // 小写的引用（不是 Excel 存的文件）也跟着挪
    assert_eq!(f("sum(b1:c1)+a1", ins), "sum(B1:E1)+a1");
}

#[test]
fn lowercase_references_in_the_file_move_too() {
    let sheet = r#"<sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c><c r="C1"><f>sum(a1:b1)</f></c></row><row r="2"><c r="A2"><v>3</v></c></row><row r="3"><c r="A3"><v>4</v></c></row><row r="4"><c r="A4"><f>sum(a1:a3)</f></c></row></sheetData>"#;
    let data = book_of(&[("S", sheet)], &[], "");
    let out = written(
        &data,
        &Edit {
            delete_rows: vec![crate::edit::DeleteRows {
                sheet: String::new(),
                rows: vec![2],
            }],
            ..Edit::default()
        },
    );
    assert_eq!(formula_of_cell(&out, "S", "A3"), "sum(A1:A2)");
    assert_eq!(formula_of_cell(&out, "S", "C1"), "sum(a1:b1)");
    let out = written(
        &data,
        &Edit {
            add_cols: vec![add_cols("", "A", 1, &[&["9"]])],
            ..Edit::default()
        },
    );
    assert_eq!(formula_of_cell(&out, "S", "D1"), "sum(A1:C1)");
}

#[test]
fn preview_and_write_agree_for_columns() {
    let data = months();
    let mut request = Edit {
        add_cols: vec![add_cols("表", "C", 2, &[&["3200", "130"]])],
        delete_cols: vec![delete_cols("表", &["B"])],
        check_only: true,
        ..Edit::default()
    };
    let checked = public(&data, &request);
    assert!(checked.rejected.is_empty() && checked.bytes.is_none());
    request.check_only = false;
    let result = public(&data, &request);
    assert_eq!(result.preview, checked.preview);
    assert_eq!(
        result.preview,
        [
            "表「表」C 列后加 1 列（从第 2 行起）：3200 | 130",
            "表「表」D2（=SUM(B2:C2)）的范围扩进了新列",
            "表「表」D3（=SUM(B3:C3)）的范围扩进了新列",
            "表「表」D4（=SUM($B$4:$C$4)+SUM(B:C)）的范围扩进了新列",
            "表「引用」A1（=SUM(表!B2:C3)+表!D4）的范围扩进了新列",
            "表「表」删 B 列：1=一月 | 2=3000 | 3=100 | 4==SUM(B2:B3)",
        ]
    );
    let out = result.bytes.unwrap();
    let r = sheet_of(&out, "表");
    assert_eq!(value(&r, 2, 3), Data::Float(3200.0));
    assert_eq!(value(&r, 1, 3), Data::Empty);
    assert_eq!(value(&r, 1, 2), Data::String("二月".into()));
}

#[test]
fn rows_and_columns_move_together_in_one_batch() {
    // 同一张表一批里既加行又加列（`docs/decisions.md`「改与建」）。新行的值照改之前的列排，新列在新行里空着；合计两个方向都扩。
    let data = months();
    let out = written(
        &data,
        &Edit {
            add_rows: vec![crate::edit::AddRows {
                sheet: "表".into(),
                after: 3,
                rows: vec![vec![
                    "其他".into(),
                    "50".into(),
                    "60".into(),
                    "=B4+C4".into(),
                ]],
            }],
            add_cols: vec![add_cols("表", "C", 1, &[&["三月", "3200", "130"]])],
            ..Edit::default()
        },
    );
    let r = sheet_of(&out, "表");
    assert_eq!(value(&r, 1, 4), Data::String("三月".into()));
    assert_eq!(value(&r, 2, 4), Data::Float(3200.0));
    assert_eq!(value(&r, 4, 1), Data::String("其他".into()));
    assert_eq!(value(&r, 4, 3), Data::Float(60.0));
    // 新行 × 新列的交叉格是空的
    assert_eq!(value(&r, 4, 4), Data::Empty);
    // 新行里的公式：行照「只做完这一条」，列照改之前再跟着加的列挪
    assert_eq!(formula_of_cell(&out, "表", "E4"), "B4+C4");
    // 原来的合计挪到第 5 行、E 列，范围两个方向都扩
    assert_eq!(formula_of_cell(&out, "表", "B5"), "SUM(B2:B4)");
    assert_eq!(formula_of_cell(&out, "表", "E2"), "SUM(B2:D2)");
    // 加列又删行：新列的值落在要删的行上拒绝
    let result = public(
        &data,
        &Edit {
            add_cols: vec![add_cols("表", "C", 1, &[&["三月", "3200"]])],
            delete_rows: vec![crate::edit::DeleteRows {
                sheet: "表".into(),
                rows: vec![2],
            }],
            ..Edit::default()
        },
    );
    assert_eq!(
        result.rejected,
        ["表「表」C 列后加的列：值「3200」落在这一批要删的第 2 行"]
    );
    // 加列又删行、值不落在删的行上：照做
    let out = written(
        &data,
        &Edit {
            add_cols: vec![add_cols("表", "C", 3, &[&["130"]])],
            delete_rows: vec![crate::edit::DeleteRows {
                sheet: "表".into(),
                rows: vec![2],
            }],
            ..Edit::default()
        },
    );
    let r = sheet_of(&out, "表");
    assert_eq!(value(&r, 2, 4), Data::Float(130.0));
    assert_eq!(value(&r, 2, 1), Data::String("水电".into()));
}
