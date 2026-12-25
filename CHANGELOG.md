# CHANGELOG

只写发出去的版本里调用方要知道的：工具和 Rust 接口的变化、已有行为的变化、升级要改什么。参数细则以 `engines/*/tools/*.json` 为准。两家 App 都接上以后，那一版压成几行；当时的全文在各版的 tag 里（`git show v1.7.0:CHANGELOG.md`，旧卡片的参数怎么转成新写法的对照表也在那里）。

## 1.7.1（2026-12-25）

修毛病、整理代码和文档，工具和参数没有增减。**升级不用改代码**：装 1.7.1 的 `engine` 就生效，钉着 1.7.0 的 App 照常用；删掉的 Rust 公开项（core `process::wait`、`runtime::Engine::manifest_full`、`Hold::renew_at` / `settle_at`，engine-pdf `terminal_toolkit`，engine-image `natural_cm`，engine-excel `CreateRequest`，engine-txt `markdown_plain`，engine-word `pages::spec_of`）两家都没用过。

- **花钱**：网页搜索、抓取换到后备的付费服务时也先占额度；Mathpix 准备以后单价变了报 `denied`，要重新报价；Parallel 回得残缺又没写用量时按请求页数估着记账；百炼的时长和 token 分两次报的，合起来再结清。
- **调用**：取消时不再等后台的孙进程；取消时只读到报价的算 `cancelled`，不当成做完；`--out` 里同名的全文改了名，`text_file` 照样指对；超过大小上限的本机文件不再先读进内存；Word 几件工具整体报 `not_editable` 时，`retry` 照清单是 false。
- **Excel**：`.xlsx` 里 1900 年 3 月前的 ISO 日期读得对，写坏的时间和时区不当日期；`excel_pages` 有东西却没导出来的表报错，老格式里分不清是不是空表的列在新字段 `unsure`。
- **Word**：设置、样式、注释部件的根是自闭合时能往里加；改完字两头的空格都留得住；借 Word 中途取消、进程被强杀也把它的提示设置改回去，强杀后留在 Word 里的副本下次调用会关掉；编号大得离谱的照数字写；Pages 正在退出时不再误报没装，等它退完再试一次。
- **PPT、图片**：EXIF 缩略图的位置信息清得干净；SVG 的 PNG 后备不超像素上限；GIF 里的 XMP 逐块找，块对不齐又带位置的报 `metadata_unsupported`。
- **PDF**：页面写着离谱的旋转值时转页不出错。
- **文字、网页、录音**：字幕时间大到溢出的不认；零时长的字幕按时间读、找、改时算起点；正则从范围中间起找，前面的字不会吞掉命中；只计数的 `web_find` 不再写「只列了前 0 处」；转写接缝两边拆词不同时少留重复；升级前转到一半的录音接着转，会从第 1 段重新交回，已转的片不重转、不重复收费。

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
