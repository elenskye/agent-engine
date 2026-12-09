# 样本

三套，用法见 `docs/design.md` §9。

## 代码生成的（`src/samples.rs`，feature `samples`）

`cargo run --features samples --example excel_samples` 写到 `samples/out/`（不提交）；加 `--big` 再写一份 10 万行 × 10 列的大表，`examples/measure.rs` 拿它量时间和内存（`docs/decisions/0003`）。

| 样本 | 内容 |
| --- | --- |
| `xlsx/budget.xlsx` | Pomelo `youzi/excel.rs` 的 `tests::sample_xlsx` 原样：共享字符串（含富文本）、日期、百分比、自定义日期格式、共享公式、合并的标题、合计、第二张表引用带空格的表名、定义的名称、`calcChain` |
| `xlsx/platform.xlsx` | Pith `research/fixtures.rs` 的 `platform_xlsx`：行内字符串、没有样式表 |
| `xlsx/kinds.xlsx` | 每种格子各一个：富文本、注音、行内字符串、浮点误差、很大的数、各种日期和时间格式、引号里有字母的数字格式、三种百分比、布尔、错误、公式（没存结果、新函数、文字/错误/布尔结果）、共享公式、数组公式、`007`、18 位证件号、很长的格子、带换行、1900 年的闰年错（序号 1、59、60、61）、只有样式的空格子；样式表里带一个把 14 号重定义成百分比的差异格式（`<dxfs>`，读格子时不该算） |
| `xlsx/structure.xlsx` | 合并的标题、空行、第 3 行才是表头、隐藏的行和列、竖着合并的格子、筛选、数据验证、超链接；隐藏的表、很隐藏的表、设了保护的表、表名带引号和空格、只有数字的表、只有一列的表 |
| `xlsx/date1904.xlsx` | 从 1904 年起算的日期（含序号 0） |
| `xlsx/recalc.xlsx` | 整份要 Excel 打开时全量重算（引擎写过、Excel 还没存过的样子） |
| `xlsx/calc.xlsx` | 借 Excel 重算用：除以 0、引用写着 `#REF!` 的两格算出错误值，一格合计；存的结果都是旧的 |
| `xlsx/markers.xlsx` | 只放标记的表：有图、有批注、有表格对象、有透视表、扩展格式，外加一张图表页 |
| `xlsx/tables.xlsx` | 表格对象：「明细」A1:D5 有表头、汇总行（`SUBTOTAL` 结构化引用）、计算列「小计」、筛选，旁边有普通合计；「清单表」没有汇总行；「汇总」用结构化引用和普通引用点过去 |
| `xlsx/pivot.xlsx` | 透视表：数据源写成表格对象名「销售」，透视表在另一张表上，格子里存着上次刷新的值；代码拼的，交给真 Excel 可能要修复，真 Excel 的验收用 `tests/office_tables.rs` 里 `excel_create` 新建的表 |
| `xlsx/odd.xlsx` | 别的程序写的怪样子：`x:` 前缀、没有 `r` 的行和格子、绝对路径的关系、共享字符串不在默认位置、`t="d"` 的 ISO 日期、`<v>` 前后的空白 |
| `xlsx/empty.xlsx` | 只有一张空表 |
| `xlsx/charts.xlsx` | 图表：「销售」12 个月的收入、支出和合计，上面一张两个系列的柱形图（有标题、颜色）、一张 `oneCell` 的折线图（没有标题）、一个形状；「汇总」引用「销售」的合计，上面一张引用「销售」的饼图。图里都带缓存 |
| `xlsx/chartsheet.xlsx` | 一张数据表和一张图表页（绝对位置的饼图，引用数据表） |
| `xlsx/ledger.xlsx` | 表格对象和透视表（1.2.0 第 4 期）：「流水」A1:E13 日期、地区、产品、数量、金额 12 行；「订单」表格对象「订单」A1:F4（计算列「金额」= 单价 × 数量，「备注」没人用）；「汇总」`COUNTA(订单[客户])`、`SUM(订单金额)`（名称 = `订单[金额]`）、`SUM(流水!E2:E13)`；「透视」两张透视表，「按地区」A3:B7 数据源写表加范围、「按产品」D3:E7 写定义的名称「流水区」，格子里存着上次刷新的值（建、删透视表和增删行列跟着挪的例子、`tests/pivots.rs`、`tests/pivot_shift.rs` 用它） |
| `xlsx/objects.xlsx` | 表上的对象（1.2.0 第 3 期）：「名单」筛选「部门 = 销售」藏了 5 行、条件格式 3 条（值、包含、色阶）、数据验证 2 条（整数、列表）、备注 2 条（`comments1.xml` + VML）、超链接 2 个（外部、内部）；「汇总」用名称「分数」的公式；「扩展」普通条件格式 1 条加 `extLst` 里的 x14 数据条、新式批注和它的旧式占位；定义的名称 5 个（一个局部、打印区域、隐藏的 `_FilterDatabase`） |
| `xlsx/gallery.xlsx` | 图表补全和图片（1.2.0 第 5 期）：「月度」A1:D13 月份、销量、收入、利润率（百分比）；组合图「收入和利润率」F1:M16（柱形「收入」，「销量」藏着，次坐标轴上的折线「利润率」，图例在下面）；F18:M33 一个组合（柱形图「销量」、面积图「收入走势」、图片「照片」）；图片「logo」（随格子移动、不随格子缩放，A15:C17）和共用它那条关系的「logo 副本」（`oneCellAnchor`，从 H35 起、显示 60×20）。「散点」A1:B11 温度、销量，一张散点图。标了 `to_excel`，`fixed/gallery.xlsx` 是 Excel 另存的 |
| `images/` | 插图片用（1.2.0 第 5 期，代码现拼的；`excel_image` 的例子用，`tests/images.rs` 直接拿 `samples::logo_png` 这些）：`logo.png` 120×40（左蓝右橙，拉伸看得出）、`square.png` 40×40、`photo.jpeg` 64×32 灰度、`dot.gif` 16×16；认得出但不收的 `vector.svg`、`scan.tiff`，认不出的 `fake.png`（文字） |
| `bad/` | 不是表格（.docx）、坏了（只剩一半字节）、没有 workbook.xml |
| `old/report2003.xls` | Excel 2003 的 XML 表格，照 Excel 另存的写法：日期、百分比、时间的样式，合并的标题，隐藏的行、列、表，设了保护的表，R1C1 的公式（相对、绝对、范围、别的表），布尔、错误、富文本、`ss:Index` 跳格 |
| `old/gbk2003.xml` | 网站导出的那种 Excel 2003 XML：开头声明 gb2312、整份 GBK |
| `web/` | 冒充 .xls 的网页：gb2312 的 HTML 表格、存成「单个文件网页」的 .mht |
| `csv/` | UTF-8、带 BOM + CRLF、UTF-16 LE（制表符）/ BE / 没有 BOM 的 LE、GBK、Big5（繁体）、分号（小数逗号）、`.tsv`、只用 `\r` 换行、各种引号的写法；前几份第一行是没有分隔符的表题 |

