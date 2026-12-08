# HANDOFF

更新于 2026-12-08。**1.2.0 第 5 期做完了**（Excel 图表补全、图片，没发版、没打 tag，`Cargo.toml` 里还是 1.1.1）。装着的 `engine` 是 1.1.1，没重装：新工具等 1.2.0 发版、两家 App 换钉以后一起上。下一步是第 6 期（Excel 收口），等站主说开。

## 这一轮做了什么

细目见 `CHANGELOG.md`「1.2.0」第 5 期；决定 `engines/excel/docs/decisions/0016`（站主定的三样：新工具 `excel_image`、图片只认本机文件路径、组合图每个系列可选类型和次坐标轴；「替站主选的」是这一轮替站主选的，请过目），做法和 Excel 验收的结论 `engines/excel/docs/design.md` §7.8。

- **`excel_chart`**：新类型面积、散点；组合图（`series[].type`、`secondary`）；图例、轴标题、数据标签、系列颜色、数字格式，新建和改都能给；换类型留着隐藏的系列（修了原来会丢的 Bug）；组合里的图能删（组合的位置不动，剩一个也留着组合）。
- **`excel_edit`**：在图的数据最后一行（列）后面加行（列），图的范围跟着扩并提醒。
- **新工具 `excel_image`**：插入本机的 PNG、JPEG、GIF（路径受调用方允许读的范围管），换图（框不变或按新图比例），删图；`excel_outline` 列出图片。
- **共用件**：图表和图片的 drawing 读写挪进 `src/drawing.rs`。
- **样本**：新 `xlsx/gallery.xlsx` 和图片样本（代码生成）；`samples/fixed/gallery.xlsx` 是站主同意后 Excel 另存的。
- 按站主要求这期没派审核子代理；整版的审查站主另开会话。

改的文件：`engines/excel/` 下 `src/`（新 `drawing.rs`、`image.rs`、`image/`、`chart/{combo,style}.rs`、`verify/{chart_doc,images}.rs`、`samples/gallery.rs`；重写 `chart/apply.rs`，改了 `chart.rs`、`chart/{build,model}.rs`、`edit/ooxml/{charts,notes}.rs`、`book.rs`、`tools.rs`、`verify.rs`、`verify/charts.rs` 等）、`tools/excel_{image,chart,outline,edit}.json`、`tests/`（新 `chart_more`、`images`、`office_visuals`，改了 `chart`、`tools`、`rules`、`baseline`、`common`；baseline 新增 gallery 两份）、`samples/fixed/gallery.xlsx`、`docs/{design.md,toolkit.md,decisions/0016}`、`samples/README.md`、`README.md`、`CLAUDE.md`；`skills/engine-excel/SKILL.md`；`cli/tests/engine.rs`；`CHANGELOG.md`、`ROADMAP.md`。

## 测试

- `./scripts/check.sh`：全部通过；加了 `fixed/gallery.xlsx` 和它的 baseline 以后又跑 `./scripts/check.sh excel`，全过。
- 真 Excel（`cargo test -p engine-excel --features samples --test office --test office_objects --test office_tables --test office_visuals -- --ignored --test-threads=1`，站主同意后跑的）：16 个全过，第 2–5 期一起。第 5 期 4 个：新建书上的散点、面积、组合图（次坐标轴、数据标签、图例、颜色、数字格式）、换类型、删组合里的图、末尾加行扩图；Excel 存过的 gallery 上改图、插图、换图、删共用数据的图、增删行列后图片跟着挪。打开都不修复、读回对。没有弹框。
- 没跑：真实文件的批量核对；两家 App 的 `pnpm check`（没改 App）。

## 已知问题

