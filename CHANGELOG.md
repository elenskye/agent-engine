# CHANGELOG

每个发出去的版本：一段话说是什么；加、改、删了哪些工具和参数（细则以 `engines/*/tools/*.json` 为准）；Rust 公开接口的变化；已有行为的变化；App 升级要改什么。

## 1.6.0（2026-12-20）

新引擎 engine-ppt（九件工具，67 → 76）；借本机 Office 更稳；账本加预占；`word_readback` 认的格式多了、指纹换成 `wfp3:`。

### 演示文稿（engine-ppt，新引擎）

- 新增 `ppt_read`、`ppt_find`，读取 OOXML 演示文稿的页面、元素、表格、图表缓存、图片、备注和批注，支持分页续取和统一全文查找。位置、字号、字体、颜色、填充、背景按 PowerPoint 的规则逐层求值。
- 新增 `ppt_template_info`（模板的版式、占位符、主题色、字体、每个版式什么时候用）、`ppt_create`（照模板新建整份：占位符里的字、表格、图片、形状、连接线、备注；写完独立核对、读回来比、体检）。不写模板用自带的默认模板（十二个版式，深蓝）。图片收 PNG、JPEG、GIF，不收 SVG。
- 新增改已有 .pptx 的三件，一批一起过、有一处做不了就整批不改，没点到的部件逐字节不变：
  - `ppt_edit`：换一个元素、一段、一格的字，全稿换一个说法（连备注），换备注；加、复制、挪、删、隐藏页，换版式（谁接上谁和 PowerPoint 一样）。批注选中的位置跟着字改。
  - `ppt_object`：加、改、换、删表格、图片、形状、文本框、连接线，换整张表的数据；连接线跟着挪，删掉的元素连动画一起清。
  - `ppt_chart`：加、改样子、换数据、整张换原生图表（柱、条、折线、面积、饼、散点、组合加次轴），图表、缓存、内嵌工作簿同一份数据；外链数据的和新式图表只读。
- 新增 `ppt_pages`：借本机 PowerPoint 出页图（隐藏的页也出）、每张十二页的缩略总览，或只做体检（不用装 PowerPoint）；同一份文件第二次看用上次导出的。
- `ppt_read`、`ppt_find`、`ppt_pages` 收 .ppt 和 .key（含包目录），借 PowerPoint、Keynote 转了再读，只读；加了打开密码的直接报 `locked`，不弹框。
- 新增 `ppt_readback`：对照原样副本读回站主改过的页、文字、批注、备注、对象、位置尺寸、格式、母版，PowerPoint 原样另存不算改动。改了母版、主题的归到那里说；全稿适用的地方都改成同一样的列成「全稿统一候选」，只改一部分的列成「重复的调整」；对不准的、没覆盖到的、没读全的各自标出来。按节续取，一条不裁。
- `ppt_read` 的图表多写图例、坐标轴标题和数字格式，缓存和内嵌工作簿对不上时提醒。
- `ppt_find` 找得到图表的坐标轴标题、SmartArt 里跨段的整句、没有页的空节的名字。`ppt_read` 的图片太大、缩不了时不带附件，写明是哪一页哪个元素、为什么。
- 体检照页和版式的「隐藏背景图形」决定母版、版式的图形算不算字底；圆角矩形、三角、箭头、六边形这类形状按实际的调整值估能写字的区域；字体行高取本机字体的度量。
- 改已有文稿时，稿子里原来就有的结构问题不再挡住无关的修改，成功的结果里提醒一句。
- Rust 接口 `Document::open`、`Document::read`、`Document::find`，公开求值后的语义模型（`model`）；`template::{builtin, info}`、`edit::{create, edit, change, chart}`、`check::check`；独立的结构核对 `verify::package`；`office::{open, prepared, Borrow}`；`readback::{run, fingerprint, same_content}`（指纹前缀 `ppt1:`，「内容一样」只问 `same_content`）；命令行工具 67 → 76。Pomelo 默认只开 `ppt_read`、`ppt_find`。

### Excel（engine-excel）

- 新 Rust 接口 `chart::part`：不经过 .xlsx，直接建、改、读一个图表部件和它的内嵌工作簿（给演示文稿用）；`verify::{chart_part, chart_data}` 核对引用、缓存、工作簿是不是同一份数。
- `excel_chart`（已有行为变化）：负数轴号的普通二维图表现在支持完整编辑；换图型时系列颜色和数据标签跟着走，饼图按块用主题色；新写的轴号不再超过 Excel 认得的范围（以前超了 Excel 打开会要求修复）。
- 图表（`excel_chart`、`ppt_chart`）更稳：扩展里别家的内容、图表内部重新绑定的前缀都认得清；分类「01」和「1」不再当成一个；引用超过 100000 个点的当读不了，不展开。
- 表格对象的列编号用完时，`excel_edit`、`excel_table` 说清并拒绝（以前会溢出）。
- `excel_chart`（已有行为变化）：主次坐标轴按轴自己的声明认（以前按绘图元素的先后，次轴那组先出现时会改错轴）；换图型时带亮度、透明度调整的纯色原样带过去，带不过去的填充在提醒里说；只改数据标签的数字格式不再丢掉单个点上自己写的字；重排、删分类后逐点标签跟着分类走。
- 图表的数据（`excel_chart`、`ppt_chart`）：缓存和工作簿比数时按 15 位有效数字，文字和空格子分开；日期分类掺了文字时，各点自己的日期格式留着；补建内嵌工作簿沿用原来的 1904 日期系统；分类最长 32767 字；图表 XML 预计超过 64 MiB 报 `too_large`；内嵌工作簿的部件数、解压后的大小有上限；工作簿里另一张图表（标题、隐藏的系列、标签、误差线）引用了要换掉的那一块，或它的引用范围定不了时，拒绝换数据。
- 新 Rust 接口 `verify::chart_part_with_cancel`（核对图表部件，能取消）。

### core

