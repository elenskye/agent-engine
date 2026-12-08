# engine-excel 设计稿

> 依据站主 2026-11-26、11-27 定的事（`docs/decisions/0001`）和根 `CLAUDE.md`。工具清单的格式、调用上下文、命中类型照 engine-core 的设计稿（`core/docs/design.md`）。读、查、找（§2–§6）在 1.0.0 做完，改与建、格式、工作表、图表（§7）在 1.1.0 做完；1.2.0 分六期：算好的值和页图（§14）、概况列对象（§7.4、§7.5）、查找替换等（§7.6）、表格对象和透视表（§7.7）、图表补全和图片（§7.8）、收口（§7.9）。文中的「v0.2 Phase N」是并进 agent-engine 之前这个引擎自己的期号。

## 0. 从哪来、什么留在 App

引擎之前两家各写了一套（下表是搬之前的样子；两家换成引擎的先后见 §8）。

| | 读 | 查 | 改和建 | CSV | 旧格式 |
| --- | --- | --- | --- | --- | --- |
| **Pomelo** `youzi/excel.rs`（2,295 行，只用 `zip` + `quick-xml`，calamine 只在测试里当另一个读法） | `Book::open`、`outline`、`read_rows`、`merged_text`：按单元格地址读，`行号：列=值 \| …`；公式写成 `=B3*2（结果 6000）`；日期、百分比按格式写成人看得懂的样子；先列出不能改的地方 | `read_rows` 的 `from`、`to`、`keyword` | `plan_cell`、`plan_add`、`plan_delete`（每处先核对，给前后对照进卡片）→ `apply`（只重写动过的表；增删行时移公式、合并格、条件格式、数据验证、超链接、筛选、定义的名称）；`new_xlsx`、`clean_sheets`、`preview` | — | — |
| **Pomelo** `youzi/office.rs` 表格部分（约 180 行） | `read_table`：calamine 读 .xlsx、.xlsm、.xls、.ods，第一行当表头；去掉空行空列；格子压成一行、`\|` 换成 `/`、截到 200 字 | `table_query`（`pomelo_table`：按行号、含某字、某列等于某值；行号按数据行从 1 数，不算表头）；`table_segments`：200 行以内整表交给模型，再大只交表头和前 50 行 | — | `parse_csv`：看第一行，逗号或制表符；编码只认 UTF-8、UTF-16 | 经 calamine |
| **Pith** `research/content.rs` 表格部分（约 90 行） | `sheet_text`：calamine（0.38）读每张表，表名一行，下面每行用制表符隔开 | — | — | `csv_rows`：看前 6 行猜逗号、制表符、分号；`decode`：BOM → 声明的编码 → UTF-8 → 退到 GB18030 | `.xls` 经 calamine |

结论：
- .xlsx 的读、改、建取 **Pomelo `excel.rs`**：柚子正式版在用，写回保原样，增删行的移动做得全。
- 只读的格式（.xls、.xlsb、.ods）用 calamine，它同时是写出后独立核对的另一个读法。
- CSV 取 **Pith** 的分隔符猜法；编码照 engine-txt 的五步，Pith、Pomelo 的都不够（Pith 把 Big5 当 GB18030，Pomelo 不认 GBK）。
- 给模型读的写法有两种：Pomelo `excel.rs` 的带地址写法（要改的时候用），`office.rs` 的 Markdown 表格（读大表、进知识库用）。

留在 App、不进引擎的：
- Pomelo `skills/toolbox.rs` 的 `pomelo_excel` 外壳：能改哪些文件、确认卡片、勾选后写入；
- Pomelo `work.rs` 的提议和写入记录；
- 知识库分段（`table_segments` 的 6000 字一段、200 行的门槛）；
- Pith 下载时按内容类型分派（`sniff`）。

## 1. 工具清单

照 engine-core §1 的字段，一个工具一份 `tools/<名字>.json`，参数和例子以清单为准。「哪版」是 agent-engine 的版本。所有工具都在本机跑：`cost` 是 `local`，`confirm` 是 `never`。改文件的工具只交回新文件的字节（`writes: new_bytes`），写回原处还是另存由 App 定，所以不用确认。Pomelo 要先给用户看卡片，就把 `excel_edit` 的 `check_only` 默认值覆盖成 `true`。

| 工具 | 哪版 | 做什么 | 主要参数 | 结果 | 影响 |
| --- | --- | --- | --- | --- | --- |
| `excel_outline` | 1.0.0 | 一份表格的概况 | `file`、`encoding`（只对 CSV，三个读的工具都有）、`sheet`（只看一张表，1.2.0） | 每张表：名字、用到第几行第几列、有内容的行数、隐藏的、设了保护的、合并的格子、猜的表头行和列名、不能增删行的原因（`Fixed`：新式批注、表单控件、连着切片器或数据透视图的透视表、扩展的条件格式）、图表页；表格对象（名字、范围、列名、有没有表头行和汇总行、计算列）和透视表（名字、范围、数据源），1.1.0 起；每张图（编号、类型、标题、位置、数据范围），1.2.0 起（§7.4）；写了 `sheet` 再列条件格式、数据验证、备注、超链接、筛选和定义的名称，1.2.0 第 3 期（§7.5）；图片，1.2.0 第 5 期（§7.8）；整份是不是「结果待 Excel 重算」 | 只读 |
| `excel_read` | 1.0.0 | 按行读一张表，或按条件查大表 | `file`、`sheet`、`rows`（`"3-200"`）、`columns`（`"A-E"` 或列名）、`where`（条件，见 §5）、`view`（`cells` 带地址 / `table` Markdown 表格）、`limit`（默认 200 行，上限 1000）、`max_chars`（默认 20000，上限 100000）、`header_row`、`table`（表格对象或透视表的名字，1.1.0 起） | §3 的写法；太长就截在行边上，`next` 给接着读的参数 | 只读 |
| `excel_find` | 1.0.0 | 找一个词或一句话 | `file`、`query`、`sheets`、`range`（`"A1:F200"`）、`within`（`values` 默认 / `formulas` / `both`）、`max_hits`、`context`、`header_row` | engine-core 的 `Found<ExcelLoc>`；每处写成「表「预算」B3（金额 · 房租）」 | 只读 |
| `excel_edit` | 1.1.0 | 改格子、在某行后加行、删行、在某列后加列、删列；1.2.0 第 3 期加查找替换、填充、排序、备注、超链接（§7.6） | `file`、`changes`（`sheet`、`cell`、`value`）、`add_rows`（`sheet`、`after`、`rows`）、`delete_rows`（`sheet`、`rows`）、`add_cols`（`sheet`、`after` 列字母、`cols`、`from_row`）、`delete_cols`（`sheet`、`cols`）、`replace`、`fill`、`sort`、`notes`、`links`、`check_only`（默认 `false`） | 每处的前后对照、拒绝的原因、提醒（如合计范围扩进新行、新列）；整批通过且 `check_only=false` 时附新文件字节 | 新字节 |
| `excel_create` | 1.1.0 | 新建一个工作簿 | `name`、`sheets`（`name`、`rows`，第一行是表头） | 新文件的字节 + 预览 | 新字节 |
| `excel_format` | 1.1.0 | 数字格式、字体（加粗、斜体、下划线、字号、颜色）、底色、对齐、换行、边框、列宽、行高、冻结；1.2.0 第 3 期加合并、拆开、条件格式、数据验证、筛选 | `file`、`cells`（`sheet`、`range`（`B3`、`B2:D20`、`B:D`、`3:5`）+ 要改的样子）、`columns`（`cols`、`width`）、`rows`（`rows`、`height`）、`freeze`（`cell`，空串取消）、`merge`、`unmerge`、`conditional`、`validation`、`filter`、`check_only` | 每处改了什么、拒绝的原因、提醒；整批通过且 `check_only=false` 时附新文件字节（§7.1） | 新字节 |
| `excel_sheet` | 1.1.0 | 新建、删除、改名、挪动、隐藏、取消隐藏、复制工作表；1.2.0 加定义的名称（§7.2） | `file`、`add`（`name`、`after`、`rows`）、`delete`、`rename`（`sheet`、`to`）、`move`（`sheet`、`to`）、`hide`、`show`、`copy`（`sheet`、`name`、`after`）、`names`、`check_only` | 改了什么、拒绝的原因、提醒；整批通过且 `check_only=false` 时附新文件字节 | 新字节 |
| `excel_chart` | 1.1.0 | 新建、改、删柱形图、条形图、折线图、饼图（1.2.0 起列出归 `excel_outline`，§7.4）；1.2.0 第 5 期加面积图、散点图、组合图（次坐标轴）和轴标题、图例、数据标签、系列颜色、数字格式，组合里的图能删（§7.8） | `file`、`add`（`type`、`data`、`series_in`、`title`、`at`、`size`、`series`（`index`/`name` + `type`、`secondary`、`color`、`data_labels`）、`legend`、`axes`（`category`、`value`、`secondary` 各 `title`、`number_format`）、`data_labels`（`show`、`position`、`number_format`））、`edit`（`chart` 编号 + `title`、`data`、`series_in`、`type`、`series`、`legend`、`axes`、`data_labels`）、`delete`（`chart`）、`check_only` | 同 `excel_edit` | 新字节 |
| `excel_image` | 1.2.0 | 插入、替换、删表上的图片（本机的 PNG、JPEG、GIF 文件；列出在 `excel_outline`，§7.8） | `file`、`add`（`sheet`、`path`、`at`、`width`、`height`、`size`（`cols`、`rows`）、`name`、`alt`）、`replace`（`image` 编号 + `path`、`fit`（`box` / `ratio`））、`delete`（`image`）、`check_only` | 同 `excel_edit` | 新字节；另读 `path` 指的本机文件 |
| `excel_table` | 1.2.0 | 新建、改、删表格对象，新建、删数据透视表（§7.7） | `file`、`add_tables`（`sheet`、`range`、`name`、`header`、`style`、`totals_row`、`totals`）、`edit_tables`（`table` + `range`、`to`、`style`、`totals_row`、`totals`）、`delete_tables`（名字）、`add_pivots`（`source`、`name`、`sheet`、`cell`、`new_sheet`、`rows`、`columns`、`values`、`filters`、`group`）、`delete_pivots`（`pivot`、`sheet`）、`check_only`、`recalc` | 同 `excel_edit`；`recalc` 时另有透视表刷新后的格子 | 新字节 |
| `excel_calc` | 1.2.0 | 借本机 Excel 重算整份，列出公式格算好的值（§14） | `file`、`sheet`、`only_errors`、`limit`（默认 100，上限 1000）、`max_chars` | 一共几个公式格、几格出错、几格和文件里存的不一样；每格「「表」格子 =公式 → 值（文件里存的 X）」，出错的排最前 | 只读 |
| `excel_pages` | 1.2.0 | 借本机 Excel 按打印的样子排页，交回页图（§14） | `file`、`sheet`、`pages`（`"2-4"`，要和 `sheet` 一起）、`limit`（默认 4，上限 20）、`max_side`、`format`（`jpeg` / `png`） | 每张表几页；页图作附件（`预算-1.jpg`）；页上有 `##` 的标出来；没交完时 `next` 给接着要的 `sheet`、`pages` | 只读 |

- 改文件的七个工具（`excel_edit`、`excel_create`、`excel_format`、`excel_sheet`、`excel_chart`、`excel_image`、`excel_table`）的结果都有 `items`：每处改动一条，给 App 做确认卡片（1.2.0 第 6 期，§7.9）。
- `excel_read`、`excel_find`、`excel_edit`、`excel_create`、`excel_table` 有参数 `recalc`（默认 `false`，1.2.0）：借 Excel 重算后再读、再找，改完、建完把变了的公式格放进结果（§14）；`excel_table` 另把透视表刷新后的格子读回（§7.7）。
- 增删列并进 `excel_edit`（`add_cols`、`delete_cols`），和增删行一个写法（`docs/decisions/0008`）。
- 表格对象、透视表里的数据由 `excel_outline` 列出、`excel_read` 的 `table` 参数读；有表格对象的表能增删行（`docs/decisions/0011`）。1.2.0 第 4 期起：建、改、删归 `excel_table`，表格里增删列、改列名、有透视表的表增删行列归 `excel_edit`（§7.7，`docs/decisions/0015`）。

错误种类（除 engine-core 的通用种类外）：

| 种类 | 什么时候 | 给模型的下一步 |
| --- | --- | --- |
| `not_spreadsheet` | 不是表格文件 | 换文件 |
| `damaged` | 包或 XML 坏了 | 请用户在 Excel 里打开另存 |
| `locked` | 加了打开密码（加密的 .xlsx 是一个带 `EncryptedPackage` 的 OLE 文件） | 请用户去掉密码 |
| `no_sheet` | 没有这个名字的表 | 照提示里列出的表名重写 |
| `no_table` | `excel_read` 的 `table` 找不到这个名字的表格对象或透视表，或几张表上有同名的透视表 | 照提示里列出的名字重写，同名的透视表加 `sheet` |
| `bad_address` | 地址、行号范围、区域写错，或超出 Excel 的 1,048,576 行、16,384 列 | 写 `B3`、`"3-200"`、`"A1:F200"` 这样的 |
| `no_column` | 条件里的列名、列字母找不到 | 照提示里的表头重写，或改 `header_row` |
| `unknown_encoding` | 认不出 CSV 的编码 | 用 `encoding` 参数指定，如 `gbk`、`big5` |
| `web_page` | 其实是网页（HTML、存成网页的 .mht），常被网站存成 .xls | 用读网页的工具，或请用户在 Excel 里另存成 .xlsx |
| `read_only_format` | 要改 .xls、.xlsb、.ods、Numbers、Excel 2003 XML（CSV、TSV 能改，`docs/decisions/0005`） | 请用户另存成 .xlsx |
| `csv_no_format` | 给 CSV、TSV 设格式（纯文字存不了格式） | 请用户另存成 .xlsx，或用 `excel_create` 建一份再设 |
| `bad_condition` | `where` 的条件写错：`>` 这类没写哪一列，或没写和什么比 | 照提示改条件 |
| `verify_failed` | 写出后独立核对不过 | 不交文件；请用户在 Excel 里做 |
| `numbers_missing` | 要读 Numbers 文件，但这台 Mac 没装 Numbers | 请用户在 Numbers 里导出成 .xlsx |
| `cannot_recalc_format` | `excel_calc` 给了 CSV、TSV、Numbers、Excel 2003 XML（没有公式，或 Excel 借不了），或带宏的文件（§14） | 用 `excel_read` 读；带宏的请用户另存成不带宏的 .xlsx |
| `cannot_print_format` | `excel_pages` 给了 CSV、TSV、Numbers、Excel 2003 XML，或带宏的文件（§14） | 请用户另存成不带宏的 .xlsx |
| `bad_pages` | `pages` 写错、超出这张表的页数，或没写 `sheet` | 照提示里的页数重写 |
| `no_excel` | 不在 Mac 上，或没装 Excel | 告诉用户算不了；`recalc` 的四个工具照常交文件里存的值，不报错 |
| `excel_busy` | 别的调用正借着 Excel，等了 2 分钟还没轮到 | 过一会儿再试 |
| `excel_stuck` | Excel 没在时限内做完（多半停在修复、密码这类对话框上） | 请用户到 Excel 里关掉对话框再试 |
| `excel_failed` | Excel 打不开这份（要修复、要密码、格式不认）、没允许控制 Excel、导出没成功 | 照提示处理 |
| `render_failed` | Excel 导出的 PDF 画不出页图 | 请用户在 Excel 里看 |
| `numbers_failed` | 借 Numbers 导出没成功（没允许控制 Numbers、打不开、超时） | 照提示处理，或请用户在 Numbers 里导出成 .xlsx |