- 删图时「图片数据还给图片 N 用着」只点第一张还在用的图；换图的「框不变」提醒只在读得出显示大小时给。
- 不看 JPEG 的 EXIF 方向，图按 96 DPI 算大小（0016）。
- 第 4 期的：分组项和部分总计表头 Excel 刷新时按界面语言重写；`excel_read`、`excel_calc`、`excel_pages` 不刷新用户文件里原来就等着刷新的透视表；改列名、改表格名、删表格时超链接 `location` 里的结构化引用不跟着改。
- 1904 日期系统的工作簿：筛选、查询比日期时可能筛错（第 6 期收口时修）。
- 概况不标「读不懂的备注」；改名、删名称时 `docProps/app.xml` 里的名称列表不跟着改。
- 用户自己的文件要修复、要密码时，Excel 的对话框会弹在用户屏幕上，引擎等到时限报 `excel_failed` / `excel_stuck`。
- 1.2.0 发版、两家换钉时要跟着改的见 `CHANGELOG.md`「App 升级要改什么」；排了期的见 `ROADMAP.md`「1.2.0」，不修的见「已知局限」。

## 等站主

- 过目 0016「替站主选的」（尤其：条形图只和条形图组合；删组合里的图不取消组合；图片按 96 DPI、不看 EXIF 方向；换图去掉裁剪）。
- **推**：本仓库 `main`（这期没有新 tag）。
- 说「开第 6 期」再开。验收：`ROADMAP.md`「用户验收清单」。

## 下一步

- 第 6 期：Excel 收口（`items` 接口、复制带对象的表、核对补盲点、大表提速、`.xlsm` 借 Excel 验、命名空间前缀、真实文件全量核对）。

## Word（worktree 分支 `claude/agent-engine-v1-phase-8-4e8796`，第 8–14 期，做完合回 `main`）

更新于 2026-12-08。**第 9 期做完了**（批注、修订；没发版，版本号还是 1.1.1）。第 8 期没跑成的借 Word 验收这一期补跑过了。约定见根 `CLAUDE.md`「四」暂时的例外。下一步是第 10 期，等站主说开。

### 这一轮做了什么

细目见 `CHANGELOG.md`「1.2.0」的「Word」第 9 期；设计 `engines/word/docs/design.md` §5、§12.2、§12.3、§12.8，决定 `engines/word/docs/decisions/0015`、`0016`。站主定的四样：列出并进 `word_read`、改各一个工具；`track: true` 才写成修订；这一期只有 `word_edit` 能写成修订；带编号的独立公式换成 Word 自己的编号写法。

- **`word_comment`**（新）：加（整段或段里几个字）、回复、标已解决、删；老式批注补齐线程部件；正文一字不改。
- **`word_revise`**（新）：接受、拒绝修订（按编号、全部、按作者、按段）；做了会带走别的修订的那一条不做、写明要一起处理哪几条。
- **`word_read`**：批注带回复和已解决；新的一节「修订」；`word_outline`、`word_find` 跟着标。
- **`word_edit`**：`track: true` 写成 Word 的修订；有字又有行内公式的段能改字了。
- **公式**：编号写成 Word 自己的（公式居中、编号靠右）；第 8 期在 Word 里看到的显示问题（`\sin x` 挤在一起、求和积分的作用对象、`\bmod`、`cases`、`array`）修了；新认 `\xrightarrow`、`\textbf`、`\textit`。
- **审核**（Opus 子代理四份）：37 条（高 1、中 13、低 23）。高的一条是公式一层套一层会栈溢出、进程退出，已修（连带之前就有的 `\left(`、矩阵深层嵌套）。其余除下面「已知问题」里的两条外都改了代码、带测试。
- 工具 10 → 12 个。

改的文件：`engines/word/` 下 `src/`（新 `comments.rs`、`revisions.rs`、`revise.rs`、`verify_revisions.rs`、`edit_track.rs`、`verify_track.rs`、`samples/` 里的修订样本；改 `edit.rs`、`patch.rs`、`read.rs`、`find.rs`、`tools.rs`、`error.rs`、`lib.rs`、`math/`、`neutral/markdown.rs`）、`tools/`（新 `word_comment.json`、`word_revise.json`；改 `word_read`、`word_edit`、`word_math_edit`、`word_create`、`word_outline`、`word_find`）、`tests/`（新 `comments`、`revisions`、`edit_track`、`edit_math`、`review_flow`、`word_review`；改 `tools`、`math_write`、`math_edit`、`create_math`、`real`、`word_app`、`math_cases/`）、`samples/out/v05-revisions.docx`、`docs/`、`CLAUDE.md`、`README.md`；`skills/engine-word/SKILL.md`；根 `CHANGELOG.md`、`ROADMAP.md`、本文件。`core`、`cli`、根 `Cargo.toml`、`THIRD_PARTY.md` 没动（没有新依赖）。

