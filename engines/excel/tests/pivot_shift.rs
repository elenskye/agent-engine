//! 有透视表的表、透视表的数据源增删行列（`docs/decisions.md`「表格对象和透视表」）：位置跟着挪、数据源照合计的规矩挪扩缩、
//! 变了的缓存打开时刷新；压到透视表、删到表头、删光数据、删掉用着的字段、加了没字段名的列、连着切片器的拒绝；
//! 独立核对能发现挪错的。
#![cfg(feature = "samples")]

mod common;
use common::zip::part_text as part;
use engine_excel::edit::{
    AddCols, AddRows, Change, DeleteCols, DeleteRows, Edit, EditResult, edit,
};
use engine_excel::{Open, samples, verify};
use std::io::Read as _;

const CACHE1: &str = "xl/pivotCache/pivotCacheDefinition1.xml";
const CACHE2: &str = "xl/pivotCache/pivotCacheDefinition2.xml";
const PIVOT1: &str = "xl/pivotTables/pivotTable1.xml";
const PIVOT2: &str = "xl/pivotTables/pivotTable2.xml";

fn run(bytes: &[u8], request: &Edit) -> EditResult {
    edit(bytes, &Open::new("账.xlsx"), request).unwrap()
}

fn written(bytes: &[u8], request: &Edit) -> (Vec<u8>, String) {
    let mut out = run(bytes, request);
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    (out.bytes.take().unwrap(), out.warnings.join("\n"))
}

fn refused(bytes: &[u8], request: &Edit) -> String {
    let out = run(bytes, request);
    assert!(out.bytes.is_none());
    out.rejected.join("\n")
}

/// 换掉 `name` 部件里的一段；`name` 不在包里时加进去（`from` 写空）。
fn swapped(bytes: &[u8], name: &str, from: &str, to: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut seen = false;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let file = f.name().unwrap().to_string();
        let mut text = vec![];
        f.read_to_end(&mut text).unwrap();
        if file == name {
            seen = true;
            let t = String::from_utf8(text).unwrap();
            assert!(t.contains(from), "{name} 里没有 {from}：{t}");
            text = t.replacen(from, to, 1).into_bytes();
        }
        w.start_file(file, zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut w, &text).unwrap();
    }
    if !seen {
        w.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut w, to.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
}

fn add_rows(sheet: &str, after: u32, rows: &[&[&str]]) -> Edit {
    Edit {
        add_rows: vec![AddRows {
            sheet: sheet.into(),
            after,
            rows: rows
                .iter()
                .map(|r| r.iter().map(|v| v.to_string()).collect())
                .collect(),
        }],
        ..Edit::default()
    }
}

fn delete_rows(sheet: &str, rows: &[u32]) -> Edit {
    Edit {
        delete_rows: vec![DeleteRows {
            sheet: sheet.into(),
            rows: rows.to_vec(),
        }],
        ..Edit::default()
    }
}

fn add_col(sheet: &str, after: &str, values: &[&str]) -> Edit {
    Edit {
        add_cols: vec![AddCols {
            sheet: sheet.into(),
            after: after.into(),
            cols: vec![values.iter().map(|v| v.to_string()).collect()],
            from_row: 1,
        }],
        ..Edit::default()
    }
}

fn delete_col(sheet: &str, col: &str) -> Edit {
    Edit {
        delete_cols: vec![DeleteCols {
            sheet: sheet.into(),
            cols: vec![col.into()],
        }],
        ..Edit::default()
    }
}

