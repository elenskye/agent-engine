# 文字能力对比：别家 Harness、三家 App、engine-txt

2026-11-29，engine-txt v0.3.1 写。别家的做法是网上查的（来源在文末），三家 App 是读它们的代码和计划文档（只读）。以后排版本时先看这一份；过时了就重写，不往后追加。网页那一块见 engine-web 的 `docs/web-capabilities.md`。

> 2026-12-06 注：这是当时的调研和排期记录。之后 Peck 退场了；Pith、Pomelo 的模型工具从 agent-engine 1.0.0 起都经命令行 `engine` 用本引擎。文中「三家 App」「接入 App 的先后」是当时的样子，现在的计划见仓库根的 `ROADMAP.md`。

## 先说结论

- **别家 Harness 读文字文件，位置只有「第几行」**：Claude Code、Codex、Gemini CLI、OpenCode 都是按行读、按正则搜。
  - EPUB 当二进制拒收，RTF、字幕当原文读；
  - GBK、Big5 多半成乱码，只有 Cline 插件和 Codex 的命令输出会猜编码；
  - 没有一家有目录工具，没有标题路径、纸书页码这样的位置，也不能简繁、全角半角互通着找。
  - engine-txt 这几样都有。
- **别家的好做法，engine-txt 已经跟上了**：分段读；告诉模型一共多少、下一段从哪起；出错说怎么改；把文件内容标成资料。还没跟上的有两样：一次搜很多文件（这归 App）、正则（1.2.0 补上了）。
- **三家 App 现在各写各的，都比 engine-txt 弱**：
  - Pomelo 拒收 GBK、Big5，文本引用没有位置；
  - Peck 的读文件工具把 GBK 读成乱码，UTF-16 当二进制拒收；
  - Pith 的 EPUB 就是 engine-txt 搬来的那一套，但 txt、Markdown 不是 UTF-8 时读成乱码。
- **Pith 要得最全，时间也最近**：它的 1.3.0「进知识库的路」要读本机的文本文件夹和 Obsidian 的 Markdown。Pith 的计划里写的是「不等 engine-txt，先在 Pith 里写一个独立的 crate」，可这些 engine-txt 现在已经交得出了。站主 2026-11-29 定：1.3.0 直接接 engine-txt（`decisions/0010`）。
- **还缺的**，按要紧排：
  1. 给知识库切块（带位置）；
  2. 段落的稳定编号；
  3. 补齐 Obsidian 的写法；
  4. 注释配对和页码跨度；
  5. txt 小说的章回目录；
  6. 把改好的文字照原编码变回字节。

## 一、别家 Harness 怎么让模型读文字文件

| 谁 | 读 | 编码 | 文档格式 | 找 | 位置 |
| --- | --- | --- | --- | --- | --- |
| Claude Code | `Read` 带行号，`offset` / `limit` 翻页；一次最多 2.5 万 token，太长先给第一页加「PARTIAL view」，说怎么接着读；超过 256 KB 的不整份读 | 不是 UTF-8 的字变成 �（GBK、Big5 乱码）；带 BOM 的 UTF-16LE 能读；`Edit` 拒改别的编码，叫模型用保留编码的命令 | 图片；PDF（`pages`，一次最多 20 页）；ipynb。EPUB、xlsx、zip 当二进制拒收；RTF、字幕当原文 | ripgrep（正则，有行号）、glob（按修改时间，最多 100 个）；macOS、Linux 上默认不开，改用命令行里内置的 ugrep、bfs | 行号；PDF 页号 |
| Codex CLI | 没有读文件工具，模型自己跑 `rg`、`sed`、`nl`；输出最多 1 万 token，超了砍掉中间 | 命令输出用 chardetng 猜编码 | 没有；PDF 靠一个 skill | `rg` | 模型跑 `rg -n` 才有行号；提示词要它写 `路径:行` |
| Gemini CLI | `read_file` 给起止行，默认 2000 行、每行 2000 字，超过 20 MB 拒收；截断时写「第 X–Y 行，一共 Z 行」 | 认 BOM（UTF-8 / 16 / 32），没有 BOM 就当 UTF-8 | 图片、PDF、音视频直接交模型；docx 跳过 | ripgrep，`L15:` 行号 | 行号 |
| Cline | 2000 行、每行 2000 字、一共 4.8 万字 | **唯一会猜编码的**（jschardet + iconv） | PDF、DOCX、XLSX、ipynb 转成字 | `rg` | 行号 |
| OpenCode、Copilot、Cursor、Aider | 都按行读（OpenCode 一次 2000 行或 50 KB） | 按 UTF-8 | 图片；OpenCode 也收 PDF | 正则（Cursor 在本机建正则索引，不存向量） | 行号 |
| 官方 MCP filesystem | 只能读开头、结尾几行，不带行号 | 只认 UTF-8 | 图片交 base64 | 只搜文件名 | 没有 |