改的时候某一处做不了（设了保护、合并在别处、数组公式、这张表不能增删行列、公式写错、公式用到自己）不是错误：进结果的 `rejected`，一处一句原因，原因前面带上是哪一处（`表「数据」B2：…`、`表「汇总」第 1 行后加的行：…`、`表「数据」C 列后加的列：…`），整批不交文件（`docs/decisions/0007`）。

## 2. Rust 接口

全部同步，纯 Rust 部分可以跨线程。v0.2 Phase 2、3 定下的部分（读 .xlsx，流式，`docs/decisions/0003`）：

```rust
let book = Book::open(&bytes, &Open::new("预算.xlsx"))?;
    // Open { name, encoding, limits: Limits { max_file, max_part }, cancel: Option<&Cancel> }
    // 按内容认格式；只读工作簿、样式、共享字符串，格子要用时流式读。NotSpreadsheet / Damaged / Locked / TooLarge 分开报
book.sheets;                          // Vec<SheetInfo { name, kind, visibility }>
book.outline()?;                      // Outline：每张表读到尾、不留格子；.text() 给模型
book.read(&Read { sheet, rows, columns, filter, view, limit, max_chars, header_row })?;
    // Rows { rows, header_row, header, columns, matched, next, last_row, text }：读到要的最后一行就停
book.grid("预算")?;                   // Grid { first_col, last_col, header_row, rows: Vec<GridRow { row, hidden, cells }> }
                                      // .markdown_header()、.markdown_row(i)：和 table 视图同一套写法
book.text()?;                         // 纯文字：表名一行，每行制表符隔开（Pith 原来的样子；CSV 不写表名）
book.csv;                             // Option<CsvInfo { encoding, delimiter, newline }>（Phase 4）
numbers::installed();                 // 这台 Mac 装没装 Numbers（Phase 4；.numbers 由 Book::open 借它导出）
book.find(&Query::new("房租"), &FindScope { sheets, range, within, header_row })?;
                                      // Found<ExcelLoc>（Phase 5，§4、docs/decisions/0005）
tools::toolkit() / toolkit_with(limits);   // engine-core 的 Toolkit<Limits>：§1 的十二个工具
book.sheet("预算 表")?;               // 整张读进来：Sheet { rows: Vec<Row { row, hidden, cells }>, merged, arrays, … }
row.line();                           // cells 视图的一行：3：A=房租 | B=3000 | D==B3*2（结果 6000）
verify::against_calamine(&bytes, &book)?;   // Vec<Problem>：另一个读法逐格比值和公式
```

改与建（1.1.0）：

```rust
edit::edit(&bytes, &open, &request)?;             // EditResult { preview, rejected, warnings, items, bytes }；check_only 只预览；items 见 §7.9
edit::create_limited(&sheets, &limits, cancel)?;  // 新建 .xlsx，同一种结果；edit::create 用默认上限
format::format(&bytes, &open, &request)?;         // 设格式（§7.1）；format::look、format::layout 读现在的样子
sheets::edit(&bytes, &open, &request)?;           // 工作表（§7.2）
chart::list(&bytes, &open, sheet)?;               // 列出图表（§7.3）；book.outline() 里也有（§7.4）
chart::chart(&bytes, &open, &request)?;           // 新建、改、删图表（§7.3、§7.8）
table::table(&bytes, &open, &request)?;           // 表格对象、透视表（§7.7）
image::image(&bytes, &open, &request)?;           // 图片（§7.8；ImageRequest.files 带图片的字节）
book.tables()?; book.pivots()?;                   // 表格对象、透视表（TableInfo、PivotInfo）
verify::compare(&before, &after, &request, &open)?; // 独立核对改过的工作簿，edit 里已经调过
```

- `Value = Empty | Text | Number | Date { serial, time_only } | Percent | Bool | Error`：日期一律是 1900 年起算的序号（1904 年起算的已换算）。`Cell::display()` 是值的样子，`Cell::text()` 是带公式的写法（§3）。
- 读的结构只为读，不留原 XML；改文件另走一套保原样的读法（`docs/decisions/0002`）。
- `Edit` 收十组原坐标操作：`changes`、`replace`、`fill`、`sort`、`notes`、`links`、`add_rows`、`delete_rows`、`add_cols`、`delete_cols`。调用方可以先预览，再把选择的操作作为新请求提交。
- `Toolkit` 的构造参数（App 交一次）：文件大小上限（默认 50 MB，照 Pomelo）、每个部件解压后的上限（默认 500 MB，防压缩炸弹），就是 `Limits`。
- `Error` 枚举，中文 `Display`，`kind()` 是种类名；工具包里映射成 engine-core 的 `ToolError`（说明用 `Display`，建议照清单）。`Cancel` 是 engine-core 的。

## 3. 读法

一格写给模型的样子（照 Pomelo `value_text`、`cell_text`）：

| 格子里存的 | 写成 |
| --- | --- |
| 共享字符串（`t="s"`）、行内字符串、富文本 | 文字；拼起各段，注音（`rPh`）不算 |
| 数字 | 最短能读回原数的写法（`31001.0` 写 `31001`）；超过 16 位的浮点误差（`0.30000000000000004`）收到 10 位小数；很小的用科学记数 |
| 日期格式的数字 | `2026-10-01`、`2026-10-01 12:00`、`06:00`。是不是日期看格式：内置的 14–22、27–36、45–47、50–58 号，或自定义格式里引号、方括号外有 y/d/e（年号）、或只有 m 没有 h/s（`E+` 是科学记数）；只有 h/m/s（含 `[h]`）的只写时间。只认 `<numFmts>` 里的自定义格式。`workbookPr date1904` 的从 1904 年算，读进来就换成 1900 年起算的序号 |
| 百分比格式的数字 | `12.5%`（内置 9、10 号，或自定义格式带 `%`） |
| 布尔、错误 | `TRUE` / `FALSE`；`#REF!` 这类照原样 |
| 公式 | `=B3*2（结果 6000）`；共享公式的子格由主格平移出自己的写法（认得工作簿的名称：`tax:vat` 这类名称不当列挪）；`_xlfn.` 前缀去掉；结果是空字符串的写 `（结果为空）` |
| 没存结果的公式，或整份带「打开时全量重算」（引擎写过、Excel 还没存过） | `=SUM(B3:B5)（结果待 Excel 重算）` |

- `cells` 视图：`行号：列=值 | 列=值`，空格子不写，格子里的换行换成空格；隐藏的行标「（隐藏的行）」。最上面几行写这张表：范围、列了几行、表头行和列名、和列出的行有交集的合并格（「只改左上角那格」）、数组公式、隐藏的列、保护和不能增删行的原因（写法见 `docs/decisions/0003`）。给了 `table` 时，开头先说读的是哪个表格对象或透视表，透视表另说是上次刷新时存下的值。
- `table` 视图：Markdown 表格，第一列是物理行号，表头写成 `B 金额`；格子只写值，压成一行、`|` 换成 `/`、超过 200 字截断（照 Pomelo `office.rs`）。
- 不能改的地方读的时候先说：设了保护的表、合并的格子、数组公式；有新式批注、表单控件、扩展条件格式、连着切片器或数据透视图的透视表的表只能改格子、不能增删行（表格对象能增删行，见 §7；图表和图片跟着增删行列移，见 §7.3；备注不挡，见 §7.5；透视表跟着挪，见 §7.7）。

要留意的（从两家的代码里看到的）：
- 图表页没有工作表部件，Pomelo 直接跳过；引擎在 `outline` 里列出来，标「图表页，没有格子」。
- Excel 把 1900 年当闰年：序号 60 是不存在的 1900-02-29，1900-03-01 之前的序号差一天。读到这段的日期照 Excel 显示的写，并在测试里各放一个例子。
- 看起来像数字的文字（`007`、18 位的证件号）是文字格，读、改都保持文字。
- 表名带空格、引号时，公式里写成 `'预算 表'!B6`；按表名找时先精确、再不分大小写。
- calamine 的 `rows()` 从第一格非空的格子算起，核对时要加上 `range.start()` 才是物理行号。

## 4. 位置和 find

v0.2 Phase 5 定的，细节和原因见 `docs/decisions/0005`。

- `ExcelLoc { sheet, cell, row, col, header, row_label, within, hidden, label }`：
  - `cell` 是 `B3` 这样的地址，`row`、`col` 是数字（从 1 起）；
  - `header` 是表头行里同一列的字（表头照 `excel_read` 的猜法，`header_row` 能改），`row_label` 是这一行最左边的文字格，都可能没有；
  - `within` 是 `value` 或 `formula`（在公式文字里找到的）；`hidden` 是 `sheet` / `row` / `column`。
- 给模型的写法（`label`）：「表「预算 表」B3（金额 · 房租）」，按需加「表头」「在公式里」「隐藏的行」；只有一张表时省掉表名；CSV 写「第 3 行 B 列（金额）」。
- **单元是一行**（站主 2026-11-28 定）：一行的格子用一个私用区的字隔开交给 engine-core 的 `Finder`。整句只在一格里（跨不了格）；整句找不到时按词找，几个词在同一行就算（「房租 3000」），每个词落回自己那一格。前后文取同一行里的，格子之间写成 ` | `。
- 找什么：按格取显示的文字（§3 的样子，日期、百分比都按显示的找，公式格找结果）；`within = formulas` 时取公式文字（`=SUM(B4:B8)`），`both` 两样都找。
- 范围参数：`sheets`（不填就找所有表，隐藏的表也找、标出来）、`range`（只在这个区域里找）。按表、按行、按列的顺序交命中，`Cancel` 逐行检查。

## 5. 大表按需查

- `excel_read` 的 `rows` 给行号范围（物理行号），`columns` 只取这几列。行号永远是文件里的行号，和 `excel_find`、`excel_edit` 一套。
- `where` 是几个条件，都要满足：`{ column, op, value }`。
  - `column` 写列名（表头里的字）或列字母；不写就是这一行的任何一格（只能配 `contains`、`=`）。
  - `op` 是 `=`、`!=`、`>`、`>=`、`<`、`<=`、`contains`、`empty`、`not_empty`。
  - 比较时数字按数字比，日期按日期比（`value` 写 `2026-10-01`，不带时间的只比到天），百分比写 `12.5%`（不带 `%` 的按显示的数比）。文字的 `=`、`!=`、`contains` 和文字对文字的大小比较用 engine-core 的归一化（大小写、全角半角、简繁、弯直引号；Phase 5 起），列名精确找不到时也比归一化后的。条件写错报 `bad_condition`。
  - 要「或」就分两次查。
- 结果最多 `limit` 行、`max_chars` 字，截在行边上，`next` 给 `rows` 接着从哪行起；按条件查时另报一共有几行符合（没给条件、读满就停的不数）。
- 流式读（`docs/decisions/0003`）：按行号读到范围的最后一行就停，前面的行只略读；按条件查读到范围的尽头、只留符合的行。

## 6. CSV 和旧格式

v0.2 Phase 4 定的，细节和原因见 `docs/decisions/0004`。

- **CSV 的编码**：engine-core v0.3.0 的 `encoding::decode`（和 engine-txt 共用；给了 `encoding` 就照它 → BOM → 没有 BOM 的 UTF-16 → 合法的 UTF-8 → chardetng 猜 GBK、Big5 等 → 替换符太多报 `unknown_encoding`）。编码名写错报 `bad_args`，二进制报 `not_spreadsheet`。
- **CSV 的分隔符**：看前 6 行，在引号外的逗号、制表符、分号中选出现最多的；`.tsv` 直接用制表符。引号里可以有分隔符、换行，两个引号是一个引号；换行由解码统一成 `\n`。
- **CSV 的值**：都是文字，不按样子转成数字或日期；查询时 `>`、`<` 这类按看起来的样子比。行号是第几条记录，表名是文件名。`Book.csv` 给编码、分隔符、换行。
- **.xls、.xlsb、.ods**：calamine 读值、日期、表的种类和隐藏、.xls 的合并格；公式只给 .ods 的（换成 Excel 的写法），.xls、.xlsb 的 calamine 解不对、只给结果。百分比、隐藏的行列、保护读不到。只读，改的话报 `read_only_format`。
- **Excel 2003 的 XML**（`Format::Xml2003`，常被存成 .xls）：自己读，值、日期和百分比格式、R1C1 公式换成 A1、合并、隐藏、保护。**网页**冒充的 .xls（HTML、.mht）报 `web_page`，交给 engine-web。
- **Numbers**（.numbers）：数据在 Apple 自己的压缩格式里，不自己解析。macOS 上装了 Numbers 就借它导出成临时的 .xlsx 再读（AppleScript，按 bundle id 找，走临时目录）；没装报 `numbers_missing`，导不出报 `numbers_failed`，非 Mac 交 `Unsupported`。

## 7. 改与建

写法从 Pomelo `apply` 搬来；范围和几处定下的事见 `docs/decisions/0007`（增删列见 `0008`），有意和 Pomelo 不一样的列在 `tests/fixtures/edit/README.md`。

