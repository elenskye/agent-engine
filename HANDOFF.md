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