#[test]
fn a_row_after_the_source_grows_both_caches() {
    let source = samples::ledger_xlsx();
    let (out, warnings) = written(
        &source,
        &add_rows("流水", 13, &[&["2026-05-02", "华南", "梨", "4", "100"]]),
    );
    // 表加范围：ref 扩进第 14 行；名称：名称自己扩，缓存只设刷新
    let c1 = part(&out, CACHE1);
    assert!(
        c1.contains("ref=\"A1:E14\"") && c1.contains("refreshOnLoad=\"1\""),
        "{c1}"
    );
    let c2 = part(&out, CACHE2);
    assert!(
        c2.contains("name=\"流水区\"") && c2.contains("refreshOnLoad=\"1\""),
        "{c2}"
    );
    assert!(part(&out, "xl/workbook.xml").contains("流水!$A$1:$E$14"));
    // 透视表本身不动，缓存里存的旧数据不动
    assert_eq!(part(&out, PIVOT1), part(&source, PIVOT1));
    assert_eq!(
        part(&out, "xl/pivotCache/pivotCacheRecords1.xml"),
        part(&source, "xl/pivotCache/pivotCacheRecords1.xml")
    );
    assert!(
        warnings
            .contains("透视表「按地区」的数据源扩进了第 14 行（流水!A1:E14），Excel 打开时刷新"),
        "{warnings}"
    );
    assert!(
        warnings.contains("透视表「按产品」的数据源「流水区」变了，Excel 打开时刷新"),
        "{warnings}"
    );
    // 上面加行：范围整个往下挪
    let (out, warnings) = written(&source, &add_rows("流水", 0, &[&["说明"]]));
    assert!(part(&out, CACHE1).contains("ref=\"A2:E14\""));
    assert!(
        warnings.contains("透视表「按地区」的数据源变成 流水!A2:E14"),
        "{warnings}"
    );
    // 不碰数据源、透视表的改动：部件逐字节不动
    let (out, warnings) = written(
        &source,
        &Edit {
            changes: vec![Change {
                sheet: "流水".into(),
                cell: "E2".into(),
                value: "999".into(),
            }],
            ..Edit::default()
        },
    );
    for name in [CACHE1, CACHE2, PIVOT1, PIVOT2] {
        assert_eq!(part(&out, name), part(&source, name), "{name}");
    }
    assert!(!warnings.contains("透视表"), "{warnings}");
}

#[test]
fn rows_and_columns_above_and_left_move_the_pivots() {
    let source = samples::ledger_xlsx();
    let mut request = add_rows("透视", 1, &[&["说明"]]);
    request.check_only = true;
    let out = run(&source, &request);
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    let warnings = out.warnings.join("\n");
    assert!(
        warnings.contains("透视表「按地区」A3:B7 → A4:B8"),
        "{warnings}"
    );
    assert!(
        warnings.contains("透视表「按产品」D3:E7 → D4:E8"),
        "{warnings}"
    );
    let (out, _) = written(&source, &add_rows("透视", 1, &[&["说明"]]));
    assert!(part(&out, PIVOT1).contains("ref=\"A4:B8\""));
    assert_eq!(part(&out, CACHE1), part(&source, CACHE1));
    // 两个透视表中间加列：左边的不动，右边的往右挪
    let (out, warnings) = written(&source, &add_col("透视", "C", &["x"]));
    assert_eq!(part(&out, PIVOT1), part(&source, PIVOT1));
    assert!(part(&out, PIVOT2).contains("ref=\"E3:F7\""));
    assert!(
        warnings.contains("透视表「按产品」D3:E7 → E3:F7"),
        "{warnings}"
    );
    // 下面删行不管
    let (out, _) = written(&source, &delete_rows("透视", &[9]));
    assert_eq!(part(&out, PIVOT1), part(&source, PIVOT1));
}

#[test]
fn refusals() {
    let source = samples::ledger_xlsx();
    let why = refused(&source, &delete_rows("透视", &[5]));
    assert!(
        why.contains("压到透视表「按地区」（「透视」A3:B7）"),
        "{why}"
    );
    let why = refused(&source, &add_rows("透视", 4, &[&["x"]]));
    assert!(why.contains("压到透视表「按地区」"), "{why}");
    let why = refused(&source, &add_col("透视", "A", &["x"]));
    assert!(why.contains("压到透视表「按地区」"), "{why}");
    let why = refused(&source, &delete_rows("流水", &[1]));
    assert!(
        why.contains("透视表「按地区」数据源（流水!A1:E13）的表头行"),
        "{why}"
    );
    let why = refused(&source, &delete_col("流水", "E"));
    assert!(
        why.contains("删掉的 E 列是透视表「按地区」用着字段「金额」"),
        "{why}"
    );
    let why = refused(&source, &delete_col("流水", "C"));
    assert!(why.contains("透视表「按产品」用着字段「产品」"), "{why}");
    let why = refused(&source, &delete_rows("流水", &(2..=13).collect::<Vec<_>>()));
    assert!(why.contains("只剩表头"), "{why}");
    let why = refused(&source, &add_col("流水", "E", &["", "1"]));
    assert!(why.contains("表头（第 1 行）要写字段名"), "{why}");
}

