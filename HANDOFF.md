# HANDOFF

更新于 2026-12-09。**1.2.0 第 15 期做完了**（接两家的 Word，同一期审核第 8–14 期；没发版、没打 tag，`Cargo.toml` 里还是 1.1.1）。剩第 16 期（排版迁移、发 `v1.2.0`），等站主说开。装着的 `engine` 是 1.1.1，站主定等 1.2.0 发版再装：两家改 Excel、Word 的新能力那之后才看得到。三个仓库都只有 `main`，没有别的分支和 worktree。

## 第 15 期做了什么

细目见 `CHANGELOG.md`「1.2.0」第 15 期；决定、审核结论、替站主选的、留给站主定的都在 `engines/word/docs/decisions/0031`（请过目）；两家怎么接见 `engines/word/docs/toolkit.md`「两家怎么接」。主会话统筹，重活派 Opus 子代理（先八个只读的审核和摸底，再每块一个，引擎的在 worktree 里做、拣回 `main`）。

- **审核第 8–14 期**：41 项功能都实现、都有测试；21 个工具的名字和分工不改，改的是会让模型用错的参数和说明。
- **工具清单**：写工具的 `ops` 拒未知字段（原来写错名字悄悄不生效）；1.2.0 新工具的参数叫法理顺（`word_ref` 的 op 改成 `add_caption` 这类、`quote`、`in`、`image`、`math`、`after_row` / `after_col`、`only_author`）；`word_table`、`word_image` 加 `was` 核对，`word_outline` 的表格带表题（用户说的「表 2」对得上）；几处说明和出错建议改准（`word_check` 只数数、`word_clean` 和 `word_revise` 怎么分、不再指向不存在的 `ppt_read`）。
- **确认卡片用的 `items`**：每条带 `op`、`index`（属于请求里哪一项）、`follow`（跟着变的）、`shared`（几项分不开，一起勾）。同一张表、同一段上的几项各认各的条。
- **修了六条已知问题**：清稿认段落样式上的隐藏；`word_comment` 补批注部件的关系；`word_math` 读中间有字、点线的编号；两行三线表；目录条目的天干、地支、大写中文编号；`word_revise` 的核对另走一条路。
- **代码**：早期十个写入入口都能取消（各多一个 `*_cancellable`，原签名不变）；删死代码、并掉重复的小函数（新 `src/dom.rs`、`tests/common`）；两个文件改名。
- **文档**：`toolkit.md` 重写（42 KB → 14 KB）、`design.md` §12 理顺、新决定 `0031`、SKILL 补「X N 从哪拿」。
- **Pomelo**（并进它的 2.1.0）：柚子改 Word 换成引擎的七个写工具、只出确认卡片，`pomelo_word` 退场；保存为 Word、Rater 速查卡、Seeker 照模板写简历换成编进去的 `engine-word`；同一轮做了它 2.1.0 P1–P5 的审核收尾（Muse 登录加固成「连接窗口 + 配对码」、Excel 卡片防重入）。
- **Pith**（2.0.5）：十二个新 Word 工具的接线和状态行；规则 4 改成只有 Word 正开着的那份改之前出逐段对照的改动卡；调研报告导出 Word 换成 `engine-word`，带图。

引擎的提交（都在 `main`，没推）：`16799d4`、`d3323c3`（开头的文档）、`40221d3`、`0935e84`（已知问题）、`a9c43bf`、`01fa363`、`c8697ec`、`255fbbe`（工具清单、`items`）、`bcbdd80`（测试用新参数名）、`5c84c3b`、`eb30d8f`、`597f19c`（文档）、`2dc7d5e`、`4b43d9c`、`9e726ad`、`5b962aa`（代码清理、取消）、`f947426`（文档里的旧名字）、`9e87df9`（`items` 几项各认各的、`shared`）、本轮收尾一笔。

## 测试

都在收尾时的 `main` 上跑（2026-12-09 夜），串行：

- `./scripts/check.sh`：全部通过（17 种配置）。别和别的大编译挤在一起跑：内存吃紧时测试进程会被系统杀掉、本机识别会超时，不是断言失败。
- 真实副本全量核对（`ENGINE_WORD_REAL=<主目录的 local/word> cargo test --release -p engine-word --features samples --test real -- --ignored --test-threads 1`）：18 项全过。
- 借本机 Word（`--test word_app --test word_review --test toc -- --ignored --test-threads 1`，`ENGINE_WORD_CHECK_DIR` 指主目录的 `local/word/word-check/`）：26 项全过（22 + 3 + 1）。
- Pomelo：`pnpm check` 全过（Rust 806 个；`ENGINE_BIN` 指收尾时现编的 `engine`，Excel、Word 卡片的测试真调引擎）。Pith：`pnpm check` 全过、`cargo clippy` 0 警告（同样带 `ENGINE_BIN`）。细目见两家的 `HANDOFF.md`。
- 没跑：真 Excel 的验收（这一期没动 Excel）；两家的打包版、真窗口（钉的 tag 没推，不装正式版）。

