//! 请求、结果的序列化（`docs/design.md` §2）：每份清单每个例子的参数 → 请求 → JSON → 请求，相等；`EditResult` 来回。

use engine_excel::chart::ChartRequest;
use engine_excel::edit::{Edit, EditResult, Item, Kind, NewSheet, Status};
use engine_excel::format::FormatRequest;
use engine_excel::image::ImageRequest;
use engine_excel::sheets::SheetEdit;
use engine_excel::table::TableRequest;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// 参数 → 请求 → JSON → 请求：两份请求相等，两份 JSON 也相等。交回例子的个数。
fn round<T: DeserializeOwned + Serialize + PartialEq + std::fmt::Debug>(tool: &str) -> usize {
    let text = std::fs::read_to_string(format!("tools/{tool}.json")).unwrap();
    let spec: Value = serde_json::from_str(&text).unwrap();
    let mut n = 0;
    for (i, ex) in spec["examples"].as_array().unwrap().iter().enumerate() {
        let mut args = ex["args"].clone();
        // 工具层的参数不进请求
        for k in ["file", "encoding", "recalc"] {
            args.as_object_mut().unwrap().remove(k);
        }
        let Ok(first) = serde_json::from_value::<T>(args) else {
            continue; // 故意写错参数的例子
        };
        let json = serde_json::to_value(&first).unwrap();
        let again: T = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(first, again, "{tool} 示例 {}", i + 1);
        assert_eq!(
            serde_json::to_value(&again).unwrap(),
            json,
            "{tool} 示例 {}",
            i + 1
        );
        n += 1;
    }
    n
}

/// `excel_create` 里照原样进请求的那一项。
#[derive(Debug, PartialEq, Serialize, serde::Deserialize)]
struct Create {
    sheets: Vec<NewSheet>,
}

#[test]
fn every_example_request_round_trips() {
    assert!(round::<Create>("excel_create") > 0);
    assert!(round::<SheetEdit>("excel_sheet") > 5);
    // 平铺工具参数由工具层转换；公开 Rust 请求仍按原 JSON 往返。
    let req: Edit = serde_json::from_value(serde_json::json!({"changes":[{"cell":"B3","value":"3200"}],"add_rows":[{"after":3,"rows":[["x"]]}]})).unwrap();
    assert_eq!(
        serde_json::from_value::<Edit>(serde_json::to_value(&req).unwrap()).unwrap(),
        req
    );
    let req: FormatRequest = serde_json::from_value(serde_json::json!({"cells":[{"range":"A1","bold":true}],"conditional":[{"rule":1,"bold":false}]})).unwrap();
    assert_eq!(
        serde_json::from_value::<FormatRequest>(serde_json::to_value(&req).unwrap()).unwrap(),
        req
    );
    let req: ChartRequest = serde_json::from_value(
        serde_json::json!({"edit":[{"chart":1,"data":"A1:B4","title":"新标题"}]}),
    )
    .unwrap();
    assert_eq!(
        serde_json::from_value::<ChartRequest>(serde_json::to_value(&req).unwrap()).unwrap(),
        req
    );
    let req: ImageRequest =
        serde_json::from_value(serde_json::json!({"replace":[{"image":1,"path":"logo.png"}]}))
            .unwrap();
    assert_eq!(
        serde_json::from_value::<ImageRequest>(serde_json::to_value(&req).unwrap()).unwrap(),
        req
    );
    let req: TableRequest =
        serde_json::from_value(serde_json::json!({"edit_tables":[{"table":"表1","to":"明细"}]}))
            .unwrap();
    assert_eq!(
        serde_json::from_value::<TableRequest>(serde_json::to_value(&req).unwrap()).unwrap(),
        req
    );
}

#[test]
fn results_round_trip_without_bytes() {
    let mut item = Item {
        op: "changes".into(),
        index: 0,
        follow: false,
        kind: Kind::Cell,
        sheet: Some("预算".into()),
        at: "B3".into(),
        before: Some("3000".into()),
        after: Some("3200".into()),
        count: None,
        status: Status::Ok,
        notes: vec![],
        text: "表「预算」B3：3000 → 3200".into(),
    };
    let result = EditResult {
        preview: vec![item.text.clone()],
        rejected: vec![],
        warnings: vec![],
        items: vec![item.clone()],
        bytes: Some(vec![1, 2, 3]),
    };
    let json = serde_json::to_value(&result).unwrap();
    assert!(json.get("bytes").is_none(), "新文件的字节不序列化");
    let back: EditResult = serde_json::from_value(json).unwrap();
    assert_eq!(back.bytes, None);
    assert_eq!(back.items, result.items);
    // 旧的结果（没有 items）也读得回
    let old: EditResult =
        serde_json::from_str(r#"{"preview":["x"],"rejected":[],"warnings":[]}"#).unwrap();
    assert!(old.items.is_empty());
    // 可选的字段没有时不写
    item.before = None;
    item.after = None;
    let json = serde_json::to_value(&item).unwrap();
    for k in ["before", "after", "count", "notes", "follow"] {
        assert!(json.get(k).is_none(), "{k}");
    }
    assert_eq!(json["kind"], "cell");
    assert_eq!(json["status"], "ok");
}
