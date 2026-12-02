# HANDOFF

更新于 2026-12-02。**1.0.0 第 3 期（两个 App 改钉）做完，1.0.0 做完**；`v1.0.0` 已打在本地，等站主在 GitHub 建仓库、推上去。计划在 Pith `docs/decisions/0053`，期表在 `ROADMAP.md`，各期做了什么见 `CHANGELOG.md`。

## 这一期做了什么

- **App 调 `engine` 的客户端**（engine-core 新模块 `runtime`，`core/docs/design.md` §4.2）：`Engine::find()`（`ENGINE_BIN` → `~/.local/bin/engine` → `PATH`）、`version()`、`at_least()`、`manifest()`（`engine tools --context -`，每个工具带它属于哪个引擎）、`call()`（参数交 `@文件`，context 走标准输入；每次调用自己的附件文件夹，结果丢掉时删；退出码 3 → `Called::Quote`，工具报错 → `Called::Failed`；`Options.cancelled` 先 SIGTERM、5 秒后杀）。
- **两个 App 接上**：
  - Pith 2.0.0 第 1 期：对话里的引擎工具启动时读 `engine tools`、调用时起 `engine call`（Pith `src-tauri/src/engines.rs`）；只给不改文件的，关掉 `web`（Pith 的联网插件自己管快照和编号）；Mathpix 先报价、按 Pith 的月上限拦。
  - Pomelo 1.3.0：柚子的工具同样走 `engine`（Pomelo `skills/enginekit.rs`），每个引擎跟同类文件的技能走，联网搜索也带 `web_*`（站主定「全部都给」）。
  - 两边 Rust 里钉的 engine-core、engine-pdf 等**暂时是本机路径**（`path = "../../agent-engine/…"`）：GitHub 上还没有这个仓库时 `[patch]` 也会去连、报错。推了 `v1.0.0` 以后换回 `git = …, tag = "v1.0.0"`（`CLAUDE.md`「先后」已写）。
- `cli/tests/engine.rs` 加两个：App 经 `runtime` 调（清单、读文件、限读、问过再调）；附件在结果丢掉前一直在。

## 验证

- `./scripts/check.sh`：全部通过。
- Pith、Pomelo 的测试里真经装好的 `engine` 调（没装就跳过）：读页、找字（繁简、跨行、扫描页）、页图、限读、报价后再调。

- **旧的总仓库删了**（站主点头）：`personal-engine-studio/` 挪进废纸篓；它的决策记录 0001–0018、问卷、`GUIDE.md`、`ROADMAP.md` 和 engine-word 里没提交的 git-plan 插件抄在 `local/history/`（不进 Git，只供查）。GitHub 上的旧仓库站主验收完自己删。

## 已知问题

- engine-web 的 `render::socks::tests::local_targets_are_refused_and_the_allowed_one_goes_through` 偶尔不过（端口重用），重跑就过。
- 本机识别的测试偶尔少认出几行：删 `~/Library/Caches/<测试程序名>` 再跑（`engines/pdf/CLAUDE.md`）。
- 经命令行调网页工具时，页面缓存和站点间隔只在一次调用里有效（`docs/plans/web.md`）。Pith 不给模型 `web_*`；Pomelo 给了，次数少，先不加缓存文件夹。

## 等站主

- 在 GitHub 建 `elenskye/agent-engine`（公开、空仓库）并推 `main` 和 `v1.0.0`，命令在 Pith 那轮的汇报里。推完说一声，两个 App 换回钉 tag。
- 验收：`ROADMAP.md`「用户验收清单」。

## 下一步

1.0.0 做完。以后做什么在 `ROADMAP.md`「1.0.0 之后」，先后到时问站主。