- `office` 能借 PowerPoint、Keynote（`App::{PowerPoint, Keynote}`、`Slot::{reserve_empty, put_dir}`）：引擎自己开起来的用完就退，用户原来开着的不动；Word、Excel 照旧从不退出。存、关一律直接按副本的名字；取消时副本还没露面的，等它露面再关（Word、Excel 也是）。
- 新 `office::without_remote(rels) -> Option<String>`、`office::NOWHERE`：交给 Office 的副本不去取外链的图片、远程模板。目标按解码后的值认；UTF-16 的关系部件用新的 `office::without_remote_bytes`（另有 `relationship_text`、`relationship_bytes`）按原编码读写。
- `office` 关副本：一份文稿一份确认（另存前后的名字算一份）；关不成的不删副本、留着名字，下次拿槽位时先按路径认出还开着的引擎副本关掉（`engine-` 开头、在槽位目录里的才碰）；宏设置先记下原值再改。新 `office::read_within(path, max)`：读 Office 写出来的文件前先看大小。
- **账本加预占**（`spend`）：几个进程同时调同一个付费服务，不会再各自按调用前的账本一起越过 24 小时门槛。新 `Book::hold(usd, asked) -> Result<Hold, Why>`、`Book::held`、`Hold`（丢掉就划掉）、`HOLD_FOR`（15 分钟没划掉的不算）；预占记在账本旁边的 `<服务>-holds.jsonl`，账本格式不变。`Toolkit::run` 执行前先占，被别人占走余量时报 `denied`。账本在但读不了时改成要问（新 `Why::NoLedger`），以前当成没花过。

### PDF（engine-pdf）

- 新 Rust 接口 `Document::overview`：把最多十二页拼成一张带页码的总览图（Mac）。

### Word、Excel（已有行为变化）

- **`word_readback`**：正文不再只列每节 20 条、也不再截短长段。列到哪条，`data` 和续取游标就到哪条；一次正文约 2 万字，没列完的每一节都给续取位置。游标多一个可选的 `files`（两份文件的摘要），文件在两次之间变了报 `stale_cursor`；越界的 `offset` 报 `bad_args`。

- `word_pages`、`word_update`、`excel_pages`、`excel_calc` 和 `recalc`：外链的图片、远程模板不再去取（以前 Word、Excel 会自己去取，不问），页图里那张图的位置是空的；原文件不变。
- `word_pages`、`word_update`：域上带 `w:dirty` 的文件不再弹「要不要更新域」的框、不再卡住。
- **`word_readback` 认的格式多了**：字距、缩放、字符位置、字符底纹和边框；段落底纹和边框；表格样式的条件格式（首行、末行、首列、末列、镶边、四角，照 `tblLook` 的开关和格子的位置求有效值）；格子的底纹和边框（照格子、表格样式、行例外、表级的先后）。以前改了这些指纹不变、读回当成没改。内容指纹的前缀从 `wfp2:` 换成 `wfp3:`，同一份文件的指纹值变了。
- **`word_readback` 少了几种「Word 原样另存却被当成改过」**（拿 12 份真实论文和模板在真 Word 里另存验的）：没写 `tblLook` 的表格照 Word 的默认算（首行、首列、镶边行开）；落在同一处的几条批注换了先后；没写时间的批注被补成 1900-01-01；批注范围的起点被挪到段落之间；没写页眉页脚的节被补上一个空段；嵌入对象（公式编辑器这些）的 OLE 文件被重写、预览图没变。
- `ppt_pages`、`word_pages`、`excel_pages`：Office 导出的 PDF、缓存里的导出结果读之前先看大小，超过上限报错、不读进内存。`ppt_pages` 认「这一页的图其实是别的页」的规则收紧（别的页全对上、这一页没对上才算）。

### App 升级要改什么

1. 钉 `tag = "v1.6.0"`、重装 `engine`（`./scripts/install.sh`），更新工具快照（多九件 `ppt_*`）。Pomelo 默认只开 `ppt_read`、`ppt_find`；Pith 和外部 Agent 九件都开。
2. **存过 `word_readback` 指纹的调用方（Pith）**：存着的指纹前缀不是 `wfp3:` 的，不能和新算的指纹直接比；从留底的原样副本重算一遍基准再比（`readback::fingerprint`、`data.fingerprints` 都是新前缀）。存着的读回结果（清单条目）里会多出上面那些新属性的条目。
3. **自己调 `Toolkit::prepare` 再调 `run` 的调用方**：`run` 现在可能因为别的进程刚占走余量报 `denied`；照「要问」那条路重新 `prepare`（这回会要确认）、问过站主再 `run`。用 `Toolkit::call` 的不用改。经命令行 `engine call` 调的：这时交回 `denied`，再调一次就交回报价和原因（退出码 3），问过站主加 `--yes`。
4. **自己包了一层读回工具、Schema 里写死 `after` 有哪些字段的调用方（Pith 的 `pith_report_readback`）**：`word_readback` 的续取位置多了可选的 `files`，Schema 里加上这一项（整数），原样传回。
5. PPT 的指纹前缀是 `ppt1:`，「两份内容一样不一样」只问 `readback::same_content`（或 `ppt_readback` 的 `same_content`），不要自己比指纹以外的东西。
6. 没有改名、删掉的工具和 Rust 接口。

## 1.5.2（2026-12-18）

工具清单新增可选 `summary`，67 件各有一句目录说明；新增 `tool::index`、`engine tools --index`、`tool::estimate` 和 `tool::definition_estimate`，供按需加载和预算估算。导出给模型时用 `overrides::slim_params` 机械压缩 Schema，清单及参数校验照旧。CLI 自检单件定义预算、豁免名单、目录预算和全量压缩前后的体积。

### App 升级要改什么

1. 钉 `tag = "v1.5.2"`、重装 `engine`。
2. 自行导出 Schema 的 Pith `for_model`、MCP 调用 `overrides::slim_params`；使用 `to_openai`、`to_anthropic` 的自动变短。更新工具快照。

## 1.5.1（2026-12-17）

修一处：读回、对比的结果文字里，长段落的改动只给开头几十个字，改在段尾时看不出改了什么。

### Word（engine-word）

- **`word_readback`、`word_compare`（已有行为变化，只动结果文字）**：改动的一行「改前」→「改后」，两边都不超过上限（读回 65 字、对比 50 字）时照旧原样；长的只留不一样的那一截，前后各带十来个没改的字，截掉的地方写「…」。`data` 里的 `before`、`after` 照旧是全文，没变。

### App 升级要改什么

1. 钉 `tag = "v1.5.1"`、重装 `engine`。接口、清单、参数都没变，调用的代码不用改。

## 1.5.0（2026-12-16）

