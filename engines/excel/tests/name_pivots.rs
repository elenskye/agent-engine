//! 定义的名称作透视表数据源时：改名跟进透视缓存的 `worksheetSource name`，删它被拒。
#![cfg(feature = "samples")]

use engine_excel::sheets::{SheetEdit, edit};
use engine_excel::{Book, Open, samples};
use serde_json::json;
use std::io::{Cursor, Read};

fn open() -> Open<'static> {
    Open::new("t.xlsx")
}

/// 所有透视缓存定义的 XML。
fn caches(data: &[u8]) -> Vec<String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(data)).unwrap();
    let names: Vec<String> = (0..zip.len())
        .map(|i| zip.by_index(i).unwrap().name().unwrap().to_string())
        .filter(|n| n.starts_with("xl/pivotCache/pivotCacheDefinition"))
        .collect();
    names
        .iter()
        .map(|n| {
            let mut s = String::new();
            zip.by_name(n).unwrap().read_to_string(&mut s).unwrap();
            s
        })
        .collect()
}

fn req(v: serde_json::Value) -> SheetEdit {
    serde_json::from_value(v).unwrap()
}

#[test]
fn renaming_a_pivot_source_name_follows_into_the_cache() {
    let data = samples::ledger_xlsx();
    // 样本里「按产品」的数据源是定义的名称「流水区」
    assert!(
        caches(&data).iter().any(|c| c.contains("name=\"流水区\"")),
        "{:?}",
        caches(&data)
    );
    let out = edit(
        &data,
        &open(),
        &req(json!({ "names": [{ "name": "流水区", "to": "全部流水" }] })),
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    let new = out.bytes.unwrap();
    let after = caches(&new);
    assert!(
        after.iter().any(|c| c.contains("name=\"全部流水\"")),
        "{after:?}"
    );
    assert!(!after.iter().any(|c| c.contains("流水区")), "{after:?}");
    // 另一个透视表的数据源是表加范围，不动
    assert!(
        after.iter().any(|c| c.contains("sheet=\"流水\"")),
        "{after:?}"
    );
    let text = Book::open(&new, &open()).unwrap().outline().unwrap().text();
    assert!(
        text.contains("「全部流水」（定义的名称 = 流水!$A$1:$E$13）"),
        "{text}"
    );
}

#[test]
fn deleting_a_name_a_pivot_uses_is_refused() {
    let data = samples::ledger_xlsx();
    let out = edit(
        &data,
        &open(),
        &req(json!({ "names": [{ "name": "流水区", "delete": true }] })),
    )
    .unwrap();
    assert!(out.bytes.is_none());
    let why = out.rejected.join("\n");
    assert!(why.contains("透视"), "{why}");
}
