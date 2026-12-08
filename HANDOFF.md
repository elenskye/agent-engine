# HANDOFF

更新于 2026-12-07。**1.2.0 第 3 期做完了**（Excel 基础对象，没发版、没打 tag，`Cargo.toml` 里还是 1.1.1）。装着的 `engine` 是 1.1.1，没重装：新工具等 1.2.0 发版、两家 App 换钉以后一起上。下一步是第 4 期，等站主说开。

## 这一轮做了什么

细目见 `CHANGELOG.md`「1.2.0」第 3 期；设计见 `engines/excel/docs/design.md` §7（§7.1、§7.2、§7.5、§7.6），决定 `engines/excel/docs/decisions/0014`。站主定的三样：并进现有工具、引擎筛好、新批注写成备注。

- **excel_format**：`merge`、`unmerge`、`conditional`（单元格值、包含、公式、重复、唯一、前后几名、色阶、数据条；按编号改、删；Excel 2010+ 的数据条按 id 配对当一条）、`validation`（下拉、整数、小数、日期、长度、自定义；新的盖掉旧的）、`filter`（引擎按存的值算好、把不符合的行藏起来，Excel 打开就是筛好的样子）。
- **excel_edit**：`replace`、`fill`（向下、向右，公式相对引用跟着挪）、`sort`（数字 < 文字 < 逻辑 < 错误，空的最后；汉字按 GBK；有隐藏行的拒绝）、`notes`（旧式备注：comments + VML；新式批注只能删）、`links`（http / https / mailto 和内部位置）。有旧式备注的表能增删行列（备注跟着挪）。
- **excel_sheet**：`names`（加、改指向、局部、改名跟着改公式等、删前查用处、内置名称不动）。
- **excel_outline**：写了 `sheet` 时列出条件格式（带编号）、数据验证、备注、超链接、筛选；整份的定义的名称总列。
- **增删行列**：停在加行（列）处的条件格式、数据验证、名称扩进新行（列）；分页符、`ignoredErrors`、`protectedRange` 跟着移；小写整列引用也挪。
- **安全**：所有能给字的地方拒控制字符、超长字（32767）和超长公式（8192）；属性里的换行转义；一批最多动 100 万格；新部件的名字一批里不撞。
- **审核**（Opus 子代理两份）提了 23 条，都修了，每条带测试。
- **接口变化**：`Fixed::Comments` 改成只指新式批注，新增 `Fixed::FormControl`（`CHANGELOG.md`「App 升级要改什么」写了）。

改的文件：`engines/excel/` 下 `src/`（新 `objects.rs`、`xml/el.rs`、`samples/objects.rs`、`format/write/objects.rs`、`edit/ooxml/{legacy,batch,cells,links,parts,remarks}.rs`、`sheets/names.rs`、`verify/{bulk,links,names,notes,req}.rs`、`verify/format/`；改了读、改、设格式、表、核对的多处）、`tools/excel_{format,edit,sheet,outline}.json`、`tests/`（新 `objects`、`format_objects`、`shift`、`edit_objects`、`names`、`safety`、`office_objects`，改了 `columns`、`query`、`read`、`rules`、`common`；baseline 只新增 `xlsx__objects.xlsx.txt`）、`docs/{design.md,toolkit.md,decisions/0008,0010,0014}`、`samples/README.md`、`CLAUDE.md`；`skills/engine-excel/SKILL.md`；`CHANGELOG.md`、`ROADMAP.md`。

## 测试

- `./scripts/check.sh`：全部通过（审核修完、最后一笔改动之后跑的）。
- 真 Excel（`cargo test -p engine-excel --features samples --test office --test office_objects -- --ignored --test-threads=1`，站主同意后跑的，第 2、3 期一起）：8 个全过。第 2 期 4 个：重算（.xlsx、.xls、.xlsb、.ods、.xlsm）、读找改建带 `recalc`、`excel_pages` 每张表出页图。第 3 期 4 个：新建的和 Excel 存过的表上加合并、条件格式、数据验证、筛选、备注、超链接、名称、排序、填充、替换，Excel 打开不报错、算出的值对；删光备注后的部件能打开；筛好的表打印只出筛下来的行。没有弹框。
- 没跑：真实文件的批量核对；两家 App 的 `pnpm check`（没改 App）。

## 已知问题

- 1904 日期系统的工作簿：筛选、查询比日期时，存成普通数字的日期格按 1900 的序号比，可能筛错（`read::Test` 共用的，第 6 期收口时修）。
- 概况不标「读不懂的备注」（VML 不是合法 XML 的）；`excel_edit` 会拒绝增删行列。
- 改名、删名称时 `docProps/app.xml` 里的名称列表不跟着改（Excel 打开不报错，只是属性里的列表旧）。
- 用户自己的文件要修复、要密码时，Excel 的对话框会弹在用户屏幕上，引擎等到时限报 `excel_failed` / `excel_stuck`。
- 1.2.0 发版、两家换钉时要跟着改的见 `CHANGELOG.md`「App 升级要改什么」。
- 排了期的见 `ROADMAP.md`「1.2.0」，不修的见「已知局限」。

## 等站主

- **推**：本仓库 `main`（这期没有新 tag）。
- 说「开第 4 期」再开。验收：`ROADMAP.md`「用户验收清单」。

## 下一步

- 第 4 期：表格对象、透视表。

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