#[test]
fn unused_columns_can_go_and_named_columns_come_in() {
    let source = samples::ledger_xlsx();
    // 数量（D 列）两个透视表都没用：删得了，两份缓存都刷新
    let (out, warnings) = written(&source, &delete_col("流水", "D"));
    assert!(part(&out, CACHE1).contains("ref=\"A1:D13\""));
    assert!(part(&out, CACHE2).contains("refreshOnLoad=\"1\""));
    assert!(part(&out, "xl/workbook.xml").contains("流水!$A$1:$D$13"));
    assert!(
        warnings.contains("透视表「按地区」的数据源变成 流水!A1:D13"),
        "{warnings}"
    );
    // 紧贴最后一列后面加、写了字段名的列扩进数据源
    let (out, warnings) = written(&source, &add_col("流水", "E", &["备注", "a"]));
    assert!(part(&out, CACHE1).contains("ref=\"A1:F13\""));
    assert!(warnings.contains("扩进了 F 列"), "{warnings}");
}

#[test]
fn pivots_linked_to_slicers_still_keep_rows_fixed() {
    let source = swapped(
        &samples::ledger_xlsx(),
        "xl/slicerCaches/slicerCache1.xml",
        "",
        r#"<slicerCacheDefinition xmlns="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main" name="切片器_地区" sourceName="地区"><pivotTables><pivotTable tabId="4" name="按地区"/></pivotTables></slicerCacheDefinition>"#,
    );
    let why = refused(&source, &add_rows("流水", 13, &[&["x"]]));
    assert!(why.contains("透视表「按地区」连着切片器"), "{why}");
    let why = refused(&source, &add_rows("透视", 0, &[&["x"]]));
    assert!(why.contains("透视表「按地区」连着切片器"), "{why}");
}

#[test]
fn renaming_an_unused_table_column_refreshes_its_pivots() {
    let source = samples::pivot_xlsx();
    let (out, warnings) = written(
        &source,
        &Edit {
            changes: vec![Change {
                sheet: "数据".into(),
                cell: "B1".into(),
                value: "品类".into(),
            }],
            ..Edit::default()
        },
    );
    let cache = part(&out, "xl/pivotCache/pivotCacheDefinition1.xml");
    assert!(cache.contains("refreshOnLoad=\"1\""), "{cache}");
    assert!(
        warnings.contains("以表格对象「销售」为数据源的透视表改了列名"),
        "{warnings}"
    );
}

#[test]
fn the_check_catches_wrongly_moved_pivots() {
    let source = samples::ledger_xlsx();
    let open = Open::new("账.xlsx");
    let grow = add_rows("流水", 13, &[&["2026-05-02", "华南", "梨", "4", "100"]]);
    let (good, _) = written(&source, &grow);
    verify::compare(&source, &good, &grow, &open).unwrap();
    for (name, from, to) in [
        (CACHE1, "ref=\"A1:E14\"", "ref=\"A1:E13\""),
        (CACHE1, "refreshOnLoad=\"1\"", "refreshOnLoad=\"0\""),
        (CACHE2, "refreshOnLoad=\"1\"", "refreshOnLoad=\"0\""),
        (CACHE1, "recordCount=\"12\"", "recordCount=\"13\""),
    ] {
        let bad = swapped(&good, name, from, to);
        assert!(
            verify::compare(&source, &bad, &grow, &open).is_err(),
            "{name} {from} → {to}"
        );
    }
    let up = add_rows("透视", 1, &[&["说明"]]);
    let (good, _) = written(&source, &up);
    verify::compare(&source, &good, &up, &open).unwrap();
    for (name, from, to) in [
        (PIVOT1, "ref=\"A4:B8\"", "ref=\"A3:B7\""),
        (PIVOT2, "ref=\"D4:E8\"", "ref=\"D4:E9\""),
        (PIVOT1, "name=\"按地区\"", "name=\"按地区2\""),
    ] {
        let bad = swapped(&good, name, from, to);
        assert!(
            verify::compare(&source, &bad, &up, &open).is_err(),
            "{name} {from} → {to}"
        );
    }
    // 没变的缓存改了也查得出
    let bad = swapped(&good, CACHE1, "refreshedBy", "refreshedby");
    assert!(verify::compare(&source, &bad, &up, &open).is_err());
}

