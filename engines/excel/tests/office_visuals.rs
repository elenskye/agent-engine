//! 图表、图片交给真 Excel（`docs/decisions.md`「图表」「图片」）。图表：
//! 新建的表上建散点、面积、柱 + 次坐标轴折线、面积 + 折线、两个条形（一个走次坐标轴）、折线、饼，带颜色、
//! 各种位置的数据标签、轴标题、数字格式、图例各个位置和关掉；再改（组合换成一种、一种改成组合、把次坐标轴上
//! 最后一个系列挪回来），再在数据末尾加行、加列。每一步交给 `excel_calc`（要修复会卡在修复框上，报错），
//! 最后一份借 Excel 另存、读回图的类型、系列的类型和坐标轴、引用。
//! `samples/fixed/gallery.xlsx`（`scripts/fixed-samples.sh` 让 Excel 另存的，没有就跳过）：带隐藏系列的组合图
//! 换成折线再换回柱形，删组合里的图到删光。
//! 图片：新建的表上插 PNG、JPEG、GIF（默认大小、只给宽、给列行数，一个文件插三次共用数据），换（`box`、`ratio`、
//! 共用数据的一张），删共用数据的一张，再在图片上面加行、左边删列；每一步交给 `excel_calc`，最后一份借 Excel
//! 另存、读回图片的位置和显示大小（Excel 留着我们写的 `ext`）；`gallery.xlsx` 删组合里的照片。
//! 要装着 Excel，标 `#[ignore]`，串行跑（跑之前问站主）：
//! `cargo test -p engine-excel --features samples --test office_visuals -- --ignored --test-threads=1`
//!
//! 不开 Excel 的 `chart_files_build_without_excel`、`picture_files_build_without_excel` 平时也跑。

#![cfg(all(target_os = "macos", feature = "samples"))]

use engine_core::Cancel;
use engine_core::call::{AttachmentContent, LocalHost, Output};
use engine_excel::edit::{NewSheet, create};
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

/// 概况里一张表上的图（`charts`）。
fn charts(path: &str, sheet: &str) -> Vec<Value> {
    let out = call("excel_outline", json!({ "file": path, "sheet": sheet }));
    out.data["charts"].as_array().cloned().unwrap_or_default()
}

fn kinds(c: &Value) -> Vec<String> {
    c["kinds"]
        .as_array()
        .map(|a| a.iter().map(|k| k.as_str().unwrap().to_string()).collect())
        .unwrap_or_default()
}

fn secondary(c: &Value) -> Vec<bool> {
    c["series"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["secondary"] == json!(true))
        .collect()
}

struct Visuals {
    /// 新建的图。
    added: String,
    /// 改过类型、组合的。
    edited: String,
    /// 数据末尾加了行的。
    rows: String,
    /// 再加了列的。
    grown: String,
}

