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

更新于 2026-12-08。**第 8 期做完了**（LaTeX 写成 Word 公式；没发版，版本号还是 1.1.1）。约定见根 `CLAUDE.md`「四」暂时的例外。下一步是第 9 期，等站主说开。

### 这一轮做了什么

细目见 `CHANGELOG.md`「1.2.0」的「Word」；设计 `engines/word/docs/design.md` §3、§12.2，决定 `engines/word/docs/decisions/0014`。站主定的三样：新工具 `word_math_edit`、字面编号加 `auto`、Markdown 默认认公式（写错的留字加提醒）。

- **LaTeX → OMML**：`math::compile`（解析成树、写成 OMML、读回自查）；用例表 120 多条写进去读回一样，另有 60 来条写不成的都报 `bad_latex`。
- **`word_math_edit`**：`insert`（独立、行内、带编号、`auto`）、`replace`、`delete`、`number`；两层核对（只有说好的段变了、公式读回一样）。
- **`word_create`**：Markdown 的 `$…$`、`$$…$$`（`\tag` 当编号）和中性文档的 `math` 写成真公式；没有公式的文档逐字节不变。
- **审核**（Opus 子代理两份）：`word_math_edit` 14 条、LaTeX 15 条，除两条只改文档（大型运算符的作用对象怎么取、空的作用对象显示占位框）外都改了代码、带测试。
- 根 `CLAUDE.md`「四」加了 worktree 的暂时例外。

改的文件：`engines/word/` 下 `src/math/`（新 `latex_read/`、`omml_write.rs`、`edit.rs`；改 `mod.rs`、`symbols.rs`）、`src/{neutral.rs,neutral/markdown.rs,create.rs,tools.rs,error.rs,lib.rs}`、`tools/{word_math_edit,word_create,word_math}.json`、`tools/schemas/neutral-doc.json`、`tests/`（新 `math_write`、`math_edit`、`create_math`、`math_cases/`；改 `tools`、`word_app`）、`docs/`、`CLAUDE.md`、`README.md`；`skills/engine-word/SKILL.md`；根 `CLAUDE.md`、`CHANGELOG.md`、`ROADMAP.md`、本文件。`core`、`cli`、根 `Cargo.toml`、`THIRD_PARTY.md` 没动（没有新依赖）。

### 测试

- `./scripts/check.sh`（`PDFIUM_STATIC_LIB_PATH` 指主目录的 PDFium）：全部通过（最后一笔代码改动之后跑的）。同时跑别的 `cargo test` 时 `core` 的 `office::tests::one_at_a_time_and_busy_after_the_wait`（计时的，这期没碰）失败过一次，单独重跑通过。
- 真实副本的公式往返（`ENGINE_WORD_REAL=<主目录的 local/word> cargo test -p engine-word --features samples --test real real_math_roundtrip -- --ignored`，只读）：读得准的 104 个公式写回去读回都一样。
- **没跑成：借本机 Word 打开**（`cargo test -p engine-word --features samples --test word_app word_opens_written_formulas -- --ignored --nocapture`，走 core 的槽位）。五份文件引擎造出来了（`local/tmp/word/word-check/math/*.docx`），Word 接了「打开」却没开出文档：它还停在更早一次验收弹出的「授权访问」对话框上（那次用的是旧的固定路径，worktree 里是新路径）。对话框要站主自己处理，处理完重跑上面那条。
- 没跑：`tests/real.rs` 里别的批量核对（这一期没碰读、润色、排版的路）；两家 App 的 `pnpm check`（没改 App）。

### 已知问题

- 带公式的段 `word_edit` 仍然改不了字；文本框、内容控件、页眉页脚、脚注里的公式和带修订的段 `word_math_edit` 不改。
- 插在中间的编号公式，后面的编号不顺延、正文里引用编号的字不跟着改（结果里提醒；自动的留给第 12 期的域）。
- LaTeX 的限制见设计稿 §12.2：`array` 列对齐一律居中；不认 `\xrightarrow`、`\textbf`、`\textit`、`\vphantom`；大型运算符的作用对象不写花括号时只取到下一个加减号或关系符号。
- `word_create`：花括号不配对的 `$$…$$` Markdown 解析器不当公式，留成字、没有提醒；行内公式不跟外面的粗体斜体；脚注里的公式不读回核对。
- 在 Word 里的样子还没看过（见上面「没跑成」）；`\xrightarrow` 没做就是因为没拿 Word 写的文件核对过它的结构。
- 1.2.0 发版、两家换钉时要跟着改的见 `CHANGELOG.md`「Word」第 8 期「App 升级要改什么」。

### 等站主

- Word 里挂着两个没打开成的窗口「polish」「created-plain」（早先那次验收让它开的 worktree 里的固定槽位，等着「授权访问」；Word 里一份文档都没开着）：请在 Word 里点「取消」关掉（不用授权），之后说一声，我重跑借 Word 的验收、看导出的 PDF。
- 推：这条分支推不推由站主定（合回 `main` 在第 14 期以后）。
- 说「开第 9 期」再开。验收：`ROADMAP.md`「用户验收清单」最后一条。

### 下一步

- 第 9 期：批注、修订（`word_comment`；读、找标出修订；写工具可以写成修订）。开工先定工具怎么拆（`decisions/0014` 里说了后面几期各自确认）。