/// 审核第 2、3 条：名称指着整列、OFFSET，缓存的 ref 写成整列：认不出范围，那张表照旧不许增删行列；
/// 别的表照常，核对不因认不出的 ref 报错。
#[test]
fn sources_the_engine_cannot_read_keep_their_sheet_fixed() {
    let ledger = samples::ledger_xlsx();
    for formula in ["流水!$A:$E", "OFFSET(流水!$A$1,0,0,13,5)"] {
        let source = swapped(&ledger, "xl/workbook.xml", "流水!$A$1:$E$13", formula);
        // D 列两个透视表都没用：原来放行，现在挡
        let why = refused(&source, &delete_col("流水", "D"));
        assert!(
            why.contains("透视表「按产品」的数据源（「流水区」）认不出是哪一块"),
            "{formula}：{why}"
        );
        let why = refused(&source, &add_rows("流水", 13, &[&["x"]]));
        assert!(why.contains("认不出是哪一块"), "{formula}：{why}");
        let (out, _) = written(&source, &delete_rows("透视", &[9]));
        assert_eq!(part(&out, CACHE2), part(&source, CACHE2));
    }
    let source = swapped(&ledger, CACHE1, "ref=\"A1:E13\"", "ref=\"A:E\"");
    let why = refused(&source, &add_rows("流水", 13, &[&["x"]]));
    assert!(
        why.contains("透视表「按地区」的数据源（流水!A:E）认不出是哪一块"),
        "{why}"
    );
    // 别的表增删：写得出、核对得过，认不出的缓存一字不动
    let (out, _) = written(&source, &add_rows("透视", 1, &[&["说明"]]));
    assert_eq!(part(&out, CACHE1), part(&source, CACHE1));
    // 核对：写入器要是放过了，核对也挡
    let open = Open::new("账.xlsx");
    let drop_d = delete_col("流水", "D");
    let (good, _) = written(&ledger, &drop_d);
    let wide = swapped(&ledger, "xl/workbook.xml", "流水!$A$1:$E$13", "流水!$A:$E");
    let bad = swapped(&good, "xl/workbook.xml", "流水!$A$1:$D$13", "流水!$A:$D");
    assert!(verify::compare(&wide, &bad, &drop_d, &open).is_err());
}

/// 认不出范围的名称作数据源：改掉的格子原来写着透视表用着的字段名时提醒；别的格子、没用着的字段不提。
#[test]
fn changing_a_likely_header_of_an_unreadable_source_warns() {
    let ledger = samples::ledger_xlsx();
    let source = swapped(
        &ledger,
        "xl/workbook.xml",
        "流水!$A$1:$E$13",
        "OFFSET(流水!$A$1,0,0,13,5)",
    );
    let set = |cell: &str, value: &str| Edit {
        changes: vec![Change {
            sheet: "流水".into(),
            cell: cell.into(),
            value: value.into(),
        }],
        ..Edit::default()
    };
    let note = "是透视表「按产品」用着的字段名";
    let head = |name: &str| {
        let book = engine_excel::Book::open(&source, &Open::new("账.xlsx")).unwrap();
        let sheet = book.sheet("流水").unwrap();
        let c = sheet
            .row(1)
            .unwrap()
            .cells
            .iter()
            .find(|c| c.display() == name);
        format!("{}1", (b'A' + c.unwrap().col as u8 - 1) as char)
    };
    let (_, warnings) = written(&source, &set(&head("产品"), "品类"));
    assert!(
        warnings.contains(note) && warnings.contains("「流水区」"),
        "{warnings}"
    );
    // 只差大小写、空格的不算改；数据格不提
    let (_, warnings) = written(&source, &set(&head("产品"), "产品"));
    assert!(!warnings.contains(note), "{warnings}");
    let (_, warnings) = written(&source, &set("E3", "5"));
    assert!(!warnings.contains(note), "{warnings}");
}

/// 审核第 4 条：缓存等刷新时（加过列还没在 Excel 里刷新）字段和列对不上，删数据源里的列一律挡；
/// 核对也查用着的字段的表头还在不在。
#[test]
fn stale_caches_refuse_column_deletes() {
    let ledger = samples::ledger_xlsx();
    let (mid, _) = written(&ledger, &add_col("流水", "B", &["备注", "a"]));
    // 金额挪到了 F：原来按位置找不到字段，放行
    let why = refused(&mid, &delete_col("流水", "F"));
    assert!(why.contains("的列对不上（加过列还没刷新）"), "{why}");
    let why = refused(&mid, &delete_col("流水", "C"));
    assert!(why.contains("的列对不上"), "{why}");
    // 数据源外的列照删
    let (_, _) = written(&mid, &delete_col("流水", "H"));
    // 核对：两张透视表都不用金额时写得出；把「用着」放回去，核对挡
    let open = Open::new("账.xlsx");
    let from = "<pivotField dataField=\"1\" showAll=\"0\"/></pivotFields>";
    let to = "<pivotField showAll=\"0\"/></pivotFields>";
    let unused = swapped(&swapped(&ledger, PIVOT1, from, to), PIVOT2, from, to);
    let drop_e = delete_col("流水", "E");
    let (out, _) = written(&unused, &drop_e);
    let bad = swapped(&swapped(&out, PIVOT1, to, from), PIVOT2, to, from);
    assert!(verify::compare(&ledger, &bad, &drop_e, &open).is_err());
}

