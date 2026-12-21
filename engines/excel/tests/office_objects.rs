//! 表上对象的改动交给真 Excel：合并、条件格式、数据验证、筛选（`excel_format`），查找替换、填充、排序、
//! 备注、超链接、在有备注和条件格式的表上增删行（`excel_edit`），表和名称（`excel_sheet`）。
//! 引擎写出的文件交给 `excel_calc`：Excel 要修复就会卡在修复框上，报 `excel_stuck` / `excel_failed`；
//! 打得开再看算好的值对不对（排序后的合计、填充的公式、改名后的名称、筛选藏掉的行）。
//! 一共开 Excel 6 次。要装着 Excel，标 `#[ignore]`，和 `tests/office.rs` 一起串行跑：
//! `cargo test -p engine-excel --features samples --test office --test office_objects -- --ignored --test-threads=1`
//!
//! 只从 Excel 存过的 `samples/fixed/structure.xlsx` 和引擎新建的表起步（规矩见 `tests/office.rs` 开头）。
//! 不开 Excel 的 `files_build_without_excel` 平时也跑：整条链引擎都收、公式改成了预期的样子。

#![cfg(all(target_os = "macos", feature = "samples"))]

use engine_core::Cancel;
use engine_core::call::{AttachmentContent, LocalHost, Output};
use engine_excel::edit::{NewSheet, create};
use engine_excel::{Book, Open};
use serde_json::{Value, json};
use std::sync::OnceLock;

const DIR: &str = "samples/out/office";

fn call(name: &str, args: Value) -> Output {
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    engine_excel::tools::call(name, &args, &host.ctx(&cancel))
        .unwrap_or_else(|e| panic!("{name}: {e:?}"))
}

/// 改的工具：整批要过，附件存成 `DIR/<file>`，交回路径。
fn step(name: &str, args: Value, file: &str) -> String {
    let mut out = call(name, args);
    assert_eq!(out.data["rejected"], json!([]), "{name}: {}", out.text);
    let att = out
        .attachments
        .pop()
        .unwrap_or_else(|| panic!("{name} 没交文件：{}", out.text));
    let AttachmentContent::Bytes(bytes) = att.content else {
        panic!("{name}：附件不是字节")
    };
    let path = format!("{DIR}/{file}");
    std::fs::write(&path, bytes).unwrap();
    path
}

fn sheet(name: &str, rows: &[&[&str]]) -> NewSheet {
    NewSheet {
        name: name.into(),
        rows: rows
            .iter()
            .map(|r| r.iter().map(|s| s.to_string()).collect())
            .collect(),
    }
}

fn addr(cell: &str) -> (u32, u32) {
    let split = cell.find(|c: char| c.is_ascii_digit()).unwrap();
    let col = cell[..split]
        .bytes()
        .fold(0, |n, b| n * 26 + u32::from(b - b'A' + 1));
    (col, cell[split..].parse().unwrap())
}

fn book(path: &str) -> Book {
    Book::open(&std::fs::read(path).unwrap(), &Open::new("x.xlsx")).unwrap()
}

/// 引擎自己读到的公式（不带 `=`）。
fn formula(path: &str, sheet: &str, cell: &str) -> String {
    let (c, r) = addr(cell);
    book(path)
        .sheet(sheet)
        .unwrap()
        .cell(c, r)
        .and_then(|c| c.formula.clone())
        .unwrap_or_else(|| panic!("{path}「{sheet}」{cell} 不是公式"))
}

fn hidden_rows(path: &str, sheet: &str) -> Vec<u32> {
    book(path)
        .sheet(sheet)
        .unwrap()
        .rows
        .iter()
        .filter(|r| r.hidden)
        .map(|r| r.row)
        .collect()
}

// ---- 三条链：每条从起点一步步改，存下每一步 ----

struct Objects {
    /// 填充、排序、备注、超链接 + 条件格式、数据验证、合并、筛选之后。
    formatted: String,
    /// 再加名称、查找替换、在有备注 / 条件格式 / 数据验证 / 筛选的表上增删行、拆开合并、改删规则、改表名和名称。
    last: String,
}