厂商写的工具设计建议（Anthropic「Writing effective tools for agents」、OpenAI 函数调用指南），对照 engine-txt：

| 建议 | engine-txt |
| --- | --- |
| 分页、选范围，截断时告诉模型怎么接着取 | `next` 就是这样，而且按段、按章、按纸书页接，不是按行 |
| 用有意义的名字和位置，不用不透明的 id | 「第二章，第 14 段，第 110 页」 |
| 精准的工具胜过整份倒出来 | `txt_find` 只交命中处和前后文 |
| 出错说清怎么改 | `bad_range` 写清一共多少、该用哪个参数 |
| 用枚举让写错的参数写不出来，工具别超过 20 个 | 四个工具，范围是五选一 |

**按行读不适合长文**：一段散文就是一长行，会撞上「每行 2000 字」的截断，按行接着读也不顺。这正是 engine-txt 按段、按章、按页交的理由。

## 二、三家 App 现在有什么、以后要什么

| | Pith | Pomelo | Peck |
| --- | --- | --- | --- |
| **读 txt** | 研究资料（`research/content.rs`）：BOM → 声明的编码 → UTF-8 → GB18030，最多 60 万字（Big5 乱码）；对话附件（`agent/extract.rs`）按 UTF-8 读，不是就乱码 | 只收 UTF-8、带 BOM 的 UTF-16，GBK、Big5 拒收（「另存为 UTF-8」）；导入见字如面时读成乱码，导入报告里记一笔 | `read_file`：一次 2000 行或 50 KB，带行号，说下一段从哪起；开头 8 KB 有 NUL 就当二进制（UTF-16 被拒），别的按 UTF-8 读，不是就乱码 |
| **Markdown** | 当 txt；知识库按空行切块，单独一行的 `#` 算标题（太短的并、太长的拆） | `split_text`：`#` 开新节，每 6000 字硬切；标签、柚子链接、Bear 记号是它自己的写法 | 模型读原文 |
| **EPUB** | concept-engine（engine-txt 就是从这里搬的），再加段落角色、Glasgow 段落号、页码跨度、注释配对、中英对齐 | 不收 | 不收 |
| **RTF、字幕** | RTF 借 textutil；字幕没有 | 都不收 | RTF 只有缩略图；字幕没有 |
| **给模型的工具** | `kb_search`、`kb_read`（上下文、整章、目录），编号 `[P123]` 带段落号和页码 | `pomelo_file`、`pomelo_kb`（目录、按段读、按字找，一段是 6000 字一块）；`pomelo_text` 改 md、txt，保留原编码和换行 | `read_file`；`search_text`（ripgrep：正则、前后文、翻页）；改文件只认 UTF-8 |
| **找** | `search.db`：FTS5 中文两字一组，加 Qwen3 向量，各取几十条再重排 | FTS5 只收记录，附件和知识库文件不进索引；文件里找是「每个词都出现」的子串 | ripgrep，不做归一化 |
| **引用** | 段落号 + 页码（「110 (I.i.3)」），点了跳到那一段 | 文本只到「第 N 段」（6000 字一块），点了只能打开文件；PDF 才有页码和框 | 只有网址 |
| **以后要的** | 1.3.0 进知识库的路：本机文本文件夹、Flomo / Obsidian 的 Markdown（计划写着「不等 engine-txt，先写独立的 crate」，`decisions/0034`）；1.5.0 伴读，在阅读器旁边聊这一页（以前没做阅读 EPUB）；1.6.0 子代理读整章、整本；1.8.0 记住读到哪。最在意准、能核对 | 路线图里没有文字格式的新计划。换成引擎时要守住：收哪些格式；知识库的目录、按段读、按字找；出处「文件名 · 第 3 页」；改文件保留编码。Old Timer 要给聊天记录切块 | 自己的文档里没有。按当时的排法先接 engine-pdf（1.4.0），再接 engine-web |

Pith 要得最全：编码、Markdown 分节和 Obsidian 写法、EPUB 的块和纸书页码、注释、整章整本地读、位置能回跳能核对。

## 三、engine-txt 能做到什么、还缺什么

✓ 已有；◐ 有一部分；✗ 没有；— 不归引擎（App 那一层）