网页引擎升级为多源搜索与多级取页后备，新增 OpenAlex 学术论文工具组与公开 Rust 客户端；`core` 支持多档位报价、多服务用量（`extra_usage`）及严格参数校验；Word 修复实测问题并明晰 Strict Open XML 边界。工具 62 → 67（网页 7 → 11）。设计在 `engines/web/docs/design.md` §7、§15、§16 和 `core/docs/design.md` §1、§14，接线说明见各引擎 `docs/toolkit.md`。

### 网页（engine-web）

- **搜索拆分与新工具**：
  - 原 Tavily 搜索改名 `web_tavily`（参数、计点、结果不变；`result_schema` 补可选 `request_id`）。
  - 新 `web_search`：按语言自动选路（至少两个汉字且无日文假名依次选 DeepSeek → 千帆 → Parallel；三家密钥均缺失时返回含三家候选名的 `auth`；其他走 Parallel），支持 `source` 指定、`objective`、`depth`（Parallel `fast` / `basic` / `advanced`）、`recency`、`domains`、`exclude_domains`；DeepSeek 失败（参数错、取消除外）或无结果时自动回落千帆（换家前按千帆账本与调用方覆盖后的确认方式重判）；HTTP 200 解析失败时 Parallel、千帆仍记已产生用量并带回 `ToolError.usage`。
- **取页后备扩展**：`web_fetch` 的 `via` 新增 `parallel`、`deepseek`；`via: auto` 本机未成时，有 Tavily 密钥沿用 Tavily，无 Tavily 密钥依次试 Parallel Extract（$0.001/网址，单页跳转同样匹配）→ DeepSeek Fetch（$0.00075/次，404 算无正文不计费）→ App 后备；换家前按该家账本与调用方覆盖后的确认方式重判；交付费服务和 App 后备前独立去 `#片段` 并重查内网；`extra_usage` 过滤零花费项；新增错误种类 `fetch_denied`。
- **OpenAlex 四个工具**：`web_paper`（按 DOI / W 编号 / PMID 单查或最多 50 篇分组批量查，单查与组内仅 1 个唯一标识符均走免费单查，2 个及以上同类型合并批量每组 $0.0001）、`web_papers`（关键词搜索，$0.001/页）、`web_citations`（查 `references` / `cited_by`，$0.0001/页）、`web_paper_pdf`（先免费查 `has_content.pdf`，有再下最多 50 MB PDF 附件，$0.01/篇，文本附防提示注入声明）；准备阶段先校验 `id`、`query` 和年份区间；新增错误种类 `not_found`、`no_pdf`；按回复头 `X-RateLimit-Cost-USD` 记入 `openalex-ledger.jsonl`（收费请求缺头按报价估算，免费单查缺头不标 `estimated`），`prices.openalex.usd` 固定为 1；返回的 DOI 和 OA 网址自动登记进 `SeenUrls`。
- **多账本与私网收紧**：Parallel、DeepSeek、千帆、Tavily、OpenAlex 五家独立记账（`Web::book_for`）。`is_public` 补拦 `::/96`（按低 32 位 IPv4 查）、`64:ff9b::/96`、`fec0::/10`、`198.18.0.0/15`、`240.0.0.0/4`。
- **Rust 公开接口**：新增 `engine_web::openalex` 模块（`Client`、`Work`（含仅 Rust 可见的 `referenced_works`）、`Author`、`Search`、`Sort`、`Direction`、`Page`、`Spent`、`Failure`、`Call`、`BASE`）；`tools::Web` 新增 `parallel_base`、`deepseek_base`、`qianfan_base` 与 `book_for`；`Transport` 新增默认方法 `send_with_head`；`Error` 新增 `SearchFiltersTooLong`、`OpenAlexDailyBudget`；`Fake::with_search_examples`（feature `fake`）。

### 共用与命令行（engine-core、engine-cli）

- **多档位与多服务用量**：清单顶层新增可选 `rates`（`tool::Rate`）；`Handler::routed` 与 `Units` 支持按参数和密钥名选档报价；`Keys::contains` 默认实现与 `LocalHost::contains` 跳过纯空白值；`Output`、`ToolError` 与 `runtime::Done` 新增 `extra_usage: Vec<Usage>`；`engine call --json` 非空时输出 `extra_usage`，文字模式同时打印 `usage` 与 `extra_usage`，调用日志与 `engine usage` 合计所有服务花费并覆盖 `rates` 中的服务；`engine list` 列出多服务名。
- **换家确认透传**：`core::call` 新增 `effective_confirm` 与 `fallback_approval`，工具执行期间换用另一付费服务前自动叠加调用方覆盖后的 `Confirm`。
- **参数校验变严（已有行为变化）**：`params` 中所有声明了 `properties` 且未设 `"additionalProperties": true` 的对象，遇到清单外参数键即报 `bad_args` 并列出可用参数（仅作用于入参，不限制返回 `data`）；Schema 子集新增布尔关键字 `additionalProperties`。`pdf_edit` 的 `plan.fill[]` 补 `"additionalProperties": true` 且 `edit::Fill` 加 `#[serde(deny_unknown_fields)]`。
- **CLI 与默认开关**：`cli/src/defaults.rs` 调整：Pith 从「网页全关」改为仅默认关 `web_tavily`、`web_crawl`、`web_map`（开放新 `web_search`、OpenAlex 四个工具和 `web_fetch`）；Pomelo 新增默认关 `web_search`、`web_paper`、`web_papers`、`web_citations`、`web_paper_pdf`（继续用 `web_tavily`）；外部 Agent 照「花钱的全关，保留 `web_fetch`」（代调方按本次调用的工具决定是否传入付费密钥，见 `core/docs/design.md` §14.2）。CLI 装 `context.keys` 时自动跳过纯空白密钥。
- **Rust 公开接口**：`ToolSpec` 多 `rates`；`Output`、`ToolError`、`runtime::Done` 多 `extra_usage`；`ToolError` 实现 `Default`、新增 `with_defaults`；新增 `Handler::routed`、`Route`、`Units`、`Keys::contains`、`effective_confirm`、`fallback_approval`；`runtime::KNOWN_FIELDS` 补 `rates`。

### Word（engine-word）

