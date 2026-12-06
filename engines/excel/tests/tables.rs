//! 表格对象和透视表：概况列出、`excel_read` 按名字读、有表格对象的表增删行（范围跟着、新行扩进表格、计算列填上）、
//! 拒绝的（表头行、汇总行、删光数据行、表格的列中间增删列、透视表）、独立核对能发现表格范围不对。
#![cfg(feature = "samples")]

use engine_excel::edit::{AddCols, AddRows, Change, DeleteCols, DeleteRows, Edit, edit};
use engine_excel::{Area, Book, Error, Open, Read, samples, verify};
use std::io::Read as _;

fn open(bytes: &[u8]) -> Book {
    Book::open(bytes, &Open::new("表.xlsx")).unwrap()
}

fn rows(sheet: &str, after: u32, values: &[&[&str]]) -> AddRows {
    AddRows {
        sheet: sheet.into(),
        after,
        rows: values
            .iter()
            .map(|r| r.iter().map(|v| v.to_string()).collect())
            .collect(),
    }
}

fn delete(sheet: &str, rows: &[u32]) -> DeleteRows {
    DeleteRows {
        sheet: sheet.into(),
        rows: rows.to_vec(),
    }
}

fn run(bytes: &[u8], request: Edit) -> engine_excel::edit::EditResult {
    edit(bytes, &Open::new("表.xlsx"), &request).unwrap()
}

fn written(bytes: &[u8], request: Edit) -> Vec<u8> {
    let out = run(bytes, request);
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    out.bytes.unwrap()
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut out).unwrap();
    out
}

fn area_of(bytes: &[u8], table: &str) -> String {
    open(bytes)
        .tables()
        .into_iter()
        .find(|t| t.name == table)
        .unwrap()
        .area
        .to_string()
}

fn formula(bytes: &[u8], sheet: &str, col: u32, row: u32) -> Option<String> {
    open(bytes)
        .sheet(sheet)
        .unwrap()
        .cell(col, row)
        .and_then(|c| c.formula.clone())
}

#[test]
fn outline_lists_tables_and_pivots() {
    let book = open(&samples::tables_xlsx());
    let outline = book.outline().unwrap();
    let text = outline.text();
    assert!(
        text.contains("表格对象「明细」A1:D5（表头第 1 行、汇总行第 5 行；列 A 品名 · B 单价 · C 数量 · D 小计；计算列 小计），能加行删行，不能在它的列中间增删列"),
        "{text}"
    );
    assert!(text.contains("表格对象「清单表」A1:B4（表头第 1 行；列 A 事项 · B 天数）"));
    // 表格对象不再让表只能改格子。
    assert!(!text.contains("只能改格子"), "{text}");
    let t = &outline.sheets[0].tables[0];
    assert_eq!(
        (t.header_at(), t.totals_at(), t.area),
        (Some(1), Some(5), Area::parse("A1:D5").unwrap())
    );
    let json = serde_json::to_value(&outline).unwrap();
    assert_eq!(json["sheets"][1]["tables"][0]["name"], "清单表");

    let pivot = open(&samples::pivot_xlsx()).outline().unwrap();
    let text = pivot.text();
    assert!(
        text.contains("透视表「数据透视表1」A3:B6（数据源 「销售」；格子是上次刷新时存的值；这张表和数据源那张表都不能增删行列）"),
        "{text}"
    );
    assert_eq!(
        pivot.sheets[1].pivots[0].source.name.as_deref(),
        Some("销售")
    );
}

