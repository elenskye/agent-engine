# engine-excel

表格引擎（Rust 库 + 给 Agent 的工具包，命令行是仓库根的 `engine`）。App 把 Excel 或 CSV 交进来，拿回带单元格地址的值和公式、查到的行、找到的位置、改好或新建的文件；表格处理只维护这一份，界面、确认卡片、文件权限、业务数据各 App 自己管。

## 能做的

读、查、找（.xlsx、.xlsm、CSV、TSV、.xls、.xlsb、.ods、Excel 2003 XML、Numbers），改和新建（格子、行列、格式、工作表、图表、图片、表格对象和透视表），借本机 Excel 算值、出页图。.xlsx、.xlsm、CSV、TSV 可改，别的只读。改的工具只交回新文件的字节，写出后独立核对；引擎不算公式。各工具见 `docs/design.md` §1。

- **图片** `image::image` / `excel_image`：插入本机图片（PNG、JPEG、GIF 原样，只去掉拍摄位置；HEIC、WebP、TIFF、BMP、SVG 经 engine-image 转，照片转正），换成新文件，删图；列出在概况里（`image::list` 也能单独列）。

## App 怎么引用

钉 tag：

```toml
[dependencies]
engine-excel = { git = "https://github.com/elenskye/agent-engine", tag = "v<版本>" }
```

工具包怎么接、能覆盖什么见 `docs/toolkit.md`。

## 命令行

```bash
engine describe excel_read
engine call excel_read '{"file":"预算.xlsx","sheet":"预算 表","rows":"1-50"}'
engine call excel_edit '{"file":"预算.xlsx","ops":[{"action":"set_cell","sheet":"预算 表","cell":"B3","value":"3200"}],"check_only":true}'
```

## 开发

```bash
./scripts/check.sh excel   # 在仓库根跑
```

样本：`cargo run --features samples --example excel_samples`（写到 `samples/out/`），借 Excel 转的固定样本见 `samples/README.md`。真实文件的核对：

```bash
ENGINE_EXCEL_REAL=$PWD/../../local/excel cargo test --release --features samples --test real -- --ignored --nocapture --test-threads=1
```

加 `ENGINE_EXCEL_NUMBERS=1` 才读 .numbers（会借本机 Numbers 导出）。Linux 编译检查：`cargo check --target aarch64-unknown-linux-gnu --all-targets --features samples`。

设计见 `docs/design.md`，接线见 `docs/toolkit.md`，为什么见 `docs/decisions.md`。
