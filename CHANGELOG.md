# CHANGELOG

每个发出去的版本：一段话说是什么；加、改、删了哪些工具和参数（细则以 `engines/*/tools/*.json` 为准）；Rust 公开接口的变化；已有行为的变化；App 升级要改什么。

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
