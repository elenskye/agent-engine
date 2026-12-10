# CHANGELOG

## 1.2.0（2026-12-10）

Excel、Word 完全体。Excel 借本机 Excel 算公式的值、出页图，补齐条件格式、数据验证、筛选排序、备注、超链接、名称、表格对象、透视表、组合图和图片；Word 能写公式、批注和修订、对比和清稿、改表格和图片、照模板填、加脚注题注书签交叉引用，引擎自己重算编号，借本机 Word 更新目录页码、出页图；Pith、Pomelo 改 Excel、Word 都换成引擎的工具。工具 44 → 61。范围见 `docs/decisions/0001-v1.2.0-scope.md`，分 16 期做，下面按期记；两家要改什么见本节末尾「App 升级要改什么」。

| 包 | 工具数 | 加了什么 | 删掉、改名的公开项 |
| --- | --- | --- | --- |
| engine-core | — | 清单分短说明、长说明（`details`），每个工具标「只看」「改」；`process`（起帮手进程）、`office`（借本机 Office 的槽位，只在 Mac）、find 按正则找（feature `regex`）；`rust-version` 1.89 | 删 `cli` 模块（`LocalHost` 挪到 `call`） |
| engine-pdf | 17 | 出错的建议补全 | — |
| engine-web | 6 | `engine` 命令的页面缓存、robots.txt、站点间隔跨调用有效；`web_fetch` 新错误 `file_too_large` | `HostPacer` 挪进 `pacer`（根上照旧导出） |
| engine-txt | 4 → 5 | `txt_edit`；`txt_find` 认正则 | 删几个没人用的公开项（第 1 期） |
| engine-excel | 8 → 12 | `excel_calc`、`excel_pages`、`excel_table`、`excel_image`；改的工具交 `items`；表上的对象、图表补全 | 删 `chart::list_text`；`Toolkit<Limits>` 改 `Toolkit<Settings>` |
| engine-word | 9 → 21 | `word_math_edit`、`word_comment`、`word_revise`、`word_compare`、`word_clean`、`word_table`、`word_image`、`word_fill`、`word_note`、`word_ref`、`word_pages`、`word_update`；写工具都有 `check_only`、`items`；域重算；排版遗留 | 模块 `equations` → `equation_numbers`、`table_notes` → `table_note_style` |

### 共用（第 1 期）

#### 第 1 期：地基和小项

- **清单分短说明和长说明**（core `docs/design.md` §1.1，`core/docs/decisions/0010`）：工具清单多一项 `details`，参数也能写 `details`；`description` 是短的（工具不超过 150 字、参数不超过 60 字）。`engine tools` 默认交短版，`engine tools --full`、`engine describe` 交长版；交出去的都没有 `details`，和 1.1 同一个格式。全家短版约是长版的三分之一。各引擎出错时的建议补到能把只看过短版的模型带回正路（PDF、Word 的出错带上原因和要哪些字段）。
- **一个工具只看或只改**（§1.2）：`excel_chart` 只管建、改、删，只给 `file` 报 `bad_args`；列出图表并进 `excel_outline`（文字里每张图一行，`data.charts`；新参数 `sheet` 看一张表上的全部图）。`web_fetch` 改标 `writes: none`。`engine list` 每行注明「只看」「改」。
- **txt**：`txt_find` 新参数 `regex`（在原文上按正则找，命中 `how: "regex"`）；新工具 `txt_edit`（改纯文本、Markdown、字幕里的几处字，照原编码、BOM、换行写回，没改的字节不变，另一套办法核对）。
- **网页**：`engine` 命令的页面缓存、robots.txt、站点间隔跨调用有效（磁盘上，`~/Library/Caches/engine-web/`，15 分钟；带 Cookie、认证头的不落盘；context 的 `web.cache: false` 关掉）。`web_fetch` 取到超过上限的原件（PDF、Office 这类）报新错误 `file_too_large`，不交半截。
- **core**：新模块 `process`（起帮手进程，五处并成一份）、`office`（借本机 Excel、Word 的槽位，只在 Mac，第 2 期起用）、find 的正则（feature `regex`）。`command::Context` 是 context 唯一的格式，`runtime::Context` 交给 `engine` 前换成它。旧的单引擎命令行骨架 `cli` 去掉（`LocalHost` 挪到 `call`，测试改走 `command::run_kit`）。`runtime::Engine::manifest_full`；`Manifest::parse` 遇到不认识的顶层项去掉再读。`rust-version` 1.89。
- **engine-txt 的公开接口**：删掉 `OtherFormat::engine`、`Document::note_target`、`Unit::page_span`，根上的 `find`、`timestamp`、`Span`、`Excerpt`、`READ_CHARS`、`READ_CHARS_MAX`、`ENTRY_MAX`；`Document::read`、`select` 收进包内。新增 `edit`、`EDIT_MAX`、`EditRequest` 等和几个错误变体。两个 App 都没用到删掉的。

### Excel（第 2–7 期）

#### 第 2 期：算好的值、页图

- **新工具 `excel_calc`**（只看）：借本机 Excel 把整份重算一遍，列出每个公式格算好的值、出错的格子（`#REF!`、`#DIV/0!` …）、和文件里存的不一样的；`sheet`、`only_errors`、`limit`、`max_chars`。新错误种类 `cannot_recalc_format`（CSV、TSV、Numbers、Excel 2003 XML，和带宏的，见下）。
- **新工具 `excel_pages`**（只看）：借本机 Excel 按表导出 PDF，engine-pdf 画成页图（附件，JPEG 或 PNG），页码按表各自从 1 数；`sheet`、`pages`、`limit`、`max_side`、`format`。新错误种类 `cannot_print_format`、`bad_pages`、`render_failed`。
- **`recalc` 参数**：`excel_read`、`excel_find` 在重算后的值上读、找；`excel_edit`、`excel_create` 交回的仍是引擎写的字节，结果多一段「重算」，列出变了的和出错的公式格（最多 50 格）。借不到 Excel 不报错：照常交存的值，开头写「没重算」，`data.recalc` 写原因。
- **借 Excel 的错误种类**：`no_excel`、`excel_busy`、`excel_stuck`、`excel_failed`（四个工具都可能有，`recalc` 除外）。
- 交给 Excel 的是去掉 VBA、去掉 calcChain、外部链接不更新、数据连接不刷新的副本；有 Excel 4.0 宏表、对话框表的，带 VBA 的 .xls、.xlsb 不借（`cannot_recalc_format`、`cannot_print_format`）；用户的文件要修复时 Excel 的对话框弹在用户屏幕上，引擎等到时限报错（修改权限密码、建议只读的框第 7 期起去掉了）。设计 `engines/excel/docs/design.md` §11，决定 `engines/excel/docs/decisions/0013`。
- **core `office`**：`Slot::reserve`（槽位里的新名字，给 Office 另存、导出用）、`Slot::renamed`（另存后文档改了名）；宏设置的原值记进槽位目录的 `macro-setting`，没还原成功时下一次 `take` 先还原；清旧副本时连 `~$` 开头的锁文件一起删；`Stuck` 的说法改成「没在时限内做完（多半停在一个对话框上）」；`Script` 的说明不再带 `open`、`osascript` 的原话（可能有路径、是英文），只留错误号。
- **engine-excel 的 Rust 接口**：`tools::toolkit*` 交回 `Toolkit<Settings>`（原来是 `Toolkit<Limits>`），`Settings { limits, office }`，新增 `toolkit_for(Settings)`；`toolkit()`、`toolkit_with(Limits)` 照旧能用。新模块 `calc`、`office`、`pages`，`Office`（`Excel`，feature `samples` 下另有 `Fake`）。`Error` 多了 `Excel`、`NoFormulas`、`NoPages`、`Macros`、`BadPages`、`RenderFailed`。engine-excel 在 Mac 上依赖 engine-pdf。

#### 第 3 期：表上的基础对象

站主定：并进现有工具、筛选由引擎筛好、新批注写成备注。决定 `engines/excel/docs/decisions/0014`，做法 `engines/excel/docs/design.md` §7、§7.1、§7.2、§7.5、§7.6。

