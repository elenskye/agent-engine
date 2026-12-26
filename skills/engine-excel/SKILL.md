---
name: engine-excel
description: 用本机命令 `engine` 的 excel_* 工具读、查、找表格，编辑 .xlsx、.xlsm、CSV、TSV 或新建 .xlsx。按物理行号读写、按条件查询、找文字的格子地址。修改可预览，生成的文件作为附件返回。借本机 Excel 算公式的值、查错误值、出打印的页图。
---

# 表格：engine 的 excel_* 工具

续取把顶层 `next` 整个并入原参数，遇到 `stale_cursor` 去掉续取参数从头读。

## 有哪些

| 要做什么 | 工具 | 常用参数（全部见 `engine describe`） |
| --- | --- | --- |
| 先看概况：每张表多大、猜的表头和列名、隐藏、合并、公式、表格对象、透视表，每张图、每张图片的编号、类型和位置 | `excel_outline` | `file`、`sheet`（只看这张表，图全列出） |
| 按行读，或按条件查 | `excel_read` | `file`、`sheet`、`rows`（如 `"3-200"`）、`columns`（`"A-E"` 或列名）、`where`（条件）、`view`（`cells` 带地址和公式，`table` 只写值）、`table`（表格对象或透视表的名字，读它那块）、`recalc` |
| 找一个词、一个数在哪个格子 | `excel_find` | `file`、`query`、`sheet`（一张表）或 `sheets`（几张表）、`range`、`within`（`formulas` 找公式的文字，`both` 两样都找）、`recalc` |
| 改格子（改表格对象的表头就是改列名）、查找替换、填充、排序、加改删备注（批注）和超链接、增删行列 | `excel_edit` | `file`、`ops`（`action`: set_cell、replace、fill、sort、set_note、set_link、add_rows、delete_rows、add_cols、delete_cols）、`check_only`、`recalc` |
| 新建 .xlsx 文件 | `excel_create` | `name`（文件名）、`sheets`（每张表的名称和行，第一行是表头）、`recalc` |
| 设格式：数字格式、加粗、颜色、底色、对齐、边框、列宽、行高、冻结；合并格、条件格式、数据验证、筛选 | `excel_format` | `file`、`ops`（`action`: format_cells、set_column_width、set_row_height、freeze、merge、unmerge、filter）、独立的 `conditional`、`validation`、`check_only` |
| 增删、改名、挪动、隐藏、复制工作表；加、改、改名、删定义的名称 | `excel_sheet` | `file`、`add`、`delete`、`rename`、`move`（`to` 从 1 数）、`hide`、`show`、`copy`、`names`、`check_only` |
| 新建、改、删柱形图、条形图、折线图、饼图、面积图、散点图、组合图（次坐标轴），设图例、轴标题、数据标签、颜色、数字格式 | `excel_chart` | `file`、`edits`（`action`: add、edit、set_data、replace、delete；`id` 原图编号，`chart` 图定义，新建可给 `at`、`size`）、`check_only` |
| 在表上插入、替换、删本机图片（HEIC、WebP、SVG 等自动转） | `excel_image` | `file`、`ops`（`action`: add、replace、delete；`path` 图片路径、`image` 原图编号）、`check_only` |
| 把一块格子建成表格对象（带筛选和样式的「表格」），改它的范围、名字、样式、汇总行，或变回普通区域；建、改、删数据透视表 | `excel_table` | `file`、`ops`（`action`: add_table、edit_table、delete_table、edit_pivot、delete_pivot；`id` 原对象名、`name` 新名，edit_pivot 的 `pivot` 写要改的）、`add_pivots`、`check_only`、`recalc` |
| 公式算出来是多少、哪几格是 `#REF!` 这类错误值 | `excel_calc` | `file`、`sheet`、`only_errors` |
| 打印出来什么样（版式、列宽、图表、分页） | `excel_pages` | `file`、`sheet`、`pages`（`"2-4"`，要和 `sheet` 一起）、`format` |

## 注意

