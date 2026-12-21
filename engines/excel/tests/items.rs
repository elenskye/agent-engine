//! 改文件的结果里的 `items`（`docs/design.md` §8.8）：七个写工具每个清单例子的结果都照格式规则查一遍，另有几条手写的
//! 期望查挂得对不对。
#![cfg(feature = "samples")]

use engine_core::Cancel;
use engine_core::call::LocalHost;
use serde_json::{Value, json};
use std::sync::Once;

fn samples() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let out = std::path::Path::new("samples/out");
        for s in engine_excel::samples::all() {
            let path = out.join(s.path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &s.bytes).unwrap();
        }
    });
}

fn call(name: &str, args: &Value) -> Option<Value> {
    samples();
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    let kit = engine_excel::tools::toolkit_for(engine_excel::tools::Settings {
        office: engine_excel::Office::Fake,
        ..Default::default()
    });
    kit.call(name, args, &host.ctx(&cancel))
        .ok()
        .map(|o| o.data)
}

const TOOLS: [&str; 7] = [
    "excel_edit",
    "excel_create",
    "excel_format",
    "excel_sheet",
    "excel_chart",
    "excel_image",
    "excel_table",
];

fn spec(tool: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(format!("tools/{tool}.json")).unwrap()).unwrap()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().map(|x| x.as_str().unwrap().to_string()).collect())
        .unwrap_or_default()
}

/// 一份结果照 `docs/design.md` §8.8 的格式规则查；交回不对的地方。
fn problems(tool: &str, groups: &[String], args: &Value, data: &Value) -> Vec<String> {
    let mut out = vec![];
    let preview = strings(&data["preview"]);
    let rejected = strings(&data["rejected"]);
    let warnings = strings(&data["warnings"]);
    let items = data["items"].as_array().cloned().unwrap_or_default();
    let mut said = preview.iter();
    let mut last: Option<(usize, u64)> = None;
    let mut prev: Option<(String, u64)> = None;
    for it in &items {
        let op = it["op"].as_str().unwrap_or_default().to_string();
        let index = it["index"].as_u64().unwrap();
        let status = it["status"].as_str().unwrap();
        let text = it["text"].as_str().unwrap().to_string();
        let notes = strings(&it["notes"]);
        let follow = it["follow"].as_bool().unwrap_or(false);
        // op 是参数的组，index 在那一组里
        let Some(rank) = groups.iter().position(|g| *g == op) else {
            out.push(format!("op「{op}」不在清单里"));
            continue;
        };
        let list = if args.get("edits").is_some() {
            "edits"
        } else if args.get("ops").is_some()
            && !matches!(op.as_str(), "conditional" | "validation" | "add_pivot")
        {
            "ops"
        } else if op == "add_pivot" {
            "add_pivots"
        } else {
            &op
        };
        let entries = &args[list];
        let len = entries.as_array().map_or(0, Vec::len) as u64;
        if index >= len
            || (matches!(list, "ops" | "edits") && entries[index as usize]["action"] != op)
        {
            out.push(format!("{op}[{index}] 与请求不符"));
        }
        // 平铺列表按原下标；独立数组和其他工具按清单参数组。
        let key = if matches!(list, "ops" | "edits") {
            (0, index)
        } else {
            (rank + 1, index)
        };
        if let Some(l) = last
            && key < l
        {
            out.push(format!("{op}[{index}] 排在 {l:?} 后面"));
        }
        last = Some(key);
        // 跟着改的紧跟在同一项后面
        if follow && prev.as_ref() != Some(&(op.clone(), index)) {
            out.push(format!("跟着改的「{text}」没紧跟着 {op}[{index}]"));
        }
        prev = Some((op.clone(), index));
        match status {
            "rejected" => {
                if !rejected.contains(&text) {
                    out.push(format!("拒绝的「{text}」不在 rejected 里"));
                }
                if notes.is_empty() {
                    out.push(format!("拒绝的「{text}」没有 notes"));
                }
            }
            "ok" | "warning" => {
                // 没被拒绝的 text 照先后出现在 preview 里（中间可以夹总结行）
                if !said.any(|l| *l == text) {
                    out.push(format!("「{text}」不在 preview 里（或先后不对）"));
                }
                if (status == "warning") == notes.is_empty() {
                    out.push(format!("「{text}」的状态和 notes 对不上"));
                }
            }
            s => out.push(format!("状态「{s}」")),
        }
        for n in &notes {
            if !warnings.contains(n) && !rejected.contains(n) {
                out.push(format!("notes「{n}」不在 warnings、rejected 里"));
            }
        }
    }
    // 没被拒绝时请求里每一项都有一条
    if rejected.is_empty() {
        for g in groups {
            let list = if args.get("edits").is_some() {
                "edits"
            } else if args.get("ops").is_some()
                && !matches!(g.as_str(), "conditional" | "validation" | "add_pivot")
            {
                "ops"
            } else if g == "add_pivot" {
                "add_pivots"
            } else {
                g
            };
            for (k, entry) in args[list].as_array().into_iter().flatten().enumerate() {
                if matches!(list, "ops" | "edits") && entry["action"] != g.as_str() {
                    continue;
                }
                if !items.iter().any(|i| {
                    (i["op"] == g.as_str() && i["index"] == k)
                        || i["shared"]
                            .as_array()
                            .is_some_and(|s| s.contains(&json!([g, k])))
                }) {
                    out.push(format!("{tool} 的 {g}[{k}] 没有 item"));
                }
            }
        }
    }
    out
}