- **`excel_outline`**：写了 `sheet` 时列出这张表的条件格式（带编号，扩展里的标「扩展，只能看」）、数据验证、备注（新式批注标出来）、超链接、筛选，最后一行是整份的定义的名称；不写 `sheet` 时开头加「；定义的名称 N 个」，每张表那一行末尾加条数和筛选范围。Excel 2010 起成对的数据条在概况里按一条列（原来列两遍）。`data`：每张表多 `counts`、有筛选才给的 `filter`，写了 `sheet` 再给 `conditional`、`validations`、`notes`、`links`；整份的 `names` 总在（不认的格式是空数组）。
- **不能增删行列的原因变了**：备注（旧式批注）不再算，`fixed` 的 `comments` 只指新式批注（标签「新式批注」）；新的一种 `form_control`（「表单控件」，表上的 VML 里有复选框、按钮这些）。
- **`excel_format` 新参数**：`merge`、`unmerge`（合并、拆开）、`conditional`（条件格式：加、按编号改、删，九种类型）、`validation`（数据验证：设、按范围删，新的盖掉旧的）、`filter`（筛选：引擎把不符合的行藏起来、写下拉条件，数和日期的 `=` 写成自定义筛选的等于、最多两个；不写 `where` 只放箭头或取消筛选）。Excel 2010 起带扩展样式的数据条能删、改范围、换 type，扩展里的那一半跟着走；删条件格式、数据验证时多给字段拒绝。
- **`excel_edit` 新参数**：`replace`（查找替换，CSV、TSV 也能换值）、`fill`（往下、往右填充）、`sort`（排序，最多 3 个键；范围收到有格子的地方；文字按编码比，汉字按 GBK，常用简体字近似拼音序，标点、重音字母、繁体字可能和 Excel 不同）、`notes`（备注：加、改、删；新式批注只能删）、`links`（超链接：网址或文件里的位置，加、换、删；网址里的空格、汉字编码成 `%XX`）。一批的 `replace`、`fill`、`sort` 一共最多动 100 万格；写进格子、备注、超链接、条件格式、数据验证的字有控制字符或超长（32767 字，公式 8192 字）拒绝。
- **`excel_edit` 增删行列**：有备注的表能增删行列了（几张表加备注各用自己的 VML 编号段，满 1024 个另开一段），备注跟着格子挪，删掉的格子上的备注一起删（提醒）；停在加的位置上的条件格式、数据验证范围和用户定义的名称扩进新行列；分页符、允许编辑的区域、忽略错误的设置跟着挪；公式里小写的整列（`a:c`）也挪。拒绝的原因里「批注」换成「新式批注」「表单控件」「读不懂的备注」三种。
- **说法改了的提醒**：格子公式的「范围会扩进新行」改成「（=…）的范围扩进了新行」；条件格式、数据验证、名称的末尾扩统一说「…扩进了新行（列）」。三个改的工具「至少给一项」的 `bad_args` 提示加上了新参数。
- **`excel_sheet` 新参数 `names`**：定义的名称的新加（整份、局部）、改指向、改名（公式、条件格式、数据验证、超链接、别的名称、图表、计算列、透视数据源里用到的跟着改，字符串、INDIRECT 里的只提醒）、删除（被用到就拒绝并列出前几处）、备注。内置名称（打印区域这类）不能动；`names` 不能和删表、复制表同一批。
- **engine-excel 的 Rust 接口**：
  - 新的公开类型：`AutoFilter`、`CfRule`、`DataCheck`、`DefinedName`、`Dxf`、`FilterColumn`、`FilterCond`、`Link`、`Note`、`SheetObjects`（读的一侧，`objects`）；`Counts`、`CondItem`、`CheckItem`、`FilterInfo`、`FilterItem`（概况）；`edit::{Replace, ReplaceIn, Fill, Direction, Sort, SortKey, NoteEdit, LinkEdit}`；`format::{MergeRange, Conditional, Validation, Filter, FilterWhere}`；`sheets::NameEdit`。
  - 结构多了字段：`Outline.names`；`SheetOutline` 的 `counts`、`filter`、`conditional`、`validations`、`notes`、`links`；`edit::Edit` 的 `replace`、`fill`、`sort`、`notes`、`links`；`format::FormatRequest` 的 `merge`、`unmerge`、`conditional`、`validation`、`filter`；`sheets::SheetEdit` 的 `names`。没写 `..Default::default()` 的结构字面量编不过。
  - `Fixed` 多了 `FormControl`（`Fixed` 没标 `#[non_exhaustive]`，穷举 `match` 的调用方要加一支；两个 App 都没 `match` 它）。`Fixed::Comments` 只指新式批注。
- **修了**：读定义的名称时，名字以多字节字符开头、长过 6 个字节的会在查 `_xlnm.` 时崩（按字节切到字符中间）。

#### 第 4 期：表格对象、透视表

决定 `engines/excel/docs/decisions/0015`，做法 `engines/excel/docs/design.md` §7.7。

- **新工具 `excel_table`**：`add_tables`（有表头、没表头、样式、汇总行和每列的汇总）、`edit_tables`（改范围、`to` 改名、换样式、开关汇总行、改汇总）、`delete_tables`（照 Excel 的「转换为区域」：结构化引用换成普通引用，透视表的数据源改成表加范围，筛选藏着的行放出来），`add_pivots`（数据源是表加范围、表格对象、定义的名称；行、列、值字段（求和、计数、平均、最大、最小，显示名、数字格式）、筛选选一个值、日期按年、季度、月分组；放新表或已有表的空地方）、`delete_pivots`（清掉占的格子和跟着它的条件格式，没人用的缓存一起去掉；连着切片器、数据透视图的拒绝），`check_only`、`recalc`。表头格子照列名规矩改写（空的「列N」、重名加数字、数和日期写成字）并提醒；名字照定义的名称的规矩，不和别的表格、名称重名。改名、删表格时整份的格子公式、条件格式、数据验证、计算列、图表、定义的名称里的结构化引用跟着改，预览里一处一行。`edit_tables` 改了透视表数据源（表格对象）的范围，缓存设成打开时刷新。透视表只写定义（缓存设成打开时刷新、不带数据），引擎不汇总；`recalc: true` 借本机 Excel 刷新，结果多一段「透视表（Excel 刷新后）」和 `data.recalc.pivots`。
- **`excel_edit` 的表格对象**：表格里面（含紧挨着最后一列右边）能加列，`tableColumns`、筛选的 `colId` 跟着改，表头那一格写成列名；能删没人用的列（被结构化引用点名用到、被透视表用着的拒绝，说出前几处；删光列拒绝）；改表头格子就是改列名，结构化引用跟着改（特殊字符照 Excel 加括号、转义），表头写公式拒绝。原来这几样整个拒绝（`0011`）。
- **`excel_edit` 的透视表**：有透视表的表在透视表上面、左边增删行列时它跟着挪（提醒「透视表「按地区」A3:B7 → A4:B8」），下面、右边的不管，压到它的拒绝；数据源所在的表能增删行列：表加范围的数据源照合计的规矩挪、扩、缩，写成表格对象、名称的跟着它们，变了的缓存设成打开时刷新并提醒；删到数据源表头、删光数据行、删掉用着的字段（含分组字段的底）、在数据源里加没字段名的列、改掉用着的字段的表头拒绝；缓存等刷新（加过列还没在 Excel 里刷新）时删数据源里的列拒绝；数据源认不出范围的（名称指整列、OFFSET，缓存范围写成整列）那张表只能改格子。改了数据源里没用着的列名、表头也设刷新。连着切片器、日程表、数据透视图的透视表照旧挡它所在的表和数据源的表（数据源是表格对象、名称时也挡）。原来有透视表、是透视表数据源的表只能改格子（`0011`）。
- **借 Excel**：交给 Excel 的副本里，只有这一批新建、改过、数据源在本工作簿的透视缓存保留「打开时刷新」，脚本逐张刷新这些透视表（脚本打开的工作簿 Excel 不照「打开时刷新」刷），`excel_edit`、`excel_table` 的 `recalc` 读回它们刷新后的格子（`data.recalc.pivots`）；原文件里本来等刷新的、`excel_read`、`excel_calc`、`excel_pages` 借 Excel 时都不刷新透视表（免得弹框卡住）。
- **`excel_outline`**：表格对象多「样式 …」；透视表多行、列、值、筛选字段，数据源写清是表格对象还是名称（名称指向哪），打开时刷新的标出来；有透视表的表、数据源的表不再写「只能改格子」，`fixed` 里的「数据透视表」只剩连着切片器、日程表、数据透视图的。去掉「能加行删行，不能在它的列中间增删列」。`data` 里表格对象、透视表的 `area` 是 `"A1:D5"` 这样的字（原来是四个数的对象），表格对象多 `style`；透视表的 `source` 里没有的项不给（原来给 `null`）。
- **样本**：`xlsx/ledger.xlsx`（流水、订单表格、汇总、两张透视表）。
- **engine-excel 的 Rust 接口**：新模块 `table`（`table::table`、`TableRequest`、`AddTable`、`EditTable`、`Total`、`AddPivot`、`DeletePivot` 等）、`verify::table`；`TableInfo` 多 `style`，`TableInfo`、`PivotInfo` 的 `area` 序列化成字；`PivotInfo` 多 `rows`、`columns`、`values`、`filters`、`refresh_on_open`，`PivotSource` 多 `kind`、`refers_to`；`TableRequest` 多 `recalc`，新类型 `table::PivotBack`；`Fixed::Pivot` 只给连着切片器、日程表、数据透视图的透视表；`samples::ledger_xlsx`。

#### 第 5 期：图表补全、图片

决定 `engines/excel/docs/decisions/0016`，做法 `engines/excel/docs/design.md` §7.8。