/// 引擎新建的「名单」「汇总」，一路改下去。
fn objects() -> &'static Objects {
    static ONCE: OnceLock<Objects> = OnceLock::new();
    ONCE.get_or_init(|| {
        std::fs::create_dir_all(DIR).unwrap();
        let start = create(
            &[
                sheet(
                    "名单",
                    &[
                        &["姓名", "部门", "分数", "奖金"],
                        &["张三", "销售", "88", "=C2*10"],
                        &["李四", "技术", "95"],
                        &["王五", "销售", "72"],
                        &["赵六", "技术", "60"],
                        &["钱七", "行政", "81"],
                    ],
                ),
                sheet(
                    "汇总",
                    &[
                        &["合计", "=SUM(名单!C2:C6)"],
                        &["最高奖金", "=名单!D2"],
                        &["销售人数", "=COUNTIF(名单!B2:B6,\"销售\")"],
                        &["看得见", "=SUBTOTAL(103,名单!A2:A6)"],
                        &["官网"],
                        &["回名单"],
                    ],
                ),
            ],
            None,
        )
        .unwrap()
        .bytes
        .unwrap();
        let p0 = format!("{DIR}/objects-0.xlsx");
        std::fs::write(&p0, start).unwrap();

        // 1. 填充、排序（分数从高到低）、一批里给两张没有备注的表加备注、外部和内部超链接
        let p1 = step(
            "excel_edit",
            json!({
                "file": p0,
                "ops": [
                    { "action": "fill", "sheet": "名单", "range": "D2:D6" },
                    {
                        "action": "sort",
                        "sheet": "名单",
                        "range": "A1:C6",
                        "by": [{ "column": "分数", "descending": true }]
                    },
                    { "action": "set_note", "sheet": "名单", "cell": "E2", "text": "组长", "author": "编者" },
                    { "action": "set_note", "sheet": "名单", "cell": "E5", "text": "实习\n第二行" },
                    { "action": "set_note", "sheet": "汇总", "cell": "A1", "text": "全员" },
                    {
                        "action": "set_link",
                        "sheet": "汇总",
                        "cell": "A5",
                        "url": "https://example.com/",
                        "text": "官网主页",
                        "tip": "打开官网"
                    },
                    { "action": "set_link", "sheet": "汇总", "cell": "A6", "to": "名单!A1", "text": "回名单" }
                ]
            }),
            "objects-1.xlsx",
        );

        // 2. 七种条件格式、三种数据验证、合并、带条件的筛选（分数 >= 85，藏 3 行）
        let p2 = step(
            "excel_format",
            json!({ "file": p1, "conditional": [
                    { "sheet": "名单", "range": "C2:C6", "type": "cell", "operator": ">=", "value": "90", "fill": "#C6EFCE" },
                    { "sheet": "名单", "range": "B2:B6", "type": "text", "text": "销", "font_color": "#9C0006" },
                    { "sheet": "名单", "range": "A2:D6", "type": "formula", "formula": "=$C2<70", "bold": true },
                    { "sheet": "名单", "range": "A2:A6", "type": "duplicate", "fill": "#FFC7CE" },
                    { "sheet": "名单", "range": "C2:C6", "type": "top", "count": 2, "bold": true },
                    { "sheet": "名单", "range": "C2:C6", "type": "color_scale", "colors": ["#F8696B", "#FFEB84", "#63BE7B"] },
                    { "sheet": "名单", "range": "D2:D6", "type": "data_bar", "color": "#638EC6" }
                ], "validation": [
                    { "sheet": "名单", "range": "B2:B6", "type": "list", "list": ["销售", "技术", "行政", "市场"] },
                    { "sheet": "名单", "range": "C2:C6", "type": "whole", "operator": "between", "value": "0", "value2": "100", "prompt": "0 到 100", "error": "要整数" },
                    { "sheet": "名单", "range": "A2:A6", "type": "custom", "formula": "=LEN(A2)<=4", "strict": false }
                ], "ops": [{ "action": "merge", "sheet": "名单", "range": "F2:G3" }, { "action": "filter", "sheet": "名单", "range": "A1:D6", "where": [{ "column": "分数", "op": ">=", "value": "85" }] }] }),
            "objects-2.xlsx",
        );

        // 3. 名称：一个公式要用的区域、一个常数、一个过会儿删的
        let p3 = step(
            "excel_sheet",
            json!({
                "file": p2,
                "names": [
                    { "name": "分数", "refers_to": "=名单!$C$2:$C$6" },
                    { "name": "税率", "refers_to": "=0.13", "comment": "测试" },
                    { "name": "临时", "refers_to": "=名单!$A$1" }
                ]
            }),
            "objects-3.xlsx",
        );

        // 4. 用名称的公式、查找替换（值和公式）、删第 5 行（带备注、被筛掉的一行）、在第 6 行（条件格式、
        //    数据验证、名称、合计的末行）后面加一行
        let p4 = step(
            "excel_edit",
            json!({
                "file": p3,
                "ops": [
                    { "action": "set_cell", "sheet": "汇总", "cell": "A7", "value": "名称合计" },
                    { "action": "set_cell", "sheet": "汇总", "cell": "B7", "value": "=SUM(分数)" },
                    { "action": "set_cell", "sheet": "汇总", "cell": "B8", "value": "=税率*100" },
                    { "action": "replace", "sheet": "名单", "range": "B2:B4", "find": "销售", "with": "市场" },
                    { "action": "replace", "sheet": "汇总", "find": "销售", "with": "市场", "within": "formulas" },
                    {
                        "action": "add_rows",
                        "sheet": "名单",
                        "after_row": 6,
                        "data": [["孙八", "市场", "90", "=C7*10"]]
                    },
                    { "action": "delete_rows", "sheet": "名单", "row_numbers": [5] }
                ]
            }),
            "objects-4.xlsx",
        );

        // 5. 拆开合并、改一条条件格式、删一条、去掉一块数据验证
        let p5 = step(
            "excel_format",
            json!({ "file": p4, "conditional": [
                    { "sheet": "名单", "rule": 1, "value": "88" },
                    { "sheet": "名单", "rule": 4, "delete": true }
                ], "validation": [{ "sheet": "名单", "range": "A2:A6", "delete": true }], "ops": [{ "action": "unmerge", "sheet": "名单", "range": "F1:G10" }] }),
            "objects-5.xlsx",
        );

        // 6. 改表名、改名称、删名称
        let p6 = step(
            "excel_sheet",
            json!({
                "file": p5,
                "rename": [{ "sheet": "汇总", "to": "总览" }],
                "names": [
                    { "name": "分数", "to": "成绩" },
                    { "name": "临时", "delete": true }
                ]
            }),
            "objects-6.xlsx",
        );
        Objects {
            formatted: p2,
            last: p6,
        }
    })
}

