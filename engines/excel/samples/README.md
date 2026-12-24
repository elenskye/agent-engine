# 样本

三套，用法见 `docs/design.md` §11。

## 代码生成的（`src/samples/`，feature `samples`）

`cargo run --features samples --example excel_samples` 写到 `samples/out/`（不提交）；加 `--big` 再写一份 10 万行 × 10 列的大表，`examples/measure.rs` 拿它量时间和内存（`docs/decisions.md`「大表」）。每份里有什么写在 `src/samples/` 各函数的注释里。清单的例子和测试按样本里的行数、地址算，改样本要一起改。

- `pivot` 是代码拼的，交给真 Excel 可能要修复，真 Excel 的验收用 `tests/office_tables.rs` 里 `excel_create` 新建的表。
- 改了样本：`ENGINE_EXCEL_BLESS=1 cargo test --features samples --test baseline` 重存旧代码的对照，标了 `to_excel` 的再跑一遍 `scripts/fixed-samples.sh`。

## 借 Excel 转的固定样本（`fixed/`，提交）

纯 Rust 写不出 .xls、.xlsb，Excel 存的 .xlsx、.ods 也和代码拼的不一样，所以借本机的 Excel 另存一份提交进来。都是从上面生成的样本转的，没有许可证问题。

- 怎么转：`scripts/fixed-samples.sh`（坑写在脚本注释里；现在这份用 Microsoft Excel 16.115.2 转的）。Excel 的沙盒对每份文件弹一次「Grant Access」，要站主点。
- 哪几份：`platform`、`kinds`、`structure`、`date1904`、`empty`，各 4 种格式；另有 `locked.xlsx`：`platform` 加了打开密码（测试用的密码 `engine-excel-test`），只用来测「打不开」。`gallery` 只要 .xlsx（`tests/office_visuals.rs` 用，`scripts/fixed-samples.sh xlsx/gallery.xlsx` 转，多出的 .xls、.xlsb、.ods 删掉）。
- Pomelo 的 `budget` 不转：它的 `calcChain.xml` 用了占位的命名空间，Excel 要修复才打得开。`markers`、`odd`、`recalc` 也不转（壳部件、怪写法 Excel 会修掉）。
- 文件里带着 Excel 写的作者名和保存时的路径，原样提交（`docs/decisions.md`「样本」）。

读的核对：`.xlsx` 和 calamine 逐格比（`tests/read.rs`）；`.xls`、`.xlsb`、`.ods` 读出的值和 Excel 存的 .xlsx 逐格比（`tests/old_formats.rs`，差别见 `docs/decisions.md`「读」）。

**Numbers**（`platform`、`structure`、`date1904` 的 `.numbers`）：`scripts/numbers-samples.sh` 借本机 Numbers 把 Excel 存的 .xlsx 另存成 .numbers。和 .xlsx 原件比：`tests/old_formats.rs` 的 `numbers_files_through_numbers`（要 `ENGINE_EXCEL_NUMBERS=1`）。

## 真实文件（`local/`，不提交）

站主的副本，或公开下载的测试文件（来源记在 `local/excel/SOURCES.md`）。核对见 `tests/real.rs`、`tests/baseline.rs` 开头。