- **`excel_chart` 新类型**：面积图（标准）、散点图（只有标记，x 值要全是数，只和散点图互换类型）。
- **组合图**：`series[].type`（column、line、area 任意搭配；bar 只和 bar）、`series[].secondary`（次坐标轴，至少一个留在主坐标轴）；改已有的图能一种改成组合、组合换成一种（次坐标轴上的照旧）、把系列挪回主坐标轴（次坐标轴空了去掉）。饼图、散点图不进组合，组合图不能直接换成饼图。
- **样子**：`legend`（right、left、top、bottom、top_right、none）、`axes`（`category`、`value`、`secondary` 各 `title`、`number_format`）、`data_labels`（`show`、`position`、`number_format`，整张图的和 `series[].data_labels` 盖过的；位置照类型限制）、`series[].color`（`#RRGGBB`）。新建、改都能给；只能改标题的图给了拒绝。
- **换类型留着隐藏的系列**（Excel「选择数据」里取消勾选的）：跟着换成新类型的元素，照旧藏着；新类型不支持的数据标签位置去掉、进提醒。
- **组合（几样东西组在一起）里的图能删**：只去掉那张图，组合的位置不动，空了的组合去掉。
- **`excel_edit` 末尾扩**：加在图的数据最后一行（列）后面的行（列），分类、值（含隐藏系列的）扩进去，逐张图提醒「扩进了新行」；按行分系列的图在最后一个系列后面加行（按列的加列）不多出系列，另提醒。数据透视图不扩。
- **`excel_outline`**：组合图写「图（柱形图 + 折线图）」，每个系列后面写类型和「次坐标轴」；系列按 `c:order` 排；隐藏的系列写个数；散点图写「x 值」；`data.charts[].series[]` 多 `type`、`secondary`，`charts[]` 多 `hidden_series`，`kinds` 每种只写一次（同一种分在主、次坐标轴上也是组合图）；`grouped` 的图能删了。`data` 多 `images`。
- **新工具 `excel_image`**：在 .xlsx、.xlsm 的工作表上插入本机的 PNG、JPEG、GIF（`at` 必写；默认原始像素、只给宽或高按比例、两个都给照写、`size` 铺满几列几行；`name`、`alt`），把已有的图换成新文件（`fit: box` 框不变、`ratio` 宽不变高按新图比例；共用数据的只换点名的一张，裁剪和 SVG 去掉），删图（组合里的只去掉它；图片数据没人用了一起去掉）。一批先删、再换、最后插，编号按改之前的。格式看文件头，SVG、TIFF 这类点名拒绝；一张最大 20 MB；图片文件经调用方允许读的范围（`Ctx.files`），读不了的进 `rejected`。图表页上不插图，链接到外部文件的图只能删。增删行列时图片跟着挪。
- **`excel_outline` 列图片**：表那一行「；图 N 张、图片 M 张」，下面每张图片一行（编号、名字、格式、原始像素、在哪、显示多大、替代文字、在组合里、链接的）；整份最多写 30 张；`data.images` 是全部的图片（`sheet`、`image`、`name`、`alt`、`format`、`width`、`height`、`shown_width`、`shown_height`、`at`、`grouped`、`linked`）；图片部件坏了开头一句「图片读不出」。
- **核对**：`verify/charts.rs` 自己算每个系列的类型、坐标轴、颜色、数据标签、图例、轴标题和格式，查轴号成对、次数值轴在最大处、条形不混别的、数据标签位置合乎类型、`c15` 前缀有声明、隐藏的系列个数和引用不变；删组合里的图查组合和别的成员不变；末尾扩用名称那套会扩的换算自己算。新的 `verify/images.rs` 自己读图片文件头、drawing、关系和内容类型：删、换、插完每个东西该是什么样（换的图 `r:embed` 指着新字节、`ratio` 按自己数的行高改锚点；新图的锚点、大小、名字、替代文字、字节）、没换的图片字节不变、没人用的图片部件去掉、新图片部件的内容类型合格式。
- **样本**：`xlsx/gallery.xlsx`（带隐藏系列和次坐标轴的组合图、组合里的两张图和一张图片、两张 logo、散点图）、`images/`（logo.png、square.png、photo.jpeg、dot.gif，认不了的 vector.svg、scan.tiff、fake.png）。
- **engine-excel 的 Rust 接口**：`chart::AddChart`、`EditChart` 多 `series`、`legend`、`axes`、`data_labels`，新类型 `chart::SeriesSet`、`Axes`、`AxisSet`、`Labels`；`SeriesInfo` 多 `kind`、`secondary`，`ChartInfo` 多 `hidden_series`；`Outline` 多 `images`（`Vec<image::ImageInfo>`）；新模块 `image`（`image::image`、`list`、`ImageRequest`（`files` 由调用方放好每个 `path` 的字节）、`AddImage`、`ReplaceImage`、`DeleteImage`、`Span`、`ImageInfo`）、`verify::images`；`samples::gallery_xlsx` 和图片样本（`logo_png`、`square_png`、`photo_jpeg`、`dot_gif`、`other_images`）。

#### 第 6 期：收口

决定 `engines/excel/docs/decisions/0017`，做法 `engines/excel/docs/design.md` §7.9。分三块做，各记各的。

##### 块 1：`items`、序列化、同批增删行列

- **改文件的七个工具都交 `items`**（`excel_edit`、`excel_create`、`excel_format`、`excel_sheet`、`excel_chart`、`excel_image`、`excel_table`）：每处改动一条（`op` + `index` 指着请求里那一项，`kind`、`sheet`、`at` 是位置，`before`、`after` 是给人看的前后，`count`、`status`、`notes`、`text`），跟着改的标 `follow`。写入器都改成经 `edit::Report` 记，三个字符串数组和 `items` 一字不差。
- **请求、结果能序列化**：请求类型都加 `Serialize`、`PartialEq`，新 `CreateRequest { name, sheets }`；`EditResult` 加 `items`、能 `Serialize`、`Deserialize`（不带新文件的字节）。
- **同一张表一批里能既增删行又增删列**（原来拒绝「分两批」）：新行的值照改之前的列排、新列在新行里空着；新行有值落在这一批要删的列上、新列有值落在要删的行上拒绝。CSV、TSV 同样放开。核对两套映射一起换算，交叉格是空的。
- **预览的字变了**（按字认的调用方留意）：前或后整个没有的不写箭头（「表「预算」第 3 行后加 1 行：网费 | 100」「删第 4 行：A=水电 | …」）、删列写「删 E 列」；格子公式扩进新行新列从 `warnings` 挪到 `preview`；`excel_sheet` 跟着改的表名、名称一张表一行（「表「汇总」里 3 处的表名「预算」跟着改成「收支」」）；`excel_create` 一张表先一句「新建表「支出」：2 行 × 2 列」再一段表格；没什么可做的（删没有的备注、拆没有的合并格……）也进 `preview`；预览照参数的先后（`excel_sheet` 原来先删、`excel_chart` 原来先删、CSV 原来照文件先后）；`excel_chart`、`excel_image` 有拒绝时不再清空能做的那几条。

##### 块 2：复制带对象、`.xlsm`、命名空间前缀、引号、1904

- **复制工作表带图表、图片、备注、表格对象**（`excel_sheet` 的 `copy`）：图里指着原表的数据改指新表、图片共用原来的数据、备注的 VML 换没用过的编号、表格对象照 Excel 改名（「明细」→「明细2」）连新表上的公式一起改；预览里跟着两种 `follow`（「表格对象「明细」复制成「明细2」」「图 1 的数据改指「销售 副本」」）。还拒绝的：透视表、新式批注、控件、切片器、日程表、嵌入对象、数据透视图、图表页。核对 `verify/copy.rs` 逐个部件比。
- **`.xlsm` 删表、复制表**：借 Excel 验过（宏禁用着打开、另存，不修复、VBA 模块代码不变），放行，那一项挂提醒「表模块里的宏不跟着删 / 复制」。
- **元素带命名空间前缀（`x:`）的工作表能改**：写入器读部件时改写成默认命名空间（`xmlns.rs`）；默认命名空间被占的部件报 `unsupported`。`samples/odd.xlsx` 上的清单例子转绿。
- **新图、改名后公式里的表名引号统一**：照 Excel 的写法，汉字表名不加引号（`月度!$B$2:$B$13`，原来新图写 `'月度'!…`）。读的时候两种都认。
- **1904 日期系统**：在 1904 起算的工作簿上建透视表原来被核对拦下，修好；读、查、找、筛选、数据验证、排序、写日期、加行两种起算结果一样（`tests/date1904.rs`）。
- **Excel 验收**（`tests/office_wrap.rs`、`tests/office_xlsm.rs`，`#[ignore]`）：复制带对象、同批加行删列、`.xlsm` 删表复制表都打得开、不修复；`office::saved_as_is`（feature `samples`）原样交给 Excel 另存，只给验收用。
- **Rust 接口**：新 `samples::date1904_ledger_xlsx`。

##### 块 3：核对补盲点、大表提速

- **核对多查的**（写坏的输出在 `tests/verify_gaps.rs`）：增删列后每列的列宽、列样式；增删行列后条件格式、数据验证里的公式（照新的左上角平移，别的表上点到这张表的也算），扩展里的公式不变；只改格子时表尾（条件格式、数据验证、超链接……）逐字节不变；增删行列、改表名、改名称后图表除了引用逐字不变（系列颜色、缓存、轴）；`excel_chart` 改图时没点名的绘图区、绘图元素、轴的设置不变。原来这些写坏了也能交出文件。
- **大表快了**（14 MB、12 万行的真实表，release，各项几秒，数见 `0017`「大表量下来」）：没做局部改写，改过的表仍整份重写；快在核对跳过原样复制的部件和没动的表，表尾只扫 `sheetData` 后面那段；解压后超过 20 MB 的部件用低一档的压缩，这种文件写出来比原来大一成左右（和 Excel 存的差不多）。
- 以前侥幸过了核对的写坏的文件现在报 `verify_failed`。

#### 第 7 期：接 Pomelo，修已知问题

两家怎么接见 `engines/excel/docs/toolkit.md`「两家怎么接」；决定和第 1–6 期的审核结论见 `engines/excel/docs/decisions/0018`。

- **跨几张表的引用**（`SUM(一:三!C5)`）只挡跨度里的表（两头也算）：原来工作簿里有一条这样的公式，任何一张表都不能增删行列；现在跨度外的表照常，三维引用不动。
- **条件格式「按格子的值比」**写日期样子的值（`2026-01-31`）按工作簿的日期系统写成序号（原来写成字，日期格子永远比不上、不报错）；要按字比写 `="2026-01-31"`。
- **模拟运算表**的输入格 `r1`、`r2` 跟着增删行列挪（原来只挪结果区域，输入格不动，Excel 静默算错）；删到输入格的行、列拒绝。
- **超链接 `location` 里的结构化引用**（`订单[金额]`）跟着改表格名、删表格、改列名改；删被超链接用到的列拒绝。
- **名称改名、删除时 `docProps/app.xml`** 的命名范围清单跟着改（新加的不加）。
- **概况标「读不懂的备注」**（`fixed` 新的一种 `odd_notes`）：原来概况说能增删行、一改就被拒。
- **借 Excel**：副本去掉 `fileSharing`（修改权限密码、建议只读），不再因此弹框；`excel_failed` 的话改成「可能要修复，或格式不认：请用户在 Excel 里打开、另存一份再试」。用户文件里本来就等刷新的透视表，`excel_read`（读到它）、`excel_calc`、`excel_pages` 的文字里说一句格子是上次存的。
- **图片**：JPEG 带拍摄方向（手机照片常见）时提醒，不转正（Excel 自己也不照它转）。
- **Excel 验收**（`tests/office_known.rs`，`#[ignore]`）：带建议只读、修改权限密码的表借 Excel 不卡；模拟运算表挪过以后 Excel 照新的输入格算；带拍摄方向的照片 Excel 画的是存着的像素。
- **新参数**（都可选，不改调用也照旧）：`excel_edit`、`excel_format`、`excel_chart`、`excel_image`、`excel_table` 的顶层 `sheet`（这一批默认的表，项里写了的优先；`excel_table` 只用于 `add_tables`、`delete_pivots`）；`excel_find` 的 `sheet`（等于只写一张表的 `sheets`，两个都写报 `bad_args`）。`excel_format` 的 `rows`、`cols` 也收 `3-5`、`B-D`。
- **出错建议**：Excel 各工具的建议改成取被调工具自己清单里的（原来取全家第一个声明这个种类的工具的）；通用 `bad_args` 的建议改成「原样再调没用：照工具说明改好参数再调用。」（PDF 的同样）。
- **清单**：`excel_outline` 的 `result_schema` 补上 `csv`；各清单、SKILL 里和代码矛盾、容易用错的话改掉；`excel_read` 读透视表的提示补上怎么看刷新后的数。
- **Rust 接口**：`Fixed` 多了 `OddNotes`。
- 代码清理（删死代码、合并写入器和核对两侧各自重复的小函数），不改行为。