- **Strict Open XML**：`Document::open` 支持读取 Strict Open XML（内存映射命名空间与关系类型），所有只读工具（`word_read`、`word_find`、`word_outline`、`word_readback` 等）直接可用，清理 `word_readback` 不可达的 `strict_ooxml` 错误；写回仅支持不含样式/设置等附属部件的最简形态（转常规写法交回），Word 另存出的常见 Strict `.docx` 写回报 `unsupported` 并提示在 Word 里另存为普通 `.docx` 再改；`xml::El` 写回时转义属性值中的双引号。
- **`word_compare`**：新增段带分节符时保留分节符、在警告和条目中标明拒绝后保留的空段并纳入核对；修正 `compare::check` 失败时的差异定位切片。
- **修订与批注**：`word_read` 与 `word_readback` 的修订清单对插入/删除附前后各 8 字上下文（`Revision.context`），空白显示为 `␣ ⇥ ↵ ⍽ □`；`word_read` 批注按「批注 N」数字升序；`word_comment` 工具层改为整批原子生效（Rust `comments::apply` 仍逐条），任一项失败时非 `check_only` 统一返回 `Err(ToolError)`（`kind`、`retry` 取首条真失败项，消息先列全部真失败项再写「另有 N 项本可执行，随整批取消」），`check_only` 预览仍返回 `Ok` 并将真失败项排在 `data.rejected` 最前；允许批注落在插入修订上或跨过修订、拒绝落在删除修订或格式修订 run 中间；`word_edit` 修订模式不再被原文空格拆成两条插入（含连续借用多处原空格的链式合并）、相邻不同格式插入合并进同一 `w:ins`；`word_readback` 两份内容一致时文案改为「两份内容一样，没有要读回的改动」。

### App 升级要改什么

1. 重装 `engine`（`engine version` 为 1.5.0），将钉 `agent-engine` 的位置改为 `tag = "v1.5.0"` 并 `cargo update`；无新增大文件，PDFium 未换。
2. 更新工具快照（工具数 `62 → 67`，网页多了 4 个 OpenAlex 工具、原 `web_search` 改名 `web_tavily` 并有新 `web_search`、`web_fetch` 增 `via` 枚举、`word_readback` 移除 `strict_ooxml`、`pdf_edit` 的 `plan.fill` 放行 `value`）。
3. **旧 `web_search` 迁移与开关提醒**：仍用 Tavily 搜索的调用方（如 Pomelo）改调 `web_tavily`；站主此前在开关文件里开过旧 `web_search` 的，升级后对应新 `web_search`，如需 Tavily 需在设置页另开 `web_tavily`。代外部 Agent 调用时（如 Pith MCP）按本次调用的工具决定是否传入付费密钥，避免借默认开启的 `web_fetch` 触发付费取页。
4. **参数校验变严与 `word_comment` 部分失败行为**：检查构造工具参数的代码路径，去掉不在清单 `properties` 里的键（否则报 `bad_args`）；`word_comment` 非 `check_only` 部分失败现在直接返回 `Err(ToolError)`（不再交回 `Ok` 读 `data.rejected`），依赖旧返回形态的测试（如 Pomelo `drafts::tests::a_word_comment_is_signed_and_a_rejected_one_never_reaches_the_card`）需同步改断言。
5. **新密钥与单价**：接新搜索/取页/OpenAlex 的 App 在 `context.keys` 中传入 `parallel`、`deepseek`、`qianfan`、`openalex`；勿将 `prices.openalex.usd` 设为非 1。
6. **Rust 编译适配与多服务花费**：构造 `Output`、`ToolError`、`tools::Web`、`readback::Revision`、`revisions::Revision` 字面量的代码补新字段或 `..Default::default()`（`runtime::Done` 新增 `pub extra_usage: Vec<Usage>`，按字段解构的同步补上）；穷举匹配 `engine_web::Error` 的补新变体；展示或记账工具花费的代码（如 Pomelo `enginekit.rs`）按需将 `usage` 与 `extra_usage` 合计。

## 1.4.0（2026-12-15）

新工具 `word_readback`：读回站主在 Word 里改过的报告，和排版时留下的原样副本比，列出改了什么。只读、不花钱、不联网。工具 61 → 62；别的工具的参数、结果和写出的文件不变。设计在 `engines/word/docs/design.md` §12.17，为什么这样选在 `engines/word/docs/decisions.md`「读回」。

- **`word_readback`**（参数 `file` 站主改过的那份、`original` 原样副本、`limit`、`after`）：先按接受全部修订后的样子比，修订另列一节。结果分节：文字的改、加、删（`text`）；格式的前后值（`format`，改了字的段也比）；同一种样式上同样的改动汇成「全文统一」候选（`uniform`）；样式定义（`styles`）；页面设置（`page`）；批注（`comments`，带锚点、挪没挪）；修订（`revisions`）。每节超过 `limit` 的给续取位置 `next`，原样传回 `after` 接着取；`counts` 始终是全量。`revision_view` 写明站主稿是按哪种修订状态比的。和 `word_compare` 的分工：任意两份对比、要写成修订的用 `word_compare`。
- **内容指纹**：`data.fingerprint`（`wfp2:` 开头；`wfp1:` 只在开发期间用过，没发过）。Word 打开再原样保存不改指纹：另存会改的写法（悬挂缩进、主题色、编号实例、字体别名等）都按同一个值算，加粗这类开关属性的叠法照 Word 实测；借本机 Word 另存 9 份、真实副本 44 份核过。进指纹的是离散的量：文字、有效格式、断行类型、链接范围、表格列数和合并格、列表起始值和「重新编号」、按节的页眉页脚、批注锚点。**图片显示尺寸、裁切、表格列宽不进指纹**（Word 另存会抖动：实测图片最多 0.65 磅、列宽 1 twip），只在清单里带容差比：图片宽高差超过 1 磅且超过 2%、裁切差超过 2%、列宽差超过 0.05 厘米才报，列数变了一定报。
- **`same_content`**：指纹相同，并且图片尺寸、裁切、列宽都在容差内。只拖了图片大小或列宽的稿子：指纹不变、清单列出、`same_content` 为 false。
- **新错误种类**：`strict_ooxml`（Strict 格式的 .docx 先在 Word 里另存成普通 .docx）；文件坏了的报错写明是哪一份。
- **开关默认值**：Pomelo 默认关 `word_readback`（`cli/src/defaults.rs`），别的调用方照 Word 那一组。
- **Rust**（engine-word）：新模块 `readback`：`run`、`run_after`（续取）、`fingerprint(doc, &cancel)`（给 App 在排版前后算指纹；拖图片大小、列宽不改指纹，要知道这些得调读回）、`Options`、`Cursor`、`Section`、`Readback` 等。`compare` 拆出段落对齐给读回共用（新增带取消的 `pair_by_checked`，`word_compare` 行为不变）；`revise` 记接受前后段的对应；`spec::FONT_ALIASES` 补到 24 对中文字体别名。feature `samples` 多了现做样本 `samples::readback`。
- **做不到的**：只认清单里的那些属性，改了别的（字距、底纹、表格边框、表格条件格式）指纹不变、读回当成没改；「重新编号」只认编号实例上的覆盖；指纹变了、清单又列不出时（只改了超链接地址、域代码）摘要请 Agent 问站主。

