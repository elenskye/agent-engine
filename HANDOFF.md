# HANDOFF

更新于 2026-12-08。**Excel：1.2.0 第 6 期做完了**（Excel 收口；没发版、没打 tag，`Cargo.toml` 里还是 1.1.1）。Excel 的 1.2.0 几期（第 2–6 期）到此做完，下一步是第 7 期（接 Pomelo 的 Excel），等站主说开。装着的 `engine` 是 1.1.1，没重装：新工具等 1.2.0 发版、两家 App 换钉以后一起上。Word 的进度见下面「Word」一节。

## Excel 这一轮做了什么

细目见 `CHANGELOG.md`「1.2.0」第 6 期；决定 `engines/excel/docs/decisions/0017`（「替站主选的」和「实现时补定的」是这一轮替站主选的，请过目），做法 `engines/excel/docs/design.md` §7.9。分四块：块 1 主会话派一个 Opus 子代理先做、提交；块 2、3 两个子代理在各自的 worktree 里并行，主会话合回；最后一块真实文件全量核对和文档。按站主要求没派审核子代理。

- **`items`**：七个改文件的工具结果里每处一条（`op`、`index`、`follow`、`kind`、`sheet`、`at`、`before`、`after`、`count`、`status` ok / warning / rejected、`notes`、`text`），和 `preview`、`rejected`、`warnings` 并存，给第 7 期 Pomelo 的确认卡片用；请求、结果的 Rust 类型都能序列化（新 `CreateRequest`）。
- **同一张表一批里能既增删行又增删列**（CSV、TSV 也放开）。
- **复制工作表**带图表（改指新表）、图片（共用图片数据）、备注、表格对象（改名「明细2」）；透视表、新式批注、控件、切片器等仍拒绝。
- **`.xlsm`**：删表、复制表借真 Excel 验过（两份公开测试文件，`local/excel/xlsm/`，站主同意下载）：宏禁用时打得开、别的模块代码不变，放行并提醒「表模块里的宏不跟着删 / 复制」。
- **命名空间前缀**（`x:`）的工作表能改；新图里表名的引号和格子公式统一（汉字表名不加）；**1904** 日期系统上建透视表的核对修了。
- **核对补盲点**：列宽、条件格式和数据验证的公式、图表除引用外不变；没动的表跳过逐格比。
- **大表**（14 MB）：设一整列 6.8 → 3.7 秒、改 3 格 6.7 → 3.5 秒、加一行 8.6 → 4.8 秒，别的都在 5 秒内（0017「大表量下来」）。
- **真实文件全量核对**（`tests/real.rs` 的 `real_writes`）：29 份文件、337 次改动，255 次交出文件、82 次有原因地拒绝，没有崩溃和核对失败；找出并修了 5 个 Bug（多表公式的排序和填充、复制带内部链接的 drawing、表格对象筛选按钮、图表页、UTF-16 的 customXml），每个带生成样本的测试。
- **文档**：design、toolkit、README、Excel 的 `CLAUDE.md`、SKILL 合了一遍；0008、0011、0012 里被后来改掉的说法标了「见 …」。

提交：`dff1aca`（块 1）、`d7e26e3`（块 2）、`719a167`（块 3）、`f12479f`（真实文件、文档）、本轮收尾一笔（HANDOFF、ROADMAP）。

## Excel 测试

- `./scripts/check.sh`：全部通过（最后一块做完以后跑的）。
- 真 Excel（`ENGINE_EXCEL_REAL` 指 `local/excel`，`cargo test -p engine-excel --features samples --test office --test office_objects --test office_tables --test office_visuals --test office_wrap --test office_xlsm -- --ignored --test-threads=1`，站主同意后跑的）：21 个全过，第 2–6 期一起；没有弹框。
- 真实文件批量核对（`cargo test -p engine-excel --features samples --test real -- --ignored --test-threads=1`）：8 个全过，报告 `local/excel/real-report.txt`。
- 没跑：两家 App 的 `pnpm check`（没改 App）。

## Excel 已知问题

- `excel_edit` 读整份模型仍是大表上最贵的一步（1–2 秒）；大部件压缩低一档，文件比原来的第 6 档大一成多（0017「已知」）。
- 条件格式「按格子的值比」写成日期字时照文字比，日期格子比不上（0017「已知」）。
- `.xlsm` 删表后表模块留在 VBA 工程里、复制的表没有模块；用户启用宏后 Excel 怎么处理没验。
- 跨几张表的公式（`SUM(一:三!C5)`）挡增删行列和改了跨度的表操作。
- 第 4、5 期的：分组项和部分总计表头 Excel 刷新时按界面语言重写；`excel_read`、`excel_calc`、`excel_pages` 不刷新用户文件里原来就等着刷新的透视表；改列名、改表格名、删表格时超链接 `location` 里的结构化引用不跟着改；不看 JPEG 的 EXIF 方向。
- 概况不标「读不懂的备注」；改名、删名称时 `docProps/app.xml` 里的名称列表不跟着改。
- 用户自己的文件要修复、要密码时，Excel 的对话框会弹在用户屏幕上，引擎等到时限报 `excel_failed` / `excel_stuck`。
- 1.2.0 发版、两家换钉时要跟着改的见 `CHANGELOG.md`「App 升级要改什么」；不修的见 `ROADMAP.md`「已知局限」。

## Excel 等站主

- 过目 0017「替站主选的」「实现时补定的」（尤其：`items` 和预览并存、勾选单位是请求里的一项；复制表时表格对象改名、图片共用数据；`.xlsm` 放行并提醒）。
- **推**：本仓库 `main`（没有新 tag）。
- 说「开第 7 期」再开（动 Pomelo：开工时列出给 Pomelo 加功能、改看得见的行为的几处给站主看）。

## Excel 下一步

- 第 7 期：接 Pomelo 的 Excel（柚子写表换成引擎，确认卡片用 `items`）；Pith 新工具的状态行和插件说明。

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