### Word（第 8–15 期）

#### 第 8 期：LaTeX 写成 Word 公式

站主定：写公式是新工具、编号是字面的加 `auto`、Markdown 默认认公式。决定 `engines/word/docs/decisions/0014`，做法 `engines/word/docs/design.md` §3、§12.2。

- **新工具 `word_math_edit`**（改，交回新文件）：`ops` 每项一种。`insert`：在某段后面加独立公式（可带 `number`：「（3.2）」或 `auto` 照前一个接着编，排成公式居中、编号靠右，`word_format` 的编号公式认得出），或 `display: false` 插在段里（`after` / `before` 写段里的原话，都不写放段末）；`replace`、`delete`、`number`（改编号）用「公式 N + 它现在的 LaTeX 开头一截」定位。一处不行别的照做；写进去的公式读回来比过，不过不交文件。错误种类 `bad_latex`、`para_mismatch`、`not_editable`、`bad_range`、`verify_failed`。`word_math` 照旧只读。
- **LaTeX → OMML**（`math::compile`）：分数、根号、上下标、求和积分、`\left \right`、矩阵、`cases`、`aligned`、`\text`、字体、重音、希腊字母和常见符号、`\pmod`、`\not…`、`\substack`；不认的报 `bad_latex` 并指出第几个字，不猜。限制和与 LaTeX 不一样的地方见设计稿 §12.2。
- **`word_create`**：Markdown 里的 `$…$`、`$$…$$` 写成真公式（`$$…$$` 里的 `\tag{3.1}` 当编号）；引擎不认的那一条原样留成字，结果的 `warnings` 里列出，文件照交；「$5 到 $10」这种不当公式。中性文档多块 `math { latex, number? }` 和行内 `math { latex }`，`doc` 里写错的报 `bad_latex`。结果多 `formulas`、`warnings`。没有公式的文档和以前逐字节一样。
- **读公式认得更多符号**：⟨⟩⌊⌋⌈⌉ 和划掉的关系符号（⊄ ≢ ∤ 等 24 个）以前读成 `\text{…}` 加一条「读不准」，现在读成 LaTeX 命令。

#### 第 9 期：批注、修订

站主定：列出并进 `word_read`、改各一个工具；`track: true` 才写成修订；这一期只有 `word_edit` 能写成修订；带编号的独立公式换成 Word 自己的编号写法。决定 `engines/word/docs/decisions/0015`、`0016`，做法 `engines/word/docs/design.md` §5、§12.2、§12.3、§12.8。

- **新工具 `word_comment`**（改，交回新文件）：`add`（批整段或段里的几个字）、`reply`、`resolve`（`done: false` 重新打开）、`delete`（原批注连回复一起删）。用「批注 N + 开头几个字」定位；作者是参数 `author`（默认 `Agent`）。老式批注（只有 `comments.xml`）上回复、标解决时补齐线程部件；正文的字一个不改。
- **新工具 `word_revise`**（改，交回新文件）：接受、拒绝修订：`accept` / `reject` 写编号，`all` 处理其余的，可配 `only_author`、`paras`。移动的两头一起做，并段用后一段的格式；做不了的几种（文本框里的、表格格子的插入删除合并……）列出来。新错误种类 `no_revisions`。
- **`word_read`**：批注一节带回复和已解决（有线程信息的文档；回复紧跟在原批注后面）；`parts` 多 `revisions`（默认就读）：新的一节「修订」，每条「修订 N · 作者 · 日期 · 种类 —— 在哪「字」」，同一个人、同一种、紧挨着的几块算一条；带修订的段说明里写出是哪几条。`word_outline` 多修订条数。`word_find` 命中插入的字时注明是哪条修订。没有修订、没有批注线程的文档读出来和以前一样。
- **`word_edit`**：`track: true`（加 `author`）把改字、加段、删段、粗斜下划线、改成标题或列表写成 Word 的修订；不写照旧直接改，输出逐字节不变。文档自己开着修订而没写 `track` 时结果里提醒。**有字又有行内公式的段能改字了**：公式是段里不能动的一处，`word_read` 的字里写成 `$LaTeX$`；独立公式段照旧。
- **带编号的独立公式换了写法**（改掉第 8 期的制表位排法）：`word_math_edit` 的 `number`、`word_create` 的 `\tag` 和块 `math` 的 `number` 都写成 Word 自己的编号（公式里、靠右），显示是完整的独立公式；读回的 LaTeX 带 `\tag{3.2}`（全角括号、带「式」的是 `\tag*{…}`），那一段没有字。`word_math_edit` 的 `number` 能直接改公式里的编号。`word_format` 的「编号公式靠右」暂时不认这种（它本来就靠右），第 14 期补。
- **公式在 Word 里的显示**（第 8 期借 Word 导出后看到的）：`\sin x`、`\max x` 写成函数（不再挤成「sinx」）；求和、积分没写花括号时作用对象取到下一个加减号、关系符号、逗号或层末；`\bmod`、`\pmod` 留空白；`array` 的列对齐保留；`cases` 的值和条件之间留空；新认 `\xrightarrow{…}`、`\xleftarrow{…}`、`\textbf`、`\textit`。读回的 LaTeX 是规范写法，和写的可能不一样（`\sin x` → `\sin{x}`，`cases` 里多 `\quad`）。
- **`word_create`**：粗体里的行内公式跟着变粗；花括号不配对、没认出来的 `$$…$$` 留成字并提醒；脚注里的公式也读回核对；公式自己带编号又另给 `number` 的报 `bad_latex`。
- **审核**（Opus 子代理四份：批注、修订、写成修订和带公式的段、公式）提了 37 条（高 1、中 13、低 23），除一条只修了一半（见 `HANDOFF.md`「已知问题」）外都改了代码、带测试。要紧的几条：
  - 公式一层套一层（`\sin\sin…`、`\int\int…`，以及之前就有的 `\left(`、矩阵套几十层）会栈溢出、让整个进程退出：现在都算进嵌套上限，报 `bad_latex`；读 Word 文件里的公式最多 110 层。
  - `word_revise`：做了会带走别的修订的那一条（并段时前一段段落标记上的修订、删整张表格时旁边的并段修订……）不再悄悄带走，拒绝并写明要一起处理哪几条；核对多查修订条数、删掉的字只能在删除修订里、属性的样子。`parts: ["revisions"]` 不带正文也列全部修订。
  - `word_edit` 带公式的段：照纯文字抄（不写 `$…$`）时挨着公式的改动不再把公式贴到字上，拿不准的那一处拒绝；`track: true` 删段遇到空的 `<w:t/>` 不再整次失败；大纲级别直接写在段落属性里的标题能改级别了。
  - `word_comment`：正文里没引用的批注不再和正文里的重号；`quote` 可以连 `$…$` 一起抄；只有公式或图片的段批整段时把它们包进去。
  - 读回的 LaTeX 又变了几处：`\sin(x)^2` → `\sin{(x)^{2}}`；作用对象空的大型运算符后面写 `{}`；两个 `\quad` 读回 `\qquad`；几行各带编号的方程组每行末尾是 `\qquad \left(1\right)`；编号 `(2-1)` 读回 `\tag*{(2-1)}`。`array` 列格式里的 `|`、`\tag` 里的 `&` `#` 改成报错。
- 真实副本的公式往返里碰到的：函数名后面带不可见的「函数应用」字符（U+2061）时，读出的 LaTeX 写回去会变成另一种结构；现在读成 `\mathrm{Pr}(B)`，往返一样。
- **验收**：借本机 Word（`tests/word_review.rs`）——Word 自己「全部接受」得到的字 = 直接改的结果、「全部拒绝」= 原文；带 17 条各种修订的样本上 `word_revise` 全部接受、全部拒绝的结果和 Word 自己做的一样；Word 数到的批注条数和「读」一样。真实副本（`tests/real.rs` 的 `real_review`）：44 份、519 段写成修订再接受、拒绝都对，批注的加、回复、标解决、删都对。

#### 第 10 期：对比、预览、清稿

站主定：对比以新稿为底、只比字；逐段对照每次都给；`check_only` 照样生成、核对，只是不交文件；清稿默认全部接受修订。决定 `engines/word/docs/decisions/0017`、`0018`、`0019`，做法 `engines/word/docs/design.md` §12.7、§12.9、§12.10。