/// 清单里 `items` 的 `op` 能写哪些（参数的组，照清单的先后）。
fn groups(tool: &str) -> Vec<String> {
    let s = spec(tool);
    let ops = &s["result_schema"]["properties"]["items"]["items"]["properties"]["op"]["enum"];
    strings(ops)
}

#[test]
fn every_example_result_follows_the_rules() {
    let mut bad = vec![];
    let mut seen = 0;
    for tool in TOOLS {
        let groups = groups(tool);
        assert!(!groups.is_empty(), "{tool} 的清单没写 op");
        for (i, ex) in spec(tool)["examples"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            let Some(data) = call(tool, &ex["args"]) else {
                continue;
            };
            if data.get("items").is_none() {
                continue;
            }
            seen += 1;
            for p in problems(tool, &groups, &ex["args"], &data) {
                bad.push(format!("{tool} 示例 {}：{p}", i + 1));
            }
        }
    }
    assert!(seen > 60, "{seen}");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

fn data(tool: &str, args: Value) -> Value {
    let d = call(tool, &args).unwrap();
    let groups = groups(tool);
    let bad = problems(tool, &groups, &args, &d);
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    d
}

fn ops(d: &Value) -> Vec<(String, u64, bool, String)> {
    d["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            (
                i["op"].as_str().unwrap().to_string(),
                i["index"].as_u64().unwrap(),
                i["follow"].as_bool().unwrap_or(false),
                i["status"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn edit_items_one_per_row_and_a_merged_replace() {
    // 删两行是同一项的两条；整批里一处位置写错，别的照旧报自己的状态
    let d = data(
        "excel_edit",
        json!({
            "file": "samples/out/xlsx/budget.xlsx",
            "check_only": true,
            "ops": [
                { "action": "set_cell", "sheet": "预算 表", "cell": "B3", "value": "1" },
                { "action": "set_cell", "sheet": "预算 表", "cell": "x", "value": "1" },
                { "action": "delete_rows", "sheet": "预算 表", "row_numbers": [4, 5] }
            ]
        }),
    );
    assert_eq!(
        ops(&d)
            .iter()
            .map(|o| (o.0.as_str(), o.1, o.3.as_str()))
            .collect::<Vec<_>>(),
        [
            ("set_cell", 0, "ok"),
            ("set_cell", 1, "rejected"),
            ("delete_rows", 2, "ok"),
            ("delete_rows", 2, "ok"),
        ]
    );
    assert_eq!(d["items"][2]["at"], "4");
    assert_eq!(d["items"][3]["at"], "5");
}

#[test]
fn format_items_carry_ranges_and_counts() {
    let d = data(
        "excel_format",
        json!({
            "file": "samples/out/xlsx/budget.xlsx",
            "check_only": true,
            "ops": [
                { "action": "format_cells", "sheet": "预算 表", "range": "b2:c3", "bold": true },
                { "action": "set_column_width", "sheet": "预算 表", "range": "B:D", "width": 12 },
                { "action": "freeze", "sheet": "预算 表", "range": "A2" },
                { "action": "unmerge", "sheet": "预算 表", "range": "H20:I21" }
            ]
        }),
    );
    let items = d["items"].as_array().unwrap();
    assert_eq!(items[0]["at"], "B2:C3");
    assert_eq!(items[0]["kind"], "range");
    assert_eq!(items[0]["count"], 4);
    assert_eq!(items[1]["at"], "B:D");
    assert_eq!(items[1]["kind"], "cols");
    assert_eq!(items[1]["count"], 3);
    assert_eq!(items[2]["op"], "freeze");
    assert_eq!(items[2]["kind"], "cell");
    // 没有合并格可拆：照样一条，text 就是那句提醒
    assert_eq!(items[3]["op"], "unmerge");
    assert_eq!(items[3]["status"], "warning");
    assert_eq!(items[3]["text"], items[3]["notes"][0]);
}

#[test]
fn sheet_rename_follows_one_per_sheet() {
    let d = data(
        "excel_sheet",
        json!({ "file": "samples/out/xlsx/budget.xlsx", "check_only": true,
            "rename": [{ "sheet": "预算 表", "to": "收支" }], "hide": ["引用"] }),
    );
    let o = ops(&d);
    assert_eq!((o[0].0.as_str(), o[0].2), ("rename", false));
    let follows: Vec<&Value> = d["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["follow"] == true)
        .collect();
    assert!(!follows.is_empty(), "{:?}", d["preview"]);
    for f in &follows {
        assert_eq!(f["op"], "rename");
        assert_eq!(f["kind"], "sheet");
        assert_eq!(f["before"], "预算 表");
        assert_eq!(f["after"], "收支");
    }
    // 一张表一条：at 不重
    let mut at: Vec<&str> = follows.iter().map(|f| f["at"].as_str().unwrap()).collect();
    at.dedup();
    assert_eq!(at.len(), follows.len());
    assert_eq!(o.last().unwrap().0, "hide");
    // 表的顺序是总结行，不进 items
    assert!(
        d["preview"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .as_str()
            .unwrap()
            .starts_with("改完以后表的顺序")
    );
}

#[test]
fn chart_image_and_table_items_use_numbers_and_names() {
    let d = data(
        "excel_chart",
        json!({ "file": "samples/out/xlsx/charts.xlsx", "check_only": true, "edits": [{ "action": "delete", "sheet": "销售", "id": 1 }] }),
    );
    assert_eq!(d["items"][0]["kind"], "chart");
    assert_eq!(d["items"][0]["at"], "1");
    assert_eq!(d["items"][0]["sheet"], "销售");
    let d = call(
        "excel_chart",
        &json!({ "file": "samples/out/xlsx/charts.xlsx", "check_only": true, "edits": [{ "action": "delete", "sheet": "销售", "id": 9 }] }),
    )
    .unwrap();
    assert_eq!(d["items"][0]["status"], "rejected");
    assert_eq!(d["items"][0]["at"], "9");

    let d = call(
        "excel_image",
        &json!({ "file": "samples/out/xlsx/charts.xlsx", "check_only": true, "ops": [{ "action": "delete", "sheet": "销售", "image": 7 }] }),
    )
    .unwrap();
    assert_eq!(d["items"][0]["kind"], "image");
    assert_eq!(d["items"][0]["status"], "rejected");
    assert_eq!(d["items"][0]["at"], "7");

    let d = data(
        "excel_table",
        json!({ "file": "samples/out/xlsx/tables.xlsx", "check_only": true, "ops": [{ "action": "edit_table", "id": "明细", "name": "订单" }] }),
    );
    assert_eq!(d["items"][0]["kind"], "table");
    assert_eq!(d["items"][0]["at"], "明细");
    // 公式里跟着改名的是 follow，挂在改名那一项上
    for f in d["items"].as_array().unwrap().iter().skip(1) {
        assert_eq!(f["op"], "edit_table");
        if f["follow"] == true {
            assert!(f["before"].as_str().unwrap().contains("明细"), "{f}");
            assert!(f["after"].as_str().unwrap().contains("订单"), "{f}");
        }
    }
}

#[test]
fn edit_items_follow_ops_order() {
    let mut args = json!({
        "file": "samples/out/xlsx/budget.xlsx", "sheet": "预算 表", "check_only": true,
        "ops": [
            {"action":"set_note", "cell":"B3", "text":"备注"},
            {"action":"set_cell", "cell":"B4", "value":"1"}
        ]
    });
    let d = data("excel_edit", args.clone());
    assert_eq!(d["rejected"], json!([]));
    assert_eq!(d["items"][0]["op"], "set_note");
    assert_eq!(d["items"][1]["op"], "set_cell");
    assert_eq!(
        d["preview"],
        json!([d["items"][0]["text"], d["items"][1]["text"]])
    );

    args["ops"][0]["cell"] = json!("坏备注地址");
    args["ops"][1]["cell"] = json!("坏格子地址");
    let d = data("excel_edit", args);
    assert_eq!(
        d["rejected"],
        json!([d["items"][0]["text"], d["items"][1]["text"]])
    );
}

#[test]
fn chart_items_follow_edits_order() {
    let d = data(
        "excel_chart",
        json!({
            "file": "samples/out/xlsx/charts.xlsx", "sheet": "销售", "check_only": true,
            "edits": [
                {"action":"delete", "id": 1},
                {"action":"add", "chart":{"type":"pie", "data":"A1:B13"}}
            ]
        }),
    );
    assert_eq!(d["rejected"], json!([]));
    assert_eq!(d["items"][0]["op"], "delete");
    assert_eq!(d["items"][1]["op"], "add");
    assert_eq!(
        d["preview"],
        json!([d["items"][0]["text"], d["items"][1]["text"]])
    );
}

#[test]
fn edit_warnings_follow_ops_order() {
    let d = data(
        "excel_edit",
        json!({
            "file":"samples/out/xlsx/budget.xlsx", "sheet":"预算 表", "check_only":true,
            "ops":[
                {"action":"set_note", "cell":"B20", "text":""},
                {"action":"replace", "find":"找不到的字", "with":"新字"}
            ]
        }),
    );
    assert_eq!(d["rejected"], json!([]));
    assert_eq!(d["items"][0]["status"], "warning");
    assert_eq!(d["items"][1]["status"], "warning");
    assert_eq!(
        d["warnings"],
        json!([d["items"][0]["notes"][0], d["items"][1]["notes"][0]])
    );
}

#[test]
fn independent_format_arrays_follow_ops() {
    let d = data(
        "excel_format",
        json!({
            "file":"samples/out/xlsx/budget.xlsx", "sheet":"预算 表", "check_only":true,
            "ops":[
                {"action":"unmerge", "range":"H20:I21"},
                {"action":"freeze", "range":"A2"}
            ],
            "conditional":[{"range":"B3:B7", "type":"top", "bold":true}],
            "validation":[{"range":"B3:B7", "type":"list", "list":["甲","乙"]}]
        }),
    );
    assert_eq!(d["rejected"], json!([]));
    assert_eq!(
        ops(&d)
            .iter()
            .map(|o| (o.0.as_str(), o.1))
            .collect::<Vec<_>>(),
        [
            ("unmerge", 0),
            ("freeze", 1),
            ("conditional", 0),
            ("validation", 0)
        ]
    );
}
