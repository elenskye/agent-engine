# engine-excel

表格引擎（Rust 库 + 给 Agent 的工具包，命令行是仓库根的 `engine`）。App 把 Excel 或 CSV 交进来，拿回带单元格地址的值和公式、查到的行、找到的位置、改好或新建的文件；表格处理只维护这一份，界面、确认卡片、文件权限、业务数据各 App 自己管。

## 能做的

- **认格式**：.xlsx / .xlsm、CSV / .tsv（编码自己认，GBK、Big5、UTF-16 都行）、.xls / .xlsb / .ods、Excel 2003 的 XML 表格、Numbers（macOS 上借装着的 Numbers 导出）；冒充 .xls 的网页报 `web_page`。
- **概况** `Book::outline` / `excel_outline`：每张表的大小、猜的表头、隐藏、保护、合并、数组公式、不能改的地方、图表页、表格对象、透视表、图表和图片；写了 `sheet` 再列条件格式、数据验证、备注、超链接、筛选和定义的名称。
- **读与查** `Book::read` / `excel_read`：按物理行号读（大表流式读，读到要的那行就停），`cells` 带地址、写出公式和上次的结果，`table` 是 Markdown 表格；`where` 按条件查（数、日期、百分比按数比，文字不分大小写、简繁、全角半角），太长分段接着读；`table` 参数只读一个表格对象或透视表。
- **找** `Book::find` / `excel_find`：整句在一格里，按词在同一行里；交回表名、单元格、表头和行名、同一行的前后文；日期、百分比按显示的找，也能找公式；隐藏的表行列也找、标出来。
- **改** `edit::edit` / `excel_edit`：改 .xlsx、.xlsm、CSV、TSV 的格子、查找替换，增删行、增删列（公式、合并格、条件格式、定义的名称、图表、表格对象、透视表跟着移）；.xlsx、.xlsm 还能填充、排序、加改删备注和超链接。位置按修改前读到的写，`check_only` 可先预览。有一处被拒绝，整批都不生成文件。
- **建** `edit::create` / `excel_create`：按所给的工作表和行新建 .xlsx，第一行为表头。
- **格式** `format::format` / `excel_format`：数字格式、字体、底色、对齐、边框、列宽、行高、冻结，合并和拆开、条件格式、数据验证、筛选；值和公式不动。
- **工作表** `sheets::edit` / `excel_sheet`：新建、删除、改名、挪动、隐藏、取消隐藏、复制（图表、图片、备注、表格对象一起复制）；加、改、改名、删定义的名称；改名时公式、名称、图表里的表名跟着改，被用到的表不让删。
- **图表** `chart::chart` / `excel_chart`：新建、改、删柱形图、条形图、折线图、饼图、面积图、散点图和组合图（次坐标轴），设轴标题、图例、数据标签、系列颜色、数字格式；列出在概况里（`chart::list` 也能单独列）。
- **表格对象和透视表** `table::table` / `excel_table`：新建、改、删表格对象，新建、删数据透视表。
- **图片** `image::image` / `excel_image`：插入本机的 PNG、JPEG、GIF，换成新文件，删图；列出在概况里（`image::list` 也能单独列）。
- **借本机 Excel**（只在 Mac 上）：`calc::calc` / `excel_calc` 重算整份、列出公式算好的值和错误值；`pages::pages` / `excel_pages` 按打印的样子出页图；读、找、改、建的 `recalc: true` 先重算。
- **整张的文字**：`Book::grid`（知识库分段用）、`Book::text`（取正文用）。

改、建、设格式、动工作表、图表、表格对象和图片都只交回新文件的字节（附件），写出后用另一种读法独立核对，不过就不交；存到哪由调用方定。**公式交给 Excel**：引擎不算公式，写过的文件打开时由 Excel 重算。

## App 怎么引用

钉 tag：

```toml
[dependencies]
engine-excel = { git = "https://github.com/elenskye/agent-engine", tag = "v<版本>" }
```

工具包怎么接、能覆盖什么见 `docs/toolkit.md`；结果的字段见清单的 `result_schema`（`engine describe`）。

## 命令行

```bash
engine tools
engine describe excel_read
engine call excel_read '{"file":"预算.xlsx","sheet":"预算 表","rows":"1-50"}'
engine call excel_find '{"file":"预算.xlsx","query":"房租 3000"}'
engine call excel_edit '{"file":"预算.xlsx","ops":[{"action":"set_cell","sheet":"预算 表","cell":"B3","value":"3200"}],"check_only":true}'
engine call excel_format '{"file":"预算.xlsx","sheet":"预算 表","ops":[{"action":"format_cells","range":"B3:B5","number_format":"#,##0"}],"check_only":true}'
engine call excel_create '{"name":"预算","sheets":[{"name":"支出","rows":[["项目","金额"],["房租","3000"]]}]}'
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

规则见根上的 `CLAUDE.md` 和本目录的 `CLAUDE.md`；设计 `docs/design.md`，决定 `docs/decisions.md`。
