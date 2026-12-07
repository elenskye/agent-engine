//! 表上的对象（1.2.0 第 3 期）：概况列条件格式、数据验证、备注、超链接、筛选和定义的名称（样本 `objects.xlsx`）。
#![cfg(feature = "samples")]

use engine_excel::{Book, Fixed, Open, samples};
use serde_json::{Value, json};

fn objects() -> Book {
    Book::open(&samples::objects_xlsx(), &Open::new("objects.xlsx")).unwrap()
}

#[test]
fn whole_book_counts_on_each_sheet_line() {
    let text = objects().outline().unwrap().text();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], ".xlsx，3 张表；定义的名称 4 个。");
    assert!(lines[1].ends_with(
        "隐藏的行 5 行；条件格式 3 条、数据验证 2 处、备注 2 条、超链接 2 个、筛选 A1:D9"
    ));
    assert_eq!(lines[2], "- 「汇总」2 行，到第 2 行、B 列；猜不出表头");
    assert_eq!(
        lines[3],
        "- 「扩展」4 行，到第 4 行、A 列（有扩展的条件格式等扩展内容、新式批注，只能改格子、不能加行删行）；表头第 1 行：A 数值；条件格式 2 条、备注 1 条"
    );
    // 不写 sheet：不列每条、不列名称
    assert!(!text.contains("定义的名称："));
    assert!(!text.contains("  条件格式"));
}

#[test]
fn one_sheet_lists_every_object() {
    let text = objects().outline_sheet("名单").unwrap().text();
    let tail = "
  条件格式 3 条：
    1. C2:C9 值 > 90（底色 #C6EFCE）
    2. D2:D9 包含「否」（字色 #9C0006）
    3. C2:C9 色阶 #F8696B → #63BE7B
  数据验证：C2:C9 整数 0 到 100；D2:D9 列表 是,否
  备注：A2「组长」（编者）；B5「兼职」（编者）
  超链接：E2 https://example.invalid/zhang；E3 → 汇总!A1
  筛选 A1:D9：部门 = 销售（藏了 5 行）
定义的名称：分数 = 名单!$C$2:$C$9；税率 = 0.13；起点 = 名单!$A$1（只在「名单」）；Print_Area（打印区域）= 名单!$A$1:$E$9（只在「名单」）";
    assert!(text.ends_with(tail), "{text}");
    // 写了 sheet：表那一行不再带计数
    assert!(!text.contains("条件格式 3 条、"));

    let ext = objects().outline_sheet("扩展").unwrap().text();
    assert!(
        ext.contains("\n    1. A2:A4 值 < 2（字色 #9C0006）\n    2. A2:A4 数据条（扩展，只能看）")
    );
    // 新式批注只列一次（旧式的占位不算）
    assert!(
        ext.contains("\n  备注：A1「要核对」（新式批注）\n"),
        "{ext}"
    );
}