#[test]
fn read_by_table_name() {
    let book = open(&samples::tables_xlsx());
    let read = |q: Read| book.read(&q);
    // 不写表名，名字不分大小写；只读表格的范围和它的列。
    let all = read(Read {
        table: Some("清单表".into()),
        ..Read::default()
    })
    .unwrap();
    assert_eq!((all.sheet.as_str(), all.from, all.to), ("清单", 1, Some(4)));
    assert_eq!(all.table.as_deref(), Some("清单表"));
    assert!(
        all.text
            .starts_with("表「清单」上的表格对象「清单表」A1:B4"),
        "{}",
        all.text
    );
    let detail = read(Read {
        table: Some("明细".into()),
        ..Read::default()
    })
    .unwrap();
    assert_eq!(detail.columns, [1, 2, 3, 4]);
    assert!(detail.text.contains("2：A=苹果 | B=3 | C=4 | D==明细[[#This Row],[单价]]*明细[[#This Row],[数量]]（结果 12）"), "{}", detail.text);
    // G 列（表格外面的合计）不在里面。
    assert!(!detail.text.contains("G="), "{}", detail.text);
    // 列名、条件用表格的列名；rows 限在表格里。
    let some = read(Read {
        table: Some("明细".into()),
        columns: Some("品名,小计".into()),
        filter: vec![engine_excel::Cond {
            column: Some("数量".into()),
            op: engine_excel::Op::Gt,
            value: "3".into(),
        }],
        ..Read::default()
    })
    .unwrap();
    assert_eq!(some.columns, [1, 4]);
    assert_eq!(some.rows.iter().map(|r| r.row).collect::<Vec<_>>(), [2, 3]);
    let tail = read(Read {
        table: Some("明细".into()),
        rows: Some("4-100".into()),
        ..Read::default()
    })
    .unwrap();
    assert_eq!((tail.from, tail.to), (4, Some(5)));
    let outside = read(Read {
        table: Some("明细".into()),
        rows: Some("8-9".into()),
        ..Read::default()
    });
    assert_eq!(outside.unwrap_err().kind(), "bad_address");
    let missing = read(Read {
        table: Some("没有".into()),
        ..Read::default()
    })
    .unwrap_err();
    assert_eq!(missing.kind(), "no_table");
    assert_eq!(
        missing.to_string(),
        "没有叫「没有」的表格对象或透视表（有：明细（表「明细」）、清单表（表「清单」））"
    );

    // 透视表：读它占的那块格子，写明是上次刷新时存的值。
    let pivot = open(&samples::pivot_xlsx());
    let p = pivot
        .read(&Read {
            table: Some("数据透视表1".into()),
            ..Read::default()
        })
        .unwrap();
    assert!(
        p.text.contains("上次刷新时存在格子里的值，引擎不重算"),
        "{}",
        p.text
    );
    assert!(p.text.contains("4：A=华东 | B=300"), "{}", p.text);
    assert_eq!((p.header_row, p.from, p.to), (Some(3), 3, Some(6)));
    assert!(matches!(
        open(&samples::budget_xlsx()).read(&Read {
            table: Some("表1".into()),
            ..Read::default()
        }),
        Err(Error::NoTable { have, .. }) if have.is_empty()
    ));
}

#[test]
fn rows_added_in_the_middle_join_the_table() {
    let source = samples::tables_xlsx();
    let out = run(
        &source,
        Edit {
            add_rows: vec![rows("明细", 3, &[&["李", "5", "2"]])],
            ..Edit::default()
        },
    );
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    assert!(
        out.warnings
            .iter()
            .any(|w| w == "第 3 行后加的行在表格对象「明细」（A1:D5）里，表格范围扩进新行"),
        "{:?}",
        out.warnings
    );
    assert!(out.warnings.iter().any(|w| w.starts_with(
        "新行的 D 列（小计）没给值，照表格对象「明细」的计算列填了公式"
    )));
    let bytes = out.bytes.unwrap();
    assert_eq!(area_of(&bytes, "明细"), "A1:D6");
    let xml = part(&bytes, "xl/tables/table1.xml");
    assert!(xml.contains("<autoFilter ref=\"A1:D5\"/>"), "{xml}");
    // 新行的计算列照公式填上；汇总行、表格外面的合计、别的表照常。
    assert_eq!(
        formula(&bytes, "明细", 4, 4).as_deref(),
        Some("明细[[#This Row],[单价]]*明细[[#This Row],[数量]]")
    );
    assert_eq!(
        formula(&bytes, "明细", 4, 6).as_deref(),
        Some("SUBTOTAL(109,明细[小计])")
    );
    assert_eq!(formula(&bytes, "明细", 7, 1).as_deref(), Some("SUM(D2:D5)"));
    assert_eq!(formula(&bytes, "汇总", 2, 2).as_deref(), Some("明细!D6"));
    assert_eq!(
        formula(&bytes, "汇总", 2, 1).as_deref(),
        Some("SUM(明细[小计])")
    );
    // 别的表格对象一个字节不动。
    assert_eq!(
        part(&bytes, "xl/tables/table2.xml"),
        part(&source, "xl/tables/table2.xml")
    );
    // 给了值的计算列用模型的。
    let given = written(
        &source,
        Edit {
            add_rows: vec![rows("明细", 1, &[&["李", "5", "2", "99"]])],
            ..Edit::default()
        },
    );
    assert_eq!(formula(&given, "明细", 4, 2), None);
    assert_eq!(area_of(&given, "明细"), "A1:D6");
}

