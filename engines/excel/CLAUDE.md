# engines/excel（engine-excel）

表格引擎：读（值、公式和上次的结果、日期和百分比，按单元格地址给模型）、大表按需查、找、改、新建、设格式、工作表和名称、图表、图片、表格对象和透视表，借本机 Excel 算值、出页图。**公式交给 Excel**：引擎从不算公式。.xlsx、.xlsm、CSV、TSV 可改；.xls、.xlsb、.ods、Excel 2003 XML、Numbers 只读。根上的 `CLAUDE.md` 照样守，这里只写本引擎自己的。

- **依赖**：`zip`、`quick-xml` 读写 .xlsx（没改的部件按原压缩字节复制，没改的格子留原 XML）；`calamine` 读 .xls、.xlsb、.ods，也是写出后独立核对用的另一个读法；core 的编码识别读 CSV。不引会整份重写文件的库（`umya-spreadsheet`、`rust_xlsxwriter` 这类）。
- **Mac 专属的**：Numbers（借本机 Numbers 导出）；借本机 Excel 重算、出页图（走 core 的槽位，页图由 engine-pdf 画，engine-pdf 只在 Mac 上依赖）。别的全是纯 Rust。
- **借 Excel**：交给它的是去掉宏、去掉 calcChain 的副本，改、建交回的仍是引擎写的字节。测试和清单的例子用假 Excel（feature `samples`），不开真 Excel。真 Excel 的验收（`tests/office*.rs`，`#[ignore]`，串行）只交 Excel 存过的 `samples/fixed/` 和引擎新建的表：代码拼的样本 Excel 要修复，修复框会弹在用户屏幕上。跑之前先问站主。
- **位置约定**（读、查、find、改共用）：
  - **表**：按表名。只有一张表时可以不写，名字大小写不同也认。CSV 只有一张表，名字取文件名。
  - **格子**：Excel 的地址（`B3`），行号、列字母都是文件里的物理位置；CSV 也用这套。隐藏的行照样占号，读的时候标出来。
  - **表头**：每张表猜一个表头行，`header_row` 能改。find 和查询的结果带这一格的列名和行名。
  - **改动用读到的编号**：一次提交的几处改动，行号、列字母、表名、图和图片的编号都按改之前读到的写。
- **改文件**：只交回新文件的字节。一批一起过，有一处被拒绝就不交文件；预览也生成、也核对。工作簿去掉 `calcChain.xml`、要求 Excel 打开时全量重算。**核对用另一种办法**：核对在 `src/verify/`，预期自己从请求算，不许调写入器（`tests/rules.rs` 守着）；核对不过不交文件。宏、外部链接、数据连接只原样保留，不执行、不跟随。CSV、TSV 按字节区间改，原编码、分隔符、换行和没改的记录照旧。
- **代码摆法**：改文件的入口和写入器按工具分目录（`src/edit/`（.xlsx 的在 `edit/ooxml/`）、`src/format/`、`src/sheets/`、`src/chart/`、`src/image/`、`src/table/`），共用同一个外壳；核对都在 `src/verify/`，有自己的包读法；借 Excel 在 `src/office/`；样本在 `src/samples/`。
- **和 Pomelo 旧写法的对照**（`tests/fixtures/edit/`、`tests/fixtures/baseline/`）只加不改；有意不一样的行为先记进那里的 `README.md`、`DIFF.md`。
- **真实文件**：`local/excel/`（`xlsx/`、`xlsm/`、`csv/`、`old/`，来源见 `local/excel/SOURCES.md`）。批量核对 `tests/real.rs`、借 Excel 的验收标 `#[ignore]`，`ENGINE_EXCEL_REAL` 指过去，`--test-threads=1` 手动跑（命令在 `tests/real.rs` 开头）。
- **检查**：`./scripts/check.sh excel`（默认、`samples`）。
- 设计 `docs/design.md`，决定 `docs/decisions.md`，接线说明 `docs/toolkit.md`，工具清单 `tools/*.json`。
