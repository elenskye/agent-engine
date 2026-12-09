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

## Word（第 8–14 期，都已合回 `main`）

更新于 2026-12-09。**第 14 期做完了**（排版遗留、收尾；没发版，版本号还是 1.1.1）。Word 的几期（第 8–14 期）到此做完；第 14 期的 worktree 分支已合进本地 `main`，推过、删掉了；根 `CLAUDE.md`「四」里 Word 在 worktree 上做的暂时例外已删。下一步是动 App 的第 15 期（接两家的 Word），等站主说开。

### 这一轮做了什么

细目见 `CHANGELOG.md`「Word」第 14 期；设计 `engines/word/docs/design.md` §12.7（v0.5 定的「做的」，这期照它做），决定 `engines/word/docs/decisions/0028`（编号公式）、`0029`（目录）、`0030`（四线表合计线、接续分隔线、摘要字数）。三块各由一个 Opus 子代理在自己的 worktree 里做，主会话拣回来、合冲突、跑全量核对和借 Word 的验收。

- **编号公式**：多认两个公式中间有字的、手打点线的；Word 自己的编号写法认出来、不改。
- **目录**：几个正文目录都更新；简单域的换成复杂域；夹分节符的照更新；条目带标题的自动编号（`numbering.rs` 从 `wordcount.rs` 抽出来共用）。借 Word 发现并修了几处旧问题（`\f`、`\b` 目录不再排；`\o` 不带 `\u` 认基于标题 N 的样式；目录域开头、结尾那段的标题不再漏）。
- **小项**：四线表合计线粗细能写进规范；接续分隔线跟着分隔线改；摘要字数可选 Word 的算法。
- 规范没写新字段时排出来和原来逐字节一样。**两处行为变了**（写进 CHANGELOG「App 升级要改什么」）：写了 `footnote_separator` 的接续分隔线现在跟着改；几个目录现在都更新。
- 没有代码审核（站主定第 8–14 期之后另开会话审）。

改的文件：`engines/word/` 下 `src/`（新 `numbering.rs`、`samples/{equations,tocs,abstract_count}.rs`；改 `equations.rs`、`toc.rs`、`wordcount.rs`、`structure.rs`、`format.rs`、`checks.rs`、`spec.rs`、`report.rs`、`verify.rs`、`verify_extras.rs`、`verify_structure.rs`、`tools.rs`、`lib.rs`、`samples.rs`）、`tools/`（`word_check`、`word_format`、`schemas/format-spec.json`）、`tests/`（新 `equations`、`toc`、`format_rules`；改 `extras`、`schemas`、`tools`、`real`、`word_app`）、`docs/`；`skills/engine-word/SKILL.md`；根 `CLAUDE.md`、`CHANGELOG.md`、`ROADMAP.md`、本文件。`core`、`cli`、根 `Cargo.toml`、`THIRD_PARTY.md` 没动。

### 测试

- `./scripts/check.sh`（`PDFIUM_STATIC_LIB_PATH` 指主目录的 PDFium）：全部通过（三块合进来之后跑的）。
- 真实副本全量核对（`ENGINE_WORD_REAL=<主目录的 local/word> cargo test --release -p engine-word --features samples --test real -- --ignored --test-threads 1`）：18 项全过（`real_format` 和 Pith 逐字节一样；`real_extras` 14 份全过；`real_word_count` 不变；`real_math_roundtrip` 104 / 104；别的各期照旧）。
- 借本机 Word（`--test word_app --test word_review --test toc -- --ignored --test-threads 1`；旧的授权路径用 `ENGINE_WORD_CHECK_DIR` 指主目录的 `local/word/word-check/`）：26 项全过，含新的 `word_lays_out_numbered_equations`（9 处编号离版心右边不到 0.5 磅）、`word_agrees_with_toc_entries`（15 份 482 条目录条目和 Word 更新的一样）、`word_draws_total_rules_and_separators`，以及第 8–13 期的批注成串、修订、对比、表格、图片、公式、模板、页图、更新域。第一遍连着跑时 `word_creates_from_real_files`（两份 700 段的论文 300 秒没做完）、`word_draws_total_rules_and_separators`（一次「Word 里没有这份文档」）没过，单独重跑都过；是 Word 连跑太久变慢，不是代码。
- 没跑：两家 App 的 `pnpm check`（没改 App）。

### 已知问题

- 编号公式：点线的只在合成样本上验过（南开那 2 处在文本框里，照旧不排）；`word_math` 读不出中间有字的编号；Word 自己写法缺 `m:maxDist` 的只提醒；编号在下一段、表格排的再夹字或点线的不认。
- 目录：Word 自己更新目录时会删掉目录里的分节符，之后 `word_update` 搬不了那个目录（列进「没搬的」）；条目的靠左制表位是估的；天干、大写中文数字这类编号不写（提示里说）；只放文本框或占位域的标题不出条目（Word 出一条空的）；英文界面的 Word 不认 `\t "标题 N"`。
- 接续分隔线在 Mac 版 Word 导出的 PDF 上看不出（跨页脚注上面画的也是分隔线），改读 Word 另存的 XML 验。
- 第 13 期留下的：`word_update` 目录块夹书签、批注范围、文本框的不搬，页眉页脚里每页不同的域和 `HYPERLINK` 不搬，慢；`word_pages` 不标命中、只给物理页。本机 Word 的「显示提示」是关着的（退出 Word 再开恢复）。
- 第 12 期留下的：域重算不算页眉页脚里的 `SEQ`、`STYLEREF` 和每页重编的注号，少见写法提醒用 `word_update`；全文一起重算会改回手改的域结果；`word_math_edit` 新公式编号写在公式里会和 SEQ 编号重号；`word_ref` 不改文本框、页眉页脚、脚注里的，`show: page` 先写「?」；`word_fill` 不做条件、格式化。
- 第 9–11 期留下的：表头下线和底线一样粗的两行三线表认不出；图片插在文本框后面不行；对比的格式差别只列出、旧稿多的表格行不插回、`word_compare` 的 `items` 规矩和别的写工具不完全一样；清稿不认段落样式上的隐藏、`clean::run` 不收 `Cancel`；`word_comment` 在批注部件没有关系时不补关系；`word_revise` 核对和写入共用 `revisions::scan`；修订上不叠修订。
- 作者默认 `Agent`：1.2.0 发版、两家换钉时在 `word_comment`、`word_edit`、`word_compare` 上覆盖。别的见 `CHANGELOG.md`「Word」「App 升级要改什么」。

### 等站主

- 第 8–14 期的代码审核和已知问题另开会话处理（站主定）。
- 过目 0028–0030「本机 Claude 定的」（尤其：中间有字的门槛每处最多 6 个字；点线只认四个字；接续分隔线默认跟着改；`\f`、`\b` 目录不再排；规范里的数法叫 `abstract_zh_chars_method`、放顶层）。
- **推**：本仓库 `main`（这期没有新 tag）。
- 说「开第 15 期」（或 Excel 的第 7 期）再开。验收：`ROADMAP.md`「用户验收清单」第 14 期那一条。

### 下一步

- 第 15 期：接两家的 Word（Pomelo 的 `word.rs`、保存为 Word、Seeker 照模板写简历换成引擎；Pith 改论文前用修订或前后对照给用户看），照 `ROADMAP.md`「1.2.0」App 那几行；动 App 前读它的 `CLAUDE.md`，给 App 加功能、改站主看得见的行为的那几处先列出来问站主。
