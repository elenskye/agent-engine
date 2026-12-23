# CHANGELOG

每个发出去的版本：一段话说是什么；加、改、删了哪些工具和参数（细则以 `engines/*/tools/*.json` 为准）；Rust 公开接口的变化；已有行为的变化；App 升级要改什么。

## 1.7.0（2026-12-23）

新引擎 engine-image（六件工具）和 engine-audio（六件，76 → 88）；重工具瘦身；1.6.0 的遗留。

### 图片（engine-image，新引擎）

- 看：`image_info`（格式、尺寸、方向、元数据、AIGC 标识、C2PA）、`image_crop`（局部原分辨率）、`image_ocr`（按阅读顺序的行和像素框）、`image_find`。
- 交新文件：`image_prep`（转正、裁剪、缩放、转 sRGB、出 PNG / JPEG；`metadata` 三档 `keep`、`strip_location`、`strip_all`，AIGC 标识每一档都留）、`image_render_svg`。
- 识别只在 Mac 上，别处报 `unsupported`；HEIC、AVIF 也只在 Mac 上解。

### 本机识别（图片和 PDF 共用一份实现）

- 密排小字切块补漏。横躺、颠倒、歪 10 度以上、镜像的图翻正再认；`image_ocr` 的 `data` 给 `turned`、`mirrored`，框照旧按原图。弯页、斜拍的双栏按栏读。
- 竖排中文能认，要 macOS 26；老系统只提示有竖排没认出来。
- 两个版本的 `engine` 同时用不再互相弄坏识别；认不了时报能重试的 `ocr_failed`（原来 PDF 说不能重试）。`install.sh` 把命令签成固定标识，以后升级不用再等系统重编模型。
- 新增 `Document::ocr_cancellable`：密排页在块与块之间能取消。`Document::ocr` 不变。

### 音频（engine-audio，新引擎）

- `audio_info`（音轨、编码、时长、章节、已有的稿）、`audio_prep`（裁时间段、抽视频音轨，出 16 kHz 单声道 WAV / M4A）：只在 Mac 上。
- `audio_transcribe`：本机用 SenseVoice 转成带时间点的逐字稿，附一份 `.vtt`；不联网、不花钱。一次最多做 8 分钟，没转完交回一部分和 `next`，再调接着做。转完了页内放不下的，`data.read_after` 交给 `audio_read` 的 `after` 接着读。
- `audio_transcribe_cloud`（计费、联网）：中文走百炼（`qwen-audio-3.1`）、英文走 OpenAI，`speakers: true` 走百炼长文件分说话人（录音在百炼留 48 小时）。同样分段交回、可接着做；被强行结束后再调不重复付费，说不清付没付的报 `result_unknown`，用户同意了用 `redo_unknown` 重做那一次。外部调用方默认关。
- 流式接口（只给 Rust，feature `stream`）：`stream::Session` 边推音频边出临时文字和定稿，后端可选本机、百炼、OpenAI 两个实时模型；接法见 `engines/audio/docs/toolkit.md`「流式接口」。
- `audio_read`、`audio_find`：读、找转好的稿和 `.vtt` / `.srt` 字幕，能按时间、说话人筛（`audio_read` 还能按段号）；跨两段的句子也找得到。各平台都能用。
- `engine transcripts list | forget | clear`：看、清留底的稿（`<底>/engine-audio/transcripts/`）。`engine version --json` 的 `features` 多 `audio_local`。
- `install.sh` 把转写库和模型克隆到 `~/.local/share/engine/audio`（约 260 MB）；没有时别的工具照常。

### Rust 接口

- 最低 rustc 1.89 → 1.95。
- `engine_core::find::Source` 多 `Asr`；`Finder::phrases_only`；`command` 放出 `read_context`、`Context::allowed_path`；`callers::utc_timestamp` 公开；`call` 转出 `TempFileBuilder`。
- `engine_txt::subtitles`：字幕解析成一条条，带起止时间和说话人。
- 花钱：`Book::begin_request` / `finish_request`（请求发出前记估值、之后按编号结清）；`Hold::state` / `settle` / `renew`；除了 `state` 都有带 `_within` 的，自己定等账本的锁等多久；`call::Handler::held`；`runtime::Engine::quote`、`Options.max_usd`、`Prepared::cap`（同意的上限，中途换的服务连同已花的一起算）、`call::fallback_approval` 多收一个「这次已经花的」；`command::Context`、`runtime::Context` 多 `audio`。账本的行多了可选的 `request`、`done`，金额可以是负的差额：合计用 `Book::entries`，别自己逐行加；1.6.0 照旧能读，只会算多。

### 命令行

- `engine call … --quote-only`：只报价、不执行，退出码 0。
- `engine call … --yes --max-usd <金额>`：重新报价超过这个数就不执行，退出码 3；执行中途换到别家服务也算在这个数里。要问时给的提示已经带上它；不写和以前一样。

### 往 Word、Excel、PPT 里插图

