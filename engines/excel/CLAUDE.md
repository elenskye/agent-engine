# engines/excel（engine-excel）

表格引擎：读（值、公式和上次的结果、日期和百分比，按单元格地址给模型）、大表按需查、找、改单元格、查找替换、填充、排序、增删行列、新建工作簿、设格式（连合并、条件格式、数据验证、筛选）、备注和超链接、管工作表和定义的名称、图表（新建、改、删）、表格对象和透视表、图片（插入、替换、删）。**公式交给 Excel**：引擎从不算公式。.xlsx、.xlsm、CSV、TSV 可改；.xls、.xlsb、.ods、Excel 2003 XML、Numbers 只读。界面、确认卡片、文件权限、业务数据归调用方。根上的 `CLAUDE.md` 照样守，这里只写本引擎自己的。

- **依赖**：`zip`、`quick-xml` 读写 .xlsx（没改的部件按原压缩字节复制，没改的格子留原 XML）；`calamine` 读 .xls、.xlsb、.ods，也是写出后独立核对用的另一个读法；`encoding_rs` + core 的编码识别读 CSV。不引会整份重写文件的库（`umya-spreadsheet`、`rust_xlsxwriter` 这类）。
- **Mac 专属的**：Numbers（借本机 Numbers 导出，没装就说明读不了）；借本机 Excel 重算、出页图（`excel_calc`、`excel_pages`、`recalc`，走 core 的槽位，页图由 engine-pdf 画，engine-pdf 只在 Mac 上依赖；没装就说算不了）。别的全是纯 Rust。
- **借 Excel**：交给它的是去掉宏、去掉 calcChain 的副本（`office.rs`），改、建交回的仍是引擎写的字节。测试和清单的例子用假 Excel（`office/fake.rs`，feature `samples`），不开真 Excel；真 Excel 的验收（`tests/office*.rs`，`#[ignore]`，串行；`.xlsm` 的那份原样交、宏强制禁用，用 `office::saved_as_is`）只交 Excel 存过的 `samples/fixed/` 和引擎新建的表：代码拼的样本 Excel 要修复，修复框会弹在用户屏幕上。跑之前先问站主。
- **位置约定**（读、查、find、改共用）：
  - **表**：按表名。只有一张表时可以不写，名字大小写不同也认。CSV 只有一张表，名字取文件名。
  - **格子**：Excel 的地址（`B3`），行号、列字母都是文件里的物理位置；CSV 也用这套。隐藏的行照样占号，读的时候标出来。
  - **表头**：每张表猜一个表头行（跳过只有一格的标题行，取前 10 行里第一个大半是文字的行），参数 `header_row` 可以改。find 和查询的结果带这一格的列名和行名。
  - **改动用读到的编号**：一次提交的几处改动，行号、列字母都按改之前读到的写。
- **改文件**：只交回新文件的字节。一批一起过，有一处被拒绝就不交文件；预览也生成、也核对。工作簿去掉 `calcChain.xml`、要求 Excel 打开时全量重算。**核对用另一种办法**：calamine 重读新旧两份，预期由 `verify.rs`、`verify/` 自己从请求算，不许调用写入器（`edit/ooxml`、`format/write`、`sheets` 的写出、`chart` 的写出）的函数，`tests/rules.rs` 守着；核对不过不交文件。宏、外部链接、数据连接只原样保留，不执行、不跟随。CSV、TSV 按字节区间改，原编码、分隔符、换行和没改的记录照旧。
- **和 Pomelo 旧写法的对照**（`tests/fixtures/edit/`，两个逐字节的测试）只加不改；有意不一样的行为先记进那里的 `README.md`。
- **真实文件**：`local/excel/`（`xlsx/`、`xlsm/`、`csv/`、`old/`，来源见 `local/excel/SOURCES.md`）。批量核对 `tests/real.rs`、借 Excel 的验收标 `#[ignore]`，`ENGINE_EXCEL_REAL` 指过去，`--test-threads=1` 手动跑（命令在 `tests/real.rs` 开头）。
- **检查**：`./scripts/check.sh excel`（默认、`samples`）。
- **代码摆法**：改文件的工具，入口和写入器在一个目录（`edit/`：`ooxml/`、`csv.rs`；`format/write/`；`sheets/`；`chart/`；`table/`；`image/`），各入口共用 `edit::guarded`（大小、认格式、写、核对、预览去掉字节）；写入器的包读法和重新打包在 `pkg.rs`（读部件时经 `xmlns.rs` 去掉主命名空间的前缀）；复制表带的对象在 `sheets/copy.rs`。核对都在 `verify/`（读入的 `read.rs`、设格式的 `format.rs`、列宽的 `columns.rs`、规则公式的 `rules.rs`……），自己的包读法在 `verify/pkg.rs`，不用 `crate::pkg`（`tests/rules.rs` 守着）；去前缀的另一份在 `verify/plain.rs`，复制带对象的核对在 `verify/copy.rs`。XML 小工具和三棵小元素树在 `xml.rs`、`xml/`；表上的对象（条件格式、数据验证、备注、超链接、筛选、名称）的读法在 `objects.rs`；图表和图片共用的 drawing 读写在 `drawing.rs`，结构化引用的改写在 `structured.rs`；样本在 `samples/`；分步记时在 `steps.rs`（`ENGINE_EXCEL_STEPS=1`，只在 feature `samples` 下有）。借 Excel 的：`office.rs`（备副本、AppleScript）、`calc.rs`（重算后比对、改后对应行列）、`pages.rs`（页码、画页图）。
- 设计稿 `docs/design.md`，接线说明 `docs/toolkit.md`，选型 `docs/decisions/`，工具清单 `tools/*.json`。