| 能力 | engine-txt v0.3.1 | 别家 Harness | 谁要 |
| --- | --- | --- | --- |
| 按范围读、接着读不重不漏 | ✓ 行、节、字幕条、时间、纸书页码；一次 2 万字（最多 10 万），截在段边上 | 只能按行 | 三家 |
| 编码识别（GBK、Big5、没有 BOM 的 UTF-16、日文、HZ） | ✓（在 engine-core） | 只有 Cline、Codex 的命令输出 | Peck、Pomelo 现在乱码或拒收；Pith 的 Big5 乱码 |
| 目录、按节读 | ✓ Markdown、EPUB；txt 的章回（v0.3.2 起） | 没有 | Pomelo 的目录、Pith 的读整章 |
| 位置：标题路径、第几段、纸书页码、字幕时间 | ✓ | 只有行号（PDF 有页号） | Pith 的引用；Pomelo 的文本引用现在没有位置 |
| EPUB（目录、页码表、段内分页点、注释引用、认出 DRM、Apple Books 的文件夹） | ✓ 和 Pith 逐块一致 | 拒收 | Pith；Pomelo、Peck 收不收，接入时问 |
| 见字如面：标签、柚子链接、嵌入、提示框、Bear 记号 | ✓ 和 Pomelo 一样 | 没有 | Pomelo；Obsidian 的写法大半相同 |
| Obsidian 另有的：`%%注释%%`、`^块编号`、`[[笔记#小标题]]`、front matter 里的 `tags`、`aliases` 列表 | ✗（front matter 只列顶层单行的字段） | 没有 | Pith 1.3.0 |
| 字幕、RTF | ✓（RTF 只在 Mac） | 当原文 | 三家的计划里都没有 |
| 带位置的找（简繁、全半角、断词、换行拆开的中文词、按词） | ✓ 一份文件之内 | 正则，不做归一化 | 三家 |
| 正则 | ✓ 1.2.0 起（`txt_find` 的 `regex`，比原文、不归一化，`decisions/0012`） | 都有 | Peck |
| 跨文件搜、glob、索引 | — | 都有 | 三家各有 |
| 给知识库切块（拼成不超过 N 字的块，带起止位置） | ✗（交单元，App 自己拼） | — | Pith、Pomelo（6000 字一块，向量另切 240 token）、Old Timer |
| 段落的稳定编号（文件别处改了、重读后不变） | ✓ v0.3.3 起，所有格式（engine-core 的 `stable_id`） | 没有 | Pith 改版后重新对位置（`reanchor`）、引用回跳 |
| 注释正文配对、页码跨度（「110–111」） | ◐ 交注释引用的指向和段内分页点，App 自己配、自己算 | 没有 | Pith `text.rs` |
| 段落角色、Glasgow 段落号、中英对齐 | — | — | Pith |
| 书的全部标识（ISBN） | ◐ 只交 `unique-identifier` 指的那一个 | — | Pith 的文献库 |
| txt 小说的章回目录（单独一行的「第三回」「第十二章」） | ✓ v0.3.2 起（两版《红楼梦》、四本 Gutenberg 的英文书核对过） | 没有 | 三家读中文 txt 小说 |
| 改好的文字照原编码、原换行变回字节 | ✓ 1.2.0 起（`txt_edit`：txt、Markdown、字幕；改到的行重新编码、别的行原字节照搬，`decisions/0011`） | Claude Code 拒改非 UTF-8 的 | Peck 改 GBK 文件；Pomelo 的 `pomelo_text` 自己做了一份 |
| 同一份文件反复调用不重读 | ✗ 每次重新解析（20 MB 的 txt 0.5 秒，一本书零点几秒） | — | 影响小 |
| MOBI、AZW3、FB2 | ✗ 报 `not_text` | 没有 | 计划里没有 |
| EPUB 的插图、封面 | ✗ 只交字 | 能看图片 | Pith 的伴读可能要 |
| 本机 HTML 文件 | —（转给 engine-web） | — | Pomelo 现在拒收本机 HTML |

## 四、之后怎么开发（建议）

下面是 2026-11-29 写的建议。站主当天定了，排出来的版本表在 `ROADMAP.md`（`decisions/0010`）：先 v0.3.2 章回目录（下面第 5 条）、v0.3.3 稳定编号（第 2 条），再照下面的先后接 App。

**接入 App 的先后**：