### 测试

- `./scripts/check.sh`（`PDFIUM_STATIC_LIB_PATH` 指主目录的 PDFium）：全部通过（最后一处代码改动之后跑的）。
- 真实副本的批量核对（`ENGINE_WORD_REAL=<主目录的 local/word> cargo test -p engine-word --features samples --test real -- --ignored`，只读）：8 组里 7 组过；`real_review`（这一期新加）44 份文档、519 段写成修订再用 `word_revise` 全部接受 = 直接改、全部拒绝 = 原文，每份加 3 条批注、回复 1、标解决 1、删 1 都对。
- 公式往返那一组先是 104 个里 2 个不过（函数名后面带不可见的「函数应用」字符 U+2061 时，读出的 LaTeX 写回去结构变了），修了以后重跑 `real_math_roundtrip`、`real_math`：104 个全一样。
- 借本机 Word（走 core 的槽位，不用授权）：六项都过。`cargo test -p engine-word --features samples --test word_app -- --ignored --nocapture --test-threads 1 word_opens_written_formulas word_opens_commented_files word_opens_revised_files`：公式 5 份、批注 3 份、修订 4 份 Word 都打开并导出了 PDF（公式页看过：编号靠右、`sin(x)²` 没有占位框）。`cargo test -p engine-word --features samples --test word_review -- --ignored --nocapture --test-threads 1`：Word 自己「全部接受」的字 = 直接改的结果、「全部拒绝」= 原文（两份，Word 数到 11、7 条修订）；17 条修订的样本上 `word_revise` 全部接受、全部拒绝的结果和 Word 自己做的一样；Word 数到的批注条数和「读」一样（6 → 8、1 → 2）。
- 没跑：两家 App 的 `pnpm check`（没改 App）。

### 已知问题

- 审核里没修完的两条：包里有 `word/comments.xml`、正文的关系里却没有它时，`word_comment` 照加批注、不补关系（少见）；`word_revise` 的核对里「编号 → 元素」的分组和写入共用 `revisions::scan`，同一个人同一种修订被分错编号查不出（另写一套要照抄三百来行合并规则）。
- 不做的：修订上再叠修订（带修订的段先 `word_revise`）；公式、样式、排版的改动写成修订；文本框里的批注和修订；表格格子的插入、删除、合并修订（只列出）；批注里的修订（只提醒）。
- 带公式的段：照纯文字抄（不写 `$…$`）时挨着公式的字改不了，要把 `$…$` 写在新文字里；这种段里写不了字面的 `$`。
- `word_format` 的「编号公式靠右」不认 Word 自己的编号写法（它本来就靠右），第 14 期补。几行各带编号的方程组里，不是编号样子的行内编号读回来是那一行的内容。
- 插在中间的编号公式，后面的编号不顺延（留给第 12 期的域）。
- 批注、修订的作者默认是 `Agent`：1.2.0 发版、两家换钉时在 `word_comment`、`word_edit` 上覆盖 `author` 的默认值。别的要跟着改的见 `CHANGELOG.md`「Word」第 9 期「App 升级要改什么」。

### 等站主

- 推：这条分支推不推由站主定（合回 `main` 在第 14 期以后）。
- 子代理用过的 worktree 还留着（`.claude/worktrees/` 下 `p9-*` 四个、`agent-*` 四个，连同它们的分支）：改动都已经合进这条分支，可以删；本会话有一道保护不让往别的 worktree 写，所以没自己删。
- 说「开第 10 期」再开。验收：`ROADMAP.md`「用户验收清单」第 9 期那一条。

### 下一步

- 第 10 期：照 `ROADMAP.md`「1.2.0」Word 那几行。