## 已知问题（Word）

- `word_math_edit` 新公式的编号是字，不进 `SEQ` 计数，和 `SEQ` 编号的公式混着会重号，只提醒（改法见 `engines/word/docs/design.md` §11，要借 Word 验）。
- 清稿：段落样式带隐藏、整段删不了的段落标记只提醒；字符样式和段落样式都写隐藏（Word 按异或算）没处理。
- 写旧的 op 名（`caption`、`bookmark`、`cross_ref`、`link`）只报「不是允许的枚举值」，说不出新名字（字段名写旧的会说新名字）。
- 只动看不见的地方的项（换图、只改格式）没有 `items` 条目，卡片上那一项没有对照可看。
- `items` 还分不开的：加的行紧挨着改了段数的格子；同一张表上有加删列时表里的条都和列操作共有；同一段里加书签又加超链接。这些标 `shared`，卡片上一起勾。
- 删掉被交叉引用的图题、表题后，引用显示「错误!未定义书签」，引擎不改引用，各工具的提醒不全（`word_table` 删表连表题没有专门的提醒）。
- 同一批里先 `add_caption` 再交叉引用它会报找不到，要分两次调。
- `word_update`：目录块里夹的书签、批注范围、文本框不搬；页眉页脚里每页不同的域、`HYPERLINK` 不搬；慢（Word 本身）。
- `word_compare`：格式差别只列在清单里、不写成修订，旧稿多的表格行不插回。
- 目录域 `\t` 写的样式名，英文界面的 Word 认不认没验。
- 这一期修的两条没借 Word 验过：`word_comment` 补关系以后 Word 里看不看得到新批注；大写中文数字 10 起、天干超过 10 Word 怎么写（引擎只写到 9 和 10）。
- 别的局限（不是 Bug）在 `ROADMAP.md`「已知局限」。

## 等站主

- 过目 Excel 的 `engines/excel/docs/decisions/0018`「替站主选的」「没做的、留给站主定的」（第 7 期留下的）。
- 过目 `0031`「本机 Claude 替站主选的」和「没做的、留给站主定的」（尤其：改名不留旧名字；`word_table` 的 `was` 只有删表必写；`word_check` 不改名；`word_compare` 的 `items` 不封顶）。
- 两家 App 里替站主选的，见各自的 `HANDOFF.md`：Pomelo（保存为 Word 和以前不一样的几处、`word_fill` 改的是模板那份本身、Muse 以后只有多给了模块才再问）；Pith（改动卡只在这一回里等、报告里的图固定亮色白底）。
- **推**：本仓库 `main` 先推（没有新 tag），再推 Pomelo、Pith。
- 说「开第 16 期」再开。验收（1.2.0 发版、重装 `engine`、装了两家正式版以后）：`ROADMAP.md`「用户验收清单」第 7 期、第 15 期两条。

## 下一步

- 第 16 期：Pith 的排版（docx-engine 的通用部分）换成 engine-word；发 `v1.2.0`（版本号、各包 `lib.rs` 的版本测试、`CHANGELOG.md`）、重装 `engine`；站主推了以后两家删掉 `[patch]`、改钉 `v1.2.0`（Pomelo 四个包一起改，要跟着改工具快照和模拟窗口的预算；Pith 两处 `Cargo.toml`），再装两家正式版。
- 发版前借 Word 补验上面「没借 Word 验过」的两条。

## 已知问题（Excel）

- 留着的都在 `ROADMAP.md`「已知局限」和 `0018`「没做的、留给站主定的」：跨度里的三维引用仍拒绝增删行列；带拍摄方向的照片只提醒不转正；图片按 96 DPI 算大小；条件格式指着不存在的 `dxfId` 的文件加规则时核对拦下（样本 `budget.xlsx` 就是这样）；`excel_edit` 读整份模型仍是大表上最贵的一步。
- 没有备注部件、只有 `legacyDrawing` 的 VML 读不懂的表：概况不标，改的时候拒绝。`excel_table` 新建透视表时新建的工作表不进 `docProps/app.xml`（Excel 打开会自己补）。
- Pomelo 提的接口缺口记在 `0018` 末尾（清单里给改文件的工具一个统一标记、图片按名字走调用方的清单），第 15 期没做，Word 同样没有。
