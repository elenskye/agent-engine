# HANDOFF

Excel Phase 1「改与建」已实现，待 Claude Code 审核。属于 1.1.0 的开发阶段，最近一次正式版仍为 `v1.0.1`。本轮只改 Excel 相关代码、文档及验收，Pith、Pomelo 只读。

## 本轮改动

- `excel_edit` 按原始物理坐标修改格子、插行和删行。支持 .xlsx、.xlsm、CSV 和 TSV。预览返回前后对照、提醒和拒绝原因，有任一拒绝就不交新文件。`excel_create` 新建 .xlsx 工作簿。
- `engines/excel/src/edit.rs` 是入口。OOXML 写回在 `ooxml_edit.rs`，独立读取新旧文件并重放预期变更在 `verify.rs`。CSV 的编码、记录和引号保真见 `csv_edit.rs`。宏部件保留原字节，只用合成包验证，不执行宏。
- 工具清单在 `engines/excel/tools/`，接线、Skill 和 CLI 端到端测试已同步。公共行为见 Excel 决定 `0007`，Pomelo 对照样本及生成来源见 `engines/excel/tests/fixtures/edit/README.md`。

## 验证

- `./scripts/check.sh` 全部通过，覆盖工作区格式、各包测试及 Clippy 检查。
- `cargo test -p engine-excel --test write excel_opens_and_recalculates -- --ignored` 通过。本机 Microsoft Excel 打开两份合成文件，计算并保存后由引擎读回：新建工作簿的合计为 7，编辑并插行后的合计为 15，求和范围随插行扩展。首次验收遇到临时文件授权窗口，改用 macOS 的文件打开事件交给 Excel 后通过。
- 仓库根执行 `ENGINE_EXCEL_REAL="$PWD/local/excel" cargo test -p engine-excel --features samples --test real real_edits -- --ignored --nocapture` 通过。30 份候选中，27 份实际编辑并读回，3 份因加密或所选位置不可改等原因跳过。原文件只读。
- 使用旧 Pomelo 源码独立生成样本，以公开入口重做相同的新建和编辑，交回的 .xlsx 逐字节一致；工具和 CLI 测试另覆盖预览、整批拒绝、附件保存和读回。

## 已知问题

- 本机识别的测试偶尔少认出几行：删 `~/Library/Caches/<测试程序名>` 再跑（`engines/pdf/CLAUDE.md`）。
- 经命令行调网页工具时，页面缓存和站点间隔只在一次调用里有效（`docs/plans/web.md`）。
- **公开仓库里的个人信息**（站主 2026-12-02 定：不处理）：`engines/excel/samples/fixed/` 的 20 个样本里有 Excel 记的最后修改人名字，其中 10 个 `.xlsx` / `.xlsb` 还带当时的本机路径；提交记录里是站主的 git 邮箱。以后用 Excel 另存样本前先勾「保存时删除个人信息」。
- **审核记下没修的**（结构上的，不急，可以攒成一个小版本）：`command::Context` 和 `runtime::Context` 两份定义；`core/src/cli.rs` 的旧骨架还给五个引擎的测试用；`cli/src/main.rs` 五段差不多的接线（要先统一各引擎 `manifest()`、`toolkit_with` 的写法）；`engines/web/src/decode.rs` 和 `core` 的编码识别重复；四处手写的「起帮手进程、轮询取消」；清单里的小不一致（服务名大小写、`pages` 的类型、`typical_ms`）；Excel 的对照测试里抄着 App 的旧代码；各引擎文档里 100 多处「Peck」和旧版本号。
- 「Claude Work 能不能跑本机命令行」（1.0.0 第 2 期）没有留下结果，用到时再核。

## 交接

Claude Code 从 `docs/plans/excel.md` 的 Phase 1 和上述固定对照开始审核。Phase 2 的列、工作表及格式，Phase 3 的图表和表格对象尚未开工。当前没有新 tag，App 的改钉和发版留到相应发布轮次。