/// 审核第 5 条：连着切片器的透视表，数据源是表格对象时，表格对象那张表也不许增删行列；核对也挡。
#[test]
fn linked_pivots_on_table_sources_keep_the_table_sheet_fixed() {
    let slicer = r#"<slicerCacheDefinition xmlns="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main" name="切片器_地区" sourceName="地区"><pivotTables><pivotTable tabId="2" name="数据透视表1"/></pivotTables></slicerCacheDefinition>"#;
    let plain = samples::pivot_xlsx();
    let source = swapped(&plain, "xl/slicerCaches/slicerCache1.xml", "", slicer);
    let below = add_rows("数据", 6, &[&["x"]]);
    let why = refused(&source, &below);
    assert!(why.contains("透视表「数据透视表1」连着切片器"), "{why}");
    // 核对：没有切片器时写得出；加上切片器再核对，挡
    let open = Open::new("账.xlsx");
    let (good, _) = written(&plain, &below);
    let bad = swapped(&good, "xl/slicerCaches/slicerCache1.xml", "", slicer);
    verify::compare(&plain, &good, &below, &open).unwrap();
    assert!(verify::compare(&source, &bad, &below, &open).is_err());
}

/// 审核第 6 条：表格对象作数据源时，用着的分组字段的底也算用着：改它的列名、删它那列都挡。
#[test]
fn group_bases_count_as_used_for_table_sources() {
    let grouped = swapped(
        &swapped(
            &samples::pivot_xlsx(),
            "xl/pivotCache/pivotCacheDefinition1.xml",
            "</cacheFields>",
            "<cacheField name=\"产品2\" numFmtId=\"0\" databaseField=\"0\"><fieldGroup base=\"1\"/></cacheField></cacheFields>",
        ),
        "xl/pivotTables/pivotTable1.xml",
        "</pivotFields>",
        "<pivotField axis=\"axisRow\" showAll=\"0\"/></pivotFields>",
    );
    let rename = Edit {
        changes: vec![Change {
            sheet: "数据".into(),
            cell: "B1".into(),
            value: "品类".into(),
        }],
        ..Edit::default()
    };
    let why = refused(&grouped, &rename);
    assert!(why.contains("透视表「数据透视表1」用着这个字段"), "{why}");
    let why = refused(&grouped, &delete_col("数据", "B"));
    assert!(why.contains("是透视表「数据透视表1」用着的字段"), "{why}");
}

/// 审核第 7 条：数据源是表加范围或名称时，改用着的字段的表头挡；改没用着的，缓存打开时刷新。核对两样都查。
#[test]
fn headers_of_used_fields_stay() {
    let ledger = samples::ledger_xlsx();
    let open = Open::new("账.xlsx");
    let head = |cell: &str, value: &str| Edit {
        changes: vec![Change {
            sheet: "流水".into(),
            cell: cell.into(),
            value: value.into(),
        }],
        ..Edit::default()
    };
    let why = refused(&ledger, &head("B1", "区域"));
    assert!(
        why.contains("透视表「按地区」用着的字段「地区」在数据源的表头里没了"),
        "{why}"
    );
    let why = refused(&ledger, &head("C1", "品名"));
    assert!(why.contains("透视表「按产品」用着的字段「产品」"), "{why}");
    // 数量没人用：改得了，两份缓存都刷新
    let rename = head("D1", "件数");
    let (out, warnings) = written(&ledger, &rename);
    for name in [CACHE1, CACHE2] {
        assert!(part(&out, name).contains("refreshOnLoad=\"1\""), "{name}");
    }
    assert!(
        warnings.contains("透视表「按地区」数据源的表头改了，Excel 打开时刷新"),
        "{warnings}"
    );
    // 核对：没设刷新的查得出
    let bad = swapped(&out, CACHE1, "refreshOnLoad=\"1\"", "refreshOnLoad=\"0\"");
    assert!(verify::compare(&ledger, &bad, &rename, &open).is_err());
    // 核对：按地区不用地区时写得出；把「用着」放回去，核对挡
    let from = "<pivotField axis=\"axisRow\" showAll=\"0\"><items";
    let to = "<pivotField showAll=\"0\"><items";
    let unused = swapped(&ledger, PIVOT1, from, to);
    let change = head("B1", "区域");
    let (out, _) = written(&unused, &change);
    let bad = swapped(&out, PIVOT1, to, from);
    assert!(verify::compare(&ledger, &bad, &change, &open).is_err());
}
