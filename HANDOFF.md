# HANDOFF

更新于 2026-12-13。**1.3.0 第 1–3 期做完**（Opus 会话；实现交 Codex CLI `gpt-6.2-sol` high 写，我审、改、跑检查），**没打 tag**：`v1.3.0` 由 Pith 3.1.0 的「审核和收尾」（Fable 会话）打。发着的还是 1.2.1，装着的 `engine` 也是 1.2.1。版本号已改成 1.3.0。

## 做了什么

- **第 1 期 设计稿**（站主 12-13 看过）：`core/docs/design.md` §14（调用方、默认值表、开关文件、怎么套上、底、调用日志、`engine callers` / `usage`），§2、§3、§4.1 跟着改；根 `docs/decisions.md`「工具开关」。
- **第 2 期 实现**：`core/src/callers.rs`（八个调用方、默认规则的类型、开关文件读写、调用日志、用量汇总）；`command.rs` 认调用方、藏 / 拒关掉的工具（通用错误种类 `disabled`，退出码 1）、每次 `call` 记一行日志、`engine callers`、`engine usage`；`runtime.rs` 给 App 读写开关、读用量；context 加 `caller`；`spend::Ledger::base` 账本、开关、日志共用一个底。`cli/src/defaults.rs` 是默认值表；`engine skills` 拿掉了。测试在 `cli/tests/callers.rs`。
- **花钱门槛改成单次 $3、24 小时 $20**（站主 12-13 在 Pith 第 6 期时定，全局、所有调用方一套）：`core/src/spend.rs` 两个常量，`CLAUDE.md`「五」、`pdf_mathpix*`、`web_crawl`、`web_map` 的说明，演示的 `demo_meter` 上限改到 1000 项好测「超过单次」。Pith 经 MCP 替外部 Agent 代调时超门槛直接回绝（Pith 那边的规矩）。
- **第 3 期 两家接上**：Pith、Pomelo 都用 `[patch]` 指本机路径，读清单和调用都交 `caller`，`MIN_VERSION` 1.3.0。Pomelo 2.1.3 拿掉了写死的「给不给」（站主 12-13 定），还接不了的改文件工具开了只回模型一句「还接不了」。Pith 的「引擎工具」页、把 `engines.rs` 的规矩换成开关是 Pith 第 6 期。文档：`CLAUDE.md`「一」第 1、2、3、4 条，`README.md`，各引擎 `docs/toolkit.md`，`skills/`。

## 测试

- `./scripts/check.sh`：全部通过（17 组配置，3144 项过、0 失败）。
- 新编的 `engine`（`target/release/engine`，带 pdfium、render）：不交 context 列出 57 个、`caller: pomelo` 47 个、`caller: pith` 55 个，和 §14.2 的表对得上。
- Pith（`ENGINE_BIN` 指新编的）：`pnpm check` 全过（Rust 771 过、0 失败、36 忽略），`cargo clippy --workspace --all-targets -- -D warnings` 0 警告。
- Pomelo（同上）：`pnpm check` 全过（Rust 827 过、0 失败、65 忽略），真调 `engine` 的测试没跳过。
- 没跑：借本机 Word、Excel 的测试；花钱的；Word 真实副本核对（这一版没动 Word）。

## 自己定了什么

- 关掉的工具在命令这一层按名单藏、拒，不并进覆盖（App 的覆盖碰到被关的工具不会把整份清单弄坏）；`describe` 关掉的也报 `disabled`。
- 没写 `caller` 时按 `app` 认：`Pith` 开头算 `pith`、`Pomelo` 开头算 `pomelo`，其余算 `other`。
- 账本是 `"off"` 时开关用默认值、`engine callers set` 拒绝；开发版 App 交 `off` 就和正式版行为一样。
- 日志一天一份（UTC 日期）、时间到秒、留 32 天；`quote` 不算出错。开关文件写的时候加一把同目录的锁、写临时文件再改名。
- Pith 那头 Codex 曾把「开发版真调」的账本改到数据目录，会放宽所有 App 合计的 24 小时门槛，我退回了：开发版真调照旧记共用账本（也就会读站主的开关）。

## 留给审核看的

- **发版时 App 升级要改什么**（写进 `CHANGELOG.md`）：花钱门槛改成 $3 / $20；读清单和调用都要交 `caller`（或 `app` 以 Pith / Pomelo 开头）；不交的算「其他」，花钱的工具从清单里消失。新 context 字段 `caller` 旧 `engine` 不认，所以两家 `MIN_VERSION` 是 1.3.0。`engine skills` 拿掉了。通用错误种类多了 `disabled`。
- **装 `engine` 1.3.0 要和两家的新版一起**：现在的正式版 Pith 3.0.0、Pomelo 2.1.2 读清单不交 `caller`，先装新 `engine` 会丢掉 Mathpix、Tavily。
- 开关不是安全边界：终端里的 Agent 也跑得动 `engine callers set`，只靠说明和 `disabled` 的建议写明别碰（根 `docs/decisions.md`）。
- Pomelo 的工具快照用的是编进去的全部清单（相当于开关全开），所以快照里多了原来被挡掉的改文件工具；正式版里默认值照旧关着它们。
- 设计稿 §14.2 写「表写在 `cli/`」，§14.7 的文字模式表长什么样没写死（现在是制表符分列、偏离默认的格子带 `*`）。

## 等站主

- **推三个仓库的 `main`**，先推本仓库（这一轮的提交在最后的汇报里）。Pith、Pomelo 的 `[patch]` 指本机路径，推上去不影响它们自己开发。
- 总览画布发在原来「agent-engine 架构图」的链接上；旧的「engine-word 示意图」「engine-excel 示意图」删不删。
- 亲自看的在 `ROADMAP.md`「用户验收清单」。

## 要留意的

- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找；直接 `cargo build --features pdfium` 不设就链接失败）。
- Codex 在沙箱里跑 `pnpm` 会因为没网把 `node_modules` 清空（这一轮 Pomelo 遇到了，已经照锁文件装回来）；给它的任务书里写明别跑 `pnpm install`、`pnpm check` 留给我在沙箱外跑。
- 全量检查、两家的检查别和别的大编译挤在一起跑：内存吃紧时测试进程会被系统杀掉，不是断言失败。
- 两家的锁文件换本机包后要 `cargo update -p engine-core …` 才真的用上本机的包。

## 下一步

Pith 3.1.0 第 6、7 期做完（引擎工具页、开关接进 Pith 的 Agent 和 MCP、云端 MCP），之后 8–9 期，第 10 期 Fable 审核两边、打 `v1.3.0`、两家改回钉 tag、装正式版和 `engine`。
