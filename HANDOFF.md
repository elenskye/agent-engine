# HANDOFF

更新于 2026-12-06。**1.1.0 三期做完、审过**（`ROADMAP.md`「1.1.0」），`CHANGELOG.md` 写好了；**还没打 tag**：借本机 Excel 的验收卡在 Excel 上（见「等站主」）。最近推上去的是 `v1.0.1`，装着的 `engine` 也是 1.0.1。Pith、Pomelo 都钉 `v1.0.1`，这一轮没动它们（站主定：发版后重装 `engine`，App 改钉下一轮做）。

## 这一轮做了什么

第 2、3 期由几个子代理分头做，主会话合并、两轮独立审核、按审核修。工具清单在 `engines/excel/tools/`，做法在 `engines/excel/docs/design.md` §7，决定 `0008`–`0012`。

- **第 2 期**：`excel_edit` 增删列（.xlsx 和 CSV；`formula.rs` 认小写引用，整列写法只认大写）；新工具 `excel_sheet`（`src/sheets/`）、`excel_format`（`src/format.rs`、`src/ooxml_format/`）。
- **第 3 期**：表格对象和透视表（`src/tables.rs`、`src/ooxml_edit/tables.rs`；`excel_outline` 列出，`excel_read` 的 `table`，有表格对象的表能增删行）；新工具 `excel_chart`（`src/chart/`，增删行列时图跟着移：`src/ooxml_edit/charts.rs`）。
- **审核后修的**（第 2 期 10 条、第 3 期 8 条）：条件格式、数据验证的相对公式和超链接位置跟着增删行列走，删到时照 Excel 缩小或去掉并提醒；冻结窗格和选中跟着移；默认列宽按 `baseColWidth` 算；组合里的图逐张列出、不许删；紧贴图下边加行不再拉长图；表头列名、汇总行的拦截；按表格查询不算表头和汇总行；新图不出界；删掉表上最后一张图时整个 drawing 去掉。
- **核对**：各自独立（`verify.rs`、`verify/tail.rs`、`verify/sheets.rs`、`verify/tables.rs`、`verify/charts.rs`、`verify_format.rs`），不调用写入器；图表另查包的完整（内容类型、关系、`cNvPr`、`<drawing>` 的位置）。
- 和 Pomelo 旧写法的第一个逐字节对照：删行时条件格式照 Excel 改正，只放过这一处，别的部件仍逐字节比（`tests/fixtures/edit/README.md`）。
- 文档：`CHANGELOG.md`（1.1.0）、`ROADMAP.md`、`engines/excel/CLAUDE.md`、设计稿、`toolkit.md`、Skill、决定 `0008`–`0012`。

提交：`21cc36f` 增删列、`a097aac` excel_format、`a105bd2` excel_sheet、`a0d0b62` 第 2 期审核修复、`62f35a1` excel_chart 和表格对象、`d065c96` 第 3 期审核修复，加上这一笔交接。

## 测试

- `./scripts/check.sh excel`：全过（2026-12-06，最后一笔之后）。`cargo test -q -p engine-cli`：全过。
- 真实文件：`ENGINE_EXCEL_REAL="$PWD/local/excel" cargo test -q --release -p engine-excel --features samples --test real -- --ignored`：7 个全过（读、改行、改列、格式、工作表、表格对象、图表）。
- 借 Excel 的验收（`#[ignore]`，要串行跑）：
  - 卡住之前过了的：`excel_opens_and_recalculates`、`excel_recalculates_after_column_edits`、`excel_opens_formatted_files`、`excel_opens_sheet_changes`、`excel_opens_table_row_edits`、`excel_opens_charts_without_repair`（审核修复前的版本）。
  - **审核修复以后还没在 Excel 里跑**：`tests/write.rs` 的全部（含新的 `excel_opens_files_after_rules_follow_deleted_columns`）、`tests/format.rs` 的 `excel_opens_formatted_files`、`tests/chart.rs` 的 `excel_opens_charts_without_repair`（加了删图、去标题、换类型）。命令：`cargo test -p engine-excel --features samples --test write --test format --test chart --test tables -- --ignored --test-threads=1`。

## 已知问题

- **改与建没做到的**：增删行列时不跟着移的还有分页符、`ignoredErrors`、`protectedRange`、模拟运算表；条件格式的范围不扩进新行新列；手写的小写整列（`c:c`）不挪；表格对象里面不能增删列、表头列名不能改；透视表挡增删行列、不刷新；复制工作表时有图、批注、表格对象、透视表、控件的拒绝；.xlsm 删 / 复制表时 VBA 的文档模块不同步（没验过 Excel 怎么反应）；组合里的图不能删、新式图表和透视图只能列出；换图表类型时丢掉 extLst 里隐藏的系列；透视表数据源写成定义的名称时概况里不标那张表（写入仍挡）。
- **核对的盲点**：样式之外的列宽、条件格式和数据验证的公式没有独立核对；图表只比到类型、标题、引用、锚点和包的完整。
- 大表慢：14 MB 的真实文件设一整列格式约 16 秒（含核对）。
- 概况里「扩展的条件格式」偶尔写两遍（旧的小毛病）。
- 本机识别的测试偶尔少认出几行：删 `~/Library/Caches/<测试程序名>` 再跑（`engines/pdf/CLAUDE.md`）。
- 经命令行调网页工具时，页面缓存和站点间隔只在一次调用里有效（`docs/plans/web.md`）。
- **公开仓库里的个人信息**（站主 2026-12-02 定：不处理）：`engines/excel/samples/fixed/` 的样本里有 Excel 记的最后修改人和本机路径；提交记录里是站主的 git 邮箱。
- **以前审核记下没修的**（结构上的，不急）：`command::Context` 和 `runtime::Context` 两份定义；`core/src/cli.rs` 的旧骨架还给五个引擎的测试用；`cli/src/main.rs` 五段差不多的接线；`engines/web/src/decode.rs` 和 `core` 的编码识别重复；四处手写的「起帮手进程、轮询取消」；清单里的小不一致；Excel 读的对照测试里抄着 App 的旧代码；各引擎文档里的「Peck」和旧版本号。

## 等站主

- **关掉本机 Excel 卡住的对话框**（关不掉就退出 Excel，里面没有打开的工作簿）。一个验收用的样本拼错了，Excel 大概停在「修复」的提示上，之后不再打开任何文件。弄好后主会话把上面没跑的 Excel 验收串行跑完，过了再打 `v1.1.0`、`clean.sh --release`、重装 `engine`。
- 推本仓库的 `main` 和之后的 `v1.1.0`。
- 验收：`ROADMAP.md`「用户验收清单」（1.1.0 三期各一条）。

## 下一步

1. Excel 验收跑完 → 打 tag `v1.1.0` → `./scripts/clean.sh --release --yes` → `./scripts/install.sh`。
2. 站主推了 tag 以后，下一轮给 Pith、Pomelo 改钉 `v1.1.0`，照 `engines/excel/docs/toolkit.md`「两家怎么接」接 Excel 工具（Pomelo 换掉 `youzi/excel.rs`，`excel_edit` 的 `check_only` 默认 `true`）。
