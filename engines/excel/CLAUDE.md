# engines/excel（engine-excel）

表格引擎：读（值、公式和上次的结果、日期和百分比，按单元格地址给模型）、大表按需查、找、改单元格、增删行、新建工作簿。后续计划见 `docs/plans/excel.md`。**公式交给 Excel**：引擎从不算公式。.xlsx、.xlsm、CSV、TSV 可改；.xls、.xlsb、.ods、Excel 2003 XML、Numbers 只读。界面、确认卡片、文件权限、业务数据归调用方。根上的 `CLAUDE.md` 照样守，这里只写本引擎自己的。

- **依赖**：`zip`、`quick-xml` 读写 .xlsx（没改的部件按原压缩字节复制，没改的格子留原 XML）；`calamine` 读 .xls、.xlsb、.ods，也是写出后独立核对用的另一个读法；`encoding_rs` + core 的编码识别读 CSV。不引会整份重写文件的库（`umya-spreadsheet`、`rust_xlsxwriter` 这类）。
- **Mac 专属的**：只有 Numbers（借本机 Numbers 导出，没装就说明读不了）。另有手动跑的验收：借本机 Excel 打开引擎写的文件、重算后读回。别的全是纯 Rust。
- **位置约定**（读、查、find、改共用）：
  - **表**：按表名。只有一张表时可以不写，名字大小写不同也认。CSV 只有一张表，名字取文件名。
  - **格子**：Excel 的地址（`B3`），行号、列字母都是文件里的物理位置；CSV 也用这套。隐藏的行照样占号，读的时候标出来。
  - **表头**：每张表猜一个表头行（跳过只有一格的标题行，取前 10 行里第一个大半是文字的行），参数 `header_row` 可以改。find 和查询的结果带这一格的列名和行名。
  - **改动用读到的编号**：一次提交的几处改动，行号都按改之前读到的写。
- **改文件**：整批预览，任何一处被拒绝即不交附件。工作簿去掉 `calcChain.xml`、要求 Excel 打开时全量重算；改后的工作簿用 calamine 独立核对，核对不过不交文件。宏、外部链接、数据连接只原样保留，不执行、不跟随。CSV 和 TSV 保留原编码、分隔符、换行和未改字段的引号写法。只交回新文件的字节。
- **真实文件**：`local/excel/`（`xlsx/`、`csv/`、`old/`，来源见 `local/excel/SOURCES.md`）。批量核对 `tests/real.rs`、借 Excel 的验收标 `#[ignore]`，`ENGINE_EXCEL_REAL` 指过去，手动跑。
- **检查**：`./scripts/check.sh excel`（默认、`samples`）。
- 设计稿 `docs/design.md`，接线说明 `docs/toolkit.md`，选型 `docs/decisions/`，工具清单 `tools/*.json`。