/// 引擎新建的「数据」「散点」，一路改下去。
fn visuals() -> &'static Visuals {
    static ONCE: OnceLock<Visuals> = OnceLock::new();
    ONCE.get_or_init(|| {
        std::fs::create_dir_all(DIR).unwrap();
        let start = create(
            &[
                sheet(
                    "数据",
                    &[
                        &["月份", "销量", "收入", "利润率"],
                        &["1月", "12", "120", "0.12"],
                        &["2月", "15", "150", "0.15"],
                        &["3月", "11", "110", "0.1"],
                        &["4月", "18", "180", "0.18"],
                        &["5月", "20", "200", "0.2"],
                        &["6月", "26", "260", "0.22"],
                    ],
                ),
                sheet(
                    "散点",
                    &[
                        &["温度", "销量"],
                        &["12", "20"],
                        &["15.5", "26"],
                        &["18", "31"],
                        &["21", "40"],
                        &["23.5", "44"],
                    ],
                ),
            ],
            None,
        )
        .unwrap()
        .bytes
        .unwrap();
        let p0 = format!("{DIR}/visuals-0.xlsx");
        std::fs::write(&p0, start).unwrap();

        // 1. 七张图：「数据」上 1 面积、2 柱 + 次坐标轴折线、3 面积 + 折线、4 两个条形、5 折线、6 饼；「散点」上 1 散点
        let added = step(
            "excel_chart",
            json!({
                "file": p0,
                "edits": [
                    {
                        "action": "add",
                        "sheet": "数据",
                        "chart": {
                            "type": "area",
                            "data": "A1:C7",
                            "title": "面积",
                            "legend": "top",
                            "series": [{ "color": "#A5A5A5", "name": "#1" }]
                        }
                    },
                    {
                        "action": "add",
                        "sheet": "数据",
                        "chart": {
                            "type": "column",
                            "data": "A1:D7",
                            "title": "收入和利润率",
                            "series": [
                                { "color": "#4472C4", "name": "#1" },
                                { "type": "line", "secondary": true, "color": "#ED7D31", "name": "#3" }
                            ],
                            "axes": [
                                { "axis": "category", "title": "月份" },
                                { "axis": "value", "title": "金额", "number_format": "#,##0" },
                                { "axis": "secondary", "title": "利润率", "number_format": "0%" }
                            ],
                            "labels": [
                                {
                                    "series": "#1",
                                    "show": ["value"],
                                    "position": "outside_end",
                                    "number_format": "#,##0"
                                },
                                {
                                    "series": "#2",
                                    "show": ["value", "series_name"],
                                    "position": "inside_base"
                                },
                                {
                                    "series": "#3",
                                    "show": ["value"],
                                    "position": "above",
                                    "number_format": "0%"
                                }
                            ]
                        }
                    },
                    {
                        "action": "add",
                        "sheet": "数据",
                        "chart": {
                            "type": "area",
                            "data": "A1:C7",
                            "legend": "left",
                            "series": [{ "type": "line", "name": "#2" }]
                        }
                    },
                    {
                        "action": "add",
                        "sheet": "数据",
                        "chart": {
                            "type": "bar",
                            "data": "A1:C7",
                            "legend": "top_right",
                            "series": [{ "secondary": true, "name": "#2" }],
                            "labels": [{ "show": ["value"], "position": "inside_end" }]
                        }
                    },
                    {
                        "action": "add",
                        "sheet": "数据",
                        "chart": {
                            "type": "line",
                            "data": "A1:B7",
                            "legend": "none",
                            "labels": [{ "show": ["category", "value"], "position": "below" }]
                        }
                    },
                    {
                        "action": "add",
                        "sheet": "数据",
                        "chart": {
                            "type": "pie",
                            "data": "A1:B7",
                            "legend": "bottom",
                            "labels": [{ "show": ["percent"], "position": "best_fit", "number_format": "0.0%" }]
                        }
                    },
                    {
                        "action": "add",
                        "sheet": "散点",
                        "chart": {
                            "type": "scatter",
                            "data": "A1:B6",
                            "axes": [{ "axis": "category", "title": "温度" }, { "axis": "value", "title": "销量" }],
                            "series": [{ "color": "#70AD47", "name": "#1" }],
                            "labels": [{ "series": "#1", "show": ["value"], "position": "right" }]
                        }
                    }
                ]
            }),
            "visuals-1.xlsx",
        );

        // 2. 一种改成组合、组合换成一种、把次坐标轴上最后一个系列挪回来
        let edited = step(
            "excel_chart",
            json!({
                "file": added,
                "edits": [
                    {
                        "action": "edit",
                        "sheet": "数据",
                        "id": 1,
                        "chart": { "series": [{ "type": "line", "name": "#2" }] }
                    },
                    { "action": "edit", "sheet": "数据", "id": 3, "chart": { "type": "line" } },
                    { "action": "edit", "sheet": "数据", "id": 2, "chart": { "type": "column" } },
                    {
                        "action": "edit",
                        "sheet": "数据",
                        "id": 4,
                        "chart": { "series": [{ "secondary": false, "name": "#2" }] }
                    }
                ]
            }),
            "visuals-2.xlsx",
        );

        // 3. 数据末尾加一行（图都扩进去）、加一列（按列分系列，不多出系列）
        let rows = step(
            "excel_edit",
            json!({ "file": edited, "ops": [{ "action": "add_rows", "sheet": "数据", "after_row": 7, "data": [["7月", "31", "310", "0.25"]] }] }),
            "visuals-3.xlsx",
        );
        let grown = step(
            "excel_edit",
            json!({ "file": rows, "ops": [{ "action": "add_cols", "sheet": "数据", "after_col": "D", "data": [["备注", "一", "二"]] }] }),
            "visuals-4.xlsx",
        );
        Visuals {
            added,
            edited,
            rows,
            grown,
        }
    })
}