- **值**：`=…` 是公式（核对括号引号；引用和函数名写成大写；比文件格式新的函数加上 Excel 要的 `_xlfn.`；`LET` 和会占好几格的函数拒绝）；`'…` 是照原样的文字；数字、百分比、日期按样子认（1900-03-01 之前的日期写成文字）；空字符串是清空。
- **样式**：格子原来的样式不动；日期、百分比写进普通格子时，复制一份它的样式、换上日期或百分比格式。原来是文字格的、看起来像数字的值（`001`）仍然写成文字。
- **文字**：写成行内字符串，`sharedStrings.xml` 不动；像 `_x0041_` 的字转义后写。
- **加行**：新行照抄上面那行的行高和每格的样式，不抄隐藏、分级；公式不自动填，要模型写出来，行号怎么理解见 `0007`。合计这类范围刚好停在加行的位置时，范围扩进新行（别的表上的合计也扩），并在结果里提醒「扩进了」；同样停在那里的条件格式、数据验证的 `sqref`（停在那里的那几段）和用户定义的名称（`_xlnm.` 开头的打印区域、筛选范围这些不扩）也扩进新行（1.2.0），逐条提醒；条件格式、数据验证公式里的范围照常挪、不扩；图表的分类、值的范围同样扩进新行（1.2.0 第 5 期，§7.8），逐张图提醒。
- **加列**：新列照抄左边那列（在 A 列前插时抄右边那列）的列宽和每格样式；值从 `from_row` 往下写，公式的列号按「只做完这一条加列」理解。合计这类范围刚好停在插入位置左边那列时扩进新列，并在结果里提醒；名称、数据验证、条件格式、图表同加行，扩进新列。
- **增删行时跟着移的**：下面的行号；所有表里的公式（带 `$` 的、范围、整行、`表!地址`；删掉的格子变 `#REF!`，范围缩小；停在最后一行的范围末端不动）；共享公式先展开；数组公式的范围；合并的格子；条件格式、数据验证（照 Excel：落空的那几段范围去掉，整条落空的去掉并提醒；公式按范围左上角写，左上角被删时相对引用按新的左上角重写；`cfvo` 的公式阈值一样挪）；超链接的格子和 `location`（随行列删掉的超链接，没人再用的关系从表的关系里去掉）；筛选；冻结窗格（在冻结线上面增删时冻结线跟着移）和选中的格子；定义的名称；允许编辑的区域（`protectedRanges`）、忽略错误的设置（`ignoredErrors`）的 `sqref`（同条件格式：落空的段去掉，整条落空去掉，前者进提醒）；分页符（`rowBreaks`，`brk` 的 `id` 是分页符上面那一行，分页符跟着下面那一行走：在那里插行时新行在分页符上面，那一行删了分页符就去掉，一个不剩去掉整个元素，`count`、`manualBreakCount` 跟着改）；备注（旧式批注，1.2.0）：comments 里的 `ref`、VML 里备注框的 `x:Row`、`x:Column`，`x:Anchor` 这个方向的两项挪和格子一样的距离（框的样子不变），格子被删的备注连框一起删并进提醒，一条不剩时去掉 comments 部件、只剩模板的 VML、它们的关系、内容类型的 Override 和表上的 `legacyDrawing`（`edit/ooxml/legacy.rs`）；别的表上点到这张表的条件格式、数据验证公式和超链接位置；所有图表里点到这张表的数据范围，和这张表上图表、图片、形状的位置（见 §7.3）。
- **删掉的格子被用到时只提醒**：格子公式、超链接 `location` 原来没有、删完新冒出 `#REF!` 的（所有表上的），照 Excel 不拒，每张表一条提醒，列前几处（地址按改之前的号）。
- **增删列时跟着移的**：同上（列号、整列 `A:C`、停在 XFD 的末端不动；`colBreaks`；备注的 `x:Column` 和锚点的列），另有 `<cols>` 的列宽和样式、筛选条件的 `colId`。公式里的整列大小写都认（`a:c`、`sum(b:b)`，挪了的写成大写）；两边有一个和工作簿里定义的名称同名时当名称不挪（`formula::with_names`，核对一样认）。
- **拒绝的**（进结果的 `rejected`，一句原因）：设了保护的表；合并在别处的格子；数组公式；公式用到自己（改的格子，和新行、新列里按「只做完这一条」算出落点的值都查；`excel_sheet` 新表、`excel_create` 同样拒）；增删行时这张表有新式批注（threadedComment）、表单控件（`legacyDrawing` 的 VML 里有备注以外的 `x:ClientData`）或读不懂的备注部件、扩展条件格式、连着切片器、日程表或数据透视图的透视表，或别的表上这样的透视表、扩展条件格式点到这张表；透视表那几样（压到透视表、数据源删到表头或用着的列）见 §7.7；表格对象的表头行、汇总行，删光数据行，改汇总行里有汇总函数的格子，碰到连着外部数据或 XML 映射的表格对象（表格里增删列、改列名 1.2.0 第 4 期起放行，见 §7.7）；删到某张图的整段数据，或删掉表上某个图、图片的全部行；跨好几张表的公式；要删的行有合并格，或一批删行把筛选、排序的范围删光。增删列同理（新式批注、透视表这类的表也挡增删列），另外拒绝：插在合并格或数组公式中间、删掉数组公式的一部分、删掉有筛选条件的列、挪出第 16384 列。同一张表一批里又增删行又增删列 1.2.0 第 6 期起放行，只拒新行的值落在要删的列上、新列的值落在要删的行上（§7.9）。
- **表格对象**（`docs/decisions/0011`）：`ref`、`autoFilter`、`sortState` 的范围跟着增删行列挪；`after` 在表头行到最后一行数据之间（含两头，所以紧贴在汇总行上面也算）时加的行扩进表格，删行缩回去；增删行时 `tableColumns`、结构化引用不动（增删列、改列名见 §7.7）；新行的计算列没给值时照 `calculatedColumnFormula` 填上（公式里有普通格子引用或是数组公式的不填，提醒模型自己写）。
- **顺序**：先改格子，再从右往左做完所有加列、从下往上做完所有加行，最后每张表一次删掉要删的行、列（号按插入换算）。结果不取决于一批里几处改动的先后；位置都按改之前读到的行号写。
- **写出**：只重写动过的表（没改的格子留原 XML）、`workbook.xml`（定义的名称、全量重算）、`styles.xml`（加了样式时）；去掉 `calcChain.xml` 和指向它的关系、内容类型；别的部件按原压缩字节复制。解压出的部件按 `Limits.max_part` 卡。
- **核对**（`verify::compare`）：用 calamine 重新读新旧两份；预期由 `verify.rs` 自己从请求算（原行号到新行号、原列号到新列号的映射，自己的引用扫描），不调用写入器的函数：没点名的格子值和公式一样（增删行列按映射换算）；点名的格子是新值；别的表除了跟着移的引用一格不差；合并格、定义的名称跟着对；条件格式、数据验证（含扩进新行列的那几段，和格子公式同一条规则）、允许编辑的区域、忽略错误的设置的范围，超链接的格子、位置，分页符自己读 XML 比（`verify/tail.rs`）；备注的 `ref`、VML 的行列和锚点、删光后部件和 `legacyDrawing` 不在了（`verify/notes.rs`）；用户定义的名称照扩进的规则比；图表引用和锚点自己解析比（`verify/charts.rs`）；表格对象另用自己的解析（`verify/tables.rs`）从原文件算出新范围、`autoFilter` 范围、汇总行位置和新行里计算列的公式，和新文件比，没增删行列的表上的表格部件逐字节一样；原来表头格子和列名对得上的，改完也要对得上；汇总行里有汇总函数的格子不变。预览也核对。核对不过报 `verify_failed`、不交文件。
- **新建**（`excel_create`）：照 Pomelo `new_xlsx`：第一行加粗（日期、百分比保留格式），列宽按字数，值的认法同上；表名去掉 Excel 不许的字符、重名的加序号；规模超过 `Limits` 报 `too_large`；写出后同样核对。
- **CSV、TSV**：按字节区间改，没改的记录、字段原字节复制；增删列时每条记录插入、删去字段，插在记录末尾以外又没有值的不补，新字段照左边那格加不加引号；新值按原编码写，写不出的字拒绝；要加引号的才加；`encoding` 和内容对不上时拒绝；写后按原来的编码和分隔符读回核对。

### 7.1 设格式（`excel_format`）

只改 .xlsx、.xlsm 的样子和表上的合并格、条件格式、数据验证、筛选，值和公式一个字节不动。几处定下的事见 `docs/decisions/0010`。

- **叠加**：每一项只改它给了的那几样，叠在格子原来的样式上（原来的字体、边框、对齐别的部分照旧）；一批里几项按先后叠。`"General"` 把数字格式改回常规；颜色写 `#RRGGBB`；`fill: ""` 去掉底色；`border` 是 `all`（每格四边）、`outline`（整块外框，只给有边界的范围）、`bottom`、`none`。
- **范围**：`B3`、`B2:D20` 这种有边界的，缺的格子和行补上（最多 10 万格），碰到合并格就扩到整个合并格并提醒。整列（`B`、`B:D`）写进 `<cols style>`，再改这几列里已有的格子和设了行样式的行里的格子；整行（`3`、`3:5`）写成 `<row s customFormat="1">`，再改行里已有的格子；原来没有行样式的行在设了列样式的列上建格子（以列样式为底），先整列后整行也按先后叠。
- **`styles.xml`**：只在各节末尾加新的 `numFmt`（自定义的从 164 起编；和内置格式一样的代码用内置编号，14–22 这几个随地区变的除外）、`font`、`fill`、`border`、`xf`，一样的不重复加，`count` 跟着改；已有的一条不改，`cellStyleXfs` 不碰。条件格式要的差异格式加在 `dxfs` 末尾，一样的复用。没有 `styles.xml` 的建一份最小的。
- **版面**：列宽拆开或并回 `<col>`、写 `customWidth`（补出来的列段用默认宽：有 `defaultColWidth` 用它，没有按 `baseColWidth` 推，见 `format/write/sheet.rs` 的 `default_width`）；行高写 `ht` 加 `customHeight`；冻结写第一个窗口的 `pane state="frozen"` 和对应的 `selection`，原来的拆分窗口换掉并提醒；`cell` 为空串或 `A1` 是取消冻结。
- **合并、拆开**（`merge`、`unmerge`）：一批里先拆后合。拆：范围要包住整个合并格（只交叉一部分拒绝），没有合并格只提醒。合：有界范围、至少两格；和已有的合并格重叠、碰到数组公式、表格对象、透视表的拒绝；左上角以外有值或公式的拒绝（不替模型丢数据）。格子的样式不动。
- **条件格式**（`conditional`）：编号照 §7.5。新加的一条一块 `conditionalFormatting`，放在最前，一批里按先后占优先级 1、2……，原来的（含 x14）都往后挪；改的照编号换掉那条（给了 `type` 就整条重写，满足时的样子没给的照旧；没给 `type` 只改给了的项；`text` 或范围变了，「包含」的公式按新的左上角重写），范围变了、原来和别的规则同一块的拆成单独一块；删的整条去掉，空了的块去掉。只改了范围时，「开头是」「结尾是」「不包含」的公式也按新的左上角重写；只改色阶的颜色、个数不变时原来的取值点（`cfvo`）照留。删的时候多给了字段（`stop`、`type` 这类）拒绝。满足时的样子写成 `dxf` 加进样式表。扩展（x14）里的只能看，改、删拒绝；但和主规则配对的（Excel 2010 起的数据条：主规则的 `extLst` 里有 `x14:id`，表的 `extLst` 里有同 `id` 的 `x14:cfRule`）算一条：删、换 `type` 两半一起去掉（扩展那块删空了连同它的 `ext` 去掉），改范围两边一起换（扩展那块里还有别的规则时拒绝），改颜色这类拒绝（扩展里另存一份样式，请在 Excel 里改）。文件里的范围认整列 `D:D`、整行 `3:3`，认不出的那条拒绝改，不悄悄丢掉。
- **数据验证**（`validation`）：照 Excel 新盖旧：新范围从原来的每条里减掉（剩下的几段写回 `sqref`，减空的整条去掉），盖到了提醒「盖掉」；`delete` 按范围同样减掉，多给了 `type`、`prompt`、`operator` 这类字段拒绝（`allow_blank`、`strict` 只拦写成 false 的：清单会补上默认的 true）。总是写出提示和出错提示的开关；`strict: false` 写成只警告。列表的选项不许有逗号（Excel 认不出），连起来不超过 255 个字；扩展里的验证和新范围重叠时拒绝。
- **筛选**（`filter`，每张表一处）：条件照 `excel_query` 的 `where` 算（比的是存的值，公式格用上次算好的值；`=` 可写 `values` 勾几项），不满足的行藏起来，满足的、原来被筛掉的放出来；原来不是筛掉的隐藏行（在原筛选范围外，或范围里但不归筛选管）照旧。条件写成 `filterColumn`（`=` 的值是文字时勾值写 `filters`；是数、百分比、日期时写 `customFilters` 的等于，拿值比，不受数字格式、日期分组影响，最多两个值，和文字混写的拒绝；比较、包含写 `customFilters`；日期按工作簿的日期系统（1904 年起算的也认）换成文件里的序号），每列至多两个比较；有条件才在 `sheetPr` 写 `filterMode`。不写 `where` 只放下拉箭头、放出原来筛掉的行；`range` 为空串去掉筛选，只放出原筛选范围里藏着的行。范围不变时留原来的 `sortState`。和表格对象重叠拒绝（表格对象自带筛选）。工作簿里的 `_xlnm._FilterDatabase` 跟着加、改、删。最多藏 10 万行。
- **拒绝的**：设了保护的表、图表页、地址写错、颜色或格式代码写错、超过 10 万格、`outline` 用在整行整列上，和上面几条里写的；条件格式的字和值、数据验证的选项和提示、筛选的值里有 XML 存不了的控制字符，或字超过 32767 个。CSV、TSV 报 `csv_no_format`。
- **写出**：只重写动过的表和 `styles.xml`（新建时加关系和内容类型）；表上的对象按工作表的元素顺序（`xml::WORKSHEET_ORDER`）插到该在的位置，没碰的元素原样；`workbook.xml` 只在设筛选时改 `_xlnm._FilterDatabase`；`calcChain.xml` 不动（没有要重算的），别的部件按原压缩字节复制。
- **核对**（`verify/format.rs`，不调用写入器 `format/write`）：calamine 读新旧两份，所有表的值和公式一样；自己解析样式表和工作表，按请求自己算出每格、每行、每列该有的样子，比点名的格子是新样子、没点名的照旧；已有的样式条目是新文件的前缀、别的节不变；列宽、行高、冻结和请求一样；表上的对象（`verify/format/objects.rs`）自己从请求算出合并格、条件格式（新加的在前、优先级、差异格式按内容比）、数据验证的范围、筛选的范围和条件、该藏的行和 `filterMode`、`_FilterDatabase`，和新文件比，元素顺序合规矩；配对的扩展数据条两半一起比，改条件格式时表的 `extLst` 里条件格式以外的 `ext` 逐字节一样；改过的 `mergeCells`、`dataValidations`、样式表各节写了 `count` 的要等于实际条数；数据验证连 `showDropDown`、`imeMode` 一起比；新写、改过的部件按 XML 1.0 严格读一遍（字符合法、属性不重复、只有一个根）；别的部件逐字节一样。请求里的范围、列名、日期的读法核对自己写一份（`verify/req.rs`），不借写入器的。

### 7.2 工作表（`excel_sheet`）

范围和定下的事见 `docs/decisions/0009`（名称见 `0014`）。代码在 `src/sheets/`（`layout` 排先后和查冲突、`names` 名称的规矩和冲突、`refs` 公式里的表名和名称、`scan` 各种部件里的公式、`write` 写出；包和关系用 `src/pkg.rs`），核对在 `verify/sheets.rs`、`verify/names.rs`。