### App 升级要改什么

1. 重装 `engine`（`engine --version` 是 1.4.0），所有钉 agent-engine 的地方改 `tag = "v1.4.0"`，`cargo update -p <包>`。没有新的大文件，PDFium 没换。不用改代码，`MIN_VERSION` 不用抬。
2. 存了工具快照的重写（多了一个工具）。
3. 要接 `word_readback` 的 App：`file`、`original` 都是要读的文件，两个都交进 context 的 `read`（或 `names`）；排版时留一份原样副本，要「没改就不读回」可以先比 `readback::fingerprint`。

## 1.3.0（2026-12-14）

工具开关和调用日志：站主在 Pith 设置里按调用方（Pith、Pomelo、Claude、ChatGPT、Gemini、AGY、Muse、其他）开关每个工具，开关存在引擎、所有调用方照同一份；每次调用记一行日志，能看各家用了多少。花钱的门槛改成单次 $3、24 小时 $20。各工具的参数、结果和写出的文件不变。设计在 `core/docs/design.md` §14，为什么这样选在 `docs/decisions.md`「工具开关」。

- **调用方和开关**：context 新项 `caller`（`pith`、`pomelo`、`claude`、`chatgpt`、`gemini`、`agy`、`muse`、`other`）。没写时按 `app` 认（`Pith`、`Pomelo` 开头），都没有算「其他」。开关文件 `<底>/engine/callers.json` 只存和默认值不一样的格子；默认值是两家原来写死的规矩（`cli/src/defaults.rs`）。关掉的工具在 `engine list`、`tools`、`describe` 里看不到，`call` 报新的通用错误种类 `disabled`（退出码 1）。App 的覆盖只能再关，打不开开关关掉的。
- **新命令**：`engine callers`（看）、`engine callers set <调用方> <工具或引擎> on|off`、`engine callers reset [调用方]`、`engine usage`（各工具、各调用方最近的次数、出错和花费，各付费服务 24 小时已花的）。`engine skills` 拿掉了（给 Agent 的说明在 `skills/`）。
- **调用日志**：`engine call` 每次在 `<底>/engine/calls/<UTC 日期>.jsonl` 记一行（谁、哪个工具、成没成、用时、花费；不记参数和结果），留 32 天。报价不算出错。
- **底**：账本、开关、日志共用一个底（`ledger`：不写是共用的，`"off"` 时开关用默认值、不记日志，写路径就都放那里）。
- **花钱的门槛**：单次超过 $3（原来 $0.5）、这个服务 24 小时合计超过 $20（原来 $5）才问，所有调用方一套；调用方仍然只能改严。
- **Rust**（engine-core）：新模块 `callers`（`Caller`、`CallerReport`、`ToolSwitches`、`UsageReport` 等）；`runtime::Engine` 多 `callers`、`set_caller`、`reset_callers`、`usage`；`command::Context`、`runtime::Context` 多 `caller`；`spend::Ledger::base`；`spend::ASK_ABOVE_USD`、`DAY_LIMIT_USD` 换了值；没人用的 `command::help` 删了。

### App 升级要改什么

1. **`engine` 和 App 一起换**：读清单、调用都交 `caller`（或 `app` 以 Pith、Pomelo 开头），`MIN_VERSION` 抬到 1.3.0。旧 App 配新 `engine` 会被算成「其他」，花钱的工具从清单里消失；新 App 配旧 `engine` 报 context 不合规。
2. 重装 `engine`（`engine --version` 是 1.3.0），所有钉 agent-engine 的地方改 `tag = "v1.3.0"`，`cargo update -p <包>`。没有新的大文件，PDFium 没换。
3. App 里写死的「给不给」拿掉，交给开关；只留 App 自己那一层（在哪给、怎么确认、算不算得了钱）。设置页用 `Engine::callers`、`set_caller`、`reset_callers`、`usage`，不自己读写开关文件。
4. 提示里写了门槛数字的改成 $3 / $20；自己另有一套门槛的 App 自己定跟不跟。
5. 用了 `engine skills` 的改读仓库里的 `skills/`。

## 1.2.1（2026-12-10）

1.2.0 的收尾：修留下的已知问题，补两个给 App 的接口，整理代码和文档。工具还是 61 个，参数、结果和写出的文件不变（下面点名的除外）。

- **清单新项 `revises`**（顶层，可选）：交回的新文件是哪个参数那份文件改过的版本。写了 `"revises": "file"` 的：`excel_chart`、`excel_edit`、`excel_format`、`excel_image`、`excel_sheet`、`excel_table`，`pdf_edit`、`pdf_redact`、`pdf_searchable`，`txt_edit`，`word_clean`、`word_comment`、`word_edit`、`word_format`、`word_image`、`word_math_edit`、`word_note`、`word_ref`、`word_revise`、`word_style`、`word_table`、`word_update`。新建、拼接、拆分、对比、照模板填的不写。
- **context 新项 `names`**（名字 → 真路径）：参数里的文件（`file`、图片的 `path`、模板）写成名字时读映射到的那份，不用另进 `read`，结果里也只有名字。名字要带真实的扩展名。
- **Word**：同一批 `ops` 里前面 `add_caption` 加的题注，后面的 `add_cross_ref` 用「表 2」这样的说法就能引用（原来要分两次调；`add_caption` 要写在前面，按段号引用不了）。列修订时，带文本框的行、格的字不再把文本框算两遍。
- **Excel**：没有备注部件、只有 `legacyDrawing` 指着的 VML 读不懂的表，`excel_outline` 标「读不懂的备注」（原来不标，改的时候才拒绝）。
- **PDF**：`fake` 用的 `zip` 升到 9，整个仓库只剩一份 `zip`。本机识别偶尔少认几行查实不在引擎里（macOS 给每个程序现编的识别模型不全一样），测试不再钉某一行；处理办法见 `engines/pdf/docs/toolkit.md`。
- **Rust**：`engine_core::tool::ToolSpec` 多 `revises`，`command::Context`、`runtime::Context` 多 `names`（结构字面量补字段或 `..Default::default()`）。engine-word 的 `verify_*`、`tool_*` 模块搬进 `verify/`、`tools/`，公开的旧路径 `verify_extras`、`verify_structure` 留着。engine-txt 隐藏的 `testing::READ_CHARS_MAX` 删了。
- **文档**：每个引擎的 `docs/decisions/` 并成一份 `docs/decisions.md`，`design.md`、`toolkit.md` 只留现状；网页的已知限制并进 `engines/web/docs/design.md` §14。

