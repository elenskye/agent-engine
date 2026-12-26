# CHANGELOG

只写发出去的版本里调用方要知道的：工具和 Rust 接口的变化、已有行为的变化、升级要改什么。参数细则以 `engines/*/tools/*.json` 为准。两家 App 都接上以后，那一版压成几行；当时的全文在各版的 tag 里（`git show v1.7.0:CHANGELOG.md`，旧卡片的参数怎么转成新写法的对照表也在那里）。

## 1.7.2（2026-12-26）

把已知问题做完。工具还是 88 件，参数和结果只加不减；下面「升级要改什么」以外，装上就生效。

### 升级要改什么

- **PPT 指纹前缀 `ppt1:` → `ppt2:`**：存着的旧指纹不能直接比、也别换字符串，拿留底的原稿重算；认前缀的代码（`starts_with("ppt1:")`）跟着改。判断「内容一样」只用 `readback::same_content`。
- **透视表的总计原来写反了**：`grand_totals: "right"` 出的是最下面那行、`"bottom"` 出的是右边那列，读的时候也反着说。1.7.1 建的、只要了一边的，重设一次。
- **`word_pages` 的 `effects.network` 改成 true**：Word 存 PDF 走微软的在线服务，文档会上传，说明里写明了。按「联不联网」给工具的 App 重新看一眼。
- **枚举多了种类**（写全了分支的 `match` 要补）：engine-txt `CalloutKind`；engine-web `Error::OriginalTooLarge`、`Error::BadReply`、`Error::PaidCancelled`（已收费以后取消：种类还是 `cancelled`，照报价记一次）。
- **自己写 `Renderer` 的**要实现 `uses_proxy`，否则给了代理就不渲染。
- 网页的磁盘缓存换了版本，旧缓存不再用，头一次重新抓。Markdown 属性区的段落 `key` 加了 `fm-` 前缀。
- 文字变了的地方：`![[图|300]]` 的链接 `text` 不再是「300」；网页去掉网站自己标明的面包屑，这些页的段号前移；网页缓存按请求头分开存。
- **`word_edit` 预览的条目多了 `op: "move"`**：它的 `index` 指 `moves` 里的第几项，不是 `edits`；让用户逐项勾选再重放的 App 要跟着改。`edits` 仍是必填，只挪段落时传空数组。
- 工具清单的快照、预算测试要重写一次。

### Word

- **正文以外也能改**：脚注、尾注、页眉页脚里改字、改表格、图、书签、交叉引用、超链接；文本框里除了改字也都行。批注只能加在正文，题注只能加在正文和正文的文本框（真 Word 不支持别处）。
- **浮动图**：`word_image` 的 `float`（四种环绕，按页、页边距、栏、段落定位）；和图题不能同用。
- **挪段落**：`word_edit` 的 `moves`，挪一段、几段或整个标题节，编号和引用跟着重算；不能和修订同用、不能跨分节。
- **Strict 的 .docx 能改**：引擎直接转成常规写法，转不准的借本机 Word 另存（`check_only` 不启动 Word）；`data.strict_conversion` 写走的哪条。Strict 里 Word 换了写法的文本框、组合图形，字也读得到了。
- **对比**：旧稿多的表格行插回去标成删除；`track_formats: true` 把格式差别也写成修订（默认不写），`format_revisions` 报几处。Rust 的 `compare::Options` 多 `track_formats`，用字面量写的补 `false`。`same` 现在把没能写成修订的正文、表格差异也算作不一样。
- **公式编号写成域**：`word_math_edit`、`word_create` 的 `number_mode: "seq"`（能按章编号），`word_ref` 的 `to.math` 指公式；Markdown 里 `\label` / `\ref` 写成域；`word_math` 多给 `number_mode`、`number_para`、`bookmarks`。
- **排版**：规范 `page.mirror_margins` 双面对称页边距；报告的 `para_map`（Rust `format::Report.para_map`）给出排版前后的段落编号对应；引擎自己写的字可选英文（`lang`）；目录收哪些段照真 Word；只有正文一个部件的最简文档也能排；核对不再把生成的目录条目当成没套样式的标题。
- 列表编号（中文计数、大写数字、天干地支、日韩数字、带圈数字等 35 种）逐个照真 Word 量过，原来一百以上和 ⑩ 以后写得不一样；更新目录不再改错目录前面别的域。
- 解压上限：单件 500 MB、整包 1 GB，超了报 `damaged`。

### Excel、PPT

