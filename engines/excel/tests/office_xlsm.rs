//! `.xlsm` 删表、复制表交给真 Excel 验一次（1.2.0 第 6 期，`docs/decisions/0017`「`.xlsm` 的验法」）：
//! 引擎删表、复制表后原样（不去掉宏）让 Excel 打开、在原处存一遍；读原件、引擎写的、Excel 存回的三份的 VBA 模块，
//! 别的模块的代码要一字不差。Excel 要修复、弹宏提示时卡在框上，到时限报错（就停下，请站主看）。
//!
//! 真实文件在 `ENGINE_EXCEL_REAL`（`local/excel`）的 `xlsm/` 下，只读；三份写进 `local/runs/v1.2.0/xlsm/`。
//! 要装着 Excel，标 `#[ignore]`，跑之前问站主，串行：
//! `cargo test -p engine-excel --features samples --test office_xlsm -- --ignored --test-threads=1`

#![cfg(all(target_os = "macos", feature = "samples"))]

use calamine::Reader;
use engine_excel::Open;
use engine_excel::sheets::{CopySheet, SheetEdit, edit};
use std::path::PathBuf;

fn real() -> Option<PathBuf> {
    std::env::var_os("ENGINE_EXCEL_REAL").map(PathBuf::from)
}

/// 模块名 → 代码。
fn modules(bytes: &[u8]) -> Vec<(String, String)> {
    let mut book = calamine::Xlsx::new(std::io::Cursor::new(bytes)).unwrap();
    let vba = book.vba_project().unwrap().expect("应有 VBA 工程");
    let mut out: Vec<(String, String)> = vba
        .get_module_names()
        .iter()
        .map(|n| (n.to_string(), vba.get_module(n).unwrap_or_default()))
        .collect();
    out.sort();
    out
}

/// 一个模块的代码去掉 `Attribute` 行和空白（Excel 存的时候会重排这些）。
fn code(text: &str) -> String {
    text.lines()
        .filter(|l| !l.trim_start().starts_with("Attribute "))
        .map(str::trim_end)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn sheet_names(bytes: &[u8]) -> Vec<String> {
    calamine::Xlsx::new(std::io::Cursor::new(bytes))
        .unwrap()
        .sheet_names()
        .to_vec()
}

/// 跑一份：`job` 是 (原件, 引擎的改法, 名字)；交回一段结论。
fn run(file: &str, what: &str, req: SheetEdit, excel: bool) -> String {
    let root = real().expect("ENGINE_EXCEL_REAL 没设");
    let original = std::fs::read(root.join("xlsm").join(file)).unwrap();
    let out_dir = root.join("../runs/v1.2.0/xlsm");
    std::fs::create_dir_all(&out_dir).unwrap();
    let stem = file.trim_end_matches(".xlsm");

    let open = Open::new(file);
    let result = edit(&original, &open, &req).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let ours = result.bytes.expect("应交回文件");
    std::fs::write(out_dir.join(format!("{stem}-{what}-engine.xlsm")), &ours).unwrap();

    if !excel {
        assert_eq!(
            modules(&original),
            modules(&ours),
            "引擎不该动 vbaProject.bin"
        );
        return format!(
            "{file} {what}：表 {:?} → {:?}；警告 {:?}",
            sheet_names(&original),
            sheet_names(&ours),
            result.warnings
        );
    }
    let saved = engine_excel::office::saved_as_is(&ours, "xlsm").unwrap_or_else(|e| {
        panic!("{file} {what}：Excel 打不开（看屏幕上有没有修复或宏的提示框）：{e}")
    });
    std::fs::write(out_dir.join(format!("{stem}-{what}-excel.xlsm")), &saved).unwrap();

    let (a, b, c) = (modules(&original), modules(&ours), modules(&saved));
    assert_eq!(a, b, "引擎不该动 vbaProject.bin");
    let names = |m: &[(String, String)]| m.iter().map(|x| x.0.clone()).collect::<Vec<_>>();
    // Excel 存回的：原来的模块（被删的表的表模块除外）代码不变
    let mut lines = vec![format!(
        "{file} {what}：表 {:?} → {:?}；模块 {:?} → Excel 存回 {:?}；警告 {:?}",
        sheet_names(&original),
        sheet_names(&saved),
        names(&a),
        names(&c),
        result.warnings
    )];
    for (n, text) in &a {
        match c.iter().find(|x| &x.0 == n) {
            Some((_, t)) if code(t) == code(text) => {}
            Some(_) => lines.push(format!("模块 {n} 的代码变了")),
            None => lines.push(format!("模块 {n} 不见了")),
        }
    }
    lines.join("\n")
}

fn delete(sheet: &str) -> SheetEdit {
    SheetEdit {
        delete: vec![sheet.into()],
        ..SheetEdit::default()
    }
}

fn copy(sheet: &str, name: &str) -> SheetEdit {
    SheetEdit {
        copy: vec![CopySheet {
            sheet: sheet.into(),
            name: name.into(),
            after: None,
        }],
        ..SheetEdit::default()
    }
}

fn all(excel: bool) -> Vec<String> {
    let mut report = vec![];
    for file in ["vba.xlsm", "SimpleMacro.xlsm"] {
        report.push(run(file, "delete", delete("Sheet2"), excel));
        report.push(run(file, "copy", copy("Sheet1", "Copy1"), excel));
    }
    report
}

/// 不开 Excel：引擎删表、复制表都放行、带提醒，VBA 工程一个字节不动。
#[test]
#[ignore]
fn xlsm_engine_side() {
    if real().is_none() {
        eprintln!("ENGINE_EXCEL_REAL 没设，跳过");
        return;
    }
    let report = all(false);
    eprintln!("{}", report.join("\n"));
    assert!(report.iter().all(|r| r.contains("宏")), "{report:?}");
}

#[test]
#[ignore]
fn xlsm_delete_and_copy_open_in_excel() {
    if real().is_none() {
        eprintln!("ENGINE_EXCEL_REAL 没设，跳过");
        return;
    }
    let report = all(true);
    eprintln!("{}", report.join("\n\n"));
    assert!(
        !report.iter().any(|r| r.contains("代码变了")),
        "{}",
        report.join("\n")
    );
}