- **新工具 `word_compare`**（改，交回新文件）：`old`、`new` 两份 .docx，以新稿为底，旧稿多的字写成删除修订、新稿多的写成插入修订（作者 `author`，默认 `Agent`）；段内按字标不同，差别碰到域、公式、图、内容控件、脚注引用的段整段换写；表格逐格比。格式差别、脚注尾注、页眉页脚、文本框里的不同只列在清单里。`data.items` 是改动清单（`kind` 有 `changed`、`added`、`deleted`、`format`、`unmarked`），另有 `counts`、`revisions`、`same`（字一样时不出文件）。新稿有修订报 `not_editable`；旧稿的按全部接受以后比。
- **新工具 `word_clean`**（改，交回新文件）：`revisions`（`accept` 默认、`reject`、`keep`）、`comments`、`hidden`、`properties` 默认都做，`title` 默认不做，`personal` 开 Word「存盘时去掉个人信息」；做不了的修订列在 `rejected`、留在文件里；本来就干净时 `clean: true`、不交文件。`data.removed.properties[].was` 是原来的值（作者名这类）。全都关了报 `bad_args`。
- **所有写工具**（`word_create`、`word_edit`、`word_format`、`word_style`、`word_math_edit`、`word_comment`、`word_revise` 和两个新的）：
  - 新参数 `check_only`（默认 `false`）：照样生成、核对（不过照样报 `verify_failed`），不交附件；`data` 没有 `bytes`、多 `check_only: true`，文字开头换成「只预览「x.docx」，没交文件：」（`word_clean` 原来的「清好了「x」：」也换掉）。`word_create` 清单里的 `bytes` 改成不必填。
  - 结果多逐段对照 `data.items`（每个变了的段一条：`kind`、`para`、`old_para`、`container`、`label`、`before`、`after`、`note`；最多 200 条，多了 `items_more`），文字末尾多「逐段对照」一节（前 20 条）。原来的文字一句不删。`word_compare` 的 `items` 是它自己的改动清单。

#### 第 11 期：表格、图片

站主定：列出图片并进 `word_outline`，`word_image` 只管换、插、删；新表题、图题写成 Word 的题注域（`SEQ`），文档里原有的题注是普通字的照写普通字；这一期不做 `track: true`。决定 `engines/word/docs/decisions/0020`、`0021`，做法 `engines/word/docs/design.md` §12.4、§12.5、§12.11。

- **新工具 `word_table`**（改，交回新文件）：`ops` 每项一种：`insert_rows`、`delete_rows`、`insert_columns`、`delete_columns`（删的编号写 `which`，加列的字写 `texts`）、`set_cells`（换格子里的字，`was` 防改错）、`create`（插新表，`look` 默认三线表，可带表题 `caption`）、`delete`（删整张表连正上方的表题，要写 `was`）。新行新列照相邻的抄，格子上画的三线表顶线底线跟着挪；切开合并格的、文本框里的、有修订的不改；写出前逐张核对表格。`data.tables` 是动过的表格改完的行列数。
- **新工具 `word_image`**（改，交回新文件）：`replace`（`fit`：`box` 默认、`width`、`original`）、`insert`（正文和表格格子的段后面，可带图题 `caption`）、`delete`（连只剩它的段和紧跟的图题）。新图只收 PNG、JPEG、GIF，最大 50 MB；共用的图片部件只换这一处，没人用的旧部件删掉；链接的外部图、旧式 VML、组合图形里的不改。不给 `ops` 报 `bad_args`。
- **`word_outline`**：有图片时多「图片」一节（每张一行「图片 N」，最多 50 行）和 `data.images`、`charts`、`smartart`、`objects`；没有图片的文档结果和以前一字不差。
- **题注**（新模块 `caption`，两个新工具共用）：照最近的同类题注写标签、章号、分隔符，`SEQ` 域或普通字照文档；一个都没有写「表 N」「图 N」加 `SEQ` 域。插在中间时后面的编号不改，提醒（`SEQ` 的全选 F9 更新）。
- **新错误种类 `bad_image`**：新图不是 PNG、JPEG、GIF，读不出大小，或超过 50 MB。

#### 第 12 期：模板、学术写作的域

站主定：三个新工具 `word_fill`、`word_note`、`word_ref`；引擎自己重算 `SEQ`、`REF`、`NOTEREF`、题注里 `STYLEREF` 的结果，Word 打开就是对的；`word_fill` 认 `{{key}}` 占位和区块、内容控件，也认「照第 N 段的样子」写一串行。决定 `engines/word/docs/decisions/0022`–`0025`，做法 `engines/word/docs/design.md` §12.12–§12.15。

- **新工具 `word_fill`**（改，交回新文件）：`values` 填 `{{key}}`、`{{a.b}}`（正文、表格、页眉页脚、脚注尾注、文本框；拆在几个 run 里也认）、区块 `{{#key}}…{{/key}}` 和 `{{^key}}…{{/key}}`（一段里、跨段、表格行，按数组重复，可套）、内容控件（按 tag 再按标题：文字、复选框、下拉、组合框、日期、重复区）；没给值的留着列进 `unfilled`，给了没用上的列进 `unused`，`missing: empty` 填空。或 `lines`：把正文（或 `replace` 的范围）换成一串行，每行照模板第 `like` 段的样子（段落属性、`\t` 分列各列的字格式、`**粗**`、项目符号）。两种一次给一种。
- **新工具 `word_note`**（改）：`add`（正文、表格格子的段里某几个字前后或段末，`in: endnote` 写尾注）、`edit`（整条换字）、`delete`（连正文里的引用）。没有脚注部件、样式、`footnotePr` 就照 Word 默认补；结果给 Word 显示的号 `shown`。
- **新工具 `word_ref`**（改）：`add_caption`（给已有的表、嵌入式图补题注）、`delete_caption`、`add_bookmark`、`delete_bookmark`、`add_cross_ref`（指向题注、书签、脚注；`show`：`label_number` 默认、`number`、`text`、`above_below`、`page`）、`add_link`、`edit_link`、`delete_link`（外部 http / https / mailto 或文档内书签）。
- **域重算**（新模块 `fields`）：`SEQ`（`\s` 按章重编、`\r`、`\c`、`\h`、`\n`、阿拉伯 / 罗马 / 字母 / 中文数字）、题注里的 `STYLEREF`、`REF`（取字、`\r`、`\p`、`\h`）、`NOTEREF` 的结果按文档顺序算好，全文一起算（和 Word 的 F9 一样，手改过的域结果会被改回，列在 `data.fields`）。`word_table`、`word_image`、`word_math_edit`、`word_note`、`word_fill`、`word_ref` 写完都重算，插在中间不再提醒 F9。`PAGEREF`、`PAGE`、目录这类要排版的不算，提醒（第 13 期借 Word）。重算核对不过时交回没重算的文件并提醒 F9。
- **`word_outline`**：多「题注」「书签」（不列隐藏的 `_` 开头的）「交叉引用」「超链接」四节和对应的 `data` 项；没有的不列，原来的输出不变。

#### 第 13 期：借本机 Word

站主定：两个新工具 `word_pages`、`word_update`；`word_update` 只把 Word 更新好的结果搬回原件；没装 Word 时 `word_pages` 用快速查看出第一页、`word_update` 报 `app_missing`。都走 core 的槽位（不碰原路径、不退出 Word、有锁排队），只在 Mac 上。决定 `engines/word/docs/decisions/0026`、`0027`，做法 `engines/word/docs/design.md` §12.6、§12.16。

- **新工具 `word_pages`**（只读）：借 Word 导出 PDF、交 engine-pdf 画页图，一次最多 5 页（`pages`、`max_side`、`format`），结果带一共几页（`pages_total`）、`via`（`word` / `quicklook`）、`cached`。同一份字节的 PDF 缓存在系统临时目录（`engine-word-pages-` 开头），再要别的页不再借 Word。也收 .doc、.rtf、.odt、.dotx。没装 Word 用快速查看出第一页缩略图，写明只有第一页、不知道一共几页。
- **新工具 `word_update`**（改，交回新文件）：Word 在槽位里依次更新 `SEQ`、目录、别的域、页码，存好；引擎把目录整段和别的域的结果搬回原来的字节，别的部件、段落逐字节不动，搬不了的列进「没搬的」。`what` 选更新哪几样（`what: []` 只数页数、不交文件），`skip` 跳过的域（默认跳过 `DATE`、`TIME` 这类会变的），`check_only`、`name`。结果带 Word 数的页数、每节从第几页起、每个目录换前换后、变了的域。.doc、.rtf、.odt 顺便转成 .docx（没有原件可搬，交 Word 存的整份；带宏的 .doc 不收）。页眉页脚里每页不同的域、`HYPERLINK` 不搬。
- 第 12 期提醒「在 Word 里按 F9」的地方（域重算核对不过、`PAGEREF`、页码、目录）改成提醒用 `word_update`。

#### 第 14 期：排版遗留、收尾

做完排版遗留（`engines/word/docs/design.md` §6.1）；规范没写新字段、也没有带自动编号标题的目录时，排出来和原来逐字节一样（`format_baseline`、`real_format` 照过）。决定 `engines/word/docs/decisions/0028`（编号公式）、`0029`（目录）、`0030`（四线表合计线、接续分隔线、摘要字数）。

- **编号公式**（`word_format` 的 `equation_numbers`）多认三种：两个公式中间有字的（每处最多 6 个字、没有句末标点和括号，照制表位排，中间的字原样）；手打点线的（「…」「．」「.」「·」删掉换成制表符，报告写删了几个字，核对只放行这几个字）；Word 自己的编号写法（`m:eqArr` + `#`，认出来、列进报告，一点不改）。报告多 `equations_words`、`equations_leader`、`equations_native`。
- **目录**：一份文档里几个正文目录都更新（报告第一个在 `toc`，别的在 `moreTocs`）；简单域的目录换成复杂域（`converted`）；夹分节符的照更新，分节符放在链到同一个标题的那一条（`sectionBreaks`）；夹表格的、`\f`、`\b` 目录不动、提示里说；图表目录照旧不动。条目写上标题的自动编号（编号算法从 `wordcount.rs` 抽成 `numbering.rs`，字数结果不变），借 Word 更新一遍比过：15 份样本 482 条的字一样。顺带修了：`\o` 不带 `\u` 时认基于标题 N 的样式；目录域开头那段、结尾那段里的标题不再漏。
- **四线表合计线**：规范 `structure.four_line_rule_pt`（可选，默认 0.75，0–6 磅，要和 `four_line_tables` 一起写）。**脚注接续分隔线**：写了 `footnote_separator` 时接续分隔线也改成同样粗、版心全宽的下边框（`continuation: false` 不动；报告 `footnote_continuation`）。
- **摘要字数**：`word_check` 的 `abstract_zh_chars` 可写 `method`（`pith` 默认 / `word` 和 Word「字数统计」一样）；规范顶层可选 `abstract_zh_chars_method`（排版不看，留给调用方）；新函数 `checks::run_with`。

