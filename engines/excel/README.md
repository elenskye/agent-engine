# engine-excel

表格引擎（Rust 库 + 给 Agent 的工具包 + 命令行）。App 把 Excel 或 CSV 交进来，拿回带单元格地址的值和公式、查到的行、找到的位置、改好或新建的文件；表格处理只维护这一份，界面、确认卡片、文件权限、业务数据各 App 自己管。


## 能做的

- **认格式**：.xlsx / .xlsm、CSV / .tsv（编码自己认，GBK、Big5、UTF-16 都行）、.xls / .xlsb / .ods、Excel 2003 的 XML 表格、Numbers（macOS 上借装着的 Numbers 导出）；冒充 .xls 的网页报 `web_page`。
- **概况** `Book::outline` / `excel_outline`：每张表的大小、猜的表头、隐藏、保护、合并、数组公式、不能改的地方、图表页。
- **读与查** `Book::read` / `excel_read`：按物理行号读（大表流式读，读到要的那行就停），`cells` 带地址、写出公式和上次的结果，`table` 是 Markdown 表格；`where` 按条件查（数、日期、百分比按数比，文字不分大小写、简繁、全角半角），太长分段接着读。
- **找** `Book::find` / `excel_find`：整句在一格里，按词在同一行里；交回表名、单元格、表头和行名、同一行的前后文；日期、百分比按显示的找，也能找公式；隐藏的表行列也找、标出来。
- **改** `edit::edit` / `excel_edit`：改 .xlsx、.xlsm、CSV、TSV 的格子或增删行。行号按修改前的位置写，`check_only` 可先预览。有一处被拒绝，整批都不生成文件。
- **建** `edit::create` / `excel_create`：按所给的工作表和行新建 .xlsx，第一行为表头。改与建成功生成的文件均作为附件返回，由调用方保存。
- **工作表** `sheets::edit` / `excel_sheet`：新建、删除、改名、挪动、隐藏、取消隐藏、复制 .xlsx、.xlsm 的工作表；改名时公式、名称、图表里的表名跟着改，被用到的表不让删。
- **整张的文字**：`Book::grid`（知识库分段用）、`Book::text`（Pith 取正文用）。

列和表、格式、图表在后两期，见仓库根的 `ROADMAP.md`「1.1.0」。

## App 怎么引用

钉 tag：

```toml
[dependencies]
engine-excel = { git = "https://github.com/elenskye/agent-engine", tag = "v1.0.0" }
```

工具包怎么接、能覆盖什么、结果和 `data` 的样子见 `docs/toolkit.md`。

## 命令行

```bash
engine tools
engine describe excel_read
engine call excel_read '{"file":"预算.xlsx","sheet":"预算 表","rows":"1-50"}'
engine call excel_find '{"file":"预算.xlsx","query":"房租 3000"}'
engine call excel_edit '{"file":"预算.xlsx","changes":[{"sheet":"预算 表","cell":"B3","value":"3200"}],"check_only":true}'
engine call excel_create '{"name":"预算","sheets":[{"name":"支出","rows":[["项目","金额"],["房租","3000"]]}]}'
```

## 开发

```bash
./scripts/check.sh excel   # 在仓库根跑
```

样本：`cargo run --features samples --example excel_samples`（写到 `samples/out/`），借 Excel 转的固定样本见 `samples/README.md`。真实文件的核对：

```bash
ENGINE_EXCEL_REAL=$PWD/../../local/excel cargo test --release --features samples --test real -- --ignored --nocapture
```

加 `ENGINE_EXCEL_NUMBERS=1` 才读 .numbers（会借本机 Numbers 导出）。Linux 编译检查：`cargo check --target aarch64-unknown-linux-gnu --all-targets --features samples`。

规则见根上的 `CLAUDE.md` 和本目录的 `CLAUDE.md`。
