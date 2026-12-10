//! 请求、结果的序列化（`docs/design.md` §2）：每份清单每个例子的参数 → 请求 → JSON → 请求，相等；`EditResult` 来回。

use engine_excel::chart::ChartRequest;
use engine_excel::edit::{CreateRequest, Edit, EditResult, Item, Kind, Status};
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

#[test]
fn every_example_request_round_trips() {
    assert!(round::<Edit>("excel_edit") > 20);
    assert!(round::<CreateRequest>("excel_create") > 0);
    assert!(round::<FormatRequest>("excel_format") > 5);
    assert!(round::<SheetEdit>("excel_sheet") > 5);
    assert!(round::<ChartRequest>("excel_chart") > 3);
    assert!(round::<ImageRequest>("excel_image") > 1);
    assert!(round::<TableRequest>("excel_table") > 3);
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
