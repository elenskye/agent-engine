# CHANGELOG

只写发出去的版本里调用方要知道的：工具和 Rust 接口的变化、已有行为的变化、升级要改什么。参数细则以 `engines/*/tools/*.json` 为准。两家 App 都接上以后，那一版压成几行；当时的全文在各版的 tag 里（`git show v1.7.0:CHANGELOG.md`，旧卡片的参数怎么转成新写法的对照表也在那里）。

## 1.7.5（2027-01-02）

开着 fake-ip 代理（Clash 这类，系统 DNS 把域名都解析成 198.18.x.x）时，公开网站不再被当成内网拒掉。工具还是 88 件，参数和结果没有变。

- 系统给的全是假地址时，先经公共 DoH（阿里、Cloudflare，IP 直连）核实真实地址都在公网，再照常连。真实地址是内网的照旧报 `private_address`。平时不多发请求。
- `web_fetch`、`web_find`、`web_crawl`、`web_map` 多一种错误 `proxy_address`（没能核实，可重试）；`web_crawl`、`web_map` 补上漏写的 `private_address`；`private_address` 的建议多一句怎么查 DNS 和代理。
- Rust：`Error` 多 `ProxyAddress`；`Fake` 多 `addrs`、`behind_proxy`。**升级要改什么**：穷举 `engine_web::Error` 的 `match` 加一支；有工具清单快照的重写一次。

## 1.7.4（2026-12-28）

`web_fetch` 不再把验证页、拒绝页、跳转页当正文交回。工具还是 88 件，说明、参数、结果没有变，升级只改钉。

- 多认谷歌整页的 reCAPTCHA（NCBI 书架）、OpenReview 的「Verifying your browser」、服务器用 200 回的「禁止访问！」「Access Denied」，报 `bot_check`；牛津期刊的登录说明顶替了正文的也算。
- 只有一句「正在跳转」、靠 `<meta refresh>` 马上跳走的小网页，和 302 一样跟过去（跨站照旧报 `redirect_elsewhere`）。
- 新增 `engine_web::blocked_text(标题, 正文)`：调用方查以前存下的网页是不是这类错误页。

## 1.7.3（2026-12-27）

`word_edit` 能改文本框里的字了。工具还是 88 件，参数和结果没有增减。

- 文本框里的段照读到的段号写，和表格格子一样只改字和粗斜下划线；文件里给旧版 Word 留的副本跟着一起改，两份本来就不一样的那一段不改（`not_editable`）。脚注、页眉页脚里的文本框也行。
- 锚着文本框、自己又有字的段也能改字了（不加段、不删段、不改成标题）。
- `track: true` 照样留痕；文本框里的修订 `word_revise` 接受、拒绝不了，要用户在 Word 里点，结果里会提醒。
- `word_read` 里这些段不再标「字不能用 word_edit 改」。**升级要改什么**：`fixed` 不再有「文本框」这个值，只放着文本框、自己没有字的段是「只有文本框」；`word_edit` 的说明变了，快照重写一次。

## 1.7.2（2026-12-26）

- 把已知问题做完，工具还是 88 件，参数和结果只加不减：Word 正文以外也能改、浮动图、挪段落（`word_edit` 的 `moves`，预览条目多 `op: "move"`）、Strict 的 .docx 能改、公式编号写成域；Excel、PPT 的新式图表和改已有的透视表；.pptm、Strict 的 .pptx 能改；图片和 PDF 识别条码、表格。
- PPT 指纹前缀 `ppt1:` → `ppt2:`：存着的旧指纹从留底的原稿重算，判断「内容一样」只用 `readback::same_content`。
- `grand_totals` 的 `right`、`bottom` 原来写反了，1.7.1 建的、只要一边总计的透视表重设一次。
- `word_pages` 的 `effects.network` 是 true（Word 存 PDF 走微软的在线服务）。
- 长结果顶层的 `next` 原样并进参数接着读，里面的 `stamp` 对不上报 `stale_cursor`；空字符串也要并进去。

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