#### 第 15 期：接两家的 Word、审核第 8–14 期

站主定：Pomelo 的柚子给七个 Word 写工具、只出确认卡片，Pith 改开着的 Word 前给逐段对照；`items` 要能对回请求。决定和第 8–14 期的审核结论见 `engines/word/docs/decisions/0031`，两家怎么接见 `engines/word/docs/toolkit.md`「两家怎么接」。

- **参数**（1.2.0 新工具的叫法，写错报 `bad_args`）：指已有对象的字段名就是「X N」里的 X（`word_image` 的 `image`、`word_math_edit` 的 `math`）；`word_ref` 的 op 是 `add_caption`、`delete_caption`、`add_bookmark`、`delete_bookmark`、`add_cross_ref`、`add_link`、`edit_link`、`delete_link`，圈段里原样的字用 `quote`、题注样式 `caption_style`、书签名 `bookmark`，`delete_caption` 用 `para` + `starts_with`；`word_note` 的脚注还是尾注写 `in`；`word_table` 插在第几行、列后面写 `after_row`、`after_col`；`word_revise` 只处理某人的修订写 `only_author`。Rust 结构体的字段名不变。
- **`ops` 拒未知字段**：每项只收这种 op 用得上的字段，多写的、写错名字的、别的 op 才用的报 `bad_args` 并说对的写法（原来静默不生效）。
- **`was` 核对**：`word_table` 除 `create` 外各项可写（表题或第一行某格的开头），`delete` 必写；`word_image` 的 `replace`、`delete` 可写（图题或替代文字的开头）。`word_outline` 的表格行带表题。
- **`data.items` 每条多 `op`、`index`、`follow`、`shared`**：属于请求里哪一项、那一项的下标，跟着变的（重算的题注编号、交叉引用、脚注号）标 `follow: true`；几项一起改出同一条、分不开时（同一段里接受一条修订又拒绝一条这类）多 `shared`（这几项的 `op`、`index`，`op`、`index` 填第一项），卡片上去勾要一起去。每一项说到它真正动的地方：同一张表上加行又改格子、同一段加几条批注或脚注，各认各的条。整次一项的工具 `op` 是固定的词、`index` 0；`word_compare` 的 `op` 是 `compare`。逐段对照里表格格子不再按行列对齐：加删行列以后后面没动的格子不算改了。
- **已知问题**：清稿也去掉段落样式带隐藏的字（原来留着）；`word_comment` 在批注部件没有关系时补上关系和内容类型（原来新批注写进 Word 看不见的部件）；`word_math` 读得出中间有字、手打点线的编号（原来 `number` 是空的），`word_math_edit` 也能改它们；两行的三线表加删行时底线跟着挪；目录条目写上天干、地支、大写中文数字的编号（原来不写）；`word_revise` 的核对另走一条路，不再和写入共用 `revisions::scan`。
- **说明和建议**：`word_check` 写明只数数、查格式用 `word_format` 加 `check_only`；`word_clean` 写明只想接受修订用 `word_revise`；`not_docx` 的建议指向 `word_update` 转格式；指向不存在的 `ppt_read` 的建议删掉，改成「请用户导出成 PDF 再用 `pdf_read`」（txt 的 `other_engine` 也改了，`OtherFormat::Slides` 不再给工具名）；`word_edit` 出错的建议取自己清单里的。`word_outline`、`word_format` 的清单补上第 9、12、14 期加的内容和例子。
- **取消**：早期的十个写入入口各多一个带 `Cancel` 的（`edit::apply_cancellable`、`revise::apply_cancellable`、`clean::run_cancellable`、`comments::apply_cancellable`、`images::apply_cancellable`、`math::edit::apply_cancellable`、`style::apply_cancellable`、`create::docx_cancellable`、`format::run_cancellable`、`fields::refresh_cancellable`），原入口转调、签名不变；工具都走带取消的，取消了不交半截文件。
- **代码清理**（行为不变，除下面一条）：删死代码和过期的 `allow(dead_code)`；XML 转义、节点小函数、`find_nth`、关系路径、新图 id 各并成一份（新模块 `dom`）；`equations.rs` 改名 `equation_numbers.rs`，`table_notes.rs` 改名 `table_note_style.rs`。**变了的**：`word_image`、`word_note`、`word_ref` 的文字参数不再拒绝 U+007F–U+009F（和 `word_edit`、`word_comment` 同一个口径）。
- **文档**：`engines/word/docs/toolkit.md` 重写（只写接线要知道的），`design.md` §12 定稿、排版遗留并进 §6.1，SKILL 补「X N 从哪拿」的表。

#### 第 16 期：发版前的收尾、Pith 排版迁到引擎、Pomelo 改成直接改

站主定（2026-12-10）：Pomelo 的把关改成 Pith 的模式，没开着的文档柚子直接改、留一键撤销。Pith 界面上的排版 Agent 从自己的 `docx-engine` 换成 `engine-word`（39 份输入新旧逐字节一样），旧排版代码删掉。引擎这一侧是发版前修的几条：

- **报错列出允许的值**（core，所有引擎）：参数不是枚举里的值时说「ops[0].op 不是允许的值，只能是 add_caption、add_cross_ref…」（超过 12 个列前 12 个加「等 N 个」），原来只说「不是允许的枚举值」。写旧的 op 名能看到新名字。
- **`word_clean` 的隐藏按 Word 的开关属性算**：字符样式和段落样式都写隐藏 = 显示（原来当成隐藏、删掉了看得见的字）；样式里写「不隐藏」不改变上一层；直接写在字上的仍优先。
- **删掉还被引用的书签时统一提醒**：所有写工具收尾时比一遍，正文里还有 `REF`、`PAGEREF`、`NOTEREF` 指着这次删掉的书签的，说是哪几段、原来是哪段的字；域重算的那句提醒补了「用 word_edit 改掉或删掉」。
- **`word_ref`**：同一批里先 `add_caption` 再 `add_cross_ref` 引用它，报错说清要分两次调。
- **`data.items` 也列字没变的改动**：换图、加删书签、只改链接地址这类，各出一条（`kind: changed`，`before`、`after` 一样，`note` 写干了什么：「换了图片 2」「加了书签「x」」），确认卡片上这一项看得见了。
- **`xml::escape_text` / `escape_attr` 去掉 XML 写不进去的控制字符**（给原文件读出来再写回、App 交来的字兜底；工具对参数照旧是拒绝，两处字符集合是同一份）。
- **`excel_format`**：条件格式指着样式表里不存在的 `dxfId` 的文件，加条件格式时先补空的 `<dxf/>`（原来核对拦下报 `verify_failed`）。
- 核实不成立的一条已知问题：新建透视表时新工作表会进 `docProps/app.xml`（加了断言）。
- 删了没人用的 `engine_word::comments::utc_date`；过期的模块注释改成现状；`THIRD_PARTY.md` 和清单对齐。
- **文档**：本文件「1.2.0」整理成发版说明；各 README、ROADMAP、各引擎的设计稿和接线说明去掉过期的版本说法。

### App 升级要改什么

1.1.1 → 1.2.0，两家都要做的（照先后）：

1. **先重装 `engine`**（`./scripts/install.sh`，`engine version` 是 1.2.0），两家重开就有新工具。两家的测试断言装着的 `engine` 不比编进来的 engine-core 旧，所以重装在前、改钉和 `pnpm check` 在后。Pomelo 的柚子重装后才有写表、写 Word 的工具。
2. **Rust 1.89 以上**（`rust-version` 原来 1.88）。
3. **改钉**：所有钉 agent-engine 的地方（含 dev 依赖）一起改 `tag = "v1.2.0"`，删掉开发时加的 `[patch."https://github.com/elenskye/agent-engine"]`，再 `cargo update -p <包>`。几个包钉同一个 tag，不然会编进两份 engine-core。
4. **依赖和大文件**：编进 engine-excel、engine-word 的，在 Mac 上会多编 engine-pdf（不开 PDFium）。没有新的大文件，PDFium 没换。
5. **删掉、改名的公开项**（两家都没用到，不用改代码）：engine-core 的 `cli` 模块（`cli::run`、`run_with`、`write_attachments`；`LocalHost` 挪到 `call::LocalHost`）；engine-txt 第 1 期删的那几个；engine-excel 的 `chart::list_text`（列出图表并进 `excel_outline`）；engine-word 的模块 `equations`（连 `number_of`）、`table_notes` 改名 `equation_numbers`、`table_note_style`；engine-web 的 `HostPacer` 挪进 `pacer`（根上照旧导出），新加 `PageCache::on_disk`、`PageCache::shared`、`cache_dir`。
6. **工具清单变了**：`engine tools` 默认交短说明，多了 17 个工具（excel 4、word 12、txt 1）。存了工具快照、按 token 估上下文预算的重新量、更新快照；新工具接进 Agent 循环和界面，接法见 `engines/excel/docs/toolkit.md`、`engines/word/docs/toolkit.md` 的「两家怎么接」「确认卡片」。
7. **`MIN_VERSION`**（两家要求装着的 `engine` 不低于几）：装着的低于 1.2.0 时 Excel、Word 写工具的结果没有 `items`，确认卡片拼不出；要不要升到 `1.2.0` 由两家定。
8. **行为变了的**：`web_fetch` 新错误种类 `file_too_large`（按错误种类出状态行的补一句说法）；Markdown 里的 `$…$` 变成公式（第 8 期）；Word 写工具写完全文重算域（第 12 期）；目录条目写上自动编号（第 14 期）；`excel_outline` 的 `area` 改成 `"A1:D5"` 这样的字（第 4 期）。
9. **测试、模拟模式不碰真东西**：网页缓存目录设 `ENGINE_CACHE_DIR` 或交 `web.cache: false`；不开真 Excel 用 `Office::Fake`（第 2 期）；不开真 Word 用 `pages::Fake`、`update::use_fake_word`（第 13 期）。