- **先后**：表名都按改之前写（`move` 还认这一批新表的名字）；先删，再把复制的、新建的放到 `after` 那张后面，最后照 `move` 把点名的表钉到第几个，别的保持先后。
- **改名跟着改的**：所有表的公式、条件格式和数据验证、超链接位置、定义的名称、图表的 `c:f`、透视缓存的 `worksheetSource`、表格对象的计算列、图形和控件的链接；要加引号的加（`'预算 表'!A1`，`'` 写成 `''`）；字符串里的不改：有 INDIRECT，或字符串里写着「表名!」（`HYPERLINK("#表!A1")`）就提醒，删表时也提醒。
- **跟着顺序走的**：`localSheetId`、`activeTab`、`firstSheet`、`tabSelected`、`docProps/app.xml` 的表名清单（认不出就整段去掉，Excel 存的时候会重写）。打开时显示的表被删、被隐藏时改成第一张显示的，并提醒。
- **删**：被别的表、定义的名称、图表、透视表、超链接用到就拒绝，列出前几处；只归这张表的部件（图表页的 drawing、chart、打印设置这类，从关系图上算）一起删掉，还被别处用的留着；它的局部名称一起删。
- **复制**：复制工作表的 XML 和打印设置，去掉 `codeName`、`tabSelected`；局部名称（打印区域）复制一份给新表。图表、图片、备注、表格对象一起复制，透视表、新式批注、控件这些拒绝（1.2.0 第 6 期，§7.9）。
- **新建**：`rows` 的值和 `excel_edit` 一样认，写进新的 `sheetN.xml`；日期、百分比要的样式加进 `styles.xml`。
- **拒绝的**：工作簿设了结构保护；同一张表在一批里既删又做别的；重名、名字不合规矩；挪到同一个位置；删光或隐藏光；跨几张表的引用（`一月:三月!A1`）的头尾或中间被删、被挪、或有新表插进去。
- **定义的名称**（`names`，1.2.0）：
  - 一项一个名称，`name` 和 `sheet`（写了是那张表的局部名称，不写是整份的）找到原来的那个。写 `refers_to`：有就改指向，没有就新加；写 `to` 改名（可以和 `refers_to`、`comment` 一起）；只写 `comment` 改备注（空串去掉）；`delete` 删掉，不能和别的写在一起。名称、表名都按改之前写，指向里的、同一批新表 `rows` 公式里的也是（同一批改了名的表、名称，引擎换成新的；新表公式用到要删的名称拒绝）。
  - 名字照 Excel：字母、汉字、`_` 或 `\` 开头，后面只能是字母、汉字、数字、`_`、`.`、`\`（`?` 也不许，比 Excel 严一点），不能有空格，不超过 255 字，不能像格子地址（`A1`、`TAX2023`，到 XFD1048576 为止；R1C1 的 `R`、`C`、`R2`、`C3`、`RC`、`R1C1`），不能是 TRUE、FALSE；同一范围里不分大小写不重名（局部的和整份的可以同名）。指向照 `excel_edit` 的公式规则查、写成文件里的写法，表名要是原来就有的，最长 8192 字。备注最长 255 字。
  - 内置名称（文件里 `_xlnm.` 开头：打印区域、打印标题、筛选范围……，写 `Print_Area` 或 `_xlnm.Print_Area` 都认）一律不能新加、改、改名、删除（「内置名称」）。
  - 改名跟着改到每一处：各表的格子公式、条件格式（含 `cfvo` 的公式）、数据验证（含 `extLst` 里的）、超链接的位置、别的名称的指向、图表的 `c:f`（`[0]!名称` 是整份的）、表格对象的计算列和汇总行、透视缓存 `worksheetSource name=`。公式里的词认法：跳过字符串、错误值、函数名、表名前缀、表格对象名和方括号、`$` 连着的、格子地址、整行整列、外部工作簿；挨着 `:` 的短字母词（`fee:B5`）按名称表认，是名称就算名称（改名跟着改、删除算用到），不靠长短猜；按范围找是哪个名称：写了 `表!名称` 先找那张表的局部名称、没有再找整份的；没写的先找所在表（定义的名称是它局部的那张，图表、表格对象跟着它们的表）的局部名称，再找整份的。字符串里写着这个名称、或用了 INDIRECT 的只提醒。
  - 删：被上面这些地方用到就拒绝，列出前五处（「表「汇总」B1 的公式」），先改掉引用再删；只在字符串里提到的提醒。
  - 和同一批的表改名、挪动、隐藏、新建可以一起：局部名称的 `localSheetId` 照改完以后的位置写。和删表、复制表不能同一批（局部名称会跟着表删、跟着表复制，「分两批」）。
  - 写出：只改 `workbook.xml` 的 `definedNames`（新加的接在最后；没有这个元素时照 CT_Workbook 的先后插在 `sheets` 之后、`calcPr` 之前）和用到改名名称的部件；`docProps/app.xml` 里的命名范围清单不跟着改（Excel 存的时候重写）。
- **核对**（`verify::compare_sheets`）：calamine 重读新旧两份，自己从请求排出表的先后、名字、类型和隐藏；每张表的格子和原表（复制的和源表）一样，公式按改名（表名、名称）换算后比；新表是 `rows` 的值；定义的名称（名字、局部的第几张表、指向、备注）跟着改名、复制、删除、新加、改指向；表或名称改名时，两份都有的工作表、图表、表格对象、透视缓存里的条件格式、数据验证、超链接、图表、计算列的公式自己读 XML 逐条比（`verify/names.rs`，自己认公式里的名称、自己按范围找）；打开时显示的表是显示的。

### 7.3 图表（`excel_chart`）

范围和定下的事见 `docs/decisions/0012`。代码在 `src/chart/`（`model` 读出每张表上的图、`build` 拼新图的 XML、`apply` 排一批改动并写出，第 5 期加的 `combo`、`style` 见 §7.8；表名的引号用 `formula::quote_sheet`；包和关系用 `src/pkg.rs`，带位置的小元素树在 `src/xml/patch.rs`，样本在 `src/samples/charts.rs`），增删行列时跟着移在 `edit/ooxml/charts.rs`，核对在 `verify/charts.rs`。

- **列出**（1.2.0 起由 `excel_outline` 交出，§7.4）：从每张表的关系找到它的 drawing，按 drawing 里的先后给图编号（每张表从 1 数，图表页也算一张表）；`mc:AlternateContent` 里的图、`cx:` 新式图表、组合（`grpSp`）里的每张图也列。系列的引用照 `c:f` 原样给，位置写成盖住的格子（`E2:L16`，绝对位置的不写）。
- **新建**：`data` 按表格的写法读，至少两行两列，默认第一行是系列名、第一列是分类，`series_in: "rows"` 反过来；值里没有数（比如公式还没算过）不拒，进提醒（图要等 Excel 重算后才有）。写 `xl/charts/chartN.xml`（带 `strCache`、`numCache`，Excel 打开时刷新）；表没有 drawing 时建一份、在表的关系里登记、在 `<sheetData>` 后照架构的先后插 `<drawing>`；有 drawing 时把锚点接在最后、`cNvPr id` 取没用过的；部件号、关系号都取没用过的；登记内容类型。不写 `at` 时放在有内容的范围（和同表的数据）右边空两列，从第 1 行起往下找第一个不和已有的图重叠的位置；右下角超出 XFD 列或第 1048576 行就拒绝。
- **改**：只重写这一张图的部件，认不出的元素照旧。改标题只换 `c:title` 里的 `c:tx`（原来的段落、字体格式套到新字上，`c:layout`、`c:overlay`、`c:spPr`、`c:txPr` 照旧；空串去掉整个标题，加 `autoTitleDeleted`）；改数据时新系列的 `idx`、`order` 避开整张图用过的（含 `c:extLst` 里藏起来的系列）；改数据按新区域重排系列，原来系列的格式（颜色这类）按先后留着；改类型在柱、条、折线、饼之间换：同一种绘图元素只改 `barDir` 和坐标轴位置，换元素时换掉整个绘图元素、只留 `idx`、`order`、`tx`、`spPr`、`cat`、`val`，丢掉的（数据标签这类）进提醒；从饼换出去时补一对坐标轴。面积、散点和组合图第 5 期起也能改（§7.8）；三维图这类只能改标题，新式图表、数据透视图只能列出；组合里的图只改 chart 部件。
- **删**：去掉锚点；锚点里用到的关系没有留下的东西再用时去掉，指着的部件（图和它独有的部件）没有别的关系指着时连同内容类型一起去掉。一张表上的东西删光了又没新建，整个 drawing、它的关系、表上的 `<drawing>` 和表的那条关系一起去掉。图表页上的图不能删（删图表页用 `excel_sheet`）；组合里的图 1.2.0 第 5 期起能删（§7.8）。
- **增删行列时跟着移**（`excel_edit`）：所有 chart 部件里点到这张表的 `c:f` 照公式的规则挪（`edit/ooxml/refs.rs` 的 `shift_formula`），删到整段（挪完冒出新的 `#REF!`）就拒绝；这张表 drawing 里每个锚点的 `from`、`to`（从 0 数）跟着挪：插在前面的往后挪；删掉的行列上的端点落到下一行、偏移归零；`to` 偏移为 0 时是最后盖住那一行（列）的下边（右边），跟着那一行走，紧贴图下边（右边）加的行列不进图；`oneCell` 的图整个挪、大小不变，`absolute` 的不动；一个两格锚点盖住的行列全被删就拒绝。缓存不改，Excel 打开时刷新。透视表的位置、数据源怎么跟着挪见 §7.7。
- **拒绝的**：设了保护的表；编号不对；类型、区域、`series_in`、`at` 写错（`series_in` 要和 `data` 一起给；改、删、新建的 `sheet` 写在每一项里）；区域太大（255 个系列、3.2 万个点）；改不了的图改数据或类型；删图表页上的图；新图超出表的边界；第 5 期加的见 §7.8。CSV、TSV 进 `rejected`；只读的格式报 `read_only_format`；`add`、`edit`、`delete` 都没给报 `bad_args`（§7.4）。
- **核对**（`verify::charts`，不调用写入器）：自己解析新旧两份的关系、drawing 和 chart，按请求自己排出每张表上该有的图（删的去掉、改的换上、新的按同一条规则放好），比数量、类型、标题、每个系列的引用（统一写法后比）和位置；calamine 读两份，格子一格不差；没动的部件逐字节一样，新部件只在 `xl/charts/`、`xl/drawings/` 和关系里；新加的、改过的部件要完整：每个 drawing、chart 有内容类型，删掉的部件没留 Override，drawing 里 `cNvPr id` 不重复、每条关系都有东西用，关系的目标都在，没有没人指着的 chart 部件，新加的 `<drawing>` 在 CT_Worksheet 规定的位置。增删行列时 `verify::compare` 另比图表引用和锚点：用自己的行列映射挪旧的，和新文件比。

### 7.4 列出图表并进概况（1.2.0）

一个工具要么只看、要么改（engine-core §1.2）。1.1 的 `excel_chart` 只给 `file` 时列出，整个工具却标 `new_bytes`，App 因此连列出一起关掉。站主 2026-12-06 定：列出并进 `excel_outline`，`excel_chart` 只管建、改、删。

- **列哪些**：.xlsx、.xlsm 的图，读法照 §7.3「列出」（编号、类型、标题、系列的 `c:f`、盖住的格子、能不能改）。.xls、.xlsb、.ods、Excel 2003 XML、Numbers 不列（`excel_chart` 本来也改不了），CSV 没有图。
- **文字**：有图的表，表那一行末尾加「；图 N 张」，下面每张图一行（缩进两格）：

  ```text
  - 「销售」14 行，到第 15 行、C 列；表头第 1 行：A 月份 · B 收入 · C 支出；图 2 张
    1. 柱形图「月度收支」，在 E2:L16：分类 '销售'!$A$2:$A$13；系列「收入」'销售'!$B$2:$B$13、「支出」'销售'!$C$2:$C$13
    2. 折线图（没有标题），在 E18:L32：…
  ```

  - 类型照 `kind_label`，组合图写「组合图（柱形图 + 折线图）」；标题来自格子的只写字（哪一格在 `data`）。
  - 改不了的写在位置后面：「（只能改标题）」「（新式图表，只能看）」「（数据透视图，只能看）」「（在组合里）」。
  - 数据：所有系列的分类一样时先写一次「分类 …」，不一样时写在每个系列后面的括号里；系列写「名字」加值的范围（照文件里存的写法，直接写在图里的写「图里的值」），没有名字的只写范围。
- **图多时怎么收**：不写 `sheet` 时整份最多写 30 张图、每张最多 3 个系列（多的写「等 N 个系列」）。写满 30 张后，后面的表只在那一行写「；图 N 张」；一张表只写了一部分时在它下面加一行「还有 N 张没列出」；有没写出的图时最后加一行「图多，只列了前 30 张：写 sheet 看某张表上的全部图。」写了 `sheet` 就不收：这张表上的图和每张图的系列全写。
- **`sheet` 参数**（新，可选）：只给这张表（或图表页）的概况，`data.sheets` 只有它一张；表名照 `pick_sheet`，写错报 `no_sheet`。开头一句照旧写整份几张表；透视表数据源这类跨表的判断仍按整份算。
- **`data.charts`**：平铺的全部图，每张和 1.1 `excel_chart` 列出时的 `charts` 一样（`ChartInfo`），不受文字里的收省影响；写了 `sheet` 只有这张表的；不列图的格式是空数组。App 从 1.1 换过来只要把读 `excel_chart` 的 `data.charts` 换成读 `excel_outline` 的。
- **读不出图**：drawing、chart 部件坏了时概况照给，开头加一句「图表读不出（部件坏了）」，`charts` 为空；取消照常报 `cancelled`。
- **`excel_chart`**：只管建、改、删，`writes: new_bytes`。顶层的 `sheet` 参数从清单去掉（老调用方多给了照 engine-core 原样留着，配上改动时拒绝原因里提醒写进每一项）。`add`、`edit`、`delete` 都空时，读文件前就报 `bad_args`：说明「只给了 file：excel_chart 只管新建、改、删图。」，建议「要看有哪些图、图的编号用 excel_outline（写 sheet 只看一张表）；要改就在 add、edit、delete 里至少给一项。」，能重试。错误种类去掉 `no_sheet`（每一项里的表名写错进 `rejected`）。
- **代码**：`Outline` 加 `charts: Vec<ChartInfo>`（另有不序列化的 `all_charts`、`charts_broken` 给文字用）；`Book::outline()` 对 .xlsx、.xlsm 用 `Xlsx` 留着的字节调 `chart::in_package`（包再开一次，只读目录、关系、drawing 和 chart 部件，不读表的 XML），只看一张表用 `Book::outline_sheet(name)`。每张图的一行是 `ChartInfo::line`，收法在 `Outline::text`（`CHARTS_SHOWN`、`SERIES_SHOWN`）；1.1 的 `chart::list_text` 去掉，`chart::list` 留着（增删行列也用）。`ChartRequest.sheet` 清单里没有了，留着只为多给了顶层 `sheet` 时在拒绝原因里说「sheet 要写在每一项里」。

### 7.5 概况列表上的对象（1.2.0 第 3 期）

条件格式、数据验证、备注、超链接、筛选、定义的名称都并进 `excel_outline`，改它们的参数在 `excel_format`、`excel_edit`、`excel_sheet` 里（选型见 `docs/decisions/0014`）。只有 .xlsx、.xlsm 列；别的格式 `data.names` 是空数组、表上没有 `counts`。

- **不写 `sheet`**：开头一句加「；定义的名称 N 个」（隐藏的不算，没有就不写）；每张表那一行末尾加条数和筛选范围，没有的不写：

  ```text
  .xlsx，3 张表；定义的名称 4 个。
  - 「名单」9 行，到第 9 行、E 列；表头第 1 行：…；隐藏的行 5 行；条件格式 3 条、数据验证 2 处、备注 2 条、超链接 2 个、筛选 A1:D9
  ```