- `word_image`、`word_create`、`excel_image`、`ppt_create`、`ppt_object` 都收 PNG、JPEG、GIF、HEIC、AVIF、TIFF、WebP、BMP、SVG，自动转格式、转正。SVG 写矢量加 PNG 后备；EMF、WMF、PDF 不收。
- **照片里的拍摄位置、设备序列号不再带进文档**（站主 2026-12-22 定），连同扩展 XMP、IPTC、大疆这类厂家自己的写法；拍摄时间、机型、AIGC 标识照留。
- Rust：`engine_word::images::probe().pixels` 改成转正以后的宽高；`create` 的图一张最大 200 MB。

### 修的毛病

- `word_format` 不再用固定行距压住嵌入的图片；改页边距时提醒页眉里按旧位置画的图形。
- `word_compare`：跨段的目录、文献表也能全部拒绝，拒绝以后各条还在原来的域里；首条整条换掉时记成一删一加（原来是「改」）；第一页就报没写成修订的有几处；拒不掉的、拒绝后换了边的列进提醒。
- Word 里写成 `true`、`on` 的开关（默认样式、勾选框这类）都认了，原来有几处只认 `1`。
- 两份差得很多的稿子（带公式换行、文本框、空段）`word_compare`、`word_revise` 不再报 `verify_failed`。
- `word_style` 设固定行距时提醒哪几段的图会被裁，`data` 多 `warnings`。
- `word_update` 报的页数和导出的一致；`word_fill` 说清是哪个键的值不对。
- 只写了 EXIF 方向的 HEIC 不再躺着；去位置时不再把拍摄时间、机型一起丢掉。
- `excel_chart` 的整图标签只照自己管的系列查；`pdf_edit` 的空列表报 `bad_args`。
- txt 的工具碰到图片、音视频时说清该用哪个工具。

### 改了名、改了参数的（引擎只认新写法）

- `word_check` → `word_count`。旧名报 `bad_args`、hint 指新名；开关里旧名的设置当新名的读。
- `word_compare`：`items` 每次最多 `limit` 条（默认 300），多的给 `next`，用 `after` 续取（续取不再交回文件）。
- `excel_edit`、`excel_format`、`excel_table`、`excel_image`：原来各类操作各一个数组，改成 `ops` + `action`；条件格式、下拉校验、透视表留独立数组。`excel_chart` 改成 `edits` + `action` + `chart`。`items` 的 `op` 是动作名、`index` 是在 `ops`（或独立数组）里的下标。
- `pdf_edit` 平铺：顶层 `pages`、`objects`、`info`、`marks`、`fields`、`outline`（加 `depth`）；颜色写 `#RRGGBB` / `#RRGGBBAA`；高亮、下划线、删除线直接收 `pdf_find` 的 `location.rects`；只给 `file` 的空调用报 `bad_args`。
- 清单多了 `files`：哪些参数是要读的本机文件（`file`、`ops[].path`、`doc.**.src`），Rust 里用 `ToolSpec::file_args` 取。旧 App 读新清单不受影响。
- 清单的参数多了 `host_only`：调用照收，导出给模型时没有。
- 调用方的覆盖不能再单独收紧某一类动作的条数，只能限整批。

### 别的

- 引擎自己启动的 Office 关掉这一次的 App Nap；`word_pages` 停在对话框上时重开再试，仍不行报 `word_stuck`。
- 本机识别在整台机器上跨进程排队，排着队也能取消。
- PPT 体检：调整值压扁了写字区时报「装不下」。

### App 升级要改什么