改了样本：`ENGINE_EXCEL_BLESS=1 cargo test --features samples --test baseline` 重存旧代码的对照，标了 `to_excel` 的再跑一遍 `scripts/fixed-samples.sh`。

## 借 Excel 转的固定样本（`fixed/`，提交）

纯 Rust 写不出 .xls、.xlsb，Excel 存的 .xlsx、.ods 也和代码拼的不一样，所以借本机的 Excel 另存一份提交进来。都是从上面生成的样本转的，没有许可证问题。

- 怎么转：`scripts/fixed-samples.sh`（AppleScript 控制 Excel：打开 → 另存成 .xlsx、.xls（Excel 97–2004）、.xlsb、.ods → 关掉不存）。.ods 不在 Excel 的脚本词典里，用它的格式号 60。
- 哪几份：`platform`、`kinds`、`structure`、`date1904`、`empty`，各 4 种格式；另有 `locked.xlsx`：`platform` 加了打开密码（测试用的密码 `engine-excel-test`），只用来测「打不开」。`gallery` 只要 .xlsx（`tests/office_visuals.rs` 用，`scripts/fixed-samples.sh xlsx/gallery.xlsx` 转，多出的 .xls、.xlsb、.ods 删掉）。
- Pomelo 的 `budget` 不转：它的 `calcChain.xml` 用了占位的命名空间，Excel 要修复才打得开。`markers`、`odd`、`recalc` 也不转（壳部件、怪写法 Excel 会修掉）。
- 转的时候：Microsoft Excel 16.115.2（macOS），2026-11-27。第一次控制 Excel 要在系统里允许；Excel 的沙盒对每份文件弹一次「Grant Access」，要站主点。读的路径用 POSIX 路径，另存的路径要在 `tell` 外面换成冒号路径，否则报参数错误或超时。
- 文件里带着 Excel 写的作者名（`lastModifiedBy`、`dc:creator`、Last Saved By）和保存时的路径（`workbook.xml` 的 `absPath`），站主 2026-11-27 定：原样提交（`ROADMAP.md`「已知局限」）。

读的核对：`.xlsx` 和 calamine 逐格比（`tests/read.rs`）；`.xls`、`.xlsb`、`.ods` 读出的值和 Excel 存的 .xlsx 逐格比（`tests/old_formats.rs`，差别见 `docs/decisions/0004`）。

**Numbers**（`platform`、`structure`、`date1904` 的 `.numbers`）：`scripts/numbers-samples.sh` 借本机 Numbers 16（「Numbers Creator Studio」，按 bundle id 找）把 Excel 存的 .xlsx 另存成 .numbers，2026-11-28。第一次控制 Numbers 时有一个窗口要站主点。每份约 600 KB（Numbers 存了预览图）；`Metadata/Properties.plist` 里只有文档的 UUID，没有用户名。读回来和 .xlsx 原件比：`tests/old_formats.rs` 的 `numbers_files_through_numbers`（要 `ENGINE_EXCEL_NUMBERS=1`）。

## 真实文件（`local/`，不提交）

站主的副本，或公开下载的测试文件（来源记在 `local/excel/SOURCES.md`）。核对见 `tests/real.rs`、`tests/baseline.rs` 开头。