- **写了 `sheet`**：表那一行不带条数，表和图的几行后面缩进两格列出，最后一行是整份的名称：

  ```text
    条件格式 3 条：
      1. C2:C9 值 > 90（底色 #C6EFCE）
      2. D2:D9 包含「否」（字色 #9C0006）
      3. C2:C9 色阶 #F8696B → #63BE7B
    数据验证：C2:C9 整数 0 到 100；D2:D9 列表 是,否
    备注：A2「组长」（编者）；B5「兼职」（编者）
    超链接：E2 https://example.invalid/zhang；E3 → 汇总!A1
    筛选 A1:D9：部门 = 销售（藏了 5 行）
  定义的名称：分数 = 名单!$C$2:$C$9；税率 = 0.13；起点 = 名单!$A$1（只在「名单」）；Print_Area（打印区域）= 名单!$A$1:$E$9（只在「名单」）
  ```

  - **条件格式**：编号是 `excel_format` 的 `conditional` 里 `rule` 写的，按文件里的先后从 1 数：先各个 `conditionalFormatting` 里的每条 `cfRule`，再接 `extLst` 里 `x14:conditionalFormatting` 的。一条一行：范围（几块用逗号）、条件、括号里满足时的样子（`dxfs` 里的底色、字色、加粗……；x14 的规则用自带的 `x14:dxf`）、「满足就不看后面的规则」、扩展里的标「扩展，只能看」。条件：值 > 90、值 介于 a 和 b、公式 =…、包含「字」、开头是、空白、错误值、重复值、唯一值、前 10 项、前 10%、高于平均值、日期在本月、色阶 a → b、数据条 #颜色、图标集 名字，认不出的写「其他（type）」。值是数、带引号的字照写，别的当公式写 `=…`。
  - **数据验证**：范围、种类和界限（整数、小数、日期、时间、字数；介于写「a 到 b」，别的写 `>= a` 这类；日期的界限写成日子），列表写选项（`"是,否"` 去掉引号）或 `=来源`，自定义写「公式 =…」。输错不拦、只警告、只提示的标出来。`extLst` 里的 `x14:dataValidation`（引用别的表的列表）也列，标「扩展，只能看」。
  - **备注**：按格子的先后，「格子「字」（作者）」，字超过 40 个截断、换行换成空格；Excel 加在前面的「作者:」去掉。新式批注一串算一条，标「新式批注」和回复条数；它在 `commentsN.xml` 里的旧式占位（作者 `tc={…}`，或和某条新式批注同一格）不列。
  - **超链接**：外部的写网址（表的关系里的），内部的写「→ 位置」，两样都有的写「网址#位置」，有屏幕提示的加在括号里。
  - **筛选**：表上的 `autoFilter`（表格对象的不算）：每列条件写成「列名 条件」（列名取筛选范围第一行；没有列名写「B 列」）：勾的值「= 销售、技术」（勾了空白加「空白」）、比较「>= 80 且 < 90」、`*字*` 写「包含「字」」、前几项、动态条件、按颜色、按图标；没有条件写「只有下拉箭头，没有条件」。括号里是范围里（表头下面）隐藏的行数，不分是不是筛掉的。
  - **名称**：用户的在前、内置的在后，各照文件里的先后；隐藏的不列；内置的去掉 `_xlnm.`、加中文（打印区域、打印标题、筛选范围……）；局部的写「只在「表」」。
  - 每块最多列 50 条（多的写「等 N 条」），`data` 里是全部。
- **`data`**：每张表多 `counts`（`conditional`、`validations`、`notes`、`links`）和有筛选才给的 `filter`（`range`、`columns[{col, name, condition}]`、`hidden`）；写了 `sheet` 再给 `conditional`（`rule`、`range`、`type`、`text`、`priority`、是才给的 `readonly`）、`validations`（`range`、`type`、`text`）、`notes`（`cell`、`text`、`author`、是才给的 `threaded`）、`links`（`cell`、`url`、`to`、`tip`）。整份的 `names`（`name`、`refers_to`、`sheet`、是才给的 `builtin`、`hidden`、`comment`，含隐藏的）总在，不受 `sheet` 影响。
- **不能增删行列的原因**：备注（`legacyDrawing` + `commentsN.xml`）不再算，只有新式批注（表的关系里有 `threadedComment`）算，标「新式批注」（`Fixed::Comments`）。增删行列时备注跟着格子挪（§7）。表上的 VML 里有备注以外的 `x:ClientData`（复选框、按钮这些表单控件）的标「表单控件」（`Fixed::FormControl`，1.2.0），`excel_edit` 增删行列时同样拒绝。
- **代码**：表尾的 `autoFilter`、`conditionalFormatting`、`dataValidations`、`hyperlinks`、`extLst` 在读格子的同一遍里整棵读进来（`xml/el.rs` 的 `El`、`capture`），交给 `objects.rs` 的 `SheetObjects::take`，记在 `Frame.objects`；差异格式在 `Xlsx` 打开时随样式表读（`Dxf`）；备注、新式批注、人员表在概况要时读（`Xlsx::notes`）；定义的名称在打开工作簿时读（`Xlsx.names`，`DefinedName`）。整理成概况的样子在 `Book::listed`（`CondItem`、`CheckItem`、`FilterInfo`、`Counts`）。

### 7.6 查找替换、填充、排序、备注、超链接（1.2.0 第 3 期）

`excel_edit` 的 `replace`、`fill`、`sort`、`notes`、`links`。位置都按改之前读到的；一批里先在原位置上做改格子、这五项（`edit/ooxml/batch.rs` 规划，`cells.rs`、`links.rs`、`remarks.rs` 写），再增删行列，所以同一批加的行会挪动刚写的备注、超链接。两项点到同一格（填充、排序点到整块）整批拒绝，叫模型分两批；一张表一批里不能既排序又增删行列。一批的查找替换、填充、排序一共最多动 100 万格，超了拒绝（「分几批提交」）。写进格子、备注、超链接的字里有 XML 存不了的控制字符，或超过 32767 个字（公式超过 8192 个字）的拒绝，说清是哪一格。

- **查找替换**：不写 `sheet` 是每张表，不写 `range` 是整张表。`values` 只换文字格和数字格（布尔、错误值、公式格不碰）：数字按读的写法比（`3200.5`，日期格按日期的写法），换完还像数（数、百分比、日期）就写成数，不然写成文字并提醒；文字照原样写（尾部空格留着）。`formulas` 只换公式的字（去掉 `_xlfn.` 再比），换完照写公式的规则核对、去掉上次的结果，坏了或用到自己整批拒绝。不分大小写时按字比；`whole_cell` 整格等于才换。一处最多 1 万格；预览列前 50 格，末尾一行「一共替换 N 格」，没找到只提醒。CSV、TSV 只有 `values`，按字节区间改那几个字段。
- **填充**：照 Excel 的 Ctrl+D、Ctrl+R：第一行（`right` 时第一列）整格抄到整块（值、样式；来源是空格子目标也清空），公式的相对引用按挪的距离改（`formula::copied`，跨几张表的 `一:三!C5` 也挪；挪出表外的那个引用写成 `#REF!`），共享公式先展开，填出来的公式不带结果。合并格、数组公式、保护、表格对象的表头和汇总行拒绝；一处最多 10 万格。
- **排序**：只挪 `range` 里那几列，`header` 时第一行不动、`by` 的列名照表头认（也可写列字母），1 到 3 列，先按第一列。范围写多大都行（`A1:F`、整表 `A1:XFD1048576`）：收到这几列里有格子的最后一行、这几行里有格子的最后一列，收完还超过 100 万格的拒绝。大的先后照 Excel：数 < 文字 < 逻辑值 < 错误值，空格子不管升降总在最后；文字之间不照 Excel：不分大小写，按编码比（ASCII 按字节，汉字按 GBK 编码，GBK 写不出的排最后），常用简体字近似拼音序（GB2312 一级字是拼音序）；ASCII 标点、带重音的字母、繁体字、GBK 扩展字的先后和 Excel（按系统区域的排序规则）可能不同；稳定。公式格按文件里存的结果比，没存结果的拒绝（`recalc` 的结果不写进文件，帮不上）。整行连值、公式、样式一起挪，公式的相对引用（含跨几张表的）按挪的行数改、结果照留。拒绝：数据行里有隐藏的行（「先取消筛选」）、合并格、数组公式、和表格对象重叠、表上有透视表、数据行上有备注或超链接（它们不跟着格子走，先删或在 Excel 里排）。表上和筛选里的 `sortState` 去掉。
- **备注**（旧式批注）：`text` 非空是加或改，空串是删。没有备注的表新建 `xl/commentsN.xml`、`xl/drawings/vmlDrawingN.vml`（`idmap` 接着全工作簿最大的；框的编号在这份绘图的 `idmap` 块里取空号，块号 n 管 `n*1024+1` 到 `n*1024+1023`，块用满了在 `data` 里加一个全工作簿没用过的块号），表的关系里加 comments、vmlDrawing 两条，内容类型加 comments 的 Override 和 `vml` 的 Default，表上照 CT_Worksheet 的先后插 `<legacyDrawing r:id>`，根元素没有关系的前缀就加 `xmlns:r`。新框照 Excel 新建的样子：从右边一列、上面一行起，三列宽、四行高，藏着。作者没写时新的记成空作者、改的保留原作者。删光了去掉部件（同 §7 随行删掉）。新式批注的格子只能删：连同对话、Excel 的旧式占位一起删，部件里不剩就去掉部件和关系；改内容拒绝（「新式批注」）。保护的表、有表单控件或读不懂的 VML 的表拒绝；作者超过 255 字拒绝。一张表的备注一次改完（comments、VML 各解析一次）。
- **超链接**：`url` 只认 `http://`、`https://`、`mailto:`，按 URI 的规矩编码后写进表的关系（`TargetMode="External"`；字母数字、`-._~` 和保留字符照留，已有的 `%XX` 照留，空格、汉字、`[]{}` 这类按 UTF-8 写成 `%XX`）；`to` 是文件里的位置，`表!A1`（表名照文件里的写法，要引号时加上）或定义的名称；`url: ""` 删掉。已有的单格超链接原地换掉，盖住好几格的拒绝；`tip` 写 `tooltip`；`text` 写进格子（文字），同时写 `display`。没人再用的超链接关系去掉；`<hyperlinks>` 没有时照先后插入，一条不剩时去掉。
- **核对**（`verify/bulk.rs`、`verify/links.rs`、`verify/notes.rs`）：预期都由核对自己算：查找替换、填充、排序后的值和公式（自己的替换、自己的相对引用平移、自己的排序键和比法），填充、排序的格子样式（自己读表 XML 的 `s`）；备注读 comments（字、作者）和 VML（框的行列、锚点），先照请求改再按行列去向挪；新建的部件要在包里、内容类型对；`legacyDrawing`、`hyperlinks` 照先后、前缀声明过；超链接逐条比格子、网址（读关系）、位置、提示、显示的字，没人用的超链接关系不许多出来，网址自己按同一套规矩编码再比；排过序的表不许留 `sortState`，排序的范围自己照同样的办法收；新框的编号在自己绘图的 `idmap` 块里、不重号，新用的块号别的绘图没用过；删掉的新式批注不许还在。

### 7.7 表格对象、透视表（1.2.0 第 4 期）

`excel_table` 建、改、删表格对象，建、删透视表；`excel_edit` 的表格里增删列、改列名，有透视表的表、数据源增删行列。选型和规则见 `docs/decisions/0015`。代码：入口 `src/table.rs`（请求类型、`table::table` 走 `edit::guarded`），写入器 `src/table/`（`objects.rs` 表格对象、`pivot.rs` 透视表、`names.rs` 列名和表格名的规矩），结构化引用的解析和改写 `src/structured.rs`（写入器用；`excel_edit` 的改列名、删列也用它），增删行列时跟着改在 `edit/ooxml/tables.rs`、`edit/ooxml/pivots.rs`（表格里的列名、删列的检查、改列名后的改写在 `edit/ooxml/columns.rs`），核对在 `verify/tables.rs`（扩充）、`verify/pivots.rs`、`verify/structured.rs`。`src/table.rs` 是 `excel_table` 的入口（照 `chart.rs` 对 `excel_chart`），读表格对象、透视表的仍是 `src/tables.rs`。

- **先后**：一批里删透视表 → 删表格对象 → 改表格对象 → 新建表格对象 → 新建透视表；`add_pivots.source` 按做完的名字找。这个工具不挪格子。
- **新建表格对象**：`xl/tables/tableN.xml`（部件号整份没用过的；`id` 整份最大加一），根元素带 `name`、`displayName`（一样）、`ref`、`headerRowCount`（没有表头时 `0`）、`totalsRowCount`（有汇总行时 `1`）；有表头时 `<autoFilter ref>` 是不含汇总行的范围；`<tableColumns>` 每列 `id` 从 1 起、`name` 就是表头格子的字；`<tableStyleInfo name showFirstColumn="0" showLastColumn="0" showRowStripes="1" showColumnStripes="0">`（不要样式时不写 `name`）。表上照 CT_Worksheet 的先后在 `extLst` 前加（或接上）`<tableParts count><tablePart r:id/>`，表的关系加一条 `table`，内容类型加 Override。表头格子按列名规矩改写的写成行内字符串；汇总行的格子写标签（`totalsRowLabel` 同字）或 `SUBTOTAL(代码,表[列])`（`totalsRowFunction`：sum 109、average 101、count 103、countNums 102、max 104、min 105、stdDev 107、var 110），不带结果，Excel 打开重算。
- **改表格对象**：`range` 换 `ref`、`autoFilter`，多出的列加 `tableColumn`（`id` 接着最大的）、去掉的列删掉；新行里空着的计算列照 `fills_as_is` 填公式（同加行）。`to` 换 `name`、`displayName`，再改写结构化引用。`style` 换 `tableStyleInfo` 的 `name`。开汇总行：`totalsRowCount="1"`、`ref` 往下一行，写汇总格；关：去掉 `totalsRowCount` 和每列的 `totalsRowFunction`、`totalsRowLabel`、`totalsRowFormula`，清空那一行的格子，`ref` 缩回。
- **删表格对象**：去掉 `tablePart`（一个不剩去掉 `tableParts`）、关系、部件、Override；结构化引用照 Excel 换成普通引用；以它为数据源的缓存把 `worksheetSource name` 换成 `sheet` + `ref`；筛选有条件时藏着的行放出来。
- **结构化引用**（`structured.rs`）：认 `表[列]`、`表[[列]]`、`表[[#特殊],[列]]`、`表[[列1]:[列2]]`、`表[#All|#Data|#Headers|#Totals|#This Row]`、`表[@列]`、`表[@[列 名]]`、只有表名的 `表`，表格自己格子里不带表名的 `[@列]`、`[列]`；转义字符 `'`。字符串里的不认。改写时只换表名、列名那一段，新列名有特殊字符（空格、`[ ] # '`、标点）时那一段写成 `[[…]]`、特殊字符前加 `'`。换成普通引用：整列 `$C$2:$C$20`（`#All` 含表头和汇总行、`#Data` 是数据行、`#Headers` 表头行、`#Totals` 汇总行），本行 `C2`，别的表上的加表名（照 `refs` 的引号规矩）。
- **新建透视表**：
  - 工作簿：`<pivotCaches><pivotCache cacheId r:id>`（照 CT_Workbook 的先后放在 `calcPr`、`oleSize`、`customWorkbookViews` 后面），工作簿关系加 `pivotCacheDefinition`。`cacheId` 整份没用过的。
  - `xl/pivotCache/pivotCacheDefinitionN.xml`：`refreshOnLoad="1"`、`recordCount="0"`、`createdVersion="6" refreshedVersion="6" minRefreshableVersion="3"`；`<cacheSource type="worksheet"><worksheetSource ref sheet>`（或 `name`）；`<cacheFields>` 每个字段一个 `cacheField name numFmtId="0"`，`sharedItems` 空着；要选筛选值的字段列出这一列的值（只认全是文字或全是数，空格子写 `<m/>`，标志位照实写）；分组的日期字段写 `containsDate` 这几个标志、最早最晚日期和 `fieldGroup`。另配一份空的 `pivotCacheRecordsN.xml`（`count="0"`）和关系，照 EPPlus 的做法（Excel 认，没试省掉）。每个新透视表一份自己的缓存，不和已有的共用。
  - `xl/pivotTables/pivotTableN.xml`：`name`、`cacheId`、`dataCaption="值"`、`rowHeaderCaption="行标签"`、`colHeaderCaption="列标签"`、`grandTotalCaption="总计"`（不写时 Excel 照它界面的语言写「Grand Total」）、`outline="1" outlineData="1"`（紧凑布局，Excel 的默认）；`<location ref>` 写主体左上角一格（Excel 刷新后改），`firstHeaderRow="1"`、`firstDataRow` 是列字段（连 `-2`）个数加一、`firstDataCol` 有行字段时 1，有筛选字段时带 `rowPageCount`、`colPageCount`；`<pivotFields>` 和缓存字段一一对应：行列字段 `axis="axisRow|axisCol"` 带 `<items><item t="default"/></items>`，筛选字段 `axis="axisPage"`（选值时列出每项），值字段 `dataField="1"`；`rowFields`、`colFields`（两个以上值字段时最后加 `<field x="-2"/>`）、`pageFields`（选值时 `item` 是下标）、`dataFields`（`name`、`fld`、`subtotal`、`numFmtId`，自定义格式码登记进样式表的 `numFmts`）；`<pivotTableStyleInfo name="PivotStyleLight16" showRowHeaders="1" showColHeaders="1" showRowStripes="0" showColStripes="0" showLastColumn="1"/>`。表的关系加 `pivotTable`，透视表的关系指缓存，内容类型加三个 Override。
  - 日期分组：最细的一级写在原字段的 `fieldGroup`（`rangePr groupBy startDate endDate`，`groupItems` 头尾是「<起」「>止」，中间是 1月…12月、第一季…第四季、2025年…），粗的几级各加一个 `databaseField="0"` 的缓存字段（名字「年」「季度」，和字段重名加数字），`fieldGroup base` 指原字段、`par` 串起来；这些字段的 `pivotField` 列出每个分组项，放在原字段前面的同一个轴上。
  - 放在新表：照 `excel_sheet` 新建表的写法建一张空表，放在数据源那张表后面；位置照「透视表放哪」算主体左上角（新表 A3，筛选字段多于一个时往下让）。