1. 钉 `tag = "v1.7.0"`、重装 `engine`，`MIN_VERSION` 抬到 1.7.0；工具名单、状态行、快照跟着改。新 App 配旧 `engine`、旧 App 配新 `engine` 都要在加载清单时就报清楚。报 `flate2` 版本冲突时先 `cargo update -p flate2`（Pomelo 会碰到）。`engine_word::images::probe` 对一帧图像都没有的残缺 GIF 不再给像素（Pith 有一条报告测试的提示语随之变）。
2. **存着的旧确认卡片**：先按旧列表、旧下标去勾，再转成新写法。
   - Excel 四件的数组并进 `ops`，每条写 `action`，其余字段不变，改了名的见下表。留独立数组的（`conditional`、`validation`、`add_pivots`）原样搬。

     | 工具 | 旧数组 → `action` | 字段改名 |
     | --- | --- | --- |
     | `excel_edit` | `changes` → `set_cell`；`notes` → `set_note`；`links` → `set_link`；`replace`、`fill`、`sort` 同名 | — |
     | | `add_rows`、`add_cols` 同名 | `after` → `after_row` / `after_col`；`rows` / `cols` → `data` |
     | | `delete_rows`、`delete_cols` 同名 | `rows` → `row_numbers`；`cols` → `columns` |
     | `excel_format` | `cells` → `format_cells`；`merge`、`unmerge`、`filter` 同名 | — |
     | | `columns` → `set_column_width`；`rows` → `set_row_height`；`freeze` 同名 | `cols` / `rows` / `cell` → `range` |
     | `excel_table` | `add_tables` → `add_table` | — |
     | | `edit_tables` → `edit_table` | `table` → `id`；`to` → `name` |
     | | `delete_tables` → `delete_table` | 每条原来是一个字符串，改成 `{"action": "delete_table", "id": 它}` |
     | | `delete_pivots` → `delete_pivot` | `pivot` → `id` |
     | `excel_image` | `add`、`replace`、`delete` 同名 | — |
   - Excel 图表的 `add`、`edit`、`delete` 并进 `edits`：`sheet`、`at`、`size` 留在外层，其余进 `chart`；`edit`、`delete` 的 `chart`（第几张）→ `id`；旧 `edit` 里的 `data`、`series_in` 拿出来单成一项 `action: "set_data"`，补 `series_match: "position"`（只管样子跟着谁走，不影响编号），其余改样子的留在 `edit`；`axes` 对象 → 数组（每条写 `axis`）；整图和各系列的 `data_labels` → `labels` 数组（系列的写 `series`）。**系列先按旧规矩认出是第几个，再一律写成 `#N`**：旧的 `index` 直接换，旧的 `name` 要对出编号，因为真名就叫 `#1` 的系列在新写法里会被当成编号；认不出就不执行、请用户重做。**对的是改完以后的先后**：这一项带 `data`（或是新建）的，照新数据区域和 `series_in` 数第几个系列；没换数据的才照原图数。一项 `edit` 可能变成几项（换数据、改样子分开），这几项同生同去、不再单独去勾。
   - PDF：`plan.pages`、`objects`、`info` 原样搬到顶层。`plan.outline` 是 `children` 嵌套的，按前序展开、每条写 `depth`（根是 0）。`plan.remove` 进 `marks`、写 `kind: "remove"`。`plan.fill` 进 `fields`：`value` 是字符串的写 `text`，是布尔的写 `checked`（`false` 也要写）。
   - PDF 的 `plan.add` 进 `marks`，每项这样换：`rect` 对象 → `[x, y, 宽, 高]`；`quads` 每个四点对象 → 八个数（左上、右上、左下、右下）；`strokes` 的点、`shape.start` / `end` → `[x, y]`；`shape` 对象 → `shape` 写种类，`start`、`end` 提到同级；`fontSize` → `font_size`；`border`、`stroke` → `line_width` + `line_color`；所有颜色的四个 0–1 的数 → `#RRGGBBAA`。
3. 预算：Pomelo 量的是完整对象，比引擎的口径多 10–20；`excel_chart`、`excel_table` 离 1000 不远，照两家各自的预算测试定豁免。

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

## 更早的版本

每版一两行；「迁移」只列现在还成立的。

- **1.5.2**（2026-12-18）：清单加目录行 `summary`，新增 `engine tools --index`、`tool::estimate`。迁移：自己导出 Schema 给模型的调用方过一遍 `overrides::slim_params`（`to_openai`、`to_anthropic` 已自带）。
- **1.5.1**（2026-12-17）：`word_readback`、`word_compare` 结果文字里长段只留改动处前后（`data` 仍是全文）。
- **1.5.0**（2026-12-16）：新网页搜索和取页后备、OpenAlex 四个工具、多服务用量（`extra_usage`）。迁移：Tavily 搜索改名 `web_tavily`（`web_search` 是新工具）；清单外的参数键报 `bad_args`；`word_comment` 整批原子，任一项失败返回 `Err`；花费要把 `usage` 和 `extra_usage` 合计；`prices.openalex.usd` 固定为 1。
- **1.4.0**（2026-12-15）：新工具 `word_readback` 和内容指纹（指纹后来换了前缀，见 1.6.0）。
- **1.3.0**（2026-12-14）：工具开关和调用日志、`engine callers` / `usage`，去掉 `engine skills`，花钱门槛改为单次 $3、24 小时 $20。迁移：App 交 `caller`（或 `app` 以 Pith、Pomelo 开头），否则算「其他」、花钱的工具看不到；「给不给」交给开关，不写死在 App。
- **1.2.1**（2026-12-10）：清单顶层 `revises`、context 的 `names`。
- **1.2.0**（2026-12-10）：Excel、Word 完全体，借本机 Office，分短、长说明，新工具 `txt_edit`。迁移：Rust 1.89 以上；`word_create` 等的 Markdown 里 `$…$` 是公式，要原样写 `\$`；App 的测试和模拟模式不碰真缓存、真 Office（做法见各引擎 `docs/toolkit.md`）。
- **1.1.1 / 1.1.0**（2026-12-06）：Excel 能改、建、排版、画图。
- **1.0.1**（2026-12-03）：`runtime::Context.read` 空着就是一份都不让读；`Manifest` 用 `Manifest::parse` 读。
- **1.0.0**（2026-12-02）：八个引擎仓库合成一个工作区和 `engine` 命令；密钥只从 context 来。