#[test]
fn data_has_the_same_objects() {
    let book = objects();
    let o = serde_json::to_value(book.outline_sheet("名单").unwrap()).unwrap();
    let s = &o["sheets"][0];
    assert_eq!(
        s["counts"],
        json!({ "conditional": 3, "validations": 2, "notes": 2, "links": 2 })
    );
    assert_eq!(
        s["filter"],
        json!({ "range": "A1:D9", "columns": [{ "col": "B", "name": "部门", "condition": "= 销售" }], "hidden": 5 })
    );
    assert_eq!(
        s["conditional"][0],
        json!({ "rule": 1, "range": "C2:C9", "type": "cell", "text": "C2:C9 值 > 90（底色 #C6EFCE）", "priority": 1 })
    );
    let types: Vec<&str> = s["conditional"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, ["cell", "text", "color_scale"]);
    assert_eq!(
        s["validations"][1],
        json!({ "range": "D2:D9", "type": "list", "text": "列表 是,否" })
    );
    assert_eq!(
        s["notes"][0],
        json!({ "cell": "A2", "text": "组长", "author": "编者" })
    );
    assert_eq!(
        s["links"],
        json!([{ "cell": "E2", "url": "https://example.invalid/zhang" }, { "cell": "E3", "to": "汇总!A1" }])
    );
    // 名称：全部（含隐藏的），不受 sheet 影响
    let names = o["names"].as_array().unwrap();
    assert_eq!(names.len(), 5);
    assert_eq!(
        names[0],
        json!({ "name": "分数", "refers_to": "名单!$C$2:$C$9" })
    );
    assert_eq!(
        names[4],
        json!({ "name": "_xlnm._FilterDatabase", "refers_to": "名单!$A$1:$D$9", "sheet": "名单", "builtin": true, "hidden": true })
    );

    let ext = serde_json::to_value(book.outline_sheet("扩展").unwrap()).unwrap();
    let ext = &ext["sheets"][0];
    assert_eq!(ext["conditional"][1]["readonly"], json!(true));
    assert_eq!(ext["conditional"][1]["type"], json!("data_bar"));
    assert_eq!(ext["conditional"][1]["priority"], json!(1));
    assert_eq!(ext["conditional"][0].get("readonly"), None);
    assert_eq!(
        ext["notes"],
        json!([{ "cell": "A1", "text": "要核对", "author": "审稿人", "threaded": true }])
    );

    // 不写 sheet：只有计数和筛选
    let whole = serde_json::to_value(book.outline().unwrap()).unwrap();
    let first = &whole["sheets"][0];
    assert!(first["counts"].is_object() && first["filter"].is_object());
    assert_eq!(first.get("conditional"), None);
    assert_eq!(whole["sheets"][1].get("filter"), None);
}

#[test]
fn only_threaded_comments_keep_rows_fixed() {
    let book = objects();
    assert!(book.sheet("名单").unwrap().fixed.is_empty());
    assert_eq!(
        book.sheet("扩展").unwrap().fixed,
        [Fixed::Extension, Fixed::Comments]
    );
    assert_eq!(Fixed::Comments.label(), "新式批注");
}

#[test]
fn names_are_always_in_data() {
    let csv = samples::csv_samples();
    let (name, bytes) = &csv[0];
    for (name, bytes) in [
        (*name, bytes.clone()),
        ("report2003.xls", samples::xml2003_xls()),
    ] {
        let book = Book::open(bytes.as_slice(), &Open::new(name)).unwrap();
        let o: Value = serde_json::to_value(book.outline().unwrap()).unwrap();
        assert_eq!(o["names"], json!([]), "{name}");
        assert_eq!(o["sheets"][0].get("counts"), None, "{name}");
    }
}

#[test]
fn other_samples_list_their_objects() {
    let budget = Book::open(&samples::budget_xlsx(), &Open::new("budget.xlsx")).unwrap();
    let text = budget.outline_sheet("预算 表").unwrap().text();
    assert!(text.contains("\n    1. B3:B5 公式 =B3>100"), "{text}");
    assert!(
        text.ends_with("\n定义的名称：合计格 = '预算 表'!$B$6"),
        "{text}"
    );

    // Excel 存过的：隐藏的 _FilterDatabase 不算进开头的个数
    let fixed = std::fs::read("samples/fixed/structure.xlsx").unwrap();
    let book = Book::open(&fixed, &Open::new("structure.xlsx")).unwrap();
    let text = book.outline_sheet("数据").unwrap().text();
    assert!(text.starts_with(".xlsx，7 张表。"), "{text}");
    assert!(
        text.contains("\n  数据验证：B4:B8 整数 0 到 100000"),
        "{text}"
    );
    assert!(
        text.contains("\n  超链接：A4 https://example.invalid/rent"),
        "{text}"
    );
    assert!(
        text.contains("\n  筛选 A3:D8：只有下拉箭头，没有条件（藏了 1 行）"),
        "{text}"
    );

    // 旧式备注不再挡增删行
    let markers = Book::open(&samples::markers_xlsx(), &Open::new("markers.xlsx")).unwrap();
    let text = markers.outline_sheet("有批注").unwrap().text();
    assert!(!text.contains("不能加行删行"), "{text}");
    assert!(text.contains("\n  备注：A1「一条批注」"), "{text}");
}