struct Structure {
    /// Excel 存过的表上设条件格式、数据验证、合并、拆开、筛选之后。
    formatted: String,
    /// 再加备注、超链接、查找替换、加行，改表名、删表之后。
    last: String,
}

/// Excel 存过的 `structure.xlsx`（`x14ac`、`xr:uid` 这些 Excel 自己的写法都在）。
fn structure() -> &'static Structure {
    static ONCE: OnceLock<Structure> = OnceLock::new();
    ONCE.get_or_init(|| {
        std::fs::create_dir_all(DIR).unwrap();
        // 1. 「数据」：表头第 3 行，4–8 行是数，第 6 行藏着、D 列藏着，已有筛选（没条件）、数据验证、超链接
        let p1 = step(
            "excel_format",
            json!({ "file": "samples/fixed/structure.xlsx", "conditional": [
                    { "sheet": "数据", "range": "B4:B8", "type": "cell", "operator": ">", "value": "100", "fill": "#FFEB9C" },
                    { "sheet": "数据", "range": "A4:A8", "type": "text", "text": "费", "bold": true },
                    { "sheet": "数据", "range": "B4:B8", "type": "color_scale", "colors": ["#FFFFFF", "#63BE7B"] },
                    { "sheet": "数据", "range": "B4:B8", "type": "data_bar", "color": "#5A8AC6" }
                ], "validation": [
                    { "sheet": "数据", "range": "B4:B8", "type": "decimal", "operator": ">=", "value": "0" },
                    { "sheet": "数据", "range": "D4:D8", "type": "list", "list": ["押一付三", "两个月一起交"] },
                    { "sheet": "数据", "range": "C4:C8", "type": "custom", "formula": "=C4>=DATE(2026,1,1)" }
                ], "ops": [{ "action": "merge", "sheet": "数据", "range": "F1:G2" }, { "action": "unmerge", "sheet": "数据", "range": "C7:C8" }, { "action": "filter", "sheet": "数据", "range": "A3:D8", "where": [{ "column": "金额", "op": ">=", "value": "100" }] }] }),
            "structure-1.xlsx",
        );

        // 2. 没有备注的表上加备注、新的外部和内部超链接、查找替换、两格新公式，在第 8 行（条件格式、
        //    数据验证、合计的末行）后面加一行
        let p2 = step(
            "excel_edit",
            json!({
                "file": p1,
                "ops": [
                    { "action": "set_cell", "sheet": "数据", "cell": "E9", "value": "=SUBTOTAL(103,A4:A8)" },
                    { "action": "set_cell", "sheet": "数据", "cell": "F9", "value": "=COUNTIF(A4:A8,\"租金\")" },
                    {
                        "action": "replace",
                        "sheet": "数据",
                        "range": "A4:A8",
                        "find": "房租",
                        "with": "租金",
                        "whole_cell": true
                    },
                    { "action": "set_note", "sheet": "数据", "cell": "B4", "text": "交给房东", "author": "编者" },
                    { "action": "set_note", "sheet": "数据", "cell": "B9", "text": "月底对账" },
                    { "action": "set_link", "sheet": "数据", "cell": "A8", "url": "mailto:someone@example.com" },
                    { "action": "set_link", "sheet": "数据", "cell": "A7", "to": "'Bob''s 表'!A1", "tip": "看表" },
                    { "action": "add_rows", "sheet": "数据", "after_row": 8, "data": [["保险", "200"]] }
                ]
            }),
            "structure-2.xlsx",
        );

        // 3. 改有引用的表名（公式、超链接跟着改）、删一张没人用的表；名称不能和删表同一批，另一批加
        let p3 = step(
            "excel_sheet",
            json!({
                "file": p2,
                "rename": [{ "sheet": "Bob's 表", "to": "鲍勃" }],
                "delete": ["单列"]
            }),
            "structure-3.xlsx",
        );
        let p4 = step(
            "excel_sheet",
            json!({
                "file": p3,
                "names": [{ "name": "金额", "refers_to": "=数据!$B$4:$B$9" }]
            }),
            "structure-4.xlsx",
        );
        Structure {
            formatted: p1,
            last: p4,
        }
    })
}