- `excel_edit` 的 `ops` 每项都要写 action。set_cell 写 cell/value；replace 写 find/with；fill 写 range；sort 写 range/by；set_note 写 cell/text；set_link 写 cell 和 url 或 to（二选一），text 可改格子显示字；加行用 after_row/data（按行），删行用 row_numbers，加列用 after_col/data（按列）、from_row，删列用 columns。
- 格子写 Excel 的地址（`B3`），行号是文件里的物理行号：表头占号，隐藏的行也占号。
- 改的工具（`excel_edit`、`excel_format`、`excel_chart`、`excel_image`、`excel_table`）的 `sheet` 写在每一项里；一批都改同一张表时也可以只在顶层写一次 `sheet`，各项写了的优先（`excel_table` 的 `add_pivots` 不跟着顶层的：它的 `sheet` 是放到哪张表）。`excel_edit` 的 `replace` 只有顶层和这一项都没写才是每张表。
- 公式交给 Excel：引擎从不算公式，读到的是公式和 Excel 上次存下的结果。要算好的值：`excel_read`、`excel_find` 加 `recalc: true`；整份查错误值用 `excel_calc`；改完、建完想知道合计变成多少，`excel_edit`、`excel_create` 加 `recalc: true`（交回的文件还是引擎写的，新值写在结果里）。这些都借本机 Excel（一次几秒，只在装了 Excel 的 Mac 上）；借不到时结果开头写「没重算」，照常交存的值。
- 借 Excel 时说「没在时限内做完」或「打不开这份」，多半是 Excel 停在一个对话框上（多半是文件要修复）：告诉用户去 Excel 里关掉，不要马上重试。
- 要改先用 `excel_outline` 看工作表，再用 `excel_read` 核对地址。增删行用修改前的行号，`after_row: 0` 表示在第一行前插入；增删列用修改前的列字母，`add_cols` 的 `after_col: ""` 表示在 A 列前插入，每列的值从 `from_row`（默认 1）往下写。
- `check_only: true` 只给预览（照样核对，预览过了真写也过；`excel_create` 没有这个参数）。任何一项被拒绝，整批不生成附件，按 `rejected` 修订后重新提交。
- 新行里的公式按「只做完这一条加行」时的行号写：在第 4 行后加的行就是第 5 行，引用自己写 `B5`；同一批别的增删由引擎挪好。新列同理：在 C 列后加的列就是 D 列，原来的 D 列变成 E。
- 同一张表一批里能既增删行又增删列：位置都按改之前写；新行的值照改之前的列排，新加的列在新行里空着，新列的值只填原有的行；新行有值落在这一批要删的列上（新列有值落在要删的行上）会被拒绝。
- 改不了的：合并格只能改左上角；数组公式、设了保护的表；有新式批注、表单控件、读不懂的备注、扩展条件格式的表只能改格子、不能增删行列（备注不挡）；有透视表的表能在透视表上面、左边、下面、右边增删行列（压到透视表的拒绝，连着切片器、数据透视图的整张表都不行），数据源能加行、加列（写字段名）、删没用着的列（加过列还没在 Excel 里刷新的不能删列），改用着的字段的表头拒绝，数据源指整列、`OFFSET` 的那张表只能改格子，透视表的位置和数据源引擎跟着挪、设成 Excel 打开时刷新（写 `recalc: true` 当场读回刷新出来的格子）；合并格中间不能插列、有合并格的行列不能删；跨几张表的引用（`一月:三月!B2`）不跟着其中一张表的增删行列挪，会错位的进提醒，加、删、挪、复制表改变它包含哪些表时拒绝；删到模拟运算表输入格的行列拒绝（输入格别的时候跟着挪）；连着外部数据（查询表）的表格对象只能看，它所在的表只能改格子。
- 删行列时条件格式、数据验证、超链接、允许编辑的区域的范围跟着缩，整条落在删掉的行列里的照 Excel 去掉，`warnings` 里会说是哪条；删掉的格子被公式、超链接用到会变成 `#REF!`，也只提醒；备注跟着格子挪，删掉的格子上的备注一起删（进提醒）；分页符、冻结窗格、选中的格子跟着移；公式里小写的整列（`sum(b:b)`）也跟着挪。
- 加在合计范围最后一行（列）后面的行列，格子公式、定义的名称、数据验证、条件格式、图表的数据范围自己扩进去：格子公式在预览里一处一行，别的在 `warnings` 里说「扩进了」；按行分系列的图在最后一个系列下面加行不会多出系列（按列的加列同理），`warnings` 里会点名，要加就用 `excel_chart` 的 set_data 改 `data`。
- 有表格对象的表能增删行：在表格里面（表头下面到汇总行上面）加的行扩进表格，计算列没给值的引擎照公式填上；表头行、汇总行不能删，不能删光数据行，汇总行里有汇总函数的格子不能改。
- 表格对象里能增删列（`excel_edit` 的 `add_cols`、`delete_cols`）：加在表格里面或紧挨着最后一列右边的列扩进表格，表头那一格就是列名（空着写「列N」、重名加数字，`warnings` 里说）；被公式点名用到的列（`订单[客户]`、`[@客户]`）删不了，拒绝里列出在哪，先改公式；挂着切片器的列不能删、不能改名（请用户在 Excel 里先删切片器）；删掉的列上有筛选条件时，表格里藏起来的行都放出来（`warnings` 里说）。改表头格子（`set_cell`）就是改列名，公式、计算列、定义的名称、图表、超链接的位置里的 `表[列]` 引擎跟着改（预览里一处一行）；表头不能写公式。
- `excel_table`：新表格默认有表头、样式 `TableStyleMedium2`、名字「表N」，表头格子是空的、数、重名的引擎改写成列名并提醒；`totals_row: true` 放在范围下面一行（那一行要空），不写 `totals` 就是第一列「汇总」、最后一列求和或计数。`name` 改名时公式里的表名跟着改；`delete_table` 照 Excel 的「转换为区域」：`表[列]` 换成普通引用、样式颜色不留；带切片器的表格删不了。一批的先后：删 → 改 → 建；同一个表格一批里只出现一次。
- 透视表：`add_pivots` 只写定义，格子要 Excel 刷新才有数（引擎不汇总）；要当场看结果加 `recalc: true`，结果的「透视表（Excel 刷新后）」一段就是刷新出来的格子。`rows`、`columns`、`values` 至少一项；`source` 写 `表!A1:E200`（要有界，不认整列）、表格对象名或定义的名称，第一行是字段名；`sheet`、`cell` 同写放在已有表上（不继承顶层 `sheet`），都不写就新建一张表；放已有表时从 `cell` 往右、往下要空着。`values` 默认求和，两个以上并排；`filters` 的 `value` 只看一个值；日期字段可按 `years`、`quarters`、`months` 分组；`grand_totals`、`sort`、值的 `percent_of` 管总计、排序、占比。改已有的用 `edit_pivot`：`pivot` 里只写要改的几样，写法同 `add_pivots`，但 `rows`、`columns`、`values`、`filters` 是改完以后的整份清单（留着的也写上）；先用 `excel_outline` 看现在有哪些字段。连着切片器、透视图的改不了。
- `excel_read` 的 `table` 写表格对象或透视表的名字（不用写 `sheet`），`rows`、`columns`、`where` 只在它那块里算，`columns` 和 `where` 可以用它的列名；`where` 只在数据行里找，不算表头行和汇总行。透视表读的是上次刷新时存下的值，引擎不重算；文件里本来就设成 Excel 打开时刷新、还没刷新的，结果里会说一句，要新的值请用户在 Excel 里打开、存一次。
- 增删行列时图表的数据范围和图、图片的位置引擎跟着挪；删到某张图的整段数据（或图所在的全部行列）会被拒绝，先用 `excel_chart` 改数据范围或删图。
- 图表：新式图表复制表时自动分配独立隐藏名称，换数据后直接引用新区域。先用 `excel_outline` 看原编号；`edits` 每项写 action。add、replace 的 chart 必填 type/data（data 是区域，首行系列名、首列分类，series_in=rows 反过来）；edit 只改样式；set_data 只给 data、series_in、series_match，默认按名字（不分大小写、去首尾空白，同名含空名等量按顺序、仅剩一对当改名；未配上用默认样式和主轴），position 按位置。隐藏系列不参加匹配，原引用留着。edit 和 set_data 可一批改同一图，计算最终状态。replace 原位重建图定义，保留锚点、组合和图表页。样式：series 用 name 指名或 #N，合法 #N 优先当编号，按新数据或原图可见顺序；可写 type、secondary、color（RGB、主题色 accent1–accent6、text1、text2、bg1、bg2，空串恢复默认）。axes 每项 axis 为 category/value/secondary，可写 title、number_format；labels 省略 series 是整图，指定 series 是单系列，整条覆盖整图；show 省略显示值，空数组关闭，指定标签清掉逐点设置。至少一条主轴系列，column/line/area 可组合，bar 只和 bar；饼图、散点图不能组合，散点 x 值必须是数。edit 换图型时隐藏系列跟着换；新式图表（waterfall、funnel、sunburst、treemap、histogram、pareto、box_whisker）不能组合，数据怎么排见 `engine describe excel_chart`；瀑布图的小计写 subtotals（第几个点），直方、排列图分箱写 binning，箱线图的画法写 series 的 box_whisker；它们换图型只能 replace。三维图只能改标题，地图和透视图只能看，replace 同样拒绝旧不支持的图；图表页的图能改不能删。 换数据时小计跟着原分类走；同批给了 `subtotals` 就按新位置，空数组清掉。
- 图片：先用 `excel_outline` 看有哪些图片和编号（每张表从 1 数，组合里的也数，和图表各数各的）。`excel_image` 只管插、换、删，一批里先删、再换、最后插，编号都按改之前的。`path` 写图片文件的绝对路径，要在调用方允许读的范围里；格式看文件内容：PNG、JPEG、GIF 原样插，HEIC、AVIF、TIFF、WebP、BMP 自动转，手机照片自动转正并去掉拍摄位置，SVG 插矢量加 PNG 后备（带脚本、外链的只插 PNG），转了什么看 `warnings`；EMF、WMF、PDF 不收；一张最大 20 MB。插入：`at` 必写（图左上角的格子）；不写大小是原始像素，只写 `width` 或 `height` 按比例缩，两个都写会被拉伸（进提醒）；`size`（`cols`、`rows`）铺满几列几行，不和宽高一起写；不写 `name` 取「图片 N」，`alt` 是替代文字。替换：`fit: "box"`（默认）位置和框不变，`"ratio"` 左上角和宽不变、高按新图比例（组合里的图只能 `box`）；几张共用一份数据时只换点名的那张；原来的裁剪和 SVG 去掉；链接到外部文件的图只能删。删组合里的图只去掉它。图表页上不能插图，单元格里的图、页眉页脚的图、背景图看不到也改不了。
- `excel_sheet` 里的表名都写改之前的（`move` 还认这一批新表的名字）。改名时公式、名称、图表里的表名引擎跟着改；要删的表被别处用到会被拒绝，并列出是哪几处，先改掉这些引用再删（格子公式用 `excel_edit`，名称用 `excel_sheet` 的 `names`，条件格式和数据验证用 `excel_format`，图表用 `excel_chart`，透视表用 `excel_table`）。复制表时图表、图片、备注、表格对象一起复制：图里指着原表的数据改指新表，表格对象照 Excel 改名（「明细」→「明细2」），结果里逐条说；有透视表、新式批注、控件、切片器、嵌入对象的表和图表页复制不了。带 VBA 宏的 .xlsm 删表、复制表时表模块里的宏不跟着走，结果里有提醒。定义的名称用 `names`：`name` + `refers_to`（`=` 开头）新加或改指向，写 `sheet` 是那张表的局部名称；`to` 改名，公式、条件格式、数据验证、别的名称、图表里用到的跟着改；`delete: true` 删，被用到会被拒绝并列出是哪几处。名字照 Excel（不能像 `A1`、不能有空格），打印区域这类内置名称改不了；`names` 和删表、复制表分两批。
- `excel_edit` 的查找替换：`within: "formulas"` 只换公式的字；数字格换完不像数会写成文字（`warnings` 里说）。填充照 Ctrl+D（`direction: "right"` 是 Ctrl+R）：第一行抄满整块，公式的相对引用跟着挪。排序只挪 `range` 里那几列（数据行上有备注、超链接的拒绝，先删或请用户在 Excel 里排），`header` 默认第一行是表头不动，`by` 写列名或列字母；空格子总在最后，文字按编码比（常用简体字近似拼音序，标点、繁体字的先后可能和 Excel 不同），`range` 写整表也行（收到有格子的地方）；有筛掉的行先取消筛选，公式格要文件里存过结果，同一张表排序和增删行列分两批。备注 `text` 空串是删，新式批注只能删；超链接 `url` 只认 http、https、mailto，`to` 写 `表!A1` 或定义的名称，`url: ""` 删掉，`text` 同时改格子里的字。一批里两项不能点到同一格，填充、排序算整块；一批的查找替换、填充、排序一共最多动 100 万格。字里不能有控制字符。CSV、TSV 能改格子、增删行列、查找替换值，填充、排序、备注、超链接做不了。
- CSV、TSV 的值都是文字，原来的编码、分隔符、换行照旧；`=`、`+`、`-`、`@` 开头的值用 Excel 打开会被当成公式。
- `excel_format` 只改样子、不动值：每项只改给了的那几样，叠在原来的样式上；动作都用 `range`，可以是 `B3`、`B2:D20`、整列 `B:D`、整行 `3:5`；set_column_width、set_row_height 的 `range` 也认 `B-D`、`1-3`；颜色写 `#RRGGBB`，`fill: ""` 去掉底色，`"General"` 把数字格式改回常规；冻结写冻结线右下第一格（`B3` 冻住第 1–2 行和 A 列），`freeze`、`filter` 的 `range` 空串取消。CSV、TSV 存不了格式，先请用户另存成 .xlsx。
- `excel_format` 的表上对象（条件格式、数据验证走独立的 `conditional`、`validation`；top/bottom 新建时 `count` 默认 10，改的时候省略保留旧值）：合并只合并左上角以外都空的格子（有值的先用 `excel_edit` 清空）。条件格式的 `rule` 写 `excel_outline`（写 `sheet`）列的编号，一批里都按改之前的；新加的排在最前、最先生效；「按格子的值比」的值写日期（`2026-01-31`）按日期比，要按字比写 `="2026-01-31"`；标「扩展，只能看」的改不了（Excel 2010 的数据条算一条，能删、改范围、换 `type`，改颜色请用户在 Excel 里改）；删的时候只写 `rule` 和 `delete`。数据验证照 Excel 新的盖掉旧的（只盖重叠的那块）；列表的选项不能有逗号，选项多就写进格子再用 `source`。筛选每张表一处，`where` 和 `excel_read` 的一样，比的是存的值（公式格用上次存的结果；没存过结果的请用户在 Excel 里打开、存一次，`excel_calc`、`recalc` 算出的值不写进文件，帮不上）；`=` 写数、日期时最多两个值，不和文字混写；不写 `where` 只放下拉箭头，`range` 写空串去掉筛选；表格对象自带筛选，请用户在 Excel 里点。
- .xls、.xlsb、.ods、Excel 2003 XML 和 Numbers 只读；需要修改时请用户先另存为 .xlsx。
- 只有一张表时 `sheet` 可以不写。CSV 的编码自己认，乱码再用 `encoding`。