#[test]
fn rows_right_under_the_data_and_deletes() {
    let source = samples::tables_xlsx();
    // 有汇总行：最后一行数据下面（汇总行上面）加的进表格，合计扩进来。
    let under = written(
        &source,
        Edit {
            add_rows: vec![rows("明细", 4, &[&["李", "5", "2"], &["杏", "1", "1"]])],
            ..Edit::default()
        },
    );
    assert_eq!(area_of(&under, "明细"), "A1:D7");
    assert_eq!(formula(&under, "明细", 7, 1).as_deref(), Some("SUM(D2:D6)"));
    // 汇总行下面加的不进。
    let below = written(
        &source,
        Edit {
            add_rows: vec![rows("明细", 5, &[&["表外"]])],
            ..Edit::default()
        },
    );
    assert_eq!(area_of(&below, "明细"), "A1:D5");
    // 没有汇总行：紧挨着最后一行下面加的扩进来；隔一行的不进。
    let list = written(
        &source,
        Edit {
            add_rows: vec![rows("清单", 4, &[&["打扫", "1"]])],
            ..Edit::default()
        },
    );
    assert_eq!(area_of(&list, "清单表"), "A1:B5");
    assert!(part(&list, "xl/tables/table2.xml").contains("<autoFilter ref=\"A1:B5\"/>"));
    let apart = written(
        &source,
        Edit {
            add_rows: vec![rows("清单", 5, &[&["表外", "1"]])],
            ..Edit::default()
        },
    );
    assert_eq!(area_of(&apart, "清单表"), "A1:B4");
    // 删行缩小，表格上面加行整个往下挪；一批里加删一起。
    let fewer = written(
        &source,
        Edit {
            delete_rows: vec![delete("明细", &[3])],
            ..Edit::default()
        },
    );
    assert_eq!(area_of(&fewer, "明细"), "A1:D4");
    assert!(part(&fewer, "xl/tables/table1.xml").contains("<autoFilter ref=\"A1:D3\"/>"));
    assert_eq!(formula(&fewer, "明细", 7, 1).as_deref(), Some("SUM(D2:D3)"));
    let both = written(
        &source,
        Edit {
            add_rows: vec![
                rows("清单", 0, &[&["标题"]]),
                rows("清单", 2, &[&["新", "3"]]),
            ],
            delete_rows: vec![delete("清单", &[3, 4])],
            ..Edit::default()
        },
    );
    assert_eq!(area_of(&both, "清单表"), "A2:B4");
}

#[test]
fn what_tables_refuse() {
    let source = samples::tables_xlsx();
    let refused = |request: Edit| {
        let out = run(&source, request);
        assert!(out.bytes.is_none());
        out.rejected.join("\n")
    };
    let why = refused(Edit {
        delete_rows: vec![delete("明细", &[1])],
        ..Edit::default()
    });
    assert!(
        why.contains("第 1 行是表格对象「明细」（A1:D5）的表头行，不能删"),
        "{why}"
    );
    let why = refused(Edit {
        delete_rows: vec![delete("明细", &[5])],
        ..Edit::default()
    });
    assert!(why.contains("汇总行，不能删"), "{why}");
    let why = refused(Edit {
        delete_rows: vec![delete("明细", &[2, 3, 4])],
        ..Edit::default()
    });
    assert!(
        why.contains("删光了表格对象「明细」（A1:D5）的数据行"),
        "{why}"
    );
    let why = refused(Edit {
        add_cols: vec![AddCols {
            sheet: "明细".into(),
            after: "B".into(),
            cols: vec![vec!["新".into()]],
            from_row: 1,
        }],
        ..Edit::default()
    });
    assert!(
        why.contains("B 列在表格对象「明细」（A1:D5）的列中间"),
        "{why}"
    );
    let why = refused(Edit {
        delete_cols: vec![DeleteCols {
            sheet: "明细".into(),
            cols: vec!["C".into()],
        }],
        ..Edit::default()
    });
    assert!(
        why.contains("第 C 列在表格对象「明细」（A1:D5）里"),
        "{why}"
    );
    let why = refused(Edit {
        changes: vec![Change {
            sheet: "明细".into(),
            cell: "B1".into(),
            value: "价格".into(),
        }],
        ..Edit::default()
    });
    assert!(why.contains("B1 是表格对象「明细」的列名「单价」"), "{why}");
    // 写成原来的列名、改汇总行的字都可以。
    written(
        &source,
        Edit {
            changes: vec![
                Change {
                    sheet: "明细".into(),
                    cell: "B1".into(),
                    value: "单价".into(),
                },
                Change {
                    sheet: "明细".into(),
                    cell: "A5".into(),
                    value: "总计".into(),
                },
            ],
            ..Edit::default()
        },
    );
}

