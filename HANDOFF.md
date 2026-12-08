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

## Word（第 8–14 期；每期在自己的 worktree 分支上做，做完合回 `main`）

更新于 2026-12-08。**第 12 期做完了**（模板、学术写作的域；没发版，版本号还是 1.1.1）。第 8–11 期的两条 worktree 分支已合进本地 `main` 并删掉（连远端的 `claude/agent-engine-v1-phase-10-fc28e9`）；第 12 期也合进了本地 `main`。下一步是第 13 期（借本机 Word），等站主说开。

### 这一轮做了什么

细目见 `CHANGELOG.md`「Word」第 12 期；设计 `engines/word/docs/design.md` §12.13–§12.16，决定 `engines/word/docs/decisions/0022`（照模板填）、`0023`（脚注尾注）、`0024`（域重算）、`0025`（题注、书签、交叉引用、超链接）。站主定的：三个新工具；引擎自己重算域的结果；`word_fill` 两种填法都认。四块各由一个 Opus 子代理在自己的 worktree 里做，主会话拣回来、合冲突、跑验收。

- **`word_fill`**（新）：`values` 填 `{{key}}` 占位、`{{#key}}…{{/key}}` 区块（一段里、跨段、表格行，可套）、内容控件；或 `lines` 照模板第 N 段的样子写一串行（Pomelo Seeker 现在的写法，第 15 期 Seeker 换引擎直接用）。
- **`word_note`**（新）：脚注尾注的加、整条换字、删，结果给 Word 显示的号。
- **`word_ref`**（新）：给已有的表、图补题注、删题注；书签；交叉引用（题注、书签、脚注）；超链接加改删。`word_outline` 多四节。
- **域重算**（`fields`）：`SEQ`、`REF`、`NOTEREF`、题注里的 `STYLEREF` 的结果引擎算好；六个写工具插在中间后面都顺延，不再提醒 F9。
- **借 Word 实测后主会话改的三处**（`0024`「借 Word 实测后改的」）：脚注编号格式只认分节里的（Word 不管 `settings.xml` 里的 `numFmt`，`word_note` 的 `shown` 一起改）；`\p` 单用时中文写「见上方 / 见下方」；书签不在的错误字 Word 照界面语言写，验收两边都是错误字算对。另修了两个测试里的 AppleScript（`before` / `after` 是保留字、超链接要写 `hyperlink objects`）。
- 工具 16 → 19 个。没有代码审核（站主定第 8–14 期之后另开会话审）。

改的文件：`engines/word/` 下 `src/`（新 `fill/`、`notes/`、`fields/`、`refs/`、`tool_fill.rs`、`tool_note.rs`、`tool_ref.rs`、`samples/{fill,notes,fields,refs}.rs`；改 `caption.rs`、`table_edit.rs`、`tool_table.rs`、`images/edit.rs`、`tool_image.rs`、`math/edit.rs`、`wordcount.rs`、`tools.rs`、`lib.rs`、`samples.rs`）、`tools/`（新 `word_fill`、`word_note`、`word_ref`；改 `word_table`、`word_image`、`word_math_edit`）、`tests/`（新 `fill`、`notes`、`field_refresh`、`refs`；改 `tools`、`caption`、`table_edit`、`images`、`math_edit`、`real`、`word_app`）、`examples/word_samples.rs`、`docs/`、`CLAUDE.md`、`README.md`；`skills/engine-word/SKILL.md`；根 `CHANGELOG.md`、`ROADMAP.md`、本文件。`core`、`cli`、根 `Cargo.toml`、`THIRD_PARTY.md` 没动。

### 测试

- `./scripts/check.sh`（`PDFIUM_STATIC_LIB_PATH` 指主目录的 PDFium）：全部通过（最后一处改动之后跑的）。
- 真实副本的批量核对（`ENGINE_WORD_REAL=<主目录的 local/word> cargo test --release -p engine-word --features samples --test real <名字> -- --ignored --nocapture --exact`，只读，44 份）：`real_fields` 算了 216 处域、和 Word 存的结果不一样 0 处；`real_notes` 做成 96 次、没做 0；`real_fill` 44 份填回去都对；`real_refs` 做成 170 次、没做 2 次（文本框里的表格、超链接，`not_editable`）；`real_tables` 470 / 44（`not_editable`），`real_images` 122 / 0（重跑，接了重算以后）。
- 借本机 Word（走 core 的槽位）：`cargo test -p engine-word --features samples --test word_app -- --ignored --nocapture --test-threads 1 word_agrees_with_refreshed_fields word_opens_edited_notes word_opens_filled_templates word_opens_edited_refs word_opens_edited_tables word_opens_edited_images`：六项全过。Word 逐个更新 46 个域，结果和引擎算的一样（第一次跑 3 处不一样，见上）；脚注 16 份、表格 16 份、图片 4 份、模板 3 份、交叉引用和超链接 4 份 Word 都打开、数对。
- 没跑：两家 App 的 `pnpm check`（没改 App）。

### 已知问题

- 域重算：页眉页脚里的 `SEQ`、`STYLEREF`，每页重编的注号，`PAGEREF`、页码、目录不算（第 13 期借 Word）；`REF \r`、`\w` 的少见写法、带书签参数的 `SEQ`、复杂的 `\#`、结果里夹着修订的不改，提醒 F9。全文一起重算，用户手改过的域结果会被改回（列在 `data.fields`）。`\p` 和编号一起用、`NOTEREF \p`、settings 里的起始号没借 Word 实测。
- `word_math_edit` 插的新公式编号仍写在公式里（`\tag`），和文档里 SEQ 编号的公式混着会重号（只提醒）。
- `word_note`：删了被 `NOTEREF` 指着的脚注，那处显示旧号（只提醒）；每页重新编号的显示号算不出。
- `word_ref`：文本框、页眉页脚、脚注里的不改；`show: page` 先写「?」；只给嵌入式图片补题注。
- `word_fill`：不做条件、格式化这类模板语言，占位里不写图片表格，不改内容控件的数据绑定，`lines` 不写进表格、文本框、页眉页脚。
- 第 9–11 期留下的：表头下线和底线一样粗的两行三线表认不出；图片插在文本框后面不行；对比的格式差别只列出、旧稿多的表格行不插回、`word_compare` 的 `items` 规矩和别的写工具不完全一样；清稿不认段落样式上的隐藏、`clean::run` 不收 `Cancel`；`word_comment` 在批注部件没有关系时不补关系；`word_revise` 核对和写入共用 `revisions::scan`；修订上不叠修订；`word_format` 不认 Word 自己的编号写法（第 14 期）。
- 作者默认 `Agent`：1.2.0 发版、两家换钉时在 `word_comment`、`word_edit`、`word_compare` 上覆盖。别的见 `CHANGELOG.md`「Word」「App 升级要改什么」。

### 等站主

- 第 8–14 期的代码审核和已知问题另开会话处理（站主定）。
- 过目 0022–0025「本机 Claude 定的」（尤其：`values` 和 `lines` 一次只给一种；布尔值填成 `true` / `false`；全文一起重算会改回手改的域结果；`word_ref` 的 `to.caption` 写「图 3」或段号）。
- **推**：本仓库 `main`（这期没有新 tag）。
- 说「开第 13 期」再开。验收：`ROADMAP.md`「用户验收清单」第 12 期那一条。

### 下一步

- 第 13 期：借本机 Word（`word_pages` 页图；更新目录、页码和所有域；数页数；.doc 转 .docx），照 `ROADMAP.md`「1.2.0」Word 那几行；页码、`PAGEREF` 接着补进 `fields` 的「要排版的」。