- **删透视表**：去掉表的关系、透视表部件和它的关系、Override；它的缓存没有别的透视表指着时，连同记录部件、工作簿里的 `pivotCache`、工作簿关系、Override 一起去掉；清掉它上次刷新占的格子，值和样式都去掉（`location` 加上面的筛选字段那几行，几列并排筛选时宽 `3×colPageCount−2` 列；`ooxml::Put::Clear`）。同一批里先删再建的，建的时候不把要清掉的格子算成「有内容」。有数据透视图（图表的 `c:pivotSource` 指着它）、切片器、日程表的拒绝。
- **`excel_edit` 的表格里增删列**：`allows` 不再挡在表格列中间增删列；加列时在位置上插 `tableColumn`（列名按规矩），删列时去掉，`autoFilter` 的 `filterColumn colId`、`sortState` 跟着改；删列前用 `structured.rs` 扫整份找点到这一列的引用。改表头格子：`check_table_cell` 放行，算出新列名、写回 `tableColumn name`，再改写全部结构化引用；汇总行有函数的格子照旧拒绝。
- **有透视表的表增删行列**：`model.rs` 不再把透视表记成「只能改格子」；`edit/ooxml/pivots.rs` 在打开时（`Workbook::load`）读每个透视表的 `location`、筛选行数（`rowPageCount`、`colPageCount`）、用着的缓存字段（`axis`、`dataField`，用着的分组字段的 `fieldGroup base`），每个缓存的数据源（表加范围、表格对象和它所在的表、定义的名称和它指向的范围；认不出范围的名称记公式里提到的表，`ref` 认不出的记 `sheet` 那张表；外部、合并计算的不管）、来自数据源列的字段数，载入后（`read_heads`）记下数据源表头那一行的字。规划（`check_pivots`，和 `check_tables` 一起调）：透视表占的地方（`location` 加筛选那几行、并排筛选的列）里插入（`top <= after < bottom`）、删除拒绝「压到透视表…」，上面、左边的放行；认不出范围的数据源那几张表增删拒绝；数据源上删到表头行拒绝；删数据源里的列：字段数和数据源列数对不上（等刷新）拒绝，按位置或那列表头的字对上用着的字段拒绝；加在数据源里或紧贴最后一列后面的列，表头那格空着拒绝（`check_pivot_cols`，空字段名 Excel 刷新报错）。写出（`PivotFollow`，和图表的 `Follow` 一起在每一步后挪）：`location ref` 照 `shift_formula` 挪；表加范围的 `worksheetSource ref` 照 `shift_formula` 加 `grows_into` / `grown_into`（同合计、名称的末尾扩），挪出 `#REF!`、只剩表头拒绝；最后（`finish`，共享字符串放回去以后）比名称的公式、表格对象的范围、表加范围和名称的数据源表头（用着的字段名原来在、现在没了拒绝，别的变了设刷新），变了的缓存只改根元素的 `refreshOnLoad="1"` 和 `ref`，记录部件不动；位置挪了的透视表只改 `location` 的 `ref`。提醒：「透视表「按地区」A3:B7 → A4:B8」「透视表「按地区」的数据源扩进了第 14 行（流水!A1:E14），Excel 打开时刷新」「…的数据源变成 流水!A2:E14…」「…的数据源「流水区」变了…」。改了表格对象（数据源）里没用着的列名，`follow_renames` 把以它为数据源的缓存也设成刷新。没有透视表用的缓存不挡、不挪。连着切片器、日程表、数据透视图的透视表：它所在的表、数据源所在的表（表格对象所在的表、名称提到的表也算）照旧挡；有透视表的表照旧不能排序。核对（`verify/pivots.rs` 的 `follows`，`verify::compare` 每次都跑）：自己的行列映射挪 `location`（不扩）和数据源（扩），比新文件；变了的缓存（含表头变了的）除 `refreshOnLoad`、`ref` 外逐事件一样，没变的缓存和透视表部件逐字节一样，`ref` 认不出的缓存不动；`blocked` 另查该挡的没挡（连着切片器的、认不出范围的数据源那几张表增删了行列，用着的字段名从数据源表头里没了）。
- **借 Excel 刷新**：`office::fresh_caches` 比新旧两份，找出这一批新建、改过、设着打开时刷新的透视缓存；`for_excel` 只给它们里数据源是本工作簿的（`worksheet`，名称的公式里没有 `[` 外部引用）留 `refreshOnLoad`，别的透视缓存、外部数据、数据连接、查询表都关掉（`excel_read`、`excel_calc`、`excel_pages` 一份都不留）。AppleScript 打开的工作簿 Excel 不照 `refreshOnLoad` 刷新（存回的缓存还是 `recordCount="0"`），所以 `READY` 脚本逐表逐张看透视表，缓存的 `refresh on file open` 是真的才 `refresh table`，再算两遍；不用 `refresh all`（会连外部数据）。`excel_table`、`excel_edit` 的 `recalc` 把写好的交给 Excel，读回的工作簿里这些缓存的透视表（`PivotInfo.cache`）按名字找到，读它刷新后的 `location` 加筛选那几行，照 `excel_read` 的 table 视图写，最多 50 行、20 列；公式格的「重算」一段照 `calc::after_edit`（这个工具不挪行列，对应关系是原样）。假 Excel 只刷新一个行字段、求和或计数、没有列字段、筛选、分组的透视表，别的留着不刷新（测「没刷新出来」那条路）。
- **概况**：`TableInfo` 加 `style`；`PivotInfo` 加 `rows`、`columns`、`values`、`filters`（字段名，分组的年、季度照名字）、`refresh_on_open`；`PivotSource` 加 `kind`（`range` / `table` / `defined_name` / `external`）和名称的 `refers_to`。文字：「透视表「按产品」D3:E7（数据源 「流水区」（定义的名称 = 流水!$A$1:$E$13）；行 产品；值 求和项:金额；格子是上次刷新时存的值）」，打开时刷新的换成「Excel 打开时刷新，格子是空的或旧的」；有透视表的表、数据源所在的表不再写「只能改格子」。
- **Excel 验收的结论**（`tests/office_tables.rs`，Excel 16 for Mac 跑过，打开都没弹修复）：
  - 空的缓存记录部件（`count="0"`）Excel 认，刷新后写满；`location` 只写一格行，刷新后 Excel 改成整块。
  - `firstDataRow`：Excel 存回的是列字段（连「值」`-2`）个数加一（没列字段 1，只有 `-2` 或一个列字段 2，列字段加 `-2` 是 3）；原来有两个时写 2，Excel 不修复、自己改，现在照它写。
  - 分组项的字（`1月`、`第一季`、`2025年`）Excel 刷新时照它界面的语言重写（英文界面是 `Jan`、`Qtr1`、`2025`），头尾的「<2025/11/3」「>2026/4/29」和 `startDate`、`endDate`（最晚一天加一天）原样留着；它存回的分组底的 `maxDate` 写成 `endDate`，我们写最晚那天也认。
  - 刷新后读回的格子是值，不套数字格式；值字段的 `numFmtId` Excel 照用到格子上。「列字段 + 两个值」时列总计的表头（「Total 金额合计」）照 Excel 界面的语言写，改不了。
  - 数据源加行、中间加列（旧缓存的字段还是旧的）、删没用着的列、整块往下挪，设成打开时刷新都对得上，合计照旧。

### 7.8 图表补全、图片（1.2.0 第 5 期）

`excel_chart` 加面积、散点、组合图和样子，组合里的图能删；`excel_edit` 加在图的数据末尾的行列扩进图；新工具 `excel_image` 插、换、删图片，`excel_outline` 列图片。选型和规则见 `docs/decisions/0016`。代码：图表照旧在 `src/chart/`（新的 `combo.rs` 组合图的分组和坐标轴、`style.rs` 图例、轴标题、数据标签、颜色、数字格式），图片在 `src/image.rs`（请求类型、走 `edit::guarded`）和 `src/image/`（`probe.rs` 认格式和像素、`model.rs` 列出、`apply.rs` 写出）；锚点、组合、删 drawing 这些图表和图片共用的放 `src/drawing.rs`（从 `chart/apply.rs` 挪出来）；核对在 `verify/charts.rs`、`verify/images.rs`。

- **新类型**：
  - 面积：`c:areaChart`（`grouping` `standard`、`varyColors` 0），系列 `idx`、`order`、`tx`、`spPr`、`cat`、`val`；坐标轴同柱形图，数值轴 `crossBetween` 是 `midCat`。
  - 散点：`c:scatterChart`（`scatterStyle` `lineMarker`、`varyColors` 0），系列写 `xVal`（第一列的数，`numRef` 带 `numCache`）、`yVal`，`spPr` 里 `a:ln` 是 `noFill`（只有标记），`smooth` 0；两根 `valAx`（x 在下、y 在左带主网格线，`crossBetween` `midCat`）。x 那一列有不是数的格子（空的除外）拒绝：「散点图的 x 值要全是数（第 N 格是「…」）：文字的分类用折线图」。
- **组合图**（`chart/combo.rs`）：把系列按 (类型, 主/次) 分组，每组一个绘图元素；`plotArea` 里先排绘图元素（面积 → 柱或条 → 折线，主在次前），再排坐标轴（主 `catAx`、主 `valAx`、次 `valAx`、次 `catAx`，照 Excel 存的先后）。次数值轴 `axPos` 是 `r`（条形是 `t`），`crosses` `max`，没有网格线；次分类轴 `delete` 1，`crosses` `autoZero`。轴号新图用 `500000001` 起，改图时取整张图没用过的。改已有组合：认出每个绘图元素的两个 `axId` 属于哪组（和第一个绘图元素同一对的是主），系列挪组时整个 `c:ser` 搬过去（换类型时只留通用的几样，同 `0012`），空了的绘图元素去掉，次坐标轴空了连两根轴去掉。拒绝：系列的 `type` 是 `pie`、`scatter`，或图本身是饼、散点又给了 `series[].type`、`secondary`：「饼图、散点图不能放进组合」；条形和别的类型在同一张图：「条形图只能和条形图组合（横条的坐标轴和柱、折线、面积对不上）」；全在次坐标轴：「至少一个系列要留在主坐标轴」。
- **预览的字**：新建组合图「表「销售」新建组合图（柱形图 + 折线图）「收支」：数据 '销售'!A1:C13（按列分系列），2 个系列，放在 E34:L48；「支出」折线、次坐标轴」（类型照 `kind_label`，几种按绘图元素的先后用「 + 」连）；改图每样一段：「系列 2「支出」改成折线、走次坐标轴」「颜色 #70AD47」「图例去掉」「数值轴标题「收入（元）」」「数据标签：值，外侧，#,##0」；换类型带隐藏系列的加「（隐藏的 1 个系列一起换）」。
- **隐藏的系列**：读绘图元素 `c:extLst` 里 `c15:filtered*Series` 的 `c15:ser`，概况给个数（`hidden_series`）、文字「另有 N 个隐藏的系列」。换类型时元素名换成新类型的（`filteredBarSeries` ↔ `filteredLineSeries` ↔ `filteredAreaSeries`，`ext` 的 `uri` `{02D57815-91ED-43cb-92C2-25804820EDAC}` 和 `xmlns:c15` 照旧），`c15:ser` 里照可见系列的规矩只留通用的几样、补新类型要的；新的绘图元素里接上这段 `c:extLst`。
- **样子**（`chart/style.rs`）：
  - 图例：`c:legend` 在 `plotArea` 后面；`legendPos` `r`、`l`、`t`、`b`、`tr`，`overlay` 0；`none` 去掉整个 `c:legend`；改位置时换 `legendPos`、去掉 `c:layout`，`c:spPr`、`c:txPr` 留着。
  - 轴标题：`c:title`（`tx` `rich` + `overlay` 0）写在轴的 `majorGridlines`、`minorGridlines` 后面、`numFmt` 前面；竖着的轴（柱、折线、面积、散点的数值轴，条形的分类轴，次数值轴）`a:bodyPr rot="-5400000" vert="horz"`。改已有的标题只换字（同 `0012` 改图的标题）。空字符串去掉。
  - 轴的数字格式：换掉（或加）轴的 `c:numFmt`：`formatCode` + `sourceLinked="0"`；空字符串写 `General` + `sourceLinked="1"`。
  - 数据标签：每个系列一份 `c:dLbls`（放在系列的 `dPt` 后、`trendline` 前）：`numFmt`（给了格式时，`sourceLinked="0"`）、`dLblPos`（给了位置时）、`showLegendKey`、`showVal`、`showCatName`、`showSerName`、`showPercent`、`showBubbleSize` 六个全写（少写 Excel 会当成显示），几样一起时 `separator` 写 `, `（中文 Excel 默认的逗号加空格），饼图加 `showLeaderLines` 1。位置 `center` `ctr`、`inside_end` `inEnd`、`inside_base` `inBase`、`outside_end` `outEnd`、`left` `l`、`right` `r`、`above` `t`、`below` `b`、`best_fit` `bestFit`。拒绝写法：「折线图的数据标签位置只能是 center、left、right、above、below」（别的类型同理）；面积图写了位置：「面积图的数据标签不能设位置」；不是饼图写 `percent`：「只有饼图能显示百分比」。
  - 颜色：`#RRGGBB`（`#` 可省，大小写都认，别的写法拒绝），写成 `a:solidFill` > `a:srgbClr`：柱、条、面积换掉 `c:spPr` 里的填充（`solidFill`、`gradFill`、`pattFill`、`noFill`、`blipFill` 中的那个），`a:ln` 留着；折线换掉 `c:spPr` > `a:ln` 里的填充，`c:marker` 的 `symbol` 不是 `none` 时它的 `c:spPr` 填充和线也换；散点换标记的填充和线，系列的线是 `noFill` 的不动。没有 `c:spPr` 的加一个。饼图拒绝：「饼图每块颜色不同，不能设系列颜色」。
