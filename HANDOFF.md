# HANDOFF

更新于 2026-12-09。**第 15 期开了头、没做完**（见下面第一节）。**Excel：1.2.0 第 7 期做完了**（接 Pomelo 的 Excel、Pith 的状态行，同一期审核第 1–6 期；没发版、没打 tag，`Cargo.toml` 里还是 1.1.1）。Excel 在 1.2.0 里的事到此做完，剩第 15、16 期（接两家的 Word、排版迁移、发版）。装着的 `engine` 是 1.1.1，站主定等 1.2.0 发版再装：Pomelo 写表的新能力那之后才看得到。Word 的进度见下面「Word」一节。

## 第 15 期（进行中，2026-12-09 傍晚停在这）

**只做了**：分支清干净（三个旧 worktree、两个 Excel 分支删了，内容核对过都在 `main`；三个仓库都只剩 `main`）；八个只读的审核和摸底（Opus 子代理），结果在 `local/runs/v1.2.0/phase15/`（不进 Git）：`word-features`、`word-tools`、`word-code`、`word-docs-known`、`pomelo-muse`、`pomelo-p1-3`、`recon-pomelo`、`recon-pith`。**代码一行没动**，`check.sh` 这一轮没跑。

**审核结论**（细目看上面的文件）：

- 功能：第 8–14 期 41 项都实现、都有测试；缺的是清单和 CHANGELOG 没写全（`word_outline` 的修订、题注、书签等四节，第 14 期目录的行为变化）。
- 工具：21 个的分工合理，不合并、不改工具名。要修：六个写工具的 `ops` 不拒未知字段（写错名字悄悄不生效）；`not_docx` 的建议指着不存在的 `ppt_read`；用户说的「表 2」是题注号、引擎要全文第几个，`word_table` 不核对会改错表；「接受全部修改」会被 `word_clean` 吸走；.doc 转 .docx 藏在 `word_update` 里。1.2.0 新工具里几个参数叫法不统一（`text` / `quote`、`kind` / `in`、`index`、`after`、`author`、`style`），没发版，这期改。
- 代码：没有 `unsafe`、没有 TODO；死代码两处；重复的小函数多（XML 转义 5 份、`find_nth` 4 份、roxmltree 小函数 21 份）；`patch.rs` 37 处过期的 `allow(dead_code)`；十一个写入入口不收 `Cancel`。
- 文档：`toolkit.md`（45 KB，还停在 v0.4）、`design.md` §12 照 Excel 的范本重写；本文件和 `ROADMAP.md`、word `README.md` 有过期的话。
- 已知问题：六条能便宜地修（`clean` 收 `Cancel`、段落样式上的隐藏、`word_comment` 补关系、`word_math` 读中间有字的编号、两行三线表、天干和大写中文编号）；`word_math_edit` 和 SEQ 重号、`word_revise` 核对和写入共用 `scan` 是中等；其余挪进 `ROADMAP.md`「已知局限」。
- Pomelo 2.1.0：P1–P3 和 Excel 换引擎没有严重问题（一条中：确认命令没防重入，点两次会存两份）。**Muse（P4、P5）现在不能接真数据**：「允许」可以被公网上任何人冒充（授权码经谁都能轮询的 `/authorize/status` 交回）、弹窗能被刷；另有 `--overwrite-dns`、撤销的授权重启后复活等五条中等的。

**站主定的**（12-09）：

- Pomelo：柚子给七个 Word 写工具（`word_edit`、`word_create`、`word_table`、`word_comment`、`word_revise`、`word_fill`、`word_image`），都只出确认卡片。
- Pith：**规则 4 改了**：只有 Word 正开着的那份改之前给看（逐段前后对照的改动卡；点头时 Word 还开着这份就先不写，关了再点），其余的模型直接改，留一键撤销的入口。调研报告导出这期就换成 engine-word，图（PNG）加数据表。
- Pomelo 的 Muse：登录加固用「连接窗口 + 配对码」（只在站主点「连接」后的 2 分钟里接受一次登录，弹窗和等待页显示同一个 4 位码，回调只认 Muse 的）；规则仍和本机 Agent 共用「发给 MCP」那套，第一次打开 Muse 开关时列出会给出去的模块、确认一次。

**本机 Claude 替站主选的**（照 Excel 第 7 期的先例，站主过目）：借本机 Word 的两个工具只在真的运行方式里给；作者名 Pomelo 用「柚子」、Pith 用「Pith」；旧的 `pomelo_word` 拿掉（装着的 `engine` 是 1.1.1 时柚子对 Word 只能读，和 Excel 一样）；「保存为 Word」、速查卡的样子调成和今天一样；Seeker 的内置模板不变、换成 `word_fill` 的 `lines`；见字如面的导出 Word 这期不换；Pith 算补丁 2.0.5；引擎给 Word 写工具的 `items` 补 `op`、`index`（卡片能逐项去勾）。

**接着做**（先引擎、后两家，每块一个 Opus 子代理，合回后跑 `check.sh`）：

1. 引擎：工具清单和参数（上面「工具」那条，加 `items` 的 `op`、`index`、`0018` 末尾的统一标记和图片按名字走清单）；六条已知问题和 `Cancel`；代码清理；文档重写。
2. Pomelo（2.1.0）：Word 换引擎（`recon-pomelo.md`）；Excel 卡片防重入和几条小的；Muse 的加固。
3. Pith（2.0.5）：新工具的接线（`word_compare`、`word_image` 的路径、`word_pages`、状态行）；Word 开着时的对照卡；报告导出换引擎；改它的规则 4。
4. 云端画布画 engine-word 示意图；收尾。

