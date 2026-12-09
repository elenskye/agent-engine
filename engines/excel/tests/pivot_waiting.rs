//! 本来就设着「Excel 打开时刷新」的透视表：`excel_read`（读到它时）、`excel_calc`、`excel_pages` 说一句格子是
//! 旧的或空的，要用户在 Excel 里打开存一次；只提醒，不替它刷新。用假 Excel，不开真的。
#![cfg(feature = "samples")]

use engine_core::Cancel;
use engine_core::call::{LocalHost, Output};
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};

const NOTE: &str = "设成 Excel 打开时刷新、还没刷新";

/// 流水样本，`waiting` 时把「按地区」的缓存设成打开时刷新。每次一个新文件夹。
fn file(waiting: bool) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("engine-excel-waiting-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut bytes = engine_excel::samples::ledger_xlsx();
    if waiting {
        bytes = swapped(
            &bytes,
            "xl/pivotCache/pivotCacheDefinition1.xml",
            "r:id=\"rId1\"",
            "r:id=\"rId1\" refreshOnLoad=\"1\"",
        );
    }
    let path = dir.join("账.xlsx");
    std::fs::write(&path, bytes).unwrap();
    path
}

fn swapped(bytes: &[u8], name: &str, from: &str, to: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        let n = f.name().unwrap().to_string();
        if n == name {
            let xml = String::from_utf8(b).unwrap();
            assert!(xml.contains(from), "{name} 里没有 {from}");
            b = xml.replacen(from, to, 1).into_bytes();
        }
        parts.push((n, b));
    }
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    engine_excel::samples::zipped(&refs)
}

fn call(name: &str, file: &Path, mut args: Value) -> Output {
    args["file"] = json!(file.to_str().unwrap());
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    let toolkit = engine_excel::tools::toolkit_for(engine_excel::tools::Settings {
        office: engine_excel::Office::Fake,
        ..Default::default()
    });
    toolkit
        .call(name, &args, &host.ctx(&cancel))
        .unwrap_or_else(|e| panic!("{name} {args}: {e:?}"))
}

#[test]
fn reading_a_waiting_pivot_says_its_cells_are_old() {
    let f = file(true);
    let by_name = call(
        "excel_read",
        &f,
        json!({ "sheet": "透视", "table": "按地区" }),
    );
    assert!(by_name.text.contains(NOTE), "{}", by_name.text);
    assert!(by_name.text.contains("「按地区」"), "{}", by_name.text);
    // 读的行列碰到它也说；只读另一张透视表、别的表不说
    let by_range = call("excel_read", &f, json!({ "sheet": "透视", "rows": "3-7" }));
    assert!(by_range.text.contains(NOTE), "{}", by_range.text);
    let other = call(
        "excel_read",
        &f,
        json!({ "sheet": "透视", "table": "按产品" }),
    );
    assert!(!other.text.contains(NOTE), "{}", other.text);
    let data = call("excel_read", &f, json!({ "sheet": "流水" }));
    assert!(!data.text.contains(NOTE), "{}", data.text);
    // 没设刷新的不说
    let plain = call(
        "excel_read",
        &file(false),
        json!({ "sheet": "透视", "table": "按地区" }),
    );
    assert!(!plain.text.contains(NOTE), "{}", plain.text);
}

#[test]
fn calc_and_pages_mention_waiting_pivots() {
    let f = file(true);
    let calc = call("excel_calc", &f, json!({}));
    assert!(calc.text.contains(NOTE), "{}", calc.text);
    // 只算别的表时不说
    let only = call("excel_calc", &f, json!({ "sheet": "流水" }));
    assert!(!only.text.contains(NOTE), "{}", only.text);
    let pages = call("excel_pages", &f, json!({ "sheet": "透视" }));
    assert!(pages.text.contains(NOTE), "{}", pages.text);
    let pages = call("excel_pages", &f, json!({ "sheet": "流水" }));
    assert!(!pages.text.contains(NOTE), "{}", pages.text);
    let plain = call("excel_calc", &file(false), json!({}));
    assert!(!plain.text.contains(NOTE), "{}", plain.text);
}
