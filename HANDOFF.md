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

更新于 2026-12-09。**第 13 期做完了**（借本机 Word；没发版，版本号还是 1.1.1）。第 13 期的 worktree 分支已合进本地 `main`，推过、删掉了。下一步是第 14 期（排版遗留、收尾），等站主说开。

### 这一轮做了什么

细目见 `CHANGELOG.md`「Word」第 13 期；设计 `engines/word/docs/design.md` §12.6、§12.17，决定 `engines/word/docs/decisions/0026`（页图）、`0027`（借 Word 更新）。站主定的：两个新工具；`word_update` 只把结果搬回原件；没装 Word 时 `word_pages` 用快速查看出第一页。两块各由一个 Opus 子代理在自己的 worktree 里做，主会话拣回来、跑全量检查。

- **`word_pages`**（新）：借 Word 导出 PDF、engine-pdf 画页图，交回一共几页；同一份字节的 PDF 缓存着；收 .doc、.rtf、.odt；没装 Word 用快速查看出第一页。
- **`word_update`**（新）：Word 在槽位里更新 `SEQ`、目录、域、页码，引擎只把目录整段和域的结果搬回原件，别的逐字节不动，搬不了的列出来；`what: []` 只数页数；.doc、.rtf、.odt 顺便转 .docx。
- 第 12 期提醒「按 F9」的地方改成提醒用 `word_update`。新错误种类 `Error::Word`（`word_busy`、`word_stuck`、`word_failed`）。
- 工具 19 → 21 个。没有代码审核（站主定第 8–14 期之后另开会话审）。

改的文件：`engines/word/` 下 `src/`（新 `pages/`、`update/`、`tool_pages.rs`、`tool_update.rs`；改 `error.rs`、`tools.rs`、`lib.rs`、`fields/mod.rs`、`refs/plan.rs`）、`tools/`（新 `word_pages`、`word_update`；改 `word_fill`、`word_table` 的说明）、`tests/`（新 `pages`、`update`；改 `tools`、`real`、`word_app`）、`Cargo.toml`（macOS 上依赖 `engine-pdf`）、`docs/`、`CLAUDE.md`、`README.md`；`skills/engine-word/SKILL.md`；根 `CHANGELOG.md`、`ROADMAP.md`、本文件。`core`、`cli`、根 `Cargo.toml`、`THIRD_PARTY.md` 没动。

### 测试

- `./scripts/check.sh`（`PDFIUM_STATIC_LIB_PATH` 指主目录的 PDFium）：全部通过（合进来之后跑的）。
- 真实副本的批量核对（`ENGINE_WORD_REAL=<主目录的 local/word> cargo test --release -p engine-word --features samples --test real <名字> -- --ignored --nocapture --exact`，只读，44 份）：`real_pages_copies` 44 份都出了页图；`real_update_transplant` 44 份搬回后没动的部分逐字节一样，27 个目录搬上。
- 借本机 Word（走 core 的槽位，`--test word_app -- --ignored --nocapture --test-threads 1`）：`word_pages_through_word` 9 项全过（48 页的论文 12.2 秒，再要别的页走缓存 0.02 秒）；`word_updates_tocs`、`word_updates_fields` 过（过期的样本、几份真实论文，2 份 .doc 转好）。
- 没跑：两家 App 的 `pnpm check`（没改 App）。

### 已知问题

- `word_update`：原件里目录块夹着书签、批注范围或文本框的（一份真实论文的目录被书签包着、一份的 `\c` 目录在批注文本框里）不搬，列进「没搬的」；页眉页脚里每页不同的域、`HYPERLINK` 不搬；慢（一个域几十到一百多毫秒，几百个域的论文一两分钟）；Pages 文稿要先导出。
- `word_pages`：页图上不标 `word_find` 的命中；只给物理页、不给页脚上的页码；缓存不按 App 分、不设总大小上限；深色模式下快速查看给 .rtf、.odt 的缩略图是深底的。
- 本机 Word 的「显示提示」现在是关着的（可能是中途停掉的一次实测留下的）；退出 Word 再开就恢复，引擎每次打开前自己关、用完不改回。
- 第 12 期留下的：域重算不算页眉页脚里的 `SEQ`、`STYLEREF` 和每页重编的注号；`REF \r`、`\w` 的少见写法、带书签参数的 `SEQ`、复杂的 `\#`、结果里夹修订的不改（现在提醒用 `word_update`）；全文一起重算会改回手改的域结果；`word_math_edit` 新公式编号写在公式里会和 SEQ 编号重号；`word_note` 每页重编的显示号算不出；`word_ref` 不改文本框、页眉页脚、脚注里的，`show: page` 先写「?」（可再跑 `word_update`）；`word_fill` 不做条件、格式化。
- 第 9–11 期留下的：表头下线和底线一样粗的两行三线表认不出；图片插在文本框后面不行；对比的格式差别只列出、旧稿多的表格行不插回、`word_compare` 的 `items` 规矩和别的写工具不完全一样；清稿不认段落样式上的隐藏、`clean::run` 不收 `Cancel`；`word_comment` 在批注部件没有关系时不补关系；`word_revise` 核对和写入共用 `revisions::scan`；修订上不叠修订；`word_format` 不认 Word 自己的编号写法（第 14 期）。
- 作者默认 `Agent`：1.2.0 发版、两家换钉时在 `word_comment`、`word_edit`、`word_compare` 上覆盖。别的见 `CHANGELOG.md`「Word」「App 升级要改什么」。

### 等站主

- 第 8–14 期的代码审核和已知问题另开会话处理（站主定）。
- 过目 0026、0027「本机 Claude 定的」（尤其：一次最多 5 页写死；`skip` 默认跳过 `DATE`、`TIME` 这类；`HYPERLINK` 和页眉页脚里每页不同的域不搬；`what: []` 只数页数不交文件）。
- **推**：本仓库 `main`（这期没有新 tag）。
- 说「开第 14 期」再开。验收：`ROADMAP.md`「用户验收清单」第 13 期那一条。

### 下一步

- 第 14 期：排版遗留、收尾（编号公式的另两种写法；多个目录、简单域的目录、夹分节符的目录；目录条目的自动编号；四线表合计线、脚注接续等），照 `ROADMAP.md`「1.2.0」Word 那几行；做完合回 `main`，删掉 `CLAUDE.md`「四」里的暂时例外。