## Excel 这一轮做了什么

细目见 `CHANGELOG.md`「1.2.0」第 7 期；决定、审核结论、替站主选的、留给站主定的都在 `engines/excel/docs/decisions/0018`（请过目）；两家现在怎么接见 `engines/excel/docs/toolkit.md`「两家怎么接」。主会话统筹，重活派 Opus 子代理：先五个只读的审核（功能、工具分工、代码、文档、已知问题），再修（已知问题、工具清单各一个 worktree，合回后代码清理、文档清理各一个），Pomelo 后端、前端各一个。

- **审核第 1–6 期**：功能都做了，只缺几处测试（补了，没测出新 Bug）；十二个工具的名字和分工不改，改的是会让模型用错的参数和说明；代码、文档各清了一遍。
- **修了九条已知问题**：三维引用只挡跨度里的表；条件格式里日期样子的值按日期比；借 Excel 的副本去掉 `fileSharing`；等着刷新的透视表在读、算、出页图时说一句；带拍摄方向的照片提醒；超链接 `location` 里的结构化引用跟着改；概况标「读不懂的备注」；名称改名、删除时 `docProps/app.xml` 跟着改；模拟运算表的输入格跟着挪。
- **工具清单**：五个改的工具收顶层 `sheet`，`excel_find` 收 `sheet`，`excel_format` 的行列也收 `3-5`、`B-D`；出错建议取被调工具自己清单里的；清单、SKILL 里和代码矛盾的话改掉。
- **代码**：删死代码、合并写入器和核对两侧各自重复的小函数（净少五百多行，行为不变）；`edit/ooxml/notes.rs` 改名 `warnings.rs`。
- **文档**：`toolkit.md` 不再重复清单；`design.md` 节号理顺（借 Excel 是 §11）；`CHANGELOG.md`「1.2.0」按共用、Excel、Word 分组；做完的 `docs/plans/word.md` 删了。
- **Pomelo**（并进它的 2.1.0）：柚子写表换成引擎的七个工具，自己的实现退场；确认卡片一回一张、里面分步，确认时从原文件重放，只有最后一步能去勾；`excel_calc`、`excel_pages`、`recalc` 只在真的运行方式里给；读附件里的表改用编进去的 `engine-excel`（钉 `v1.1.1`）；以前附上的表格下次用到时重新抽成物理行号。
- **Pith**（2.0.4）：`excel_calc`、`excel_pages` 的状态行；`excel_pages` 只给看得了图的模型；`excel_image` 的 `path` 当项目里的文件；插件说明。

提交：`d607a14`（工具清单）、`82224df`（已知问题）、`412d840`、`c8601a3`（两句提示、格式）、`168d043`（文档）、`77032bc`（代码清理）、`432fb9b`（决定、路线图）、本轮收尾一笔（HANDOFF）。

## Excel 测试

- `./scripts/check.sh`：全部通过（代码清理合回以后跑的，17 种配置）。跑的时候别和别的大编译挤在一起：内存吃紧时测试进程会被系统杀掉（不是断言失败），本机识别的测试会超时。
- 两家 App：见它们各自的 `HANDOFF.md`。Pomelo 的卡片测试真调引擎，装着的 `engine` 是旧的时跳过，用 `ENGINE_BIN` 指新构建的 `engine` 才真跑。
- 真 Excel 的验收：`cargo test -p engine-excel --features samples --test office_known -- --ignored --test-threads=1`，3 个都过（2026-12-09，站主同意后跑；结论在 `0018`「真 Excel 验的三样」）。
- 没跑：以前各期的真 Excel 验收没重跑、真实文件批量核对（`tests/real.rs`，这一期修的九条都带生成样本的测试，没在真实副本上重跑）。

## Excel 已知问题

- 留着的都在 `ROADMAP.md`「已知局限」和 `0018`「没做的、留给站主定的」：跨度里的三维引用仍拒绝增删行列；带拍摄方向的照片只提醒不转正；图片按 96 DPI 算大小；条件格式指着不存在的 `dxfId` 的文件加规则时核对拦下（样本 `budget.xlsx` 就是这样）；`excel_edit` 读整份模型仍是大表上最贵的一步。
- 没有备注部件、只有 `legacyDrawing` 的 VML 读不懂的表：概况不标，改的时候拒绝。`excel_table` 新建透视表时新建的工作表不进 `docProps/app.xml`（Excel 打开会自己补）。
- Pomelo 提的三个接口缺口记在 `0018` 末尾，接 Word 时一起看。

## Excel 等站主

- 过目 `0018`「替站主选的」（尤其：一回只改一个文件、只有最后一步能去勾、确认时从原文件重放、认新版 `engine` 的办法）和「没做的、留给站主定的」。
- **推**：本仓库 `main` 先推（没有新 tag），再推 Pomelo、Pith。

## Excel 下一步

- 第 15 期：接两家的 Word。第 16 期：排版迁移、发 `v1.2.0`、重装 `engine`、两家改钉（Pomelo 多一个 `engine-excel`）；那时走 `ROADMAP.md`「用户验收清单」第 7 期。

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
