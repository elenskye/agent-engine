# HANDOFF

更新于 2026-12-05。**1.0.1 已发版、已推**（`main` 和 `v1.0.1` 在 GitHub 上）；装着的 `engine` 是 1.0.1。Pith、Pomelo 都钉 `v1.0.1`（Pith `32d34d3`、Pomelo `371e4bb`），Pomelo 1.3.0 正式版已装。

## 这一版做了什么

审核 1.0.0 以后修的（记录在 Pith `docs/decisions/0054`），都在 App 调 `engine` 的那一层（`core/src/runtime.rs`、`core/src/cli.rs`）和文档，工具清单没变。逐条见 `CHANGELOG.md`「1.0.1」，App 要跟着改的两处（`Context.read` 必填、`Manifest::parse`）也在那里；Pith、Pomelo 已经跟着改了。

12-05 校正三处文档：`ROADMAP.md` 的发版状态，根路线图、`CHANGELOG.md` 和 PDF 文档里的阅读器网页套件去向，以及 Word 决定 `0002` 的基线说明。

## 验证

- `./scripts/check.sh`：2026-12-05 全过。文档差异经 `git diff --check` 核对。
- 花钱的测试、真实文件的批量核对（`#[ignore]`）：本轮未跑。

## 已知问题

- 本机识别的测试偶尔少认出几行：删 `~/Library/Caches/<测试程序名>` 再跑（`engines/pdf/CLAUDE.md`）。
- 经命令行调网页工具时，页面缓存和站点间隔只在一次调用里有效（`docs/plans/web.md`）。
- **公开仓库里的个人信息**（站主 2026-12-02 定：不处理）：`engines/excel/samples/fixed/` 的 20 个样本里有 Excel 记的最后修改人名字，其中 10 个 `.xlsx` / `.xlsb` 还带当时的本机路径；提交记录里是站主的 git 邮箱。以后用 Excel 另存样本前先勾「保存时删除个人信息」。
- **审核记下没修的**（结构上的，不急，可以攒成一个小版本）：`command::Context` 和 `runtime::Context` 两份定义；`core/src/cli.rs` 的旧骨架还给五个引擎的测试用；`cli/src/main.rs` 五段差不多的接线（要先统一各引擎 `manifest()`、`toolkit_with` 的写法）；`engines/web/src/decode.rs` 和 `core` 的编码识别重复；四处手写的「起帮手进程、轮询取消」；清单里的小不一致（服务名大小写、`pages` 的类型、`typical_ms`）；Excel 的对照测试里抄着 App 的旧代码；各引擎文档里 100 多处「Peck」和旧版本号。
- 「Claude Work 能不能跑本机命令行」（1.0.0 第 2 期）没有留下结果，用到时再核。

## 等站主

- 推 Pith、Pomelo 的 `main`（钉 tag 的提交在那两边）。
- 验收：`ROADMAP.md`「用户验收清单」。

## 下一步

以后做什么在 `ROADMAP.md`「1.0.0 之后」，先后到时问站主。