- **改图能动什么**（`model::chart_doc` 的 `editable` 放宽）：二维的柱、条、折线、面积、饼、散点和它们的组合（只有 `barChart`、`lineChart`、`areaChart`，最多两组坐标轴）。`ChartInfo` 的系列按 `c:order` 排，多出 `type`（组合图才给）、`secondary`（是才给）；`hidden_series`。绘图元素不止一个就是组合图（同一种分在主、次坐标轴上也是），`kinds` 每种只写一次。散点图的文字把「分类」写成「x 值」。
- **删组合里的图**：`chart/apply.rs` 不再拒绝 `grouped`；删的时候按 `drawing.rs` 的规矩：锚点里只去掉那个 `graphicFrame`；它所在的组合一个不剩就去掉这个组合（是最外层的去掉整个锚点）；组合的 `grpSpPr` 不动。删光一张表上的东西照旧去掉整个 drawing。
- **末尾扩**（`edit/ooxml/charts.rs`）：`Follow::moved` 对加行（列）的那一步，挪完以后对每个 `f`：原来的公式 `grows_into`（同名称：`here` 空、`pos` 0）就用 `grown_into` 扩；`growth_warnings` 里图表那段改成「扩进了」：「表「销售」的图 1「月度收支」的数据（'销售'!$A$2:$A$13、'销售'!$B$2:$B$13、'销售'!$C$2:$C$13）扩进了新行」（图表页写「图表页「…」的图 1」，没标题不写「…」）。按行分系列、在最后一个系列后面加了一行时另提醒：「…的图 1 按行分系列，新加的第 N 行没有成为新系列：要的话用 excel_chart 改 data」（按列分系列的加列同理：「按列分系列，新加的 E 列…」）。数据透视图（`c:pivotSource`）不扩。核对（`verify/charts.rs` 的 `follows`）用名称那套会扩的换算（`Where` 的 `grow`）自己算一份。
- **图片**（`excel_image`）：
  - **列出**（`image/model.rs`，概况用 `image::in_package`）：每张表（含图表页）的 drawing 里每个 `xdr:pic`，按先后编号；`name` 取 `cNvPr name`、`alt` 取 `descr`；格式看 `r:embed` 指的部件的文件头（`image/probe.rs`），`a:blip` 的 `extLst` 里有 `asvg:svgBlip` 的写 `svg`，只有 `r:link` 的写 `linked`；原始像素是文件头里的，显示大小是 `oneCellAnchor` 的 `ext`（或 `pic` 的 `a:xfrm` `a:ext`，`absoluteAnchor` 的 `ext`）÷ 9525；`at` 照锚点（`twoCellAnchor` 写盖住的格子，`oneCellAnchor` 写左上角，绝对的不给）。概况文字：表那一行「；图 N 张、图片 M 张」，图下面每张图片一行：「图片 2.「logo」PNG 120×40，在 A15:C17」「图片 3.「logo 副本」PNG 120×40，从 H35 起，显示 60×20」，后面依次加「，替代文字「…」」「（在组合里）」「（链接到外部文件，只能删）」；最多 30 张，同图表的收法（`IMAGES_SHOWN`）。
  - **读文件**：工具层（`tools.rs` 的 `excel_image`）对 `add`、`replace` 里每个不同的 `path` 调一次 `ctx.files.read`，读不了的记下 core 给的那句（不在允许读的范围、读不了），读到的字节放进请求（`ImageRequest.files: HashMap<String, Result<Vec<u8>, String>>`，不序列化），写入器和核对都只用这份字节。
  - **认格式**（`image/probe.rs`）：PNG `89 50 4E 47 0D 0A 1A 0A` 后第一个块是 `IHDR`，宽高是大端 4 字节；JPEG `FF D8` 起逐段跳，`SOF0`–`SOF15`（不含 `C4`、`C8`、`CC`）里取高、宽（大端 2 字节），碰到 `SOS` 还没有帧头算坏的；GIF `GIF87a`/`GIF89a` 后小端 2 字节的宽、高。点名拒绝的：`<svg` / `<?xml`（SVG）、`II*\0` / `MM\0*`（TIFF）、`BM`（BMP）、`RIFF….WEBP`、`….ftypheic`/`ftypheif`/`ftypmif1`（HEIC）、`%PDF`、EMF（`01 00 00 00` 且第 40 字节起 ` EMF`）、WMF（`D7 CD C6 9A`）。拒绝写法：「图片 samples/out/images/vector.svg 是 SVG（只认 PNG、JPEG、GIF）：请先转成 PNG 再插入」；认不出：「图片 … 不是 PNG、JPEG、GIF 图片（只认 PNG、JPEG、GIF）」；太大：「图片 … 有 N MB，一张最大 20 MB」；读不了：「图片 … 读不了：<core 的那句>」。
  - **插入**（`image/apply.rs`）：部件 `xl/media/imageN.<png|jpeg|gif>`（`NewPart` 加一种 `Bytes(Vec<u8>)`，`repack` 写原字节、用 deflate），关系类型 `…/relationships/image`，内容类型缺这个扩展名（不分大小写）的 `Default` 就加（`image/png`、`image/jpeg`、`image/gif`）。锚点：
    - 像素大小：`<xdr:oneCellAnchor><xdr:from>…</xdr:from><xdr:ext cx cy/><xdr:pic>…</xdr:pic><xdr:clientData/></xdr:oneCellAnchor>`；
    - 列行数：`<xdr:twoCellAnchor editAs="oneCell">` 的 `from`、`to`（偏移 0），`pic` 的 `a:xfrm` 照默认列宽（64 像素）、默认行高（20 像素）估一个 `ext`（Excel 照锚点画）；
    - `xdr:pic`：`nvPicPr`（`cNvPr id`（drawing 里最大的加一）`name` `descr`、`cNvPicPr` > `a:picLocks noChangeAspect="1"`）、`blipFill`（`a:blip r:embed`，`xmlns:r` 在 `a:blip` 上声明，`a:stretch` > `a:fillRect`）、`spPr`（`a:xfrm`（`a:off` 0 0、`a:ext`）、`a:prstGeom prst="rect"` > `a:avLst`）。
    - 表没有 drawing 时新建一份（同 `0012`）。图表页上插拒绝：「「图表1」是图表页，不能插图片」。
    - 预览：「表「预算 表」插入图片「图片 1」：PNG 120×40 像素，从 G2 起，显示 60×20 像素」；列行数的：「…：JPEG 64×32 像素，占 G2:I5（3 列 × 4 行）」。宽高都给、比例差超过 1%：「…被拉伸（原图 3:1，显示 1:1）」；显示的宽或高超过 2000 像素：「…很大（显示 N×M 像素）：要小一点写 width」。
  - **替换**：新部件、新关系，`a:blip` 的 `r:embed` 换成新关系号，去掉 `a:srcRect`、`asvg:svgBlip` 扩展（进提醒）；`ratio` 的锚点改法见 `0016`。旧关系、旧部件没人用了去掉（`referenced` 照旧）。预览「表「月度」图片 2「logo」换成 square.png（PNG 40×40 像素），位置和框不变」、「…，按新图比例：宽不变，显示 120×120 像素」；`box` 比例不同提醒「…新图比例 1:1、框 3:1，被拉伸：要按新图比例写 fit=ratio」。原来带裁剪（`l`、`t`、`r`、`b` 有不是 0 的）提醒「…原来的裁剪去掉了（新图不裁）」，带 SVG 提醒「…原来带的 SVG 去掉了，换成的图只有 PNG」；`extLst` 里只剩 SVG 那个 `a:ext` 时整个 `extLst` 去掉。共用数据的几张只换点名的一张，提醒「表「月度」图片 2 和图片 3 共用图片数据：只换了图片 2，图片 3 还是原来的图」。`ratio` 的行高读表 XML 的 `sheetFormatPr defaultRowHeight` 和每个 `row` 的 `ht`、`hidden`（读到 `sheetData` 完）。
  - **删**：同删组合里的图的规矩（`drawing.rs`），预览「表「月度」删图片 3「logo 副本」」，共用的图片数据还有别的图（这一批没删、没换的，哪张表都算）用时提醒「表「月度」图片 3 的图片数据还给图片 2 用着，留着」（别的表上的写「表「X」图片 2」）。
  - **拒绝**（都进 `rejected`）：表名、编号不对（「表「月度」只有 3 张图片」）；设了保护的表；同一张图一批里出现两次；`size` 和 `width`、`height` 一起写；`at` 不是格子；`fit` 不是 box、ratio；`fit=ratio` 用在组合里的图（会挪动组合）、锚点没存宽的图；`size` 超出表的边；替换链接的图；CSV、TSV；文件的四种（读不了、格式、太大、宽高为 0）。只给 `file` 报 `bad_args`（「只给了 file：excel_image 只管插入、替换、删图片。」，建议「要看有哪些图片、编号用 excel_outline（写 sheet 只看一张表）」，能重试）；.xls 这类报 `read_only_format`。
- **共用的 `drawing.rs`**（从 `chart/apply.rs` 挪出，图表、图片都用）：`read_drawing` 读 drawing 和锚点（`Obj`：`charts` 是 `ChartRef`、`pics` 是 `PicRef`，各带在锚点里的路径、关系号、在不在组合里）；`cut` 在锚点里去掉几个成员（`Cut::Whole` 去掉整个锚点，`Cut::Parts` 去掉成员、空了的组合跟着去掉）；`free_part`、`free_id` 找空的部件号、关系号，`Drawing::next_id` 给 `cNvPr id`；`with_drawing`、`without_drawing` 给表加、去 `<drawing>`；`content_types` 加删 `Override`、加 `Default`；`referenced` 找没人用的部件。一次改动用 `Batch` 攒起来：`modified` 换部件、`remove` 删成员（删光去掉 drawing 和关系、没人用的部件连带去掉）、`target` + `new_part` + `link` + `place` 往表的 drawing 里加锚点，`finish` 一次写出。`chart` 和 `image` 各自只管自己的部件。
- **核对**：见 `0016`「独立核对」。`tests/rules.rs` 的 `WRITERS` 加 `drawing`、`image::apply`、`image::model`、`image::probe`、`chart::combo`、`chart::style`。
- **概况的 `images`**：`Outline` 加 `images: Vec<ImageInfo>`（`sheet`、`image`、`name`、`alt`、`format`、`width`、`height`、`shown_width`、`shown_height`、`at`、`grouped`、`linked`），读不出时和图表一样开头加一句「图片读不出（部件坏了）」。
- **Excel 验收的结论**（`tests/office_visuals.rs`，Excel 16 for Mac 跑过，打开都没弹修复）：新建书上的散点、面积、组合图（次坐标轴、数据标签、图例、颜色、数字格式）、换类型、删组合里的图（只剩一个成员的组合留着）、在数据末尾加行扩图；Excel 另存过的 `fixed/gallery.xlsx` 上改图、插图、换图（box、ratio）、删共用数据的图、增删行列后图片跟着挪，Excel 都照样打开，存回后读回的结果和预期一致。

### 7.9 收口：`items`、复制带对象、大表（1.2.0 第 6 期）

范围和替站主选的见 `docs/decisions/0017`。

- **`items`**（七个改文件的工具都有）：`EditResult` 加 `items: Vec<Item>`，`Item { op, index, follow, kind, sheet, at, before, after, count, status, notes, text }`，`Status = Ok | Warning | Rejected`，`Kind = Cell | Range | Rows | Cols | Sheet | Name | Chart | Image | Table | Pivot`（serde 小写）。写入器不再直接往 `preview`、`rejected`、`warnings` 里推字，改调 `edit::Report`（`edit/report.rs`）：`done`（能做的一处）、`follow`（跟着改的，插在同一项最后一条后面）、`reject`（做不了的一处）、`refuse`（记过的一处后来查出做不了）、`warn`、`warn_at`（挂到同一项上，先找请求点名的那条）、`warn_all`、`reject_all`（只进顶层）、`summary`（只进 `preview`）、`order`（照清单里参数的先后排，预览照文件先后写出来的 CSV、几组交错规划的工具最后调一次）、`into_result`。它同时记 `items` 和三个字符串数组，保证两边一字不差。一张表上一批对象（条件格式、数据验证）一起规划的，写入器先记「第几处说了什么」（`format/write.rs` 的 `Said`、`edit/ooxml/columns.rs` 的 `Said`），再按请求的下标记进 `Report`。工具层 `edit_output` 把 `items` 放进 `data`。

  | 工具 | `op` | 一条是什么 | `before` / `after` |
  | --- | --- | --- | --- |
  | `excel_edit` | `changes`、`notes`、`links` | 一格 | 格子的写法 / 备注的字 / 链接 |
  | | `replace` | 一格（一项最多 50 条，再多并成一条带 `count`） | 格子的写法 |
  | | `fill`、`sort` | 一块（`count` 是格数、行数） | 没有；`text` 说怎么填、按什么排 |
  | | `add_rows`、`add_cols` | 一项（`at` 是 `after`，`count` 是几行几列） | 没有 / 新行（`网费 \| 100`，几行各一行）、新列的值 |
  | | `delete_rows`、`delete_cols` | 一行、一列 | 那一行（`A=… \| B=…`）、那一列有内容的格子（`B1=… \| B2=…`，最多 20 格）/ 没有 |
  | `excel_create` | `sheets` | 一张表 | 给的名字（被改过时）/ `2 行 × 2 列` |
  | `excel_format` | `cells` | 一块（`count` 是格数，整行整列是行数、列数） | 没有 / 改成什么样 |
  | | `merge`、`unmerge` | 一块 | 拆掉的合并格 / 合并成的 |
  | | `conditional`、`validation`、`filter` | 一项（规则、验证、筛选） | 没有；`text` 说改成什么 |
  | | `columns`、`rows`、`freeze` | 几列、几行、冻结 | 没有 / 新的宽、高、冻结 |
  | `excel_sheet` | `add`…`copy` | 一张表 | 删、改名的原名 / 新名、挪到第几个、新表几行放第几个 |
  | | `names` | 一个名称的一种改动（改名、改指向、改备注各一条） | 原名 / 新名、新指向、新备注 |
  | `excel_chart` | `add`、`edit`、`delete` | 一张图 | 删的是概况里那一行（类型、标题、数据），别的没有 |
  | `excel_image` | `add`、`replace`、`delete` | 一张图片 | 没有；`text` 说名字、格式、位置 |
  | `excel_table` | 五组 | 一个表格对象、透视表（改一项可以有几条：范围、名字、样式、汇总行） | 删的是范围，别的没有 |

  跟着改的（`follow: true`）用引起它的 `op` + `index`：合计这类扩进新行新列的公式、跟着挪的透视表范围、`excel_table` 和 `excel_edit` 改名改列名时改写的公式（照 `preview` 一格一条）；`excel_sheet` 改表名、名称时跟着改的一张表并成一条（`at` 是那张表，`count` 是几处）。
