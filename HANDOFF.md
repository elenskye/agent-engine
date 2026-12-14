# HANDOFF

更新于 2026-12-14。发着的是 **1.3.0**（tag `v1.3.0`）。正在做 **1.4.0 `word_readback`**（跟 Pith 3.2.0 并行、随它发，`ROADMAP.md`）：**第 1 期（设计稿和清单）做完，等站主看清单**。

## 这一轮（1.4.0 第 1 期）做了什么

- 新清单 `engines/word/tools/word_readback.json`（参数 `file`、`original`、`limit`；结果分文字、格式、全文统一、样式、页面、批注、修订七节；六个例子）。还没登记进工具包（第 2 期和实现一起登记）。
- `word_compare` 的说明加一句「Pith 排出的报告读回用 word_readback」。
- 设计稿 `engines/word/docs/design.md` §12.17（怎么比、属性表、内容指纹的算法、样本怎么编），决定写进 `engines/word/docs/decisions.md`「读回」。

### 自己定了什么

- 内容指纹不单做工具：结果里给 `data.fingerprint`，另有 Rust 接口 `readback::fingerprint` 给 Pith 排版前用。
- 参数叫 `file`（站主那份）和 `original`：`file` 照别的工具的叫法，两家现成的「哪个参数是文件」不用改就认得一份。
- 指纹不算样式定义本身、文件属性和 Word 另存会换的 id；样式带来的改动只在样式一节列。

## 测试

- `./scripts/check.sh`（12-14，打 tag 前）：全部通过（17 组配置合计 3145 过、0 失败、133 忽略；clippy、fmt 过）。
- Pith（`ENGINE_BIN` 指新编的 `target/release/engine`）：`pnpm check`、`cargo clippy --workspace --all-targets -- -D warnings` 全过；真窗口里「引擎工具」页八列、整组开关、锁住的格、外部客户端经 MCP 列出和调用引擎工具都走过。
- 没跑：借本机 Word、Excel 的测试；花钱的真调（Mathpix 经 Pith 的 MCP 没真调）；Word 真实副本核对（这一版没动 Word）。

## 已知问题

- 开关不是安全边界：终端里的 Agent 也跑得动 `engine callers set`，只靠说明和 `disabled` 的建议写明别碰（根 `docs/decisions.md`「工具开关」）。
- 几个进程同时调同一个付费服务时，各自按调用前的账本算门槛，没有预占；合计可能略超 24 小时的门槛才开始问。
- 账本读不了时按没花过算（照旧记不进去）；设计稿 §14.2 写「表写在 `cli/`」，§14.7 文字模式的表长什么样没写死（现在是制表符分列、偏离默认的格子带 `*`）。

## 等站主

- **推本仓库的 `main`**：tag `v1.3.0` 已推；之后多了一笔只改计划的提交（1.4.0 提前）。
- **Pomelo 2.1.3 的引擎那一半还没装**：正式版 Pomelo 读清单不交 `caller`，装了 1.3.0 的 `engine` 以后它算「其他」，Mathpix、Tavily 会从它的清单里消失，要等 Pomelo 的会话改回钉 `v1.3.0`、装正式版。装着的 `engine` 已经是 1.3.0（Pith 3.1.0 收尾时换的）。
- 总览画布发在原来「agent-engine 架构图」的链接上；旧的「engine-word 示意图」「engine-excel 示意图」删不删。
- 亲自看的在 `ROADMAP.md`「用户验收清单」。

## 要留意的

- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找；直接 `cargo build --features pdfium` 不设就链接失败）。
- Codex 在沙箱里跑 `pnpm` 会因为没网把 `node_modules` 清空；给它的任务书里写明别跑 `pnpm install`，`pnpm check` 留在沙箱外跑。
- 全量检查、两家的检查别和别的大编译挤在一起跑：内存吃紧时测试进程会被系统杀掉，不是断言失败。
- 两家的锁文件换本机包后要 `cargo update -p engine-core …` 才真的用上本机的包。

## 下一步

1.4.0 第 1 期（`word_readback` 的清单和例子，站主看过再实现）：Opus 会话做，和 Pith 3.2.0 的期并行、随时可开；三期在 Pith 3.2.0 第 9 期之前做完，不打 tag（tag 由那一期的 Fable 会话打）。