按期的细目（把引擎编进去、直接调 Rust 接口的才要逐条看）：

- **第 1 期**：读 `engine tools` 的不用改代码，重装 `engine` 后拿到的就是短版。把引擎编进去、自己拿清单给模型的（Pith `engines.rs` 的 `built_in_manifest`）：`Toolkit::manifest()` 现在带 `details`，要改用 `manifest_for(Detail::Brief)` 或 `Detail::Full`，别把 `details` 原样发给模型接口。Pith 状态行里 `excel_chart` 只给 `file` 写「看了 x 里的图表」那一支用不上了，删掉；文档里「excel_chart 只给 file 是列出」改成 `excel_outline`。
- **第 2 期**：把 engine-excel 编进去、类型里写了 `Toolkit<Limits>` 的：改成 `Toolkit<engine_excel::tools::Settings>`。工具多了 `excel_calc`、`excel_pages`（会在用户屏幕后台开 Excel、页图是附件）；测试里不想开真 Excel 的用 `toolkit_for(Settings { office: Office::Fake, .. })`（feature `samples`）。
- **第 3 期**：直接构造 `edit::Edit`、`format::FormatRequest`、`sheets::SheetEdit` 的要补新字段（或写 `..Default::default()`）；`match` 了 `Fixed` 的加 `FormControl`。读 `excel_outline` 的 `fixed` 文字的：备注不再挡增删行列，多了「表单控件」。
- **第 4 期**：工具多了 `excel_table`；读 `excel_outline` 的 `data.sheets[].tables[].area`、`pivots[].area` 的，从 `{first_col, …}` 改成按 `"A1:D5"` 读；构造 `TableInfo` 的补 `style`，构造 `PivotInfo`、`PivotSource` 的补新字段（`TableRequest`、`PivotSource` 可写 `..Default::default()`）。按「有数据透视表」「只能改格子」认表能不能增删行列的，改看 `fixed`（只剩连着切片器的透视表）。
- **第 5 期**：直接构造 `chart::AddChart`、`EditChart`、`SeriesInfo`、`ChartInfo`、`Outline` 的补新字段；按 `kinds` 的个数判断组合图的改看 `type == "combo"`。
- **第 6 期**：直接构造 `EditResult` 的补 `items`（或 `..Default::default()`）；按字认预览的照块 1「预览的字变了」核对；按字认新图 `c:f` 带引号的改成两种都认（Pith、Pomelo 都不按字认）。确认卡片用 `items`，规则见 `engines/excel/docs/toolkit.md`「确认卡片」、`engines/excel/docs/decisions/0017`「规则」。
- **第 7 期**：自己拼参数、过滤清单外字段的，放过新的顶层 `sheet`（五个改的工具）和 `excel_find` 的 `sheet`。按 hint 原文判断的跟着改（多半没有）。`Fixed` 多了 `OddNotes`（两家都不 `match` 它，不用改代码）。
- **第 8 期（Word）**：`neutral::Block` 多 `Math { latex, number }`、`neutral::Inline` 多 `Math { latex }`，`Error` 多 `BadLatex`（`bad_latex`）：穷举 `match` 的补一支。Markdown 里的 `$…$` 现在变成公式，要原样的字转义成 `\$`。`create::Created` 多 `formulas`、`warnings`；新函数 `neutral::from_markdown_noted`（`from_markdown` 签名不变）；新模块 `math::edit`、`math::compile`。
- **第 9 期**：`read::Parts` 多 `revisions`（自己写 `Parts { … }` 的补；`Parts::ALL` 多读一节修订）；`Reading`、`Counts` 多 `revisions`，`Para` 多 `resolved`、`reply_to`、`revisions`、`inserted`，`Locked` 多 `at`；带行内公式的段 `fixed` 不再是「公式」，`text` 里出现 `$…$`（`plain` 不变）。`edit::apply` 签名不变，新入口 `edit::apply_with`；`Edited` 多 `tracked`、`revisions`、`warnings`。`Error` 多 `BadArgs`、`NoRevisions`。新模块 `comments`、`revisions`、`revise`。`math::ast` 的 `Node` 多几支，存着旧的读回 LaTeX 去比的留意写法变了。
- **第 10 期**：新模块 `compare`、`clean`、`preview`。所有写工具多 `check_only` 和 `data.items`，确认卡片用它（见第 15 期）。
- **第 11 期**：新模块 `table_edit`、`images`、`caption`；`Error` 多 `BadImage`（收到先把图转成 PNG 再调）。`word_image` 的 `src` 经 `Ctx.files` 读，只能是调用方允许读的文件。
- **第 12 期**：新模块 `fill`、`notes`、`refs`、`fields`；`table_edit::TableApplied`、`images::ImageApplied`、公式的编辑结果、`caption::Built` 多公开字段，直接构造的补。`word_table`、`word_image`、`word_math_edit`（第 8、11 期就有）和 `word_note`、`word_fill`、`word_ref` 写完对全文重算域：会改到说好的段以外的题注编号、交叉引用，手改过的域结果会被改回；确认卡片照 `data.fields`（第 15 期起也在 `items` 里，`follow: true`）一起列。
- **第 13 期**：新模块 `pages`、`update`；`Error` 多 `Word(office::Error)`（`word_busy`、`word_stuck`、`word_failed`）。`word_pages`、`word_update` 一调就在用户屏幕后台开 Word：测试、模拟模式里不想开的，开 feature `samples`、启动时调 `pages::use_for_tools(Box::new(pages::Fake::word(n)))` 和 `update::use_fake_word(true)`，或者不给这两个工具（`engines/word/docs/toolkit.md`「借本机 Word」）。
- **第 14 期**：规范多可选字段 `structure.four_line_rule_pt`、`footnote_separator.continuation`、`abstract_zh_chars_method`（`tools/schemas/format-spec.json` 跟着改）。Rust 结构体 `StructReport` 多 `equations_words`、`equations_leader`、`equations_native`、`more_tocs`、`footnote_continuation`、`four_line_rule_pt`，`toc::TocReport` 多 `converted`、`section_breaks`，`numbered_headings` 现在是「写了编号的条目数」；按 JSON 读报告的，键名是 `equationsWords`、`equationsLeader`、`equationsNative`、`moreTocs`、`footnoteContinuation`、`fourLineRulePt`、`converted`、`sectionBreaks`、`numberedHeadings`。**行为变了**（规范没写新字段也生效）：目录条目写上标题的自动编号（原来要 Word 更新域后才有），有带编号标题的目录排出来和 docx-engine 不再逐字节一样，Pith 迁移排版（第 16 期）对照时要预期到；`\f`、`\b` 目录原来照 `\o` 排，现在不动；简单域的目录换成复杂域；挑条目时 `\o` 不带 `\u` 也收基于标题 N 的样式、`\u` 不收大纲级别 9 的段、目录域首尾段里的标题不再漏、只放分节符的空段不编号；几个目录都更新，「只更新了第一个」的提示去掉。规范写了 `footnote_separator` 的，接续分隔线也跟着改，不想改写 `continuation: false`。
- **第 15 期**：Word 写工具的参数是 1.2.0 新工具里定下的叫法（见第 15 期「参数」），1.1.1 里没有这些工具，两家的代码里没写死；自己拼 JSON 的照清单写，`ops` 多写字段会报 `bad_args`。确认卡片用 `items` 的 `op`、`index`、`follow`（`engines/word/docs/toolkit.md`「确认卡片」）；`rejected`、`changed` 里的 `op` 仍是下标。作者名覆盖 `word_edit`、`word_comment`、`word_compare` 的 `author`，`word_revise` 的 `only_author` 不覆盖。按 hint 原文认 `ppt_read` 的跟着改。编进去调、又要能取消的改调 `*_cancellable`（原入口照旧能用）。
- **第 16 期**：按报错原文认「不是允许的枚举值」的改成认「不是允许的值」；`data.items` 里会有 `before`、`after` 一样的条（字没变的改动），确认卡片照常当一项显示（两家已经是这样）。`engine_word::comments::utc_date` 删了（两家没用）。自己先过滤控制字符再调 `xml::escape_*` 的可以不过滤了（Pith 的 `pith-word`）。

## 1.1.1（2026-12-06）

审核 1.1.0 的 Excel 三期以后修的。工具的参数和结果的结构没变；别的引擎只动了文档。下一个版本的计划见 `ROADMAP.md`「1.2.0」。

- **新拒绝的**：新行、新列、新表和新建文件里，公式用到自己所在的格子（循环引用），以前会写进去。
- **新提醒的**（进 `warnings`，文件照交）：
  - 删行、删列让别处的公式或内部超链接新冒出 `#REF!`：每张表一条，列前几格。
  - 在一块数据的末尾加行、加列，图表的数据、定义的名称、数据验证、条件格式的范围没扩进新行新列：说清是哪张图、哪个名称、哪条规则。真的跟着扩排在 1.2.0。
- **拒绝的原因都带位置**：`表「数据」B2：…`、`表「汇总」第 1 行后加的行：…`。按文字认原因的调用方留意前面多了这一段。
- **改对的**：
  - 删掉带外部超链接的行以后，没人用的关系从表的关系文件里去掉。
  - `excel_edit` 按关系找工作簿、样式、共享字符串，部件名不分大小写；工作簿不在 `xl/` 下的文件也能改。`excel_format`、`excel_sheet`、`excel_chart` 也先按 ZIP 头挡过大的部件。
  - 核对表格对象时不再写死工作簿的路径。
  - 换成饼图时同一条提醒不再出两遍；`excel_create` 的预览每张表一个写法。