/// 删行把唯一的备注、超链接、整条条件格式和数据验证都删掉：部件、关系、元素要去干净。
fn emptied() -> &'static String {
    static ONCE: OnceLock<String> = OnceLock::new();
    ONCE.get_or_init(|| {
        std::fs::create_dir_all(DIR).unwrap();
        let start = create(
            &[sheet(
                "表",
                &[
                    &["项", "数", "备"],
                    &["甲", "1", "x"],
                    &["乙", "2", "y"],
                    &["丙", "3", "z"],
                    &["丁", "4", "w"],
                    &["和", "=SUM(B2:B5)"],
                ],
            )],
            None,
        )
        .unwrap()
        .bytes
        .unwrap();
        let p0 = format!("{DIR}/emptied-0.xlsx");
        std::fs::write(&p0, start).unwrap();
        let p1 = step(
            "excel_format",
            json!({
                "file": p0,
                "conditional": [{ "range": "B2:B3", "type": "cell", "operator": ">", "value": "1", "fill": "#C6EFCE" }],
                "validation": [{ "range": "C2:C3", "type": "list", "list": ["x", "y"] }]
            }),
            "emptied-1.xlsx",
        );
        let p2 = step(
            "excel_edit",
            json!({ "file": p1, "ops": [{ "action": "set_note", "cell": "A3", "text": "要删的" }, { "action": "set_link", "cell": "C2", "url": "https://example.com/gone" }] }),
            "emptied-2.xlsx",
        );
        step(
            "excel_edit",
            json!({ "file": p2, "ops": [{ "action": "delete_rows", "row_numbers": [2, 3] }] }),
            "emptied-3.xlsx",
        )
    })
}

