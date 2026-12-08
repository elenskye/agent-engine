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

## Word（worktree 分支 `claude/agent-engine-v1-phase-10-fc28e9`，第 8–14 期，做完合回 `main`）

更新于 2026-12-08。**第 10 期做完了**（对比、预览、清稿；没发版，版本号还是 1.1.1）。这条分支接着第 9 期的 `claude/agent-engine-v1-phase-8-4e8796`（含第 8、9 期全部提交），已推上 GitHub；下一期从这条分支接着做。约定见根 `CLAUDE.md`「四」暂时的例外。下一步是第 11 期，等站主说开。

### 这一轮做了什么

细目见 `CHANGELOG.md`「1.2.0」的「Word」第 10 期；设计 `engines/word/docs/design.md` §12.9–§12.11，决定 `engines/word/docs/decisions/0017`（对比）、`0018`（清稿）、`0019`（逐段对照）。站主定的三样：对比以新稿为底、只比字；清稿默认全部接受修订；逐段前后对照每次都给。三块各由一个 Opus 子代理在自己的 worktree 里做，合进来后由主会话接线。

- **`word_compare`**（新）：两份 .docx 对比，交回以新稿为底、差别写成修订的文档和改动清单（`data.items`）。段按字对齐（Myers + 相似度 ≥ 0.5 配成「改了」），段内按字和词；表格逐行逐格；碰到域、公式、图的段整段换写。格式差别、脚注页眉里的差别、旧稿多的表格行只在清单里列出。
- **`word_clean`**（新）：修订（默认全部接受，可 `reject`、`keep`）、批注全删、隐藏文字去掉、作者和元数据清掉、开「存盘时去掉个人信息」，各项可选；`title: true` 另清标题、主题、关键词。
- **所有写工具**（`word_create`、`word_edit`、`word_format`、`word_style`、`word_math_edit`、`word_comment`、`word_revise`、`word_clean`）：`check_only: true` 照样生成并核对、不交文件；结果 `data.items` 是逐段前后对照（最多 200 条，文字里列前 20 段）。共用的在 `src/preview.rs`（`preview::deliver`）。`word_compare` 的 `items` 是它自己的改动清单。
- 工具 12 → 14 个。没有代码审核（站主定第 8–14 期之后另开会话审）。

改的文件：`engines/word/` 下 `src/`（新 `compare/`、`clean.rs`、`verify_clean.rs`、`preview.rs`、`tool_compare.rs`、`tool_clean.rs`、`samples/{compare,clean}.rs`；改 `tools.rs`、`lib.rs`、`samples.rs`、`revise.rs`（加 `apply_with`）、`verify_revisions.rs`（加 `view_with`）、`comments.rs`）、`tools/`（新 `word_compare.json`、`word_clean.json`；7 个写工具加 `check_only`、`items`）、`tests/`（新 `compare`、`clean`、`preview`；改 `tools`、`real`、`word_app`）、`examples/word_samples.rs`、`docs/`、`CLAUDE.md`；`skills/engine-word/SKILL.md`；根 `CLAUDE.md`（暂时的例外不再写死分支名）、`CHANGELOG.md`、`ROADMAP.md`、本文件。`core`、`cli`、根 `Cargo.toml`、`THIRD_PARTY.md` 没动。

### 测试

- `./scripts/check.sh`（`PDFIUM_STATIC_LIB_PATH` 指主目录的 PDFium）：全部通过；之后改了清单和文档，又跑 `./scripts/check.sh word cli`：全部通过。
- 真实副本的批量核对（`ENGINE_WORD_REAL=<主目录的 local/word> cargo test --release -p engine-word --features samples --test real --test preview -- --ignored`，只读）：11 组全过（第 9 期没过的那组这次也过了）。新的三组：`real_compare` 44 份，每份改一段、删一段、加一段后对比，全部接受 = 新稿、全部拒绝 = 旧稿，没写成修订的 0 处；`real_clean` 44 份清了 43 份、1 份本来就干净，没有失败；`real_preview_timing` 每份和自己比都是 0 条，最慢 75 ms。
- 借本机 Word（走 core 的槽位）：`cargo test -p engine-word --features samples --test word_app -- --ignored --nocapture --test-threads 1 word_opens_compared_files word_opens_cleaned_files`：两项都过。对比结果 Word 数到的修订 15、4 条；清过的 4 份打开后批注、修订都是 0（`keep` 的那份照留 2 条修订）。
- 没跑：两家 App 的 `pnpm check`（没改 App）。

### 已知问题

- 对比：格式差别不写成格式修订；脚注、尾注、页眉页脚、文本框里的差别只列出；旧稿多的表格行、整张没了的表格不插回；段的移动算一删一加；表格在末尾这类位置，全部拒绝会多一个空段（清单里写明）。`items` 的规矩和别的写工具不完全一样（删掉的段 `para` 是它插在新稿第几段前，`kind` 多 `format`、`unmarked`，没有 200 条上限）。
- 清稿：段落样式、文档默认上的隐藏不认；域、公式、文本框、修订里的隐藏字不动（提醒）；`clean::run` 不收 `Cancel`。
- 逐段对照：样式定义、页面、字号行距这类不在段里的格式看不出，`word_style`、`word_format` 的对照多半是空的；格式只看粗体、斜体、下划线；`check_only` 时 `word_edit track` 的文字仍写「写成了修订」。
- 第 9 期留下的照旧：`word_comment` 在批注部件没有关系时不补关系；`word_revise` 核对的编号分组和写入共用 `revisions::scan`；修订上不叠修订；带公式的段的几处限制；`word_format` 不认 Word 自己的编号写法（第 14 期）；插在中间的编号公式后面不顺延（第 12 期）。
- 作者默认 `Agent`：1.2.0 发版、两家换钉时在 `word_comment`、`word_edit`、`word_compare` 上覆盖 `author` 的默认值。别的见 `CHANGELOG.md`「Word」「App 升级要改什么」。

### 等站主

- 第 8–14 期的代码审核和已知问题另开会话处理（站主定）。
- 第 8、9 期的子代理 worktree 和分支已删。第 8–9 期会话自己的 worktree（`claude/agent-engine-v1-phase-8-4e8796`）还留着：它的提交都在这条分支里，没推，删不删由站主定。第 10 期三个子代理的 worktree（`.claude/worktrees/agent-*`）也还留着，改动都已合进来。
- 说「开第 11 期」再开。验收：`ROADMAP.md`「用户验收清单」第 10 期那一条。

### 下一步

- 第 11 期：表格、图片（照 `ROADMAP.md`「1.2.0」Word 那几行）。