- **说得更清楚的**：`excel_chart` 改图只给 `series_in` 时说明要和 `data` 一起给，把 `sheet` 误写在顶层时点明要写在每一项里；`excel_read` 按 `table` 读的三种报错说清表格对象占哪几行、在哪张表上；`excel_create` 的说明指向 `excel_format`；表头列名里空格的规矩照实写。
- **Rust 接口**：`engine_excel::Error` 多一个变体 `TableScope`（错误种类还是 `bad_address`、`no_column`、`no_table`；枚举是 `#[non_exhaustive]`）。别的公开接口没变。
- **里面的整理**（不改行为）：engine-excel 的模块按「读、改、格式、工作表、图表、核对」重排；包的读法和打包从四份并成一份（`src/pkg.rs`），XML 小工具并成一份（`src/xml.rs`），四个写工具共用一个外壳；几个几百行的函数拆开；核对用自己的一份包读法，`tests/rules.rs` 守着核对不调用写入器。`engine` 命令里五段一样的接线并成一个函数。
- **文档**：Excel 的设计稿、接线说明、Skill 和清单对齐实现，去掉过时的；`engines/excel/docs/toolkit.md`「两家怎么接」改成现状；txt、网页文档里过时的 App 计划标明；新增 `docs/decisions/0001-v1.2.0-scope.md`。

### App 升级要改什么

- 不用改代码。重装 `engine`（`./scripts/install.sh`）就是新的。
- `Cargo.toml` 钉的 tag 换成 `v1.1.1`（engine-core、engine-pdf、engine-web、engine-txt 的接口没变；engine-excel 只多了一个错误变体）。

## 1.1.0（2026-12-06）

Excel 引擎能改、能建、能排版、能画图（三期，`ROADMAP.md`「1.1.0」）。别的引擎没变。做法见 `engines/excel/docs/design.md` §7，范围和定下的事见 `engines/excel/docs/decisions/0007`–`0012`。

- **新工具**（都在本机跑、不花钱、不用确认；改文件的只交回新文件的字节，写出后用另一种读法独立核对，不过就不交）：
  - `excel_edit`：改格子、增删行、增删列（.xlsx、.xlsm、CSV、TSV）。位置都按改之前读到的写；一批有一处被拒绝整批不交文件；同一张表一批里不能既增删行又增删列。
  - `excel_create`：新建 .xlsx。
  - `excel_sheet`：工作表的增、删、改名、挪动、隐藏 / 取消隐藏、复制。改名时公式、名称、图表里的表名跟着改；要删的表被别处用到就拒绝并列出是哪几处。
  - `excel_format`：数字格式、字体、底色、对齐、换行、边框、列宽、行高、冻结窗格。
  - `excel_chart`：列出图表；新建柱 / 条 / 折线 / 饼；改标题、数据、类型；删图。
- **读**：`excel_outline` 列出表格对象和透视表；`excel_read` 新参数 `table`（按表格对象或透视表的名字读，`where` 只算数据行）。
- **行为变了**：有图表、图片、表格对象的表能增删行列了（图表的数据范围和位置、表格对象的范围跟着移）；删行列碰到条件格式、数据验证、超链接时照 Excel 缩小或去掉它们并提醒，不再整条拒绝；公式里的小写引用（`sum(a2:a4)`）也跟着挪；概况里图表、表格对象不再算「只能改格子」。透视表仍挡增删行列。
- **新的错误种类**：`csv_no_format`（CSV 存不了格式）、`no_table`（没有这个表格对象或透视表）。`Error` 是 `#[non_exhaustive]`。
- **Rust 接口**：新模块 `engine_excel::{edit, format, sheets, chart}`，`Book::tables()`、`Book::pivots()`，`TableInfo`、`PivotInfo`、`PivotSource`；`Read` 多一项 `table`；`SheetOutline` 多 `tables`、`pivots`。
- 和 Pomelo 旧写法的对照：删行时条件格式的公式照 Excel 改正（旧的写成 `#REF!`），这一处不再逐字节一样，记在 `engines/excel/tests/fixtures/edit/README.md`。

### App 升级要改什么

- 两个 App 都只经 `engine` 用 Excel 工具：重装 `engine`（`./scripts/install.sh`）就有 `excel_edit`、`excel_create`、`excel_sheet`、`excel_format`、`excel_chart`。Pith 的 Agent 下一段对话就能用；Pomelo 的柚子不给会出新文件的工具，不受影响。要换掉 Pomelo 自己的 `youzi/excel.rs`，照 `engines/excel/docs/toolkit.md`「两家怎么接」。
- 提示词、测试里写着「有图表 / 表格对象的表不能增删行」的要跟着改。
- `Cargo.toml` 钉的 tag 换成 `v1.1.0`（engine-core、engine-pdf 的接口没变）。

## 1.0.1（2026-12-03）

审核 1.0.0 以后修的，都在 App 调 `engine` 的那一层（engine-core `runtime`）和文档；工具清单没变。

- **App 升级要改什么**：`runtime::Context.read` 从 `Option<Vec<PathBuf>>` 改成 `Vec<PathBuf>`，总是交过去，空着就是一份文件都不让读（以前忘了填等于整块盘都能读）。`Manifest` 多一项 `skipped`，不再能直接 `Deserialize`，用 `Manifest::parse`。
- 清单里某个工具读不懂（装着的 `engine` 比 App 编进来的新）：只跳过它，不再让整份清单作废。
- 问版本、读清单 15 秒没回应就结束它；以前卡住的 `engine` 会一直拖住 App。
- 叫停以后被强行结束的调用交回 `cancelled`，不再是「没有交回结果」。
- `Engine::find` 只认能执行的文件。
- `engine call --out <文件夹>`：文件夹里已有同名的附件时，新的名字后面加 `-2`、`-3`；以前工具跑完了才报错、白跑一次。
- 文档：旧的各引擎仓库地址换成本仓库的（`core/docs/design.md`、Word 的三份 schema、网页核对用的网址）；各引擎 `0001`、PDF `0002` 开头写明分工和引用方式以根 `CLAUDE.md` 为准；`engine-word` 的说明里 `word_format` 的 `spec` 写成对象。
- 测试：engine-web 的 SOCKS 代理测试不再因为端口被同时在跑的测试拿去用而偶尔不过。
- Claude Code 的开工钩子（清 `target/`）从 `.claude/settings.json` 挪到不进 Git 的 `.claude/settings.local.json`：公开仓库的访客打开不会自动跑。

## 1.0.0（2026-12-02）

八个引擎仓库合成一个 Cargo 工作区，一个版本号。各包从这些版本合过来，公共接口和工具清单都没变（Word 多了 `word_math`）：

| 包 | 原来的版本 | 变了什么 |
| --- | --- | --- |
| engine-core | v0.5.1 | `clean::plan` 也找工作区各包（`core/`、`engines/*/`）里可重装的输出 |
| engine-pdf | v1.0.3 | 移出阅读器网页套件 `web/` 和试用页 `examples/studio`；PDFium 静态库挪到 `local/pdf/pdfium/` |
| engine-web | v0.6.1 | 修：网页前 4 KB 的末尾落在多字节字符中间时 `web_extract` 读文件崩溃（找存网页时写的原网址那一步） |
| engine-word | v0.5.0 第 2 期 | 新工具 `word_math`（只读：正文、表格、文本框里的公式读成 LaTeX，带编号、独立 / 行内）；`word_read` 段说明带 LaTeX，MathType 这类嵌入对象不再算图片；新模块 `engine_word::math`、`patch` |
| engine-txt | v0.4.1 | — |
| engine-excel | v0.2.2 | — |

- **`engine` 命令**（新包 `engine-cli`，`cli/`）：一个命令管全部工具，`./scripts/install.sh` 装到 `~/.local/bin/engine`。`list`、`describe`、`call`（默认打印文字，`--json` 整个结果；`@文件` 交长参数；太长的全文落文件；`--progress`；Ctrl-C / SIGTERM 取消）、`tools`（全部清单，带版本和编进去的能力）、`skills <文件夹>`、`version`。调用方用 `--context`（文件或标准输入）交名字、密钥、允许读的文件、附件文件夹、账本、单价、清单的覆盖、网页的设置（`core/docs/design.md` §4.1）。**密钥只从 context 来，不读环境变量。**
- **App 调 `engine` 的客户端**（engine-core `runtime`）：找 `engine`、读清单、起 `engine call --json --context -`、收附件、问过再调、取消（`core/docs/design.md` §4.2）。Pith、Pomelo 都用它。
- 各引擎自己的命令行（`engine-pdf`、`engine-web`、`engine-word`、`engine-txt`、`engine-excel`）拿掉了，用 `engine`。engine-core 加 `call::Kit`（几套工具包放在一起）、`command`（`engine` 的骨架），`cli::write_attachments` 公开；`cli::run`、`LocalHost` 照旧，给测试用。
- **给 Agent 的说明**：`skills/engine-<引擎>/SKILL.md`，本仓库的 `.claude/skills`、`.agents/skills` 链过去。
- 最低 Rust 版本统一成 1.88；包的例子改了名，免得在工作区里重名（`<引擎>_samples`、`pdf_probe`、`txt_probe`）。
- 许可证 MIT。

### App 升级要改什么

- `Cargo.toml` 里每个引擎换成 `{ git = "https://github.com/elenskye/agent-engine", tag = "v1.0.0", … }`，包名、feature、代码里的 `engine_pdf::` 都不变。只引用一个 tag。
- PDFium 的克隆脚本改指 `local/pdf/pdfium/`。
- PDF 阅读器网页套件由 Pith 保存。Pomelo 只接引擎工具和 Rust 接口，无需保存这套网页。
- 模型用的工具改走 `engine`：启动时 `engine tools --context -` 读清单（覆盖照样交），调用时 `engine call <工具> '<JSON>' --json --context -`，context 里交 `app`、`keys`、`read`、`out`、`ledger`、`overrides`、`web.seen_urls`；要问的（退出码 3）问过用户再加 `--yes`。`engine version --json` 看版本和能力，没装或太旧时不给模型这些工具。