/// 读回的「数据」上的图该有的样子：(kinds, 每个系列走不走次坐标轴)。`type` 为 combo 时看 kinds。
fn check_edited(path: &str) {
    let all = charts(path, "数据");
    assert_eq!(all.len(), 6, "{all:?}");
    assert_eq!(kinds(&all[0]), ["area", "line"], "一种改成组合");
    assert_eq!(all[2]["type"], "line", "组合换成一种");
    assert_eq!(kinds(&all[1]), ["column"], "组合换成柱形，次坐标轴照旧");
    assert_eq!(secondary(&all[1]), [false, false, true]);
    assert_eq!(all[3]["type"], "bar", "次坐标轴挪空了就不是组合");
    assert_eq!(secondary(&all[3]), [false, false]);
    assert_eq!(all[5]["type"], "pie");
    assert_eq!(charts(path, "散点")[0]["type"], "scatter");
}

// ---- 不开 Excel ----

#[test]
fn chart_files_build_without_excel() {
    let v = visuals();
    let all = charts(&v.added, "数据");
    assert_eq!(kinds(&all[1]), ["column", "line"]);
    assert_eq!(secondary(&all[1]), [false, false, true]);
    assert_eq!(kinds(&all[3]), ["bar"]);
    check_edited(&v.edited);
    for c in charts(&v.grown, "数据") {
        for s in c["series"].as_array().unwrap() {
            let values = s["values"].as_str().unwrap();
            assert!(values.ends_with("$8"), "{c}");
        }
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

/// 借 Excel 重算：打不开（要修复、卡住）就失败。
fn calc(path: &str) {
    let out = call("excel_calc", json!({ "file": path, "limit": 10 }));
    assert_eq!(out.data["errors"], 0, "{path}: {}", out.text);
}

/// 借 Excel 打开、保存一份副本（`<名>-excel.xlsx`），交回副本的路径。
fn saved_by_excel(path: &str) -> String {
    use std::process::Command;
    let copy = path.replace(".xlsx", "-excel.xlsx");
    std::fs::copy(path, &copy).unwrap();
    let full = std::fs::canonicalize(&copy).unwrap();
    assert!(
        Command::new("/usr/bin/open")
            .args(["-g", "-b", "com.microsoft.Excel"])
            .arg(&full)
            .status()
            .unwrap()
            .success()
    );
    let script = r#"on run argv
set testName to item 1 of argv
tell application "Microsoft Excel"
    with timeout of 45 seconds
        repeat 100 times
            if exists workbook testName then exit repeat
            delay 0.2
        end repeat
        set testBook to workbook testName
        try
            save testBook
        on error msg number num
            close testBook saving no
            error msg number num
        end try
        close testBook saving no
    end timeout
end tell
end run"#;
    let run = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .arg(full.file_name().unwrap())
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "Excel 没打开、保存：{}",
        String::from_utf8_lossy(&run.stderr)
    );
    copy
}

#[test]
#[ignore = "要本机装着 Excel"]
fn charts_on_a_new_book_open_in_excel() {
    if !excel() {
        return;
    }
    let v = visuals();
    for p in [&v.added, &v.edited, &v.rows, &v.grown] {
        calc(p);
    }
    let back = saved_by_excel(&v.grown);
    check_edited(&back);
    for c in charts(&back, "数据") {
        for s in c["series"].as_array().unwrap() {
            assert!(s["values"].as_str().unwrap().ends_with("$8"), "{c}");
        }
    }
}

#[test]
#[ignore = "要本机装着 Excel"]
fn fixed_gallery_charts_open_in_excel() {
    let fixed = "samples/fixed/gallery.xlsx";
    if !excel() || !std::path::Path::new(fixed).exists() {
        eprintln!("没有 {fixed}（先跑 scripts/fixed-samples.sh），跳过");
        return;
    }
    std::fs::create_dir_all(DIR).unwrap();
    let line = step(
        "excel_chart",
        json!({ "file": fixed, "edits": [{ "action": "edit", "sheet": "月度", "id": 1, "chart": { "type": "line" } }] }),
        "gallery-line.xlsx",
    );
    let column = step(
        "excel_chart",
        json!({ "file": line, "edits": [{ "action": "edit", "sheet": "月度", "id": 1, "chart": { "type": "column" } }] }),
        "gallery-column.xlsx",
    );
    // 组合里三个成员：删一张图剩两个，再删一张剩一个（图片），再把剩下的图删光
    let two = step(
        "excel_chart",
        json!({ "file": fixed, "edits": [{ "action": "delete", "sheet": "月度", "id": 2 }] }),
        "gallery-two.xlsx",
    );
    let one = step(
        "excel_chart",
        json!({ "file": two, "edits": [{ "action": "delete", "sheet": "月度", "id": 2 }] }),
        "gallery-one.xlsx",
    );
    let none = step(
        "excel_chart",
        json!({ "file": one, "edits": [{ "action": "delete", "sheet": "月度", "id": 1 }] }),
        "gallery-none.xlsx",
    );
    for p in [&line, &column, &two, &one, &none] {
        calc(p);
    }
    for (p, kind) in [(&line, "line"), (&column, "column")] {
        let back = saved_by_excel(p);
        let c = &charts(&back, "月度")[0];
        assert_eq!(kinds(c), [kind], "{c}");
        assert_eq!(c["hidden_series"], 1, "隐藏的系列还在：{c}");
    }
    let back = saved_by_excel(&one);
    assert_eq!(charts(&back, "月度").len(), 1);
}

// ---- 图片 ----

/// 概况里一张表上的图片：(at, 显示宽, 显示高, 格式)。
fn pictures(path: &str, sheet: &str) -> Vec<(String, Value, Value, String)> {
    let out = call("excel_outline", json!({ "file": path, "sheet": sheet }));
    out.data["images"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|i| {
            (
                i["at"].as_str().unwrap_or_default().to_string(),
                i["shown_width"].clone(),
                i["shown_height"].clone(),
                i["format"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

struct Pictures {
    added: String,
    swapped: String,
    deleted: String,
    moved: String,
}

/// 引擎新建的「图」上插、换、删、挪。
fn pictures_book() -> &'static Pictures {
    static ONCE: OnceLock<Pictures> = OnceLock::new();
    ONCE.get_or_init(|| {
        use engine_excel::samples;
        std::fs::create_dir_all(DIR).unwrap();
        for (name, bytes) in [
            ("logo.png", samples::logo_png()),
            ("square.png", samples::square_png()),
            ("photo.jpeg", samples::photo_jpeg()),
            ("dot.gif", samples::dot_gif()),
        ] {
            std::fs::write(format!("{DIR}/{name}"), bytes).unwrap();
        }
        let start = create(
            &[sheet("图", &[&["名称", "数"], &["甲", "1"], &["乙", "2"]])],
            None,
        )
        .unwrap()
        .bytes
        .unwrap();
        let p0 = format!("{DIR}/pictures-0.xlsx");
        std::fs::write(&p0, start).unwrap();
        let img = |n: &str| format!("{DIR}/{n}");
        // 1 logo 原大，2 照片只给宽，3 点给列行数，4、5 logo（和 1 共用数据）
        let added = step(
            "excel_image",
            json!({
                "file": p0,
                "ops": [
                    { "action": "add", "sheet": "图", "path": img("logo.png"), "at": "E2" },
                    { "action": "add", "sheet": "图", "path": img("photo.jpeg"), "at": "E8", "width": 32 },
                    {
                        "action": "add",
                        "sheet": "图",
                        "path": img("dot.gif"),
                        "at": "H2",
                        "size": { "cols": 2, "rows": 3 }
                    },
                    { "action": "add", "sheet": "图", "path": img("logo.png"), "at": "K2", "width": 60 },
                    {
                        "action": "add",
                        "sheet": "图",
                        "path": img("logo.png"),
                        "at": "K8",
                        "height": 20,
                        "alt": "标志"
                    }
                ]
            }),
            "pictures-added.xlsx",
        );
        let swapped = step(
            "excel_image",
            json!({
                "file": added,
                "ops": [
                    { "action": "replace", "sheet": "图", "image": 4, "path": img("square.png") },
                    {
                        "action": "replace",
                        "sheet": "图",
                        "image": 2,
                        "path": img("square.png"),
                        "fit": "ratio"
                    }
                ]
            }),
            "pictures-swapped.xlsx",
        );
        let deleted = step(
            "excel_image",
            json!({ "file": swapped, "ops": [{ "action": "delete", "sheet": "图", "image": 5 }] }),
            "pictures-deleted.xlsx",
        );
        let rows = step(
            "excel_edit",
            json!({ "file": deleted, "ops": [{ "action": "add_rows", "sheet": "图", "after_row": 1, "data": [["新"]] }] }),
            "pictures-rows.xlsx",
        );
        let moved = step(
            "excel_edit",
            json!({ "file": rows, "ops": [{ "action": "delete_cols", "sheet": "图", "columns": ["C"] }] }),
            "pictures-moved.xlsx",
        );
        Pictures {
            added,
            swapped,
            deleted,
            moved,
        }
    })
}

/// 挪完的样子：(at, 显示宽, 显示高, 格式)。
fn check_moved(path: &str) {
    let got = pictures(path, "图");
    let want = [
        ("D3", json!(120), json!(40), "png"),
        ("D9", json!(32), json!(32), "png"),
        ("G3:H5", json!(128), json!(60), "gif"),
        ("J3", json!(60), json!(20), "png"),
    ];
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (g, w) in got.iter().zip(want) {
        assert_eq!(
            (g.0.as_str(), &g.1, &g.2, g.3.as_str()),
            (w.0, &w.1, &w.2, w.3),
            "{got:?}"
        );
    }
}

#[test]
fn picture_files_build_without_excel() {
    let p = pictures_book();
    assert_eq!(pictures(&p.added, "图").len(), 5);
    assert_eq!(pictures(&p.swapped, "图")[3].3, "png");
    assert_eq!(pictures(&p.deleted, "图").len(), 4);
    check_moved(&p.moved);
}

#[test]
#[ignore = "要本机装着 Excel"]
fn pictures_on_a_new_book_open_in_excel() {
    if !excel() {
        return;
    }
    let p = pictures_book();
    for path in [&p.added, &p.swapped, &p.deleted, &p.moved] {
        calc(path);
    }
    // Excel 另存后位置和显示大小不变（像素大小的图 Excel 留着我们写的 ext）
    check_moved(&saved_by_excel(&p.moved));
}

#[test]
#[ignore = "要本机装着 Excel"]
fn fixed_gallery_pictures_open_in_excel() {
    let fixed = "samples/fixed/gallery.xlsx";
    if !excel() || !std::path::Path::new(fixed).exists() {
        eprintln!("没有 {fixed}（先跑 scripts/fixed-samples.sh），跳过");
        return;
    }
    std::fs::create_dir_all(DIR).unwrap();
    let path = step(
        "excel_image",
        json!({ "file": fixed, "ops": [{ "action": "delete", "sheet": "月度", "image": 1 }, { "action": "delete", "sheet": "月度", "image": 3 }] }),
        "gallery-pictures.xlsx",
    );
    calc(&path);
    let back = saved_by_excel(&path);
    assert_eq!(pictures(&back, "月度").len(), 1);
    assert_eq!(charts(&back, "月度").len(), 3);
}