// ---- 不开 Excel：整条链引擎都收，公式、隐藏的行是预期的样子 ----

#[test]
fn files_build_without_excel() {
    let o = objects();
    assert_eq!(hidden_rows(&o.formatted, "名单"), [4, 5, 6]);
    assert_eq!(formula(&o.formatted, "名单", "D4"), "C4*10");
    assert_eq!(formula(&o.last, "总览", "B1"), "SUM(名单!C2:C6)");
    assert_eq!(
        formula(&o.last, "总览", "B3"),
        "COUNTIF(名单!B2:B6,\"市场\")"
    );
    assert_eq!(formula(&o.last, "总览", "B4"), "SUBTOTAL(103,名单!A2:A6)");
    assert_eq!(formula(&o.last, "总览", "B7"), "SUM(成绩)");
    assert_eq!(formula(&o.last, "名单", "D6"), "C6*10");
    // 删了第 5 行（筛掉的），新行没藏
    assert_eq!(hidden_rows(&o.last, "名单"), [4, 5]);
    let outline = call("excel_outline", json!({ "file": o.last, "sheet": "名单" }));
    for want in ["C2:C6", "B2:B6", "成绩", "组长"] {
        assert!(outline.text.contains(want), "{want}\n{}", outline.text);
    }
    assert!(!outline.text.contains("临时"), "{}", outline.text);
    assert!(
        !outline.text.contains("实习"),
        "第 5 行的备注随行删掉\n{}",
        outline.text
    );
    let outline = call("excel_outline", json!({ "file": o.last, "sheet": "总览" }));
    for want in ["全员", "https://example.com/", "名单!A1"] {
        assert!(outline.text.contains(want), "{want}\n{}", outline.text);
    }

    let s = structure();
    assert_eq!(hidden_rows(&s.formatted, "数据"), [6, 7, 8]);
    assert_eq!(formula(&s.last, "数据", "C10"), "鲍勃!B2");
    assert_eq!(formula(&s.last, "数据", "B10"), "SUBTOTAL(9,B4:B9)");
    assert_eq!(formula(&s.last, "数据", "E10"), "SUBTOTAL(103,A4:A9)");
    assert_eq!(formula(&s.last, "数据", "F10"), "COUNTIF(A4:A9,\"租金\")");

    let e = emptied();
    assert_eq!(formula(e, "表", "B4"), "SUM(B2:B3)");
    let outline = call("excel_outline", json!({ "file": e, "sheet": "表" }));
    for gone in ["条件格式", "数据验证", "备注", "超链接"] {
        assert!(!outline.text.contains(gone), "{gone}\n{}", outline.text);
    }
}

// ---- 交给 Excel ----

fn excel() -> bool {
    let ok = engine_core::office::installed(engine_core::office::App::Excel);
    if !ok {
        eprintln!("没装 Excel，跳过");
    }
    ok
}

/// 借 Excel 重算：打不开（要修复、卡住）就失败；交回算好的值。
fn calc(path: &str) -> Output {
    let out = call("excel_calc", json!({ "file": path, "limit": 1000 }));
    assert_eq!(out.data["errors"], 0, "{path}: {}", out.text);
    out
}