- **新式图表**：瀑布、漏斗、旭日、树状、直方、排列、箱线图能建、改样式、换数据，两家共用；带这种图的表能复制。
- **Excel**：`excel_table` 的 `edit_pivot` 改已有的透视表；单张表增删行列时，跨几张表的引用（`=SUM(一:三!C5)`）照真 Excel 不动；文字排序里标点、连字符的先后照真 Excel；大表只改几格时不读整张表；刚建好的透视表再改，`recalc` 交回的是刷新过的。
- **PPT**：.pptm、Strict 的 .pptx 能改，原格式交回，宏原样留着、从不执行；签过名的文档改了会去掉签名并提醒。读回不再把 PowerPoint 自己存盘的变化当成用户的改动。体检的行高照真机量过，少误报「放不下」。

### 图片、PDF、文字、网页、共用

- `image_ocr` 加 `barcodes`（条码、二维码，内容只列出、不打开）；`image_ocr`、`pdf_ocr` 加 `tables`（行列、合并格，拿不准的标问号，要 macOS 26）。
- `pdf_info` 加 `bibliography`（文件里自带的题录）；知网叠印的圈码 ⑩–㊿ 取成正常的字。
- `txt_edit` 的每处改动可用 `key` 指段落，`txt_outline` 带标题的 `key`；Markdown 认 Obsidian 的提示框、嵌入尺寸、块编号、`%%` 注释、列表属性；`txt_info` 报 EPUB 有没有封面，`cover: true` 取图。
- 网页：超过上限的原件看回复头就停，不先下载；付费服务回了残缺内容也记账；给了代理也能渲染。
- core：三家的包读写并进 feature `opc`；`Book::try_entries` 能分辨「没有账本」和「账本读不了」；Office 开着启动提示框时，出错的话直接说到哪个软件里关掉它。
- **接着取的办法统一了**：长结果的顶层 `next` 原样并进原来的参数就能接着读（各件工具一样，`docs/tool-spec.md`「续取约定」）；`next` 里多一个 `stamp`，文件在两次之间变了报 `stale_cursor`。不带 `stamp` 的旧写法照样认。`next` 里有空字符串时也要照样并进去（表示清掉原来的那个参数）。
- 发版前全部改动另审过两遍，修的地方再审一遍，查出的 78 处都修了：多处改动一起时改错地方、核对放过错的或误拒对的、读到离谱的数时占满内存、付费服务断流漏记账这几类。

## 1.7.1（2026-12-25）

修毛病、整理代码和文档，工具和参数没有增减，升级不用改代码。Mathpix 准备以后单价变了报 `denied`，要重新报价；`excel_pages` 分不清是不是空表的列在 `unsure`。

## 1.7.0（2026-12-23）

- 新引擎 engine-image（`image_*` 六件）、engine-audio（`audio_*` 六件，流式接口在 feature `stream`），工具 76 → 88。
- Word、Excel、PPT 插的图都走 engine-image：多收 HEIC、AVIF、TIFF、WebP、BMP、SVG，去掉拍摄位置和设备序列号，AIGC 标识照留。
- 改了写法、只认新的：`word_check` → `word_count`；`excel_edit`、`excel_format`、`excel_table`、`excel_image` 收成 `ops` + `action`，`excel_chart` 收成 `edits`；`pdf_edit` 平铺；`word_compare` 一次最多 `limit` 条，用 `after` 续。覆盖只能限整批条数，不能单独收紧某类动作。
- 清单多 `files`（哪些参数是本机文件）、`host_only`；`engine call` 多 `--quote-only`、`--max-usd`；新命令 `engine transcripts`。
- 最低 rustc 1.95。App 报 `flate2` 版本冲突时先 `cargo update -p flate2`。

## 更早的版本

- **1.6.0**（2026-12-20）：新引擎 engine-ppt（九件）。账本加预占：`Toolkit::prepare` 之后的 `run` 可能因别的进程占走余量报 `denied`，要重新报价。借 Office 时不取外链图片和远程模板。读回的内容指纹前缀换成 `wfp3:`，存着的旧前缀不能直接比，要从留底的副本重算。
- **1.5.x**（2026-12-16 至 12-18）：新网页搜索和 OpenAlex（Tavily 搜索改名 `web_tavily`）；一次调用的花费是 `usage` 加 `extra_usage`；清单外的参数键报 `bad_args`；清单加目录行 `summary`，自己导出 Schema 的要过 `overrides::slim_params`。
- **1.4.0**（2026-12-15）：`word_readback` 和内容指纹。
- **1.3.0**（2026-12-14）：工具开关、调用日志；花钱门槛改成单次 $3、24 小时 $20。App 要交 `caller`（或以 Pith、Pomelo 开头的 `app`），不然算「其他」、看不到花钱的工具。
- **1.2.x**（2026-12-10）：Excel、Word 完全体，借本机 Office；Markdown 里 `$…$` 是公式，要原样写 `\$`；清单顶层 `revises`。
- **1.1.x**（2026-12-06）：Excel 能改、建、排版、画图。
- **1.0.x**（2026-12-02）：八个引擎仓库合成一个；密钥只从 context 来；`runtime::Context.read` 空着就是一份都不让读。
