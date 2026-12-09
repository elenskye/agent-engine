//! 几个测试共用的：对照文件的读法、和 Pomelo 有意不同的地方、样本清单；和旧代码逐格比在 `compare.rs`。
#![allow(dead_code)]

use std::path::{Path, PathBuf};

/// 对照文件里一节的内容。
pub fn section<'a>(saved: &'a str, title: &str) -> Option<&'a str> {
    let start = saved.find(&format!("## {title}\n"))? + title.len() + 4;
    let end = saved[start..]
        .find("\n## ")
        .map_or(saved.len(), |i| start + i);
    Some(saved[start..end].trim_end_matches('\n'))
}

/// 和 Pomelo 不一样、而且是有意的（每条的原因见 DIFF.md）：(样本, 表, 行号, Pomelo 的, 本引擎的)。行号 0 是 outline。
pub const EXPECTED: &[(&str, &str, u32, &str, &str)] = &[
    (
        "xlsx/kinds.xlsx",
        "格子",
        23,
        "23：A=没存结果的公式 | B==SUM(B6:B7)",
        "23：A=没存结果的公式 | B==SUM(B6:B7)（结果待 Excel 重算）",
    ),
    (
        "xlsx/kinds.xlsx",
        "格子",
        32,
        "32：A=序号 1（1900-01-01） | B=1899-12-31",
        "32：A=序号 1（1900-01-01） | B=1900-01-01",
    ),
    (
        "xlsx/kinds.xlsx",
        "格子",
        33,
        "33：A=序号 59（1900-02-28） | B=1900-02-27",
        "33：A=序号 59（1900-02-28） | B=1900-02-28",
    ),
    (
        "xlsx/kinds.xlsx",
        "格子",
        34,
        "34：A=序号 60（Excel 的 1900-02-29） | B=1900-02-28",
        "34：A=序号 60（Excel 的 1900-02-29） | B=1900-02-29",
    ),
    (
        "xlsx/date1904.xlsx",
        "日期",
        4,
        "4：A=序号 0 | B=00:00",
        "4：A=序号 0 | B=1904-01-01",
    ),
    (
        "xlsx/recalc.xlsx",
        "预算",
        4,
        "4：A=合计 | B==SUM(B2:B3)（结果 3120.5）",
        "4：A=合计 | B==SUM(B2:B3)（结果待 Excel 重算）",
    ),
    (
        "xlsx/odd.xlsx",
        "别的程序",
        0,
        "别的程序 2 行，到第 5 行、C 列（）",
        "别的程序 3 行，到第 5 行、C 列（）",
    ),
    ("xlsx/odd.xlsx", "别的程序", 1, "", "1：A=名字 | B=数量"),
    (
        "xlsx/odd.xlsx",
        "别的程序",
        2,
        "2：B= 42 ",
        "2：A=苹果 | B=42",
    ),
    (
        "xlsx/odd.xlsx",
        "别的程序",
        5,
        "5：B=2026-10-01T12:00:00 | C=跟在 B5 后面",
        "5：B=2026-10-01 12:00 | C=跟在 B5 后面",
    ),
    (
        "xlsx/tables.xlsx",
        "明细",
        0,
        "明细 5 行，到第 5 行、G 列（有表格对象，不能加行删行）",
        "明细 5 行，到第 5 行、G 列（）",
    ),
    (
        "xlsx/tables.xlsx",
        "清单",
        0,
        "清单 4 行，到第 4 行、B 列（有表格对象，不能加行删行）",
        "清单 4 行，到第 4 行、B 列（）",
    ),
    (
        "xlsx/pivot.xlsx",
        "数据",
        0,
        "数据 4 行，到第 4 行、C 列（有表格对象，不能加行删行）",
        "数据 4 行，到第 4 行、C 列（）",
    ),
    (
        "xlsx/pivot.xlsx",
        "透视",
        0,
        "透视 4 行，到第 6 行、B 列（有数据透视表，不能加行删行）",
        "透视 4 行，到第 6 行、B 列（）",
    ),
    (
        "xlsx/charts.xlsx",
        "销售",
        0,
        "销售 14 行，到第 15 行、C 列（有图表或图片，不能加行删行）",
        "销售 14 行，到第 15 行、C 列（）",
    ),
    (
        "xlsx/charts.xlsx",
        "汇总",
        0,
        "汇总 1 行，到第 1 行、B 列（有图表或图片，不能加行删行）",
        "汇总 1 行，到第 1 行、B 列（）",
    ),
    (
        "xlsx/objects.xlsx",
        "名单",
        0,
        "名单 9 行，到第 9 行、E 列（有批注，不能加行删行）",
        "名单 9 行，到第 9 行、E 列（）",
    ),
    (
        "xlsx/objects.xlsx",
        "扩展",
        0,
        "扩展 4 行，到第 4 行、A 列（有批注、扩展的条件格式，不能加行删行）",
        "扩展 4 行，到第 4 行、A 列（有扩展的条件格式、新式批注，不能加行删行）",
    ),
    (
        "xlsx/gallery.xlsx",
        "月度",
        0,
        "月度 13 行，到第 13 行、D 列（有图表或图片，不能加行删行）",
        "月度 13 行，到第 13 行、D 列（）",
    ),
    (
        "xlsx/gallery.xlsx",
        "散点",
        0,
        "散点 11 行，到第 11 行、B 列（有图表或图片，不能加行删行）",
        "散点 11 行，到第 11 行、B 列（）",
    ),
    (
        "xlsx/ledger.xlsx",
        "订单",
        0,
        "订单 4 行，到第 4 行、F 列（有表格对象，不能加行删行）",
        "订单 4 行，到第 4 行、F 列（）",
    ),
    (
        "xlsx/ledger.xlsx",
        "透视",
        0,
        "透视 6 行，到第 7 行、E 列（有数据透视表，不能加行删行）",
        "透视 6 行，到第 7 行、E 列（）",
    ),
];

/// 样本（生成的 + `samples/fixed/` 里借 Excel 转的）：(路径, 字节)。`fixed/locked.xlsx`（打不开）、`*.numbers`（要借
/// Numbers）、图片（`images/`，不是表格）不算。
pub fn all_samples() -> Vec<(String, Vec<u8>)> {
    let mut all: Vec<(String, Vec<u8>)> = engine_excel::samples::all()
        .into_iter()
        .filter(|s| !s.path.starts_with("images/"))
        .map(|s| (s.path.to_string(), s.bytes))
        .collect();
    let fixed = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/fixed");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&fixed)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        // .numbers 要借本机 Numbers 导出，只在手动测试里读（tests/old_formats.rs）
        .filter(|p| p.extension().is_some_and(|e| e != "md" && e != "numbers"))
        .filter(|p| {
            !p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("locked")
        })
        .collect();
    files.sort();
    for p in files {
        all.push((
            format!("fixed/{}", p.file_name().unwrap().to_string_lossy()),
            std::fs::read(&p).unwrap(),
        ));
    }
    all
}

/// 旧代码在这份样本上的输出（`tests/fixtures/baseline/`）。
pub fn saved(path: &str) -> String {
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/baseline")
        .join(format!("{}.txt", path.replace('/', "__")));
    std::fs::read_to_string(file).unwrap()
}

pub mod compare;
#[cfg(feature = "samples")]
pub mod zip;