/// 算好的一格（数）。
fn num(out: &Output, sheet: &str, cell: &str) -> f64 {
    let c = out.data["cells"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["sheet"] == sheet && c["cell"] == cell)
        .unwrap_or_else(|| panic!("没算「{sheet}」{cell}：{}", out.text));
    c["value"]["value"]
        .as_f64()
        .unwrap_or_else(|| panic!("「{sheet}」{cell} 不是数：{c}"))
}

#[test]
#[ignore = "要本机装着 Excel"]
fn objects_on_a_new_book_open_in_excel() {
    if !excel() {
        return;
    }
    let o = objects();
    // 第 1 次：排序、填充、备注、超链接、七种条件格式、三种数据验证、合并、筛选
    let out = calc(&o.formatted);
    assert_eq!(num(&out, "汇总", "B1"), 396.0, "{}", out.text);
    assert_eq!(num(&out, "汇总", "B2"), 950.0, "排序后第 2 行是 95 分");
    assert_eq!(num(&out, "汇总", "B3"), 2.0);
    assert_eq!(num(&out, "汇总", "B4"), 2.0, "筛选藏了 3 行");
    for (cell, want) in [("D3", 880.0), ("D4", 810.0), ("D5", 720.0), ("D6", 600.0)] {
        assert_eq!(num(&out, "名单", cell), want, "填充的 {cell}");
    }

    // 第 2 次：名称、查找替换、删行加行、拆开合并、改删规则、改表名和名称
    let out = calc(&o.last);
    assert_eq!(num(&out, "总览", "B1"), 414.0, "{}", out.text);
    assert_eq!(num(&out, "总览", "B2"), 950.0);
    assert_eq!(num(&out, "总览", "B3"), 2.0, "替换后的「市场」");
    assert_eq!(num(&out, "总览", "B4"), 3.0, "新行没藏");
    assert_eq!(
        num(&out, "总览", "B7"),
        414.0,
        "改名后的名称「成绩」扩进了新行"
    );
    assert!((num(&out, "总览", "B8") - 13.0).abs() < 1e-9);
    assert_eq!(num(&out, "名单", "D6"), 900.0, "新行的公式");
}

#[test]
#[ignore = "要本机装着 Excel"]
fn objects_on_an_excel_saved_book_open_in_excel() {
    if !excel() {
        return;
    }
    let s = structure();
    // 第 3 次：Excel 存过的表上设的条件格式、数据验证、合并、拆开、筛选
    let out = calc(&s.formatted);
    assert_eq!(num(&out, "数据", "C9"), 7.0, "{}", out.text);

    // 第 4 次：备注、超链接、替换、加行、改表名、删表、加名称
    let out = calc(&s.last);
    assert_eq!(
        num(&out, "数据", "C10"),
        7.0,
        "改名后的「鲍勃」：{}",
        out.text
    );
    assert_eq!(num(&out, "数据", "E10"), 3.0, "看得见第 4、5 行和新行");
    assert_eq!(num(&out, "数据", "F10"), 1.0, "替换后的「租金」");
}

#[test]
#[ignore = "要本机装着 Excel"]
fn emptied_parts_open_in_excel() {
    if !excel() {
        return;
    }
    // 第 5 次：备注、超链接、条件格式、数据验证随行删光
    let out = calc(emptied());
    assert_eq!(num(&out, "表", "B4"), 7.0, "{}", out.text);
}

#[test]
#[ignore = "要本机装着 Excel"]
fn filtered_sheet_prints() {
    if !excel() {
        return;
    }
    // 第 6 次：筛过、合并过、带条件格式的表排成页
    let out = call(
        "excel_pages",
        json!({ "file": objects().last, "sheet": "名单" }),
    );
    assert_eq!(out.data["sheets"][0]["pages"], 1, "{}", out.text);
    assert_eq!(out.data["images"][0]["overflow"], false, "{}", out.text);
}