### App 升级要改什么

1. 重装 `engine`（`engine --version` 是 1.2.1），所有钉 agent-engine 的地方改 `tag = "v1.2.1"`，`cargo update -p <包>`。没有新的大文件，PDFium 没换。
2. 存了工具快照的重写（清单多了 `revises`，`word_ref` 的长说明改了一句）。钉旧 tag 的 App 读 1.2.1 的 `engine tools` 不受影响：不认识的顶层项自动忽略。
3. 可选：按 `revises` 认「改的是哪份文件」，不再按工具名记；文件按 `names` 交，不再自己换路径。用 `names` 要 1.2.1 的 `engine`（旧的见到这一项报 context 不合规），`MIN_VERSION` 跟着抬。

## 1.2.0（2026-12-10）

Excel、Word 完全体：借本机 Excel 重算、出页图，补齐表上的对象、表格对象、透视表、组合图和图片；Word 写公式、批注和修订、对比和清稿、改表格和图片、照模板填、脚注题注书签交叉引用，引擎自己重算域，借本机 Word 更新目录页码、出页图。工具 44 → 61（excel 8 → 12、word 9 → 21、txt 4 → 5）。

### 共用

- 清单分短说明 `description` 和长说明 `details`（参数也有）：`engine tools` 默认交短版，`--full`、`engine describe` 交长版，交出去的都不含 `details`。`engine list` 每行标「只看」「改」。
- 参数不在枚举里时报错列出允许的值（原来「不是允许的枚举值」）；通用 `bad_args` 的建议改成「原样再调没用：照工具说明改好参数再调用。」；出错建议取被调工具自己清单里的。
- Rust（engine-core）：新模块 `process`、`office`（借本机 Office 的槽位，只在 Mac）、find 正则（feature `regex`）；`Toolkit::manifest()` 带 `details`，给模型用 `manifest_for(Detail::Brief | Detail::Full)`；`runtime::Engine::manifest_full`；`Manifest::parse` 跳过不认识的顶层项；`xml::escape_text` / `escape_attr` 去掉 XML 写不进的控制字符。删 `cli` 模块（`LocalHost` 挪到 `call::LocalHost`）。`rust-version` 1.89。

### Excel

- 新工具：`excel_calc`（借 Excel 重算，列算好的值和出错的格）、`excel_pages`（借 Excel 出打印页图）、`excel_table`（表格对象、透视表的建、改、删）、`excel_image`（工作表上插、换、删图片）。
- 新参数：`excel_read`、`excel_find`、`excel_edit`、`excel_create`、`excel_table` 的 `recalc`（借不到 Excel 照常交存的值）；`excel_edit` 的 `replace`、`fill`、`sort`、`notes`、`links`；`excel_format` 的 `merge`、`unmerge`、`conditional`、`validation`、`filter`，`rows`、`cols` 收 `3-5`、`B-D`；`excel_sheet` 的 `names`；`excel_chart` 面积图、散点图、组合图（`series[].type`、`secondary`）和 `legend`、`axes`、`data_labels`、`series[].color`；五个改的工具的顶层 `sheet`、`excel_find` 的 `sheet`、`excel_outline` 的 `sheet`。
- 新错误种类：`cannot_recalc_format`、`cannot_print_format`、`bad_pages`、`render_failed`、`no_excel`、`excel_busy`、`excel_stuck`、`excel_failed`。
- 改文件的七个工具交 `items`（每处改动一条，`op` + `index` 对回请求，跟着改的标 `follow`），确认卡片用它。
- 行为变了：
  - `excel_chart` 只建、改、删，只给 `file` 报 `bad_args`；列出图表并进 `excel_outline`。
  - `excel_outline` 多列条件格式、数据验证、备注、超链接、筛选、定义的名称、图片（`data.images`）、透视表字段；`tables[].area`、`pivots[].area` 从四个数的对象改成 `"A1:D5"`；透视表 `source` 里没有的项不给（原来 `null`）；`kinds` 每种只写一次。
  - 能增删行列的更多：有备注、表格对象（能加删列、改表头即改列名）、透视表（不压到它）、透视数据源的表；同一批能既增删行又增删列；三维引用只挡跨度里的表。还挡的看 `fixed`：备注不再算，`comments` 只指新式批注，新加「表单控件」「读不懂的备注」，「数据透视表」只剩连着切片器、日程表、数据透视图的。
  - 在数据末尾加行列时图表数据、条件格式、数据验证、名称扩进去（1.1.1 只提醒）。
  - 预览的字变了：缺前或后的不写箭头、删列写「删 E 列」、公式扩进新行从 `warnings` 挪到 `preview`、照参数先后排；`excel_chart`、`excel_image` 有拒绝时不再清空能做的。
  - 复制工作表带图表、图片、备注、表格对象；`.xlsm` 能删表、复制表（提醒宏不跟着）；元素带 `x:` 前缀的表能改；新写的引用里汉字表名不加引号；条件格式按值比的日期写成序号。
  - 核对查得更多，以前侥幸过了的写坏文件现在报 `verify_failed`。
- Rust：`Toolkit<Limits>` → `Toolkit<Settings>`（`Settings { limits, office }`、`toolkit_for`；`Office::Excel`，feature `samples` 下 `Office::Fake`）；删 `chart::list_text`；新模块 `calc`、`office`、`pages`、`table`、`image`；`Error` 多 `Excel`、`NoFormulas`、`NoPages`、`Macros`、`BadPages`、`RenderFailed`；`Fixed` 多 `FormControl`、`OddNotes`（没标 `#[non_exhaustive]`）；`edit::Edit`、`format::FormatRequest`、`sheets::SheetEdit`、`chart::AddChart` / `EditChart`、`Outline`、`SheetOutline`、`SeriesInfo`、`ChartInfo`、`TableInfo`、`PivotInfo`、`PivotSource`、`EditResult` 多字段，没写 `..Default::default()` 的字面量编不过；请求类型加 `Serialize`、`PartialEq`，新 `CreateRequest`。在 Mac 上依赖 engine-pdf（不开 PDFium）。

