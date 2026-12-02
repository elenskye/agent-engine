//! 把代码生成的样本写到 `samples/out/`：`cargo run --features samples --example excel_samples`。
//! 加 `--big` 再写一份 10 万行 × 10 列的大表（`xlsx/big.xlsx`，约十几 MB）。

use std::path::Path;

fn main() {
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/out");
    let mut all = engine_excel::samples::all();
    if std::env::args().any(|a| a == "--big") {
        all.push(engine_excel::samples::Sample {
            path: "xlsx/big.xlsx",
            bytes: engine_excel::samples::big_xlsx(100_000, 10),
            to_excel: false,
        });
    }
    // 要借 Excel 转固定样本的，列给 scripts/fixed-samples.sh
    let to_excel: Vec<&str> = all.iter().filter(|s| s.to_excel).map(|s| s.path).collect();
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("to-excel.txt"), to_excel.join("\n") + "\n").unwrap();
    for s in &all {
        let path = out.join(s.path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &s.bytes).unwrap();
        println!("{}（{} 字节）", s.path, s.bytes.len());
    }
}
