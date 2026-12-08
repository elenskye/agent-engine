//! 增删行：下面的行和引用怎么移、合计扩行、别的表跟着、拒绝、新行公式的行号、顺序无关。
use super::*;

#[test]
fn adding_rows_moves_whats_below() {
    let data = sample_xlsx();
    let b = Workbook::open(&data, None).unwrap();
    let p = b
        .plan_add(
            "预算 表",
            4,
            &[
                vec![
                    "水费".into(),
                    "60".into(),
                    "2026-10-20".into(),
                    "=B5*2".into(),
                ],
                vec!["电费".into(), "70".into()],
            ],
        )
        .unwrap();
    assert_eq!(
        (p.label.as_str(), p.after.as_str()),
        (
            "表「预算 表」第 4 行后加 2 行",
            "水费 | 60 | 2026-10-20 | =B5*2\n电费 | 70"
        )
    );
    let out = apply(&data, &[p.op]).unwrap();
    let r = sheet_of(&out, "预算 表");
    assert_eq!(value(&r, 5, 1), Data::String("水费".into()));
    assert_eq!(value(&r, 6, 2), Data::Float(70.0));
    assert_eq!(value(&r, 7, 1), Data::String("网费".into()));
    assert_eq!(value(&r, 8, 1), Data::String("合计".into()));
    // the new date got the look of the one above; formulas follow, the total's range grew
    let again = Workbook::open(&out, None).unwrap();
    let (_, text, _) = again.read_rows("预算 表", 5, 5).unwrap();
    assert!(text.contains("C=2026-10-20"), "{text}");
    assert_eq!(formula_of_cell(&out, "预算 表", "B8"), "SUM(B3:B7)");
    assert_eq!(formula_of_cell(&out, "预算 表", "D7"), "B7*2");
    assert_eq!(formula_of_cell(&out, "预算 表", "D4"), "B4*2");
    // other sheets and the defined name too; a reference above stays
    assert_eq!(formula_of_cell(&out, "引用", "A1"), "'预算 表'!B8*2");
    assert_eq!(formula_of_cell(&out, "引用", "B1"), "'预算 表'!B4");
    assert!(
        part(&out, WORKBOOK)
            .unwrap()
            .unwrap()
            .contains("'预算 表'!$B$8")
    );
    // conditional format and its rule
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
    assert!(
        xml.contains(r#"sqref="B3:B7""#) && xml.contains("<formula>B3&gt;100</formula>"),
        "{xml}"
    );
    // added right after the last item: the 合计 below takes it in (Excel would not); another sheet's range stays
    assert_eq!(
        b.ranges_ending_at(Axis::Row, "预算 表", 5, 1),
        [(
            "预算 表".to_string(),
            "B6".to_string(),
            "=SUM(B3:B5)".to_string(),
            "=SUM(B3:B6)".to_string()
        )]
    );
    assert!(b.ranges_ending_at(Axis::Row, "预算 表", 4, 1).is_empty());
    let out = apply(
        &data,
        &[
            b.plan_add("预算 表", 5, &[vec!["物业费".into(), "150".into()]])
                .unwrap()
                .op,
        ],
    )
    .unwrap();
    assert_eq!(formula_of_cell(&out, "预算 表", "B7"), "SUM(B3:B6)");
    assert_eq!(formula_of_cell(&out, "预算 表", "D5"), "B5*2");
    assert_eq!(formula_of_cell(&out, "引用", "A1"), "'预算 表'!B7*2");
}

#[test]
fn a_range_grows_only_from_outside_its_rows() {
    assert_eq!(
        grown_into(Axis::Row, "SUM(B3:B5)", "S", "S", 9, 5, 2),
        "SUM(B3:B7)"
    ); // a total below
    assert_eq!(
        grown_into(Axis::Row, "SUM(B5:B3)", "S", "S", 1, 5, 1),
        "SUM(B6:B3)"
    ); // above, written backwards
    assert!(!grows_into(Axis::Row, "SUM(B3:B5)", "S", "S", 5, 5)); // a running total inside the rows
    assert!(
        !grows_into(Axis::Row, "SUM(B3:D3)", "S", "S", 9, 3)
            && !grows_into(Axis::Row, "B5*2", "S", "S", 9, 5)
            && !grows_into(Axis::Row, "其他!B3:B5", "S", "S", 9, 5)
    );
    assert!(grows_into(Axis::Row, "'S'!B3:B5", "S", "S", 9, 5));
}

#[test]
fn deleting_rows_moves_whats_below() {
    let data = sample_xlsx();
    let b = Workbook::open(&data, None).unwrap();
    let p = b.plan_delete("预算 表", 4).unwrap();
    assert!(p.before.starts_with("A=水电 | B=120.5"), "{}", p.before);
    let out = apply(&data, &[p.op]).unwrap();
    let r = sheet_of(&out, "预算 表");
    assert_eq!(value(&r, 4, 1), Data::String("网费".into()));
    assert_eq!(value(&r, 5, 1), Data::String("合计".into()));
    assert_eq!(formula_of_cell(&out, "预算 表", "B5"), "SUM(B3:B4)");
    assert_eq!(formula_of_cell(&out, "预算 表", "D4"), "B4*2");
    // a cell that pointed at the deleted row
    assert_eq!(formula_of_cell(&out, "引用", "B1"), "'预算 表'!#REF!");
    assert_eq!(formula_of_cell(&out, "引用", "A1"), "'预算 表'!B5*2");
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
    assert!(xml.contains(r#"sqref="B3:B4""#), "{xml}");
}

#[test]
fn several_changes_use_the_numbers_as_read() {
    let data = sample_xlsx();
    let b = Workbook::open(&data, None).unwrap();
    let ops = vec![
        b.plan_delete("预算 表", 3).unwrap().op,
        b.plan_add("预算 表", 5, &[vec!["加的".into()]]).unwrap().op,
        b.plan_cell("预算 表", "B5", "90").unwrap().op,
        b.plan_delete("预算 表", 4).unwrap().op,
    ];
    let out = apply(&data, &ops).unwrap();
    let r = sheet_of(&out, "预算 表");
    assert_eq!(value(&r, 3, 1), Data::String("网费".into()));
    assert_eq!(value(&r, 3, 2), Data::Float(90.0));
    assert_eq!(value(&r, 4, 1), Data::String("加的".into()));
    assert_eq!(value(&r, 5, 1), Data::String("合计".into()));
    // 加一行、删一行 around the total: it sums what is left
    let out = apply(
        &data,
        &[
            b.plan_delete("预算 表", 4).unwrap().op,
            b.plan_add("预算 表", 5, &[vec!["物业费".into(), "150".into()]])
                .unwrap()
                .op,
        ],
    )
    .unwrap();
    assert_eq!(
        (
            value(&sheet_of(&out, "预算 表"), 5, 1),
            formula_of_cell(&out, "预算 表", "B6")
        ),
        (Data::String("物业费".into()), "SUM(B3:B5)".into())
    );
}

#[test]
fn a_sheet_with_a_drawing_still_takes_row_edits() {
    let chart = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="r"><sheetData><row r="1"><c r="A1"><v>1</v></c></row><row r="2"><c r="A2"><v>2</v></c></row></sheetData><drawing r:id="rId1"/></worksheet>"#;
    let locked = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData><sheetProtection sheet="1"/></worksheet>"#;
    let spanning = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><f>SUM(a:b!A1)</f></c></row></sheetData></worksheet>"#;
    let workbook = r#"<workbook xmlns="m" xmlns:r="r"><sheets><sheet name="图" sheetId="1" r:id="rId1"/><sheet name="锁" sheetId="2" r:id="rId2"/><sheet name="跨" sheetId="3" r:id="rId3"/></sheets></workbook>"#;
    let rels = r#"<Relationships xmlns="p"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="/xl/worksheets/sheet3.xml"/></Relationships>"#;
    let data = zipped(&[
        (WORKBOOK, workbook),
        (WORKBOOK_RELS, rels),
        ("xl/worksheets/sheet1.xml", chart),
        ("xl/worksheets/sheet2.xml", locked),
        ("xl/worksheets/sheet3.xml", spanning),
    ]);
    let b = Workbook::open(&data, None).unwrap();
    assert!(b.plan_cell("图", "A1", "9").is_ok());
    // 图不再挡增删行；这里挡住的是「跨」表的三维引用。
    assert!(b.plan_delete("图", 1).unwrap_err().contains("跨几张表"));
    assert!(b.plan_cell("锁", "A1", "9").unwrap_err().contains("保护"));
    assert!(
        b.plan_add("跨", 1, &[vec!["x".into()]])
            .unwrap_err()
            .contains("跨几张表")
    );
    assert!(b.sheets[1].protected && b.sheets[0].fixed.is_empty());
    // no calcPr yet: one is added after the sheets
    let out = apply(&data, &[b.plan_cell("图", "A1", "9").unwrap().op]).unwrap();
    assert!(
        part(&out, WORKBOOK)
            .unwrap()
            .unwrap()
            .contains(r#"</sheets><calcPr fullCalcOnLoad="1"/>"#)
    );
}

#[test]
fn references_move_the_way_excel_moves_them() {
    let ins = Shift::Insert { after: 5, count: 2 };
    let del = Shift::Delete(&[5]);
    let f = |s: &str, m| shift_formula(s, "S", "S", m).unwrap();
    assert_eq!(f("A5+A6+$B$7", ins), "A5+A8+$B$9");
    assert_eq!(f("SUM(A1:A10)", ins), "SUM(A1:A12)");
    assert_eq!(f("A5+A6", del), "#REF!+A5");
    assert_eq!(f("SUM(A5:A9)", del), "SUM(A5:A8)");
    assert_eq!(f("SUM(A1:A5)", del), "SUM(A1:A4)");
    assert_eq!(f("SUM(A5:A5)", del), "SUM(#REF!)");
    assert_eq!(f("SUM(6:9)+SUM(A:A)", ins), "SUM(8:11)+SUM(A:A)");
    assert_eq!(
        f(r#"IF(A9="A9",LOG10(A9),TAXES2024)"#, del),
        r#"IF(A8="A9",LOG10(A8),TAXES2024)"#
    );
    assert_eq!(
        shift_formula("别的!A9+A9", "S", "S", del).unwrap(),
        "别的!A9+A8"
    );
    assert_eq!(
        shift_formula("'S'!A9+A9", "别的", "S", del).unwrap(),
        "'S'!A8+A9"
    );
    assert_eq!(
        shift_formula("[1]S!A9+A9", "S", "S", del).unwrap(),
        "[1]S!A9+A8"
    );
    assert_eq!(
        translate("$A$1+A1+B$2+$C3+SUM(A1:A2)", 1, 2),
        "$A$1+B3+C$2+$C5+SUM(B3:B4)"
    );
    assert_eq!(
        moved_sqref("A1:B3 D9", Shift::Delete(&[5])).unwrap(),
        "A1:B3 D8"
    );
    assert_eq!(moved_sqref("A5", Shift::Delete(&[5])), None);
}

#[test]
fn other_sheets_rules_follow_a_move() {
    let rules = r#"<dataValidations count="1"><dataValidation type="list" sqref="D2:D10"><formula1>Lists!$A$1:$A$3</formula1></dataValidation></dataValidations>"#;
    let data = book_of(
        &[
            ("Data", &format!("{}{rules}", numbered(2))),
            ("Lists", &numbered(3)),
        ],
        &[],
        "",
    );
    let b = Workbook::open(&data, None).unwrap();
    let out = apply(
        &data,
        &[b.plan_add("Lists", 1, &[vec!["新".into()]]).unwrap().op],
    )
    .unwrap();
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
    assert!(
        xml.contains("<formula1>Lists!$A$1:$A$4</formula1>"),
        "{xml}"
    );
}

#[test]
fn charts_follow_rows_but_extended_rules_elsewhere_keep_them() {
    let chart = r#"<c:chartSpace xmlns:c="c"><c:chart><c:plotArea><c:barChart><c:ser><c:val><c:numRef><c:f>Lists!$A$1:$A$3</c:f></c:numRef></c:val></c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#;
    let pivot = r#"<pivotCacheDefinition xmlns="m"><cacheSource type="worksheet"><worksheetSource ref="A1:A3" sheet="Lists"/></cacheSource></pivotCacheDefinition>"#;
    let ext = r#"<extLst><ext uri="x"><x14:dataValidations xmlns:x14="x14" xmlns:xm="xm"><x14:dataValidation><x14:formula1><xm:f>Lists!$A$1:$A$3</xm:f></x14:formula1><xm:sqref>D2</xm:sqref></x14:dataValidation></x14:dataValidations></ext></extLst>"#;
    let add = |data: &[u8], sheet: &str| {
        Workbook::open(data, None)
            .unwrap()
            .plan_add(sheet, 1, &[vec!["新".into()]])
            .map(|_| ())
    };
    let data = book_of(
        &[("Data", &numbered(2)), ("Lists", &numbered(3))],
        &[("xl/charts/chart1.xml", chart)],
        "",
    );
    assert!(add(&data, "Lists").is_ok());
    assert!(add(&data, "Data").is_ok());
    let b = Workbook::open(&data, None).unwrap();
    let out = apply(
        &data,
        &[b.plan_add("Lists", 1, &[vec!["新".into()]]).unwrap().op],
    )
    .unwrap();
    let xml = part(&out, "xl/charts/chart1.xml").unwrap().unwrap();
    assert!(xml.contains("<c:f>Lists!$A$1:$A$4</c:f>"), "{xml}");
    let ops: Vec<Op> = (1..=3)
        .map(|r| b.plan_delete("Lists", r).unwrap().op)
        .collect();
    match apply(&data, &ops) {
        Err(Fail::Reject(r)) => assert!(r.contains("整段数据"), "{r}"),
        other => panic!("{other:?}"),
    }
    let data = book_of(
        &[("Data", &numbered(2)), ("Lists", &numbered(3))],
        &[("xl/pivotCache/pivotCacheDefinition1.xml", pivot)],
        "",
    );
    // 没有透视表用的缓存不挡（透视表跟着增删行列见 `tests/pivot_shift.rs`）
    assert!(add(&data, "Lists").is_ok());
    let data = book_of(
        &[
            ("Data", &format!("{}{ext}", numbered(2))),
            ("Lists", &numbered(3)),
        ],
        &[],
        "",
    );
    assert!(add(&data, "Lists").unwrap_err().contains("表「Data」"));
}

#[test]
fn new_rows_take_height_and_looks_but_stay_visible() {
    let sheet = r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row><row r="2" ht="30" customHeight="1" hidden="1" outlineLevel="1" collapsed="1"><c r="A2"><v>2</v></c></row></sheetData>"#;
    let data = book_of(&[("S", sheet)], &[], "");
    let b = Workbook::open(&data, None).unwrap();
    let out = apply(
        &data,
        &[b.plan_add("S", 2, &[vec!["3".into()]]).unwrap().op],
    )
    .unwrap();
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
    assert!(
        xml.contains(r#"<row r="3" ht="30" customHeight="1">"#),
        "{xml}"
    );
}

#[test]
fn whole_column_ranges_stop_at_the_last_row() {
    let ins = Shift::Insert { after: 5, count: 2 };
    let del = Shift::Delete(&[5]);
    let f = |s: &str, m| shift_formula(s, "S", "S", m);
    assert_eq!(f("SUM(A2:A1048576)", ins).unwrap(), "SUM(A2:A1048576)");
    assert_eq!(f("SUM(A9:A1048576)", ins).unwrap(), "SUM(A11:A1048576)");
    assert_eq!(f("SUM(9:1048576)", ins).unwrap(), "SUM(11:1048576)");
    assert_eq!(f("SUM(A2:A1048576)", del).unwrap(), "SUM(A2:A1048576)");
    assert!(f("SUM(A2:A1048575)", ins).is_err());
    let rules = r#"<dataValidations count="1"><dataValidation type="whole" sqref="B2:B1048576"><formula1>0</formula1></dataValidation></dataValidations>"#;
    let data = book_of(&[("S", &format!("{}{rules}", numbered(5)))], &[], "");
    let b = Workbook::open(&data, None).unwrap();
    let out = apply(
        &data,
        &[b.plan_add("S", 1, &[vec!["9".into()]]).unwrap().op],
    )
    .unwrap();
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
    assert!(xml.contains(r#"sqref="B3:B1048576""#), "{xml}");
}

#[test]
fn an_empty_row_can_go() {
    let sheet = r#"<sheetData><row r="1"><c r="A1"><f>A5</f></c></row><row r="2"><c r="A2"><v>2</v></c></row><row r="5"><c r="A5"><v>5</v></c></row></sheetData>"#;
    let data = book_of(&[("S", sheet)], &[], "");
    let b = Workbook::open(&data, None).unwrap();
    let out = apply(&data, &[b.plan_delete("S", 3).unwrap().op]).unwrap();
    assert_eq!(value(&sheet_of(&out, "S"), 4, 1), Data::Float(5.0));
    assert_eq!(formula_of_cell(&out, "S", "A1"), "A4");
}

#[test]
fn shared_formulas_elsewhere_expand_for_quoted_names() {
    let used = r#"<sheetData><row r="1"><c r="B1"><f t="shared" ref="B1:B10" si="0">'Bob''s'!A1</f></c></row><row r="10"><c r="B10"><f t="shared" si="0"/></c></row></sheetData>"#;
    let data = book_of(&[("Bob's", &numbered(12)), ("Use", used)], &[], "");
    let b = Workbook::open(&data, None).unwrap();
    let out = apply(
        &data,
        &[b.plan_add("Bob's", 5, &[vec!["9".into()]]).unwrap().op],
    )
    .unwrap();
    assert_eq!(formula_of_cell(&out, "Use", "B10"), "'Bob''s'!A11");
    assert_eq!(formula_of_cell(&out, "Use", "B1"), "'Bob''s'!A1");
}

#[test]
fn full_recalc_goes_after_empty_function_groups() {
    let data = book_of(&[("S", &numbered(2))], &[], "<functionGroups/>");
    let b = Workbook::open(&data, None).unwrap();
    let out = apply(&data, &[b.plan_cell("S", "A1", "9").unwrap().op]).unwrap();
    let wb = part(&out, WORKBOOK).unwrap().unwrap();
    assert!(
        wb.contains(r#"<functionGroups/><calcPr fullCalcOnLoad="1"/>"#),
        "{wb}"
    );
}

#[test]
fn a_total_on_another_sheet_grows_too() {
    let sum = r#"<sheetData><row r="1"><c r="A1"><f>SUM(Data!A2:A5)</f></c></row></sheetData>"#;
    let data = book_of(&[("Data", &numbered(5)), ("Sum", sum)], &[], "");
    let b = Workbook::open(&data, None).unwrap();
    let out = apply(
        &data,
        &[b.plan_add("Data", 5, &[vec!["9".into()]]).unwrap().op],
    )
    .unwrap();
    assert_eq!(formula_of_cell(&out, "Sum", "A1"), "SUM(Data!A2:A6)");
    let warned = b.ranges_ending_at(Axis::Row, "Data", 5, 1);
    assert!(
        warned.iter().any(|(s, c, ..)| s == "Sum" && c == "A1"),
        "{warned:?}"
    );
}

#[test]
fn a_new_row_formula_counts_rows_after_its_own_insert() {
    // 第 1 行后加 `=A5`：只做完这次插入时的第 5 行 = 原第 4 行；第 3 行后又加了一行，它最后在第 6 行
    let out = added_with(6, |b| {
        vec![
            b.plan_add("S", 3, &[vec!["x".into()]]).unwrap().op,
            b.plan_add("S", 1, &[vec!["=A5".into()]]).unwrap().op,
        ]
    });
    assert_eq!(formula_of_cell(&out, "S", "A2"), "A6");
    assert_eq!(value(&sheet_of(&out, "S"), 6, 1), Data::Float(4.0));
}

#[test]
fn a_new_row_can_point_at_itself_among_other_moves() {
    // 第 4 行后加一行：B 指它自己的 A（第 5 行），再加原第 8 行（这时是第 9 行）；
    // 同一批：删第 2 行（在它上面）、第 6 行后加一行、删第 7 行（都在它下面）
    let out = added_with(8, |b| {
        vec![
            b.plan_delete("S", 2).unwrap().op,
            b.plan_add("S", 4, &[vec!["7".into(), "=A5*2+A9".into()]])
                .unwrap()
                .op,
            b.plan_add("S", 6, &[vec!["x".into()]]).unwrap().op,
            b.plan_delete("S", 7).unwrap().op,
        ]
    });
    let r = sheet_of(&out, "S");
    assert_eq!(value(&r, 4, 1), Data::Float(7.0));
    assert_eq!(value(&r, 8, 1), Data::Float(8.0));
    assert_eq!(formula_of_cell(&out, "S", "B4"), "A4*2+A8");
}

#[test]
fn new_rows_of_one_insert_point_at_each_other() {
    let out = added_with(4, |b| {
        vec![
            b.plan_delete("S", 1).unwrap().op,
            b.plan_add("S", 2, &[vec!["1".into()], vec!["=A3+1".into()]])
                .unwrap()
                .op,
        ]
    });
    assert_eq!(value(&sheet_of(&out, "S"), 2, 1), Data::Float(1.0));
    assert_eq!(formula_of_cell(&out, "S", "A3"), "A2+1");
}

#[test]
fn a_new_row_pointing_at_a_deleted_row_gets_ref() {
    // 第 2 行后加 `=A5`（原第 4 行），同一批删了第 4 行
    let out = added_with(6, |b| {
        vec![
            b.plan_add("S", 2, &[vec!["=A5+A6".into()]]).unwrap().op,
            b.plan_delete("S", 4).unwrap().op,
        ]
    });
    assert_eq!(formula_of_cell(&out, "S", "A3"), "#REF!+A5");
}

#[test]
fn inserts_and_deletes_do_not_depend_on_order() {
    // 插在被删的两行中间：新行留在范围里，原来两行删掉后剩它
    assert_eq!(total_after("SUM(A2:A3)", &[2], &[2, 3]), "SUM(A2:A2)");
    // 插在被删行正后面
    assert_eq!(total_after("SUM(A2:A12)", &[3], &[3]), "SUM(A2:A12)");
    // 插在被删的一段前一行之后、删的行挨着
    assert_eq!(total_after("SUM(A2:A12)", &[4], &[4, 5]), "SUM(A2:A11)");
    // 插在两条被删行中间、一次两处插入
    assert_eq!(
        total_after("SUM(A2:A12)", &[6, 9], &[6, 7, 10]),
        "SUM(A2:A11)"
    );
    // 加在范围最后一行后面（合计扩进来），同时删掉最后一行
    assert_eq!(total_after("SUM(A2:A12)", &[12], &[12]), "SUM(A2:A12)");
    // 插在范围上面、删范围里第一行
    assert_eq!(total_after("SUM(A3:A5)", &[1], &[3]), "SUM(A4:A5)");
}

#[test]
fn many_deleted_rows_move_once() {
    let rows: String = (1..=60)
        .map(|r| {
            format!(r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c><c r="B{r}"><f>A{r}*2</f></c></row>"#)
        })
        .collect();
    let sheet = format!(
        r#"<sheetData>{rows}<row r="61"><c r="A61"><f>SUM(A1:A60)</f></c></row></sheetData><conditionalFormatting sqref="C20:C30"><cfRule type="expression" priority="1"><formula>A20&gt;0</formula></cfRule></conditionalFormatting>"#
    );
    let data = book_of(
        &[
            ("S", &sheet),
            (
                "T",
                r#"<sheetData><row r="1"><c r="A1"><f>S!A40+SUM(S!A2:A9)</f></c></row></sheetData>"#,
            ),
        ],
        &[],
        "",
    );
    let gone: Vec<u32> = (2..=40).step_by(2).collect();
    let b = Workbook::open(&data, None).unwrap();
    let ops: Vec<Op> = gone
        .iter()
        .map(|&r| b.plan_delete("S", r).unwrap().op)
        .collect();
    let at_once = apply(&data, &ops).unwrap();
    let mut one_by_one = data.clone();
    for &r in gone.iter().rev() {
        let b = Workbook::open(&one_by_one, None).unwrap();
        one_by_one = apply(&one_by_one, &[b.plan_delete("S", r).unwrap().op]).unwrap();
    }
    for sheet in ["xl/worksheets/sheet1.xml", "xl/worksheets/sheet2.xml"] {
        assert_eq!(
            part(&at_once, sheet).unwrap(),
            part(&one_by_one, sheet).unwrap()
        );
    }
    // 一批删光一段条件格式：照 Excel 去掉这一条
    let small = book_of(
        &[(
            "S",
            &format!(
                "{}{}",
                numbered(6),
                r#"<conditionalFormatting sqref="C3:C4"><cfRule type="expression" priority="1"><formula>A3&gt;0</formula></cfRule></conditionalFormatting>"#
            ),
        )],
        &[],
        "",
    );
    let b = Workbook::open(&small, None).unwrap();
    let ops: Vec<Op> = [3, 4]
        .iter()
        .map(|&r| b.plan_delete("S", r).unwrap().op)
        .collect();
    let out = apply(&small, &ops).unwrap();
    let xml = part(&out, "xl/worksheets/sheet1.xml").unwrap().unwrap();
    assert!(!xml.contains("conditionalFormatting"), "{xml}");
}