### Word

- 新工具：`word_math_edit`（LaTeX 写成公式）、`word_comment`（批注）、`word_revise`（接受、拒绝修订）、`word_compare`（两份对比写成修订）、`word_clean`（交稿前清稿）、`word_table`（改表格、插三线表）、`word_image`（换、插、删图片）、`word_fill`（照模板填）、`word_note`（脚注尾注）、`word_ref`（题注、书签、交叉引用、超链接）、`word_pages`（借 Word 出页图，没装用快速查看出第一页）、`word_update`（借 Word 更新目录、页码和域）。
- 所有写工具：新参数 `check_only`；结果多 `data.items`（逐段对照，每条带 `op`、`index`、`follow`，分不开的带 `shared`；字没变的改动也出一条，`before` 等于 `after`）；`ops` 每项多写、写错的字段报 `bad_args`（原来静默不生效）。
- `word_edit`：`track: true` + `author` 写成修订；有字又有行内公式的段能改（公式在字里写成 `$LaTeX$`）。
- 读：`word_read` 的 `parts` 多 `revisions`（默认读），批注带回复、已解决；`word_outline` 多修订条数、图片、题注、书签、交叉引用、超链接；`word_find` 标出命中的插入修订。读回的 LaTeX 改成规范写法（如 `\sin{x}`，带编号的独立公式读成 `\tag{…}`），也认更多符号。
- `word_create`：Markdown 的 `$…$`、`$$…$$` 写成公式（`\tag` 当编号），中性文档多 `math` 块和行内；结果多 `formulas`、`warnings`。
- 写工具写完全文重算 `SEQ`、`REF`、`NOTEREF`、题注里的 `STYLEREF`（会改到别处的编号，手改过的结果改回，列在 `data.fields`）；页码、目录提醒用 `word_update`；删掉仍被引用的书签时提醒。
- `word_format`：编号公式多认三种；几个目录都更新，条目写上标题的自动编号（原来 Word 更新后才有），简单域目录换成复杂域，`\f`、`\b` 目录不再照 `\o` 排；规范多可选 `structure.four_line_rule_pt`、`footnote_separator.continuation`（写了 `footnote_separator` 的接续分隔线也跟着改）、`abstract_zh_chars_method`。`word_check` 的 `abstract_zh_chars` 可写 `method`。
- 新错误种类：`bad_latex`、`no_revisions`、`bad_image`、`app_missing`、`automation_denied`、`word_busy`、`word_stuck`、`word_failed`。建议不再指向不存在的 `ppt_read`。
- Rust：模块 `equations` → `equation_numbers`（删 `number_of`）、`table_notes` → `table_note_style`；新模块 `math::edit`、`math::compile`、`comments`、`revisions`、`revise`、`compare`、`clean`、`preview`、`table_edit`、`images`、`caption`、`fill`、`notes`、`refs`、`fields`、`pages`、`update`；`Error` 多 `BadLatex`、`BadArgs`、`NoRevisions`、`BadImage`、`Word(office::Error)`；`neutral::Block::Math`、`Inline::Math`、`from_markdown_noted`；`read::Parts`、`Reading`、`Counts`、`Para`、`Locked`、`edit::Edited`、`create::Created`、`StructReport`、`toc::TocReport`、`TableApplied`、`ImageApplied`、`caption::Built` 多字段；`edit::apply_with`；十个写入入口各多一个 `*_cancellable`（原入口不变）；删 `comments::utc_date`。

### PDF、网页、文字

- PDF：出错建议补全（带原因和要哪些字段）。
- 网页：`engine` 命令的页面缓存、robots.txt、站点间隔跨调用有效（磁盘缓存，带 Cookie、认证头的不落盘；context 的 `web.cache: false` 关）；`web_fetch` 标只看，原件超上限报新错误 `file_too_large`。Rust：`HostPacer` 挪进 `pacer`（根上照旧导出），新 `PageCache::on_disk`、`shared`、`cache_dir`。
- 文字：新工具 `txt_edit`（改几处字，照原编码写回）；`txt_find` 新参数 `regex`。Rust 删了 `OtherFormat::engine`、`Document::note_target`、`Unit::page_span` 和根上的 `find`、`timestamp`、`Span`、`Excerpt`、`READ_CHARS*`、`ENTRY_MAX`；`OtherFormat::Slides` 不再给工具名。

### App 升级要改什么