1. **Pith 先，并进它的 1.3.0「进知识库的路」**。
   - 1.3.0 要读本机文本文件夹和 Obsidian 的 Markdown。按现在的计划，Pith 会先自己写一个独立的 crate，以后再搬进引擎。engine-txt 现在已经交得出编码、分节、标签和链接，直接接，就省掉「写一份、再搬一次」。
   - 同一版顺手换掉 concept-engine 的 `epub`、`markup`：两边逐块一致，对照程序也是现成的。
   - 这要改 Pith 的计划（`decisions/0034`）。站主定了，Pith 1.3.0 开工时由 Pith 的会话改。
   - engine-web 也想并进 Pith 1.3.0（一个网址进知识库）。照「两个引擎同时要接同一个 App，就并进同一版」，1.3.0 两个一起接（站主定）。
2. **Pomelo 第二**（排在它接 engine-web 之后），用户看得见的好处最多：GBK、Big5 不再拒收，文本引用有了位置（节和行），能收 EPUB 和字幕。知识库要多收哪些格式，站主点头。
3. **Peck 最后**（排在它接 engine-web 之后）：`read_file` 读文字的那一路换成 `txt_read`，编码就对了；改文件的那一路要照原编码写回（下面第 6 条）。

**引擎这边的候选**（每样都不大，可以跟着接入的那一版做）：

1. **切块**：`Document::chunks(最多几字)` 把单元拼成块，每块带起止位置；块多大由 App 定。Pith、Pomelo、Old Timer 都要。
2. **稳定编号**：每个单元一个按内容算的短编号，文件别处改了、重读后这一段的编号不变。最好放进 engine-core，和 engine-web 候选里的「段落稳定编号」是同一件事。
3. **补齐 Obsidian 写法**：`%%注释%%`、`^块编号`、`[[笔记#小标题]]`、front matter 里的 `tags`、`aliases` 列表。Pith 1.3.0 要。
4. **注释配对、页码跨度**：引擎直接交出「这条注释引用指的是哪一段」「这一段从第几页到第几页」，Pith `text.rs` 就能少一截。顺手交出书的全部标识（ISBN）。
5. **txt 章回目录**：认单独一行的「第X回」「第X章」「Chapter N」，纯文本小说也能看目录、按章读。拿两版《红楼梦》核对，别把正文里的句子认成标题。
6. **照原编码写回**（1.2.0 做了，放在 engine-txt 的 `txt_edit`，没进 engine-core，`decisions/0011`）：原来的建议是 engine-core 加一个函数，把改好的文字照原来的编码和换行变回字节；引擎仍然只交字节、不碰文件。Peck 改 GBK 文件要用，Pomelo 的 `pomelo_text` 也能换成它。
7. **小的**：正则找（1.2.0 做了）。MOBI、AZW3 以后有人要再说。

## 来源（2026-11-29 查）

- Claude Code：<https://code.claude.com/docs/en/tools-reference>、<https://code.claude.com/docs/en/changelog>、<https://code.claude.com/docs/en/errors>
- Codex CLI：<https://github.com/openai/codex/tree/main/codex-rs/core/src/tools/handlers>、<https://raw.githubusercontent.com/openai/codex/main/codex-rs/protocol/src/prompts/base_instructions/default.md>、<https://raw.githubusercontent.com/openai/codex/main/codex-rs/utils/output-truncation/src/lib.rs>、<https://github.com/openai/codex/pull/6182>
- Gemini CLI：<https://raw.githubusercontent.com/google-gemini/gemini-cli/main/packages/core/src/tools/read-file.ts>、<https://raw.githubusercontent.com/google-gemini/gemini-cli/main/packages/core/src/utils/fileUtils.ts>、<https://raw.githubusercontent.com/google-gemini/gemini-cli/main/packages/core/src/tools/ripGrep.ts>
- Cline：<https://raw.githubusercontent.com/cline/cline/main/apps/vscode/src/integrations/misc/extract-text.ts>、<https://raw.githubusercontent.com/cline/cline/main/sdk/packages/core/src/extensions/tools/executors/output-limits.ts>
- 别的：<https://opencode.ai/docs/tools/>、<https://cursor.com/docs/agent/tools/search>、<https://code.visualstudio.com/docs/agents/reference/tools-reference>、<https://aider.chat/docs/config/options.html>、<https://raw.githubusercontent.com/modelcontextprotocol/servers/main/src/filesystem/README.md>
- 工具设计：<https://www.anthropic.com/engineering/writing-tools-for-agents>、<https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents>、<https://developers.openai.com/api/docs/guides/function-calling>
- 三家 App（只读）：Pith `ROADMAP.md`、`docs/requirements.md`、`docs/decisions/0034`、`crates/concept-engine/`、`src-tauri/src/kb/`；Pomelo `src-tauri/src/youzi/files.rs`、`skills/files.rs`、`docs/requirements.md`；Peck `src-tauri/src/harness/tools/fs.rs`、`search.rs`、`docs/roadmap.md`。
