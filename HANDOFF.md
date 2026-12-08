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

更新于 2026-12-08。**第 11 期做完了**（表格、图片；没发版，版本号还是 1.1.1）。第 10、11 期都在这条分支上（它接着第 9 期的 `claude/agent-engine-v1-phase-8-4e8796`，含第 8、9 期全部提交），已推上 GitHub；下一期接着在这条分支上做。约定见根 `CLAUDE.md`「四」暂时的例外。下一步是第 12 期，等站主说开。

### 这一轮做了什么

细目见 `CHANGELOG.md`「1.2.0」的「Word」第 11 期；设计 `engines/word/docs/design.md` §12.4、§12.5、§12.12，决定 `engines/word/docs/decisions/0020`（表格、题注）、`0021`（图片）。站主定的三样：列出图片并进 `word_outline`、`word_image` 只管换插删；新表格、新图的题注写成 Word 的题注域（SEQ），文档里原有题注是普通字的照写普通字；这一期不做 `track: true`。两块各由一个 Opus 子代理在自己的 worktree 里做（题注模块由表格那边先做、图片那边拣过去用），合进来后主会话写文档、跑验收。

- **`word_table`**（新）：增删行列（删的编号叫 `which`、加列的字叫 `texts`）、`set_cells` 改格子里的字、`create` 插整张新表（三线表默认、全框线、无线或文档里的表格样式，可带表题）、`delete` 删整表（要写 `was`，紧挨着的表题一起删）。新行照相邻行；三线表画在格子上的顶线、底线跟着挪；切开合并格的拒绝。
- **`word_image`**（新）：换（放进原框、照宽、按原大）、插（嵌入式、居中，可带图题）、删（只有这张图的段整段删，连图题）。只收 PNG、JPEG、GIF，别的报新的错误种类 `bad_image`；最大 50 MB。链接的外部图只列不改。
- **`word_outline`**：多一节「图片」（`data.images`：第几张、在哪段、嵌入还是浮动、大小、像素、格式、替代文字、题注……），另数图表、SmartArt、嵌入对象。
- **题注**（`src/caption.rs`）：照文档里已有的同类题注写（标签、章号、分隔符、SEQ 开关、STYLEREF），没有时写「表 1」/「图 1」加 `SEQ`；插在中间时提醒后面的编号要在 Word 里全选 F9 更新。
- 工具 14 → 16 个。没有代码审核（站主定第 8–14 期之后另开会话审）。
- 文档代理顺手查出的三处对不上，修了：`word_image` 的 `fit` 短说明补 `width`；`0021` 里 BMP 也读像素；题注找章号时正文部件不叫 `word/document.xml` 的文档拿不到标题编号（`wordcount::labels` 改成按 `main_part` 找）。

改的文件：`engines/word/` 下 `src/`（新 `caption.rs`、`table_edit.rs`、`tool_table.rs`、`images/{mod,edit,check}.rs`、`tool_image.rs`、`samples/images.rs`；改 `tools.rs`（`word_outline` 的图片一节）、`lib.rs`、`error.rs`（`BadImage`）、`create.rs`（`image_ext` 挪走）、`samples.rs`、`wordcount.rs`、`document.rs`）、`tools/`（新 `word_table.json`、`word_image.json`；改 `word_outline.json`）、`tests/`（新 `caption`、`table_edit`、`images`；改 `tools`、`real`、`word_app`）、`samples/images/`（6 个小图）、`examples/word_samples.rs`、`docs/`、`CLAUDE.md`；`skills/engine-word/SKILL.md`；根 `CHANGELOG.md`、`ROADMAP.md`、本文件。`core`、`cli`、根 `Cargo.toml`、`THIRD_PARTY.md` 没动。

### 测试

- `./scripts/check.sh`（`PDFIUM_STATIC_LIB_PATH` 指主目录的 PDFium）：core、pdf、web、word、txt、excel 全过；cli 那一步挂在我中途改的一句清单说明超过 60 字，改短后 `./scripts/check.sh word cli`：全部通过。
- 真实副本的批量核对（`ENGINE_WORD_REAL=<主目录的 local/word> cargo test --release -p engine-word --features samples --test real --test preview -- --ignored`，只读）：13 组全过。新的两组：`real_tables` 每份前三张表各改格子、加行、删行、加列、删列，再插带表题的新表、删第一张表（子代理报：做成 470 次、核对全过，不能做的 44 次都是 `not_editable`）；`real_images` 39 份有图的、220 张，每份换、插（带图题）、删各一张（子代理报：做成 122 次、没做 0 次）。
- 借本机 Word（走 core 的槽位）：`cargo test -p engine-word --features samples --test word_app -- --ignored --nocapture --test-threads 1 word_opens_edited_tables word_opens_edited_images`：两项都过。表格 16 份（样本 4 份、真实副本改过的 12 份）Word 打开不报错、每张表的行数对；图片 4 份（原样、换、插、删）都打开并导出了 PDF。
- 没跑：两家 App 的 `pnpm check`（没改 App）。

### 已知问题

- 表格：表头下线和底线一样粗的两行三线表认不出，新行照抄原来的线；格子里有图片、批注、域、套表的、切开合并格的不改（`not_editable`）。
- 图片：插在文本框（或套着文本框的段）后面不行；大小核对按 0.01 cm 比；浮动图只换、只删。
- 题注：一批里插几个带题注的，编号按同一批接着编，但插在中间时后面原有的题注不顺延（SEQ 的靠 Word 更新域，普通字的只提醒）。
- 第 10 期留下的：对比的格式差别、脚注页眉里的差别只列出，旧稿多的表格行不插回；`word_compare` 的 `items` 规矩和别的写工具不完全一样；清稿不认段落样式上的隐藏、`clean::run` 不收 `Cancel`；逐段对照看不出样式定义、页面这类格式。
- 第 9 期留下的：`word_comment` 在批注部件没有关系时不补关系；`word_revise` 核对的编号分组和写入共用 `revisions::scan`；修订上不叠修订；`word_format` 不认 Word 自己的编号写法（第 14 期）；插在中间的编号公式后面不顺延（第 12 期）。
- 作者默认 `Agent`：1.2.0 发版、两家换钉时在 `word_comment`、`word_edit`、`word_compare` 上覆盖。别的见 `CHANGELOG.md`「Word」「App 升级要改什么」。

### 等站主

- 第 8–14 期的代码审核和已知问题另开会话处理（站主定）。
- 第 8–9 期会话自己的 worktree（`claude/agent-engine-v1-phase-8-4e8796`）还留着：它的提交都在这条分支里，没推，删不删由站主定。各期子代理的 worktree 和分支合完都删了。
- 说「开第 12 期」再开。验收：`ROADMAP.md`「用户验收清单」第 10、11 期那两条。

### 下一步

- 第 12 期：模板、学术写作的域（`word_fill`；题注和编号、交叉引用、书签、超链接、脚注尾注），照 `ROADMAP.md`「1.2.0」Word 那几行；题注接着用 `src/caption.rs`。