1. **先重装 `engine`**（`engine version` 是 1.2.0）再改钉、跑检查：两家的测试断言装着的 `engine` 不比编进来的旧。Pomelo 的柚子重装后才有写表、写 Word 的工具。
2. **Rust 1.89 以上**；所有钉 agent-engine 的地方（含 dev 依赖）一起改 `tag = "v1.2.0"`，删开发时的 `[patch]`，`cargo update -p <包>`。没有新的大文件，PDFium 没换。
3. **清单**：存了工具快照、按 token 估上下文的重新量；自己拿 `Toolkit::manifest()` 给模型的（Pith `built_in_manifest`）改用 `manifest_for(Detail::…)`，别把 `details` 发给模型。新工具按 `engines/{excel,word}/docs/toolkit.md` 接（确认卡片见其中「结果」）；`MIN_VERSION` 低于 1.2.0 时写工具没有 `items`，要不要升由两家定。
4. **确认卡片**用 `items` 的 `op`、`index`、`follow`（Word 另有 `shared`），`rejected`、`changed` 里的 `op` 仍是下标；`before`、`after` 一样的条照常当一项；Word 卡片要连带列出重算改到的题注编号、交叉引用。作者名覆盖 `word_edit`、`word_comment`、`word_compare` 的 `author`，不覆盖 `word_revise` 的 `only_author`。
5. **自己拼参数、过滤字段的**：放过新的顶层 `sheet`；Word `ops` 多写字段会报 `bad_args`，照清单写。
6. **按原文认字的**：报错「不是允许的枚举值」→「不是允许的值」；hint 里的 `ppt_read` 没了；Excel 预览的写法变了（见上）；新图 `c:f` 的表名引号两种都认；`excel_outline` 的 `fixed` 文字（备注不再挡、多「表单控件」）；不再按「有数据透视表」「只能改格子」判断能否增删行列，改看 `fixed`；组合图改看 `type == "combo"`，不数 `kinds`。
7. **Rust 编不过要改的**：`Toolkit<Limits>` → `Toolkit<engine_excel::tools::Settings>`；上面列的多了字段的结构字面量补字段或 `..Default::default()`；穷举 `match` 的补 `Fixed::FormControl`、`OddNotes`，Word 的 `neutral::Block::Math`、`Inline::Math`、`Error` 新变体；`read::Parts { … }` 补 `revisions`（`Parts::ALL` 多读一节）；读 `excel_outline` 的 `area` 改按字读；`word_format` 报告按 JSON 读的新键是 `equationsWords`、`equationsLeader`、`equationsNative`、`moreTocs`、`footnoteContinuation`、`fourLineRulePt`、`converted`、`sectionBreaks`，`numberedHeadings` 改成「写了编号的条目数」。删掉、改名的公开项两家都没用到。
8. **行为变了**：Markdown 的 `$…$` 变公式，要原样写 `\$`；带行内公式的段 `text` 里出现 `$…$`（`plain` 不变）、`fixed` 不再是「公式」；读回的 LaTeX 写法变了，存着旧的去比的留意；Word 写工具会改到说好的段以外的域结果；目录条目带编号，和旧 docx-engine 的输出不再逐字节一样；`web_fetch` 的 `file_too_large` 补一句状态行说法；`word_image` 的 `src` 只读 `Ctx.files` 允许的文件，`bad_image` 时先转 PNG 再调。Pith 状态行里 `excel_chart` 只给 `file` 的那一支删掉。
9. **测试、模拟模式不碰真东西**：网页缓存设 `ENGINE_CACHE_DIR` 或交 `web.cache: false`；Excel 用 `toolkit_for(Settings { office: Office::Fake, .. })`；Word 开 feature `samples`，启动时调 `pages::use_for_tools(Box::new(pages::Fake::word(n)))` 和 `update::use_fake_word(true)`，或不给 `word_pages`、`word_update`（`excel_calc`、`excel_pages` 和这两个一调就在用户屏幕后台开 Office）。
10. 编进去调、要能取消的改调 `*_cancellable`；自己先滤控制字符再调 `xml::escape_*` 的可以不滤了（Pith 的 `pith-word`）。

## 1.1.1（2026-12-06）

审核 1.1.0 的 Excel 以后修的；工具的参数和结果结构没变。

- 新拒绝：新行、新列、新表里公式用到自己所在的格子（循环引用）。
- 新提醒（文件照交）：删行列让别处公式或内部超链接冒出 `#REF!`；末尾加行列时图表、名称、数据验证、条件格式没扩进去（1.2.0 起真的扩）。
- 拒绝的原因开头带位置（`表「数据」B2：…`），按文字认原因的留意。
- 修：删带外部超链接的行后清掉没人用的关系；部件名不分大小写，工作簿不在 `xl/` 下的也能改；过大部件先挡。
- Rust：`engine_excel::Error` 多变体 `TableScope`（错误种类不变；枚举 `#[non_exhaustive]`）。
- **App 升级**：不用改代码；重装 `engine`，钉 `v1.1.1`。

## 1.1.0（2026-12-06）

Excel 引擎能改、能建、能排版、能画图。别的引擎没变。

- 新工具（本机、不花钱、不确认；只交回新文件的字节，独立核对过才交）：`excel_edit`（改格子、增删行列；一处被拒整批不交）、`excel_create`（新建 .xlsx）、`excel_sheet`（工作表增删、改名、挪、隐藏、复制，表名引用跟着改）、`excel_format`（格式、列宽行高、冻结）、`excel_chart`（柱、条、折线、饼的建、改、删）。
- 读：`excel_outline` 列表格对象和透视表；`excel_read` 新参数 `table`。
- 行为变了：有图表、图片、表格对象的表能增删行列；删行列碰到条件格式、数据验证、超链接时照 Excel 缩小或去掉并提醒；小写引用也跟着挪。透视表仍挡增删行列。
- 新错误种类 `csv_no_format`、`no_table`。Rust：新模块 `edit`、`format`、`sheets`、`chart`，`Book::tables()`、`pivots()`，`TableInfo`、`PivotInfo`、`PivotSource`；`Read` 多 `table`，`SheetOutline` 多 `tables`、`pivots`。
- **App 升级**：重装 `engine`，钉 `v1.1.0`；提示词、测试里写着「有图表 / 表格对象的表不能增删行」的跟着改。

## 1.0.1（2026-12-03）

审核 1.0.0 以后修 engine-core `runtime` 和文档；工具清单没变。

- **App 升级**：`runtime::Context.read` 从 `Option<Vec<PathBuf>>` 改成 `Vec<PathBuf>`，空着就是一份都不让读；`Manifest` 多 `skipped`，不能直接 `Deserialize`，用 `Manifest::parse`。
- 读不懂的单个工具只跳过它；问版本、读清单 15 秒没回应就结束；叫停后强行结束的交 `cancelled`；`Engine::find` 只认能执行的文件；`engine call --out` 遇同名附件加 `-2`、`-3`。

## 1.0.0（2026-12-02）

八个引擎仓库合成一个 Cargo 工作区、一个版本号，各包的接口和工具清单没变。

- 新工具 `word_math`（公式读成 LaTeX）；`word_read` 段说明带 LaTeX，MathType 这类不再算图片。修 `web_extract` 读文件时遇多字节字符崩溃。
- `engine` 命令（包 `engine-cli`）：`list`、`describe`、`call`、`tools`、`skills`、`version`；调用方的东西用 `--context` 交，密钥只从 context 来。各引擎自己的命令行拿掉。
- engine-core `runtime`：App 调 `engine` 的客户端；`call::Kit`、`command`。PDF 阅读器网页套件和试用页移出（归 Pith）。最低 Rust 1.88。MIT。
- **App 升级**：`Cargo.toml` 每个引擎换成 `{ git = "https://github.com/elenskye/agent-engine", tag = "v1.0.0", … }`，包名、feature 不变，只引用一个 tag；PDFium 改指 `local/pdf/pdfium/`；模型用的工具改走 `engine`（启动 `engine tools --context -`，调用 `engine call <工具> '<JSON>' --json --context -`，退出码 3 问过用户再加 `--yes`；没装或太旧不给模型这些工具）。