## 怎么调

```bash
engine describe <工具>                         # 参数（JSON Schema）、默认值和例子：第一次用一个工具先看
engine call <工具> '<JSON 参数>'               # 调用；文件一律写绝对路径
engine call <工具> @/某处/args.json            # 参数长（几百字以上）时先写进文件
```

- 打印的是给你看的文字。页图、新文件写进一个临时文件夹，打印「附件：路径（类型）」；要放到指定的地方加 `--out <文件夹>`。图片可以直接用读文件的工具看。
- 结果太长只印开头，最后一行写着全文在哪个文件。没读完时打印「接着取（… 的 next）：{…}」：把这几项并进这次的参数再调一次。
- 退出码：0 成功；1 工具出错（「出错（种类）：…」加一行建议，照建议改）；2 参数或命令写错；3 要先问用户（只报价，用户同意了加 `--yes` 再调一次）。
- 改文件的工具从不动原文件：交回新文件（附件）。要不要覆盖原文件、存到哪，问用户。
- 花钱的工具默认关闭，调了报 `disabled`（站主在 Pith 设置里按调用方开关工具）。不要找密钥、不要设环境变量、不要跑 `engine callers` 去打开，换不花钱的做法或告诉用户；别的工具报 `disabled` 也一样。
- 命令找不到（`command -v engine` 没有结果）：告诉用户在 agent-engine 仓库里跑 `./scripts/install.sh` 装上。