#[test]
fn columns_outside_the_table_move_it() {
    let source = samples::tables_xlsx();
    let before_a = written(
        &source,
        Edit {
            add_cols: vec![AddCols {
                sheet: "明细".into(),
                after: "".into(),
                cols: vec![vec!["序号".into()]],
                from_row: 1,
            }],
            ..Edit::default()
        },
    );
    assert_eq!(area_of(&before_a, "明细"), "B1:E5");
    assert!(part(&before_a, "xl/tables/table1.xml").contains("<autoFilter ref=\"B1:E4\"/>"));
    let right = written(
        &source,
        Edit {
            add_cols: vec![AddCols {
                sheet: "明细".into(),
                after: "D".into(),
                cols: vec![vec!["备注".into()]],
                from_row: 1,
            }],
            delete_cols: vec![],
            ..Edit::default()
        },
    );
    assert_eq!(area_of(&right, "明细"), "A1:D5");
    assert_eq!(
        part(&right, "xl/tables/table1.xml"),
        part(&source, "xl/tables/table1.xml")
    );
    let gone = written(
        &source,
        Edit {
            delete_cols: vec![DeleteCols {
                sheet: "明细".into(),
                cols: vec!["F".into()],
            }],
            ..Edit::default()
        },
    );
    assert_eq!(area_of(&gone, "明细"), "A1:D5");
}

#[test]
fn pivots_still_keep_rows_and_columns_fixed() {
    let source = samples::pivot_xlsx();
    let reason = |sheet: &str, request: Edit| {
        let out = run(&source, request);
        assert!(out.bytes.is_none(), "{sheet}");
        out.rejected.join("\n")
    };
    // 数据源写成表格对象名：表格对象所在的表也挡。
    let why = reason(
        "数据",
        Edit {
            add_rows: vec![rows("数据", 4, &[&["华南", "橙", "50"]])],
            ..Edit::default()
        },
    );
    assert!(why.contains("数据透视表以表「数据」为数据源"), "{why}");
    let why = reason(
        "数据",
        Edit {
            add_cols: vec![AddCols {
                sheet: "数据".into(),
                after: "D".into(),
                cols: vec![vec!["x".into()]],
                from_row: 1,
            }],
            ..Edit::default()
        },
    );
    assert!(why.contains("数据透视表"), "{why}");
    let why = reason(
        "透视",
        Edit {
            delete_rows: vec![delete("透视", &[1])],
            ..Edit::default()
        },
    );
    assert!(why.contains("有数据透视表"), "{why}");
    // 不相干的表照常；透视表的部件一个字节不动。
    let other = written(
        &source,
        Edit {
            add_rows: vec![rows("其他", 1, &[&["新"]])],
            ..Edit::default()
        },
    );
    for name in [
        "xl/pivotTables/pivotTable1.xml",
        "xl/pivotCache/pivotCacheDefinition1.xml",
        "xl/tables/table1.xml",
    ] {
        assert_eq!(part(&other, name), part(&source, name));
    }
}

#[test]
fn the_check_catches_a_wrong_table_range() {
    let source = samples::tables_xlsx();
    let request = Edit {
        add_rows: vec![rows("明细", 3, &[&["李", "5", "2"]])],
        ..Edit::default()
    };
    let good = written(&source, request.clone());
    let open = Open::new("表.xlsx");
    verify::compare(&source, &good, &request, &open).unwrap();
    // 把表格范围改回去、把筛选范围改错、去掉新行的计算列公式，都核对不过。
    let swap = |from: &str, to: &str, name: &str| {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(good.as_slice())).unwrap();
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for i in 0..zip.len() {
            let mut f = zip.by_index(i).unwrap();
            let file = f.name().unwrap().to_string();
            let mut text = vec![];
            f.read_to_end(&mut text).unwrap();
            if file == name {
                text = String::from_utf8(text)
                    .unwrap()
                    .replacen(from, to, 1)
                    .into_bytes();
            }
            w.start_file(file, zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut w, &text).unwrap();
        }
        w.finish().unwrap().into_inner()
    };
    for bad in [
        swap("ref=\"A1:D6\"", "ref=\"A1:D5\"", "xl/tables/table1.xml"),
        swap(
            "<autoFilter ref=\"A1:D5\"/>",
            "<autoFilter ref=\"A1:D4\"/>",
            "xl/tables/table1.xml",
        ),
        swap(
            "<c r=\"D4\"><f>明细[[#This Row],[单价]]*明细[[#This Row],[数量]]</f></c>",
            "<c r=\"D4\"/>",
            "xl/worksheets/sheet1.xml",
        ),
    ] {
        assert_ne!(bad, good);
        assert_eq!(
            verify::compare(&source, &bad, &request, &open).unwrap_err(),
            Error::VerifyFailed
        );
    }
}