- **序列化**：请求类型都 `Serialize + Deserialize + PartialEq`，`EditResult`、`Item` 都 `Serialize + Deserialize`；`bytes`、`ImageRequest.files` 不序列化。`excel_create` 加 `CreateRequest { name, sheets }`，只为调用方存请求；`create`、`create_limited` 照旧收 `&[NewSheet]`。
- **同一张表既增删行又增删列**：去掉 `edit/ooxml.rs`、`edit/csv.rs` 里「不能同时增删行和增删列」的拒绝，改成两条：新行的值落在这一批要删的列上、新列的值落在这一批要删的行上，拒绝。写入器的先后照旧（先改格子，从右往左加列，从下往上加行，最后一次删行删列）；新行的值按改之前的列号换成加列以后的列号再写（`write.rs` 的 `spread`，CSV 是 `Cols::spread`），新列在新行里空着；新列的值只写原有的行。新行里的公式先照「只做完这一条加行」理解行号，再照加列挪列（停在加列位置上的范围和别的行一样扩进新列）。核对（`verify.rs` 的 `expected_cells`）新行的列、新列的行都按另一套映射换算，交叉格是空的。
- **复制表带对象**（`sheets/copy.rs`，新）：`Copier` 先扫整份已有的表格对象 `id` 和名字、VML 的块；复制一张表时逐个跟它的关系：外部的照抄，图片、媒体这类（`SHARED`）新关系指着同一个部件，drawing、chart（连 `chartStyle`、`colors`、`userShapes`）、comments、vmlDrawing、table、打印设置（`COPIED`）复制一份、取没用过的部件名，部件自己的 rels 关系号照抄，加内容类型。`c:f` 里的表名照 `sheets/refs.rs` 的扫描换成新表（只换指着源表的，`formula::quote_sheet` 写）；表格对象改 `id`、`name`、`displayName`（`fresh_table_name`），新表上的格子公式、计算列、汇总行、条件格式和数据验证公式里的结构化引用用 `structured.rs` 的改名换掉；VML 换 `o:idmap`、`o:spid`、`id`。图片的 `r:embed` 关系号照抄，新 drawing 的 rels 指着原来的图片部件。拒绝的在 `copy::problem`，`sheets/write.rs` 的 `copy_problems` 从表的关系往下走一遍收原因。核对 `verify/copy.rs`：新旧两份逐个关系比，图只差 `c:f` 里的表名，VML 只差编号，表格对象只差 `id`、名字和公式里的名字，别的逐字节一样；表格对象名、`id`、VML 的块整份不重。
- **`.xlsm`**：`sheets/write.rs` 看工作簿的关系里有没有 `vbaProject`，有就在删表、复制表那一项挂提醒（见 `0017`「块 2」）。
- **命名空间前缀**（`xmlns.rs`，新）：`unprefix(xml) -> Result<Cow<str>, Fail>`，根元素带前缀、前缀绑着主命名空间时，元素名去掉前缀、根上补 `xmlns`，原声明留着；默认命名空间被占或前缀被改绑交 `Fail`。`pkg.rs` 的 `Package::read` 读每个部件时都过一遍（写入器才用 `Package`，读的路径 `xlsx.rs` 不动），`Fail` 报 `Unsupported`。核对的另一份在 `verify/plain.rs`（`edit::guarded` 先把新旧两份改写再交给各工具的核对，另查前缀没留下）。
- **表名的引号**：`formula::quote_sheet`、`formula::needs_quotes` 一份（原 `chart/pkg.rs` 删掉，`sheets/refs.rs` 改用它，`structured.rs` 经 `refs::prefix_text` 用它）。核对在 `verify/` 另写一份。
- **1904**：`tests/date1904.rs` 拿 `samples::date1904_ledger_xlsx`（`ledger_xlsx` 的 1904 版，序号少 1462）和 1900 的那份跑同样的请求比结果。结论见 `0017`「块 2」。
- **大表**（量出来的数和省在哪见 `0017`「大表量下来」）：
  - 量：`examples/measure.rs` 有 `format-col`、`edit-cells`、`add-row`、`chart`、`table`、`pivot`、`image`、`rename`、`all`，每种记一次工具调用的总时间和单独一遍核对的时间；`ENGINE_EXCEL_STEPS=1` 时 `src/steps.rs` 的 `step("…")` 把写入器、核对里各步的用时打在标准错误上（feature `samples` 以外是空函数）。`tests/big.rs`（`#[ignore]`）在 `local/excel/xlsx/big/` 上查上限。
  - 核对：`verify/pkg.rs` 的 `same_raw`（压缩字节、CRC、压缩法一样）让「改写的部件读得通」跳过原样复制的部件，`Kept` 认出没动的表（部件原样、共享字符串和样式只往后加），`verify.rs` 的 `untouched` 再去掉请求点名的表，两样都满足的逐格比跳过；表格对象的表头、汇总行用逐表比时顺手取的格子（`on_rows`），不再另读一遍。`verify/format.rs` 只用 calamine 比改了的表；自己读样子时格子只取 `r`、`s`。`verify/tail.rs` 的规则、分页符、规则公式只扫 `sheetData` 后面那段（`tail_part`）。格子坐标的表用 `verify.rs` 的 `CellHash`。
  - 写入：格子的属性只扫一遍（`edit/ooxml/model.rs` 的 `cell_of`、`format/write/sheet.rs`）；`pkg.rs` 解压后超过 20 MB 的部件用第 2 档压缩。
  - 流式局部改写没做（各项已达标；`excel_edit` 读整份模型是剩下最贵的一步，见 `0017`「已知」）。
- **核对补盲点**：`verify/columns.rs`（新，列宽逐列跟着增删列，别的改过的表 `<cols>` 不变；`verify/copy.rs` 查复制出来的表 `<cols>` 和源表一样）；`verify/rules.rs`（新，条件格式、数据验证的公式照写入的先后换算后比：先加、再删行、再删列，删的那步照新左上角平移；扩展里的公式一字不变），从 `tail.rs` 调；`tail.rs` 另查只改格子时表尾逐字节不变；`verify/charts.rs` 的 `same_but_refs` 查增删行列、改名、复制表后图表除 `f` 外逐字不变（`follows`、`names.rs` 的 `compare_parts`、`copy.rs`）；`verify/chart_doc.rs` 的 `rest_of_plot` 查 `excel_chart` 没点名的绘图区、绘图元素和轴的设置。写坏的输出在 `tests/verify_gaps.rs`。
- **Excel 验收的结论**（2026-12-08）：复制带对象（`gallery.xlsx` 的组合图和图片、新建表上的表格对象、备注、图）、一批里加行又删列、`.xlsm` 删表和复制表，交给 Excel 原样打开都不修复、不弹框；存回读回对，VBA 工程的模块代码一字不差。`.xlsm` 删表、复制表放行并提醒。详见 `0017`「Excel 验收」。

## 8. 从两家搬什么、怎么核对旧行为

| 什么时候 | 搬什么 | 怎么核对 |
| --- | --- | --- |
| 读（1.0.0，做完） | Pomelo `excel.rs` 的读（`Book::open`、`parse_sheet`、`Styles`、日期、公式文字、`outline`、`read_rows`、`merged_text`）；`office.rs` 的 `read_table`、`parse_csv`、`table_query`；Pith `content.rs` 的 `csv_rows`、`decode`、`sheet_text` | Phase 1 先把这几段旧代码原样复制进测试的对照工具（`tests/baseline/`，只补最少的垫片，不进库），在样本和真实副本上跑一遍，结果存成对照：样本的进 `tests/fixtures/baseline/`，真实副本的只放 `local/baseline/`。搬完逐字段比；有意的差别（物理行号、日期写法、编码）写进 `tests/fixtures/baseline/DIFF.md` |
| 改与建（1.1.0，做完） | Pomelo `plan_cell`、`plan_add`、`plan_delete`、`ranges_ending_at`、`apply`、`new_xlsx`、`clean_sheets`、`preview` 和它们的 14 个测试 | 测试搬过来照样过；同样的改动，新文件和旧 `apply` 逐字节一样；借本机 Excel 打开重算、读回，公式的结果对（Mac，`#[ignore]`） |
| 接 Pomelo（1.1.0 发版以后） | 换 `excel.rs`、`office.rs` 表格部分；`pomelo_excel`、`pomelo_table` 换成引擎的工具，Pomelo 照名字覆盖说明，`excel_edit` 的 `check_only` 默认 `true` | 柚子的工具箱测试（`excel_reads_proposes_and_writes`）、`chat.rs` 里读改 Excel 的测试照样过；`pomelo_table` 原来的行号不算表头，换成物理行号，提示词和测试跟着改 |
| 接 Pith（同上） | 换 `content.rs` 的表格和 CSV | `csv_handles_quotes_and_delimiters`、`spreadsheets_pdfs_and_documents`、`encodings` 照样过；`fixtures::platform_xlsx` 读出的正文和原来一样（日期从序号变成日期是改进，写进 DIFF） |

**回退**：引擎有问题，App 把 tag 改回上一版。接入本身有问题，装回 App 的上一版，或 `git revert` 接入那几笔。不在 App 里留新旧两套。

## 9. 样本和真实文件

- **生成的样本**（`samples` feature，能提交）：
  - 搬 Pomelo `tests::sample_xlsx`：共享字符串（含富文本）、日期、百分比、自定义日期格式、共享公式、合并的标题、合计、第二张表引用带空格的表名、定义的名称、`calcChain`；
  - 搬 Pith `research/fixtures.rs` 的 `platform_xlsx`；
  - 新拼的：1904 年起算；隐藏的表和行；设了保护的表；数组公式；行内字符串；布尔和错误；带注音的字符串；图表页；带图表、表格对象、批注、透视表、扩展条件格式的表（只放标记）；数据验证、超链接、筛选；整份要全量重算的；没存结果的公式；`007` 和 18 位证件号；很长的格子；
  - CSV：UTF-8、带 BOM、UTF-16 LE / BE、GBK、Big5；逗号、制表符、分号；引号里有分隔符、换行、两个引号；第一行是没有分隔符的表题；`\r\n`；
  - 10 万行 × 10 列的大表：测试时现拼，不提交。
- **借 Excel 转的固定样本**（提交进 `samples/fixed/`）：.xls、.xlsb 纯 Rust 写不出来。Phase 1 用本机 Excel（`scripts/fixed-samples.sh`）把生成的 .xlsx 各另存成 Excel 存的 .xlsx、.xls、.xlsb、.ods，再加一份加了打开密码的。都是自己生成的，没有许可证问题；来源写进 `samples/README.md`。
- **真实文件**（只在本机 `local/`，不进 Git）：站主给的副本，见 `HANDOFF.md`「等你」；另有站主同意下载的公开测试文件约 40 份（来源、许可在 `local/excel/SOURCES.md`，`docs/decisions/0002`）。批量核对在 `tests/real.rs`，标 `#[ignore]`，用环境变量 `ENGINE_EXCEL_REAL=<目录>` 指过去，`--test-threads=1` 手动跑（命令在文件开头）：每份读一遍 `outline`、每张表读完、和 calamine 逐格对值（`real_copies`）；每份做几处改动再核对、读回（`real_edits`、`real_column_edits`、`real_formats`、`real_sheets`、`real_table_edits`、`real_charts`）；1.2.0 各期的工具每份做一批代表性的改动，要么交文件、要么拒绝，崩溃和核对不过算 Bug（`real_writes`，结论见 `0017`「真实文件验收」）。报告写进 `local/excel/real-report.txt`。

## 10. Mac 专属

| 什么 | 怎么做 | 没有时 |
| --- | --- | --- |
| Numbers 的文字和值 | 借装着的 Numbers 导出 .xlsx 再读（`docs/decisions/0004`） | `numbers_missing`；非 Mac 交 `Unsupported` |
| 重算、页图（1.2.0） | 借 Excel 在 core 的槽位里打开副本、重算、另存或导出 PDF，页图由 engine-pdf 画（§14，`docs/decisions/0013`） | `no_excel`；`recalc` 照常交存的值并说明没重算 |
| 借 Excel 的验收 | 打开引擎写的文件、重算、另存到临时目录、读回比公式结果；不开窗口 | 只是手动跑的测试，不进工具 |
| 借 Excel 转固定样本 | 一次性，Phase 1 | — |

engine-pdf 只在 Mac 上依赖（`[target.'cfg(target_os = "macos")'.dependencies]`）。别的全是纯 Rust，Linux 上能编译、能测。真实副本只在本机。

## 14. 算好的值和页图（1.2.0 第 2 期）

借本机 Excel，走 engine-core 的槽位（core `docs/design.md` §13）。选型见 `docs/decisions/0013`。

- **交给 Excel 的副本**（`office.rs`）：.xlsx、.xlsm 去掉 `calcChain.xml` 和宏部件（`vbaProject.bin`、签名，连同关系、内容类型）、要求打开时全量重算，主部件的类型（带宏的、模板的）改成普通工作簿的，存成 .xlsx；有外部链接的加 `updateLinks="never"`，数据连接、查询表、透视缓存的 `refreshOnLoad` 关掉（不联网、不弹提示）。.xls、.xlsb、.ods 原样交。不交的：CSV、TSV、Numbers、Excel 2003 XML，有 Excel 4.0 宏表、对话框表的，带 VBA 的 .xls、.xlsb（二进制里去不掉宏），报 `cannot_recalc_format`、`cannot_print_format`；读找改建的 `recalc` 照常交存的值。格式在读整份之前先认（Numbers 读一次要开 Numbers）。
- **重算**：AppleScript 等这份打开（最多 60 秒），按序号把每张表算两遍，另存成 .xlsx 到槽位里的新名字，读回字节再用 `Book` 读。原文件、交回的字节都不是 Excel 存的那份。
- **比对**（`calc.rs`）：重算后的每个公式格和原文件里存的结果比（按写出来的样子比，和 `excel_read` 的写法一样）；文件里没存结果的算「变了」，写「（文件里没存）」；出错（`#DIV/0!`、`#REF!` …）的排最前，其次是变了的，再其次照表、行、列。`excel_calc` 列到 `limit` 格、`max_chars` 字为止，`truncated` 标出来。
- **读、找**（`recalc: true`）：在重算后的那份上读、找，公式的结果是算好的，不再标「待重算」。借不到 Excel（没装、不在 Mac、忙、卡住）不报错：照常读存的值，文字开头写「没重算：原因」，`data.recalc` 是 `{status: "skipped", reason: 种类}`；做了是 `{status: "done"}`。
- **改、建**（`recalc: true`）：引擎照常写、核对，交回的仍是引擎写的字节；另把写好的（`check_only` 也写）交给 Excel 重算，结果里加一段「重算」：变了的和出错的公式格，改动所在的表排前面，最多 50 格。新旧格子的对应按这一批的增删行列算（加在第 4 行后的行，原来的第 5 行变成第 6 行）。新建的没有旧值，每个公式格都算「变了」，出错的排前面，同样最多 50 格。
- **页图**（`pages.rs`）：每张要排的表单独导出一份 PDF（只留这张表看得见，`save workbook as … PDF file format`），交给 engine-pdf 画成 JPEG 或 PNG；页码按表各自从 1 数；没交完时 `next` 照原样列这张表剩下的页（`1-3,5`），之后还有的表写在文字里。不写 `sheet` 时排所有没隐藏的工作表和图表页，写了 `sheet` 隐藏的也排。页上的字里有 `##`（列太窄放不下数）标 `overflow`。
- **对话框**：用户的文件要修复、要密码时，Excel 会在用户屏幕上弹框，脚本等到时限报 `excel_failed` 或 `excel_stuck`，对话框留给用户答。宏的提示不该出（带宏的去掉了或不借）；外部链接、数据连接的提示照上面关掉，还没拿真 Excel 验过。
- **没导出来的表**：表里有不空的格子（或是图表页）却没导出 PDF，报 `excel_failed`，不说成空表；空表是 0 页。
- **假 Excel**（`office/fake.rs`，feature `samples`）：清单的例子和 `tests/tools.rs` 用它，不开 Excel：会算数字、引用、四则、括号、`SUM(区域)`，出 `#DIV/0!`、`#REF!`；页图每张表一页。真 Excel 的验收在 `tests/office.rs`（`#[ignore]`，串行跑），只交 Excel 存过的固定样本和引擎新建的表（代码拼的样本有几份 Excel 要修复，会弹在用户屏幕上）。

