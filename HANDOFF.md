# HANDOFF

更新于 2026-12-06。**1.1.0 开发中**（Excel 三期，`ROADMAP.md`「1.1.0」），第 1 期「改与建」做完、审过、修过；没打新 tag。最近发出去的是 `v1.0.1`，装着的 `engine` 也是 1.0.1（没有 `excel_edit`、`excel_create`）。Pith、Pomelo 都钉 `v1.0.1`，这一轮没动它们。

## 这一轮做了什么

第 1 期由 Codex 实现（`5e17a57`），本轮 Claude Code 审核并修正：

- **版本**：根 `Cargo.toml` 和各包版本测试改成 1.1.0（原来提交说明写 v1.1.0、代码还是 1.0.1）；`ROADMAP.md` 补上 1.1.0 的三期表，`docs/plans/excel.md` 并进去后删了。
- **写入**（`engines/excel/src/ooxml_edit/`）：解压出的部件按 `Limits` 卡；别的表上点到被挪表的数据验证、条件格式跟着移，图表、透视表点到的拒绝增删行；小写公式写成大写；新行里公式的行号定了规则；一批里先加行再删行，结果不取决于先后；早期日期、`_xHHHH_` 文字、`_xlfn.` 名单、整列范围、空行、表头格式等十几处。逐条和测试名见 `engines/excel/tests/fixtures/edit/README.md`「有意和 Pomelo 不一样的」。
- **核对**（`verify.rs`）：不再调用写入器的函数，预期自己从请求算；多比合并格、定义的名称。预览也生成文件并核对。
- **CSV**（`csv_edit.rs`）：读回不重猜编码和分隔符；`encoding` 和内容对不上时拒绝；末尾有没有换行照原样；引号没闭合报 `damaged`。
- **工具清单**：两份说明补了做不到什么、新行公式的规则；例子加了 .xlsx 增删行、.xlsm；`excel_create` 认调用方的 `Limits`。
- **结构**：`ooxml_edit.rs` 拆成目录，和读的模块重复的实现合并了不改输出字节的那几处。
- 文档：设计稿 §1、§7、决定 `0007`、`toolkit.md`、Skill、引擎 `CLAUDE.md` 都照现在的行为改了。`docs/plans/web.md` 站主的一处改动一起提交。

## 测试

- `./scripts/check.sh`：全过（2026-12-06）。
- `cargo test -p engine-excel --test write excel_opens_and_recalculates -- --ignored`：过。本机 Excel 打开三份生成的文件（新建、改格子加行、新函数加删行），重算、另存、读回，结果对。
- `ENGINE_EXCEL_REAL="$PWD/local/excel" cargo test -p engine-excel --features samples --test real -- --ignored`：过。读 34 份，和 calamine 对不上 0 处；30 份候选里改了 27 份并读回，3 份跳过（加密或选的位置不能改）。原件只读。
- 两个和 Pomelo 旧写法逐字节的对照（`pomelo_byte_baseline`、`public_edit_matches_pomelo_bytes`）一直过，夹具没动。

## 已知问题

- **文件里原有的小写引用**（不是 Excel 存的文件才会有，如 `sum(a2:a4)`）：增删行时写入器不挪它（`formula.rs` 只认大写），独立核对会拦下、报 `verify_failed`，不交文件。要修就让 `formula.rs` 认小写；它和读的那一侧共用，第 2 期做增删列时一起改、一起过读的对照。
- **Excel 改与建还没做的小处**：增删行时不跟着移的还有分页符、`ignoredErrors`、`protectedRange`、超链接的 `location`、选中的格子；核对比不了样式、条件格式、数据验证（calamine 读不出）；大表改的时候内存约是表 XML 的三四倍，几张大表没有总量上限；预览里加行、删行那两行留着多余的「→」；core 的清单自检不认 `minItems`（`excel_create` 至少一张表靠代码拦）。
- 本机识别的测试偶尔少认出几行：删 `~/Library/Caches/<测试程序名>` 再跑（`engines/pdf/CLAUDE.md`）。
- 经命令行调网页工具时，页面缓存和站点间隔只在一次调用里有效（`docs/plans/web.md`）。
- **公开仓库里的个人信息**（站主 2026-12-02 定：不处理）：`engines/excel/samples/fixed/` 的 20 个样本里有 Excel 记的最后修改人名字，其中 10 个 `.xlsx` / `.xlsb` 还带当时的本机路径；提交记录里是站主的 git 邮箱。以后用 Excel 另存样本前先勾「保存时删除个人信息」。
- **以前审核记下没修的**（结构上的，不急，可以攒成一个小版本）：`command::Context` 和 `runtime::Context` 两份定义；`core/src/cli.rs` 的旧骨架还给五个引擎的测试用；`cli/src/main.rs` 五段差不多的接线；`engines/web/src/decode.rs` 和 `core` 的编码识别重复；四处手写的「起帮手进程、轮询取消」；清单里的小不一致（服务名大小写、`pages` 的类型、`typical_ms`）；Excel 读的对照测试里抄着 App 的旧代码；各引擎文档里的「Peck」和旧版本号（Excel 的设计稿这轮清了）。
- 「Claude Work 能不能跑本机命令行」（1.0.0 第 2 期）没有留下结果，用到时再核。

## 等站主

- 推本仓库的 `main`（这一轮的提交都没推）；Pomelo 的 `main` 还领先远端。
- 定什么时候让 App 用上 `excel_edit`、`excel_create`：现在装着的 `engine` 是 1.0.1。重装（`./scripts/install.sh`）以后 Pith 项目里的 Agent 下一段对话就有这两个工具（Pomelo 的柚子不给会出新文件的工具，不受影响）。默认等 1.1.0 发版再装。
- 验收：`ROADMAP.md`「用户验收清单」（多了 1.1.0 第 1 期一条）。

## 下一步

1.1.0 第 2 期（列、工作表、格式）。照「Agent First」先写 `excel_sheet`、`excel_format` 和 `excel_edit` 增删列的工具清单草案和例子，给站主看过再实现；增删列复用第 1 期行的那套移动（`ooxml_edit/` 里的 `Shift`）和 `verify.rs` 的映射，两边仍各写各的。
