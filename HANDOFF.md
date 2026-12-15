# HANDOFF

更新于 2026-12-15。发着的是 **1.4.0**（tag `v1.4.0`）；`main` 上在做 **1.5.0**（新搜索和 OpenAlex，跟 Pith 3.4.0），第 1、2 期做完，版本号已改成 1.5.0，**不打 tag**（留给 Pith 3.4.0 的「审核和收尾」）。

## 这一轮（1.5.0 第 1、2 期）做了什么

- **第 1 期 设计稿和清单**（站主看过）：`docs/plans/web.md`、OpenAlex 四个工具的清单草案 `docs/plans/web-tools/`。实测：Parallel `fast` 认中文（两条中文问题前几条都是原始出处）；DeepSeek 中英文站同一个地址 `api.deepseek.com`，中文站 ¥5 / 千次成功请求。站主定了四处：多家计费走 core 的 `rates`、搜索按语言自动选路可覆盖、OpenAlex 分四个工具、`web_fetch` 有 Tavily 密钥只用 Tavily（没有时 Parallel → DeepSeek）。
- **第 2 期 改名和新搜索**（工具 62 → 63）：
  - core：清单顶层加 `rates`（一个工具对几家付费服务），`Handler::routed`（报价时按参数和密钥名选档），`Keys::contains`；`engine list`、用量报告认 `rates` 里的服务。`core/docs/design.md` §1、§2、§9、§14.2。
  - web：Tavily 的搜索改名 `web_tavily`（参数、计点不变）；新 `web_search`：中文先 DeepSeek、没成或没搜到换千帆，别的走 Parallel（`fast` / `basic` / `advanced`），`source` 能指定；去重、日期统一、各家各一份账本。新文件 `src/{parallel,deepseek,qianfan,search_service}.rs`、`src/tools/search_net.rs`、`tests/search_route.rs`、`tools/web_tavily.json`。文档 `engines/web/docs/design.md` §11、§15、`toolkit.md`、`decisions.md`、`README.md`、`CLAUDE.md`、`skills/engine-web/SKILL.md`。
  - cli：默认开关加一条「Pomelo 不给新 `web_search`」（Pomelo 用 `web_tavily`）；测试跟着改名。
  - Pomelo（同一轮改好，提交 `8366c6f`，算进它的 2.1.3）：引擎工具的快照 `real_keys.txt` 重写（`web_search` → `web_tavily`，多了新 `web_search`：快照按开关全开算）、`Cargo.lock` 跟着本机引擎 1.5.0；顺手改了它交接里挂着的 `pub2md` 那条测试（还按旧的 $5 日门槛写，改成 $20）。
- 实现由 Codex（Sol High）照任务书写，我审、改、跑检查。

### 自己定了什么

- 新 `web_search` 对 Pomelo 默认关提前到这一期做（原排第 4 期）：Pomelo 只交 Tavily 密钥，不关的话模型看得到却用不了。
- `max_results` 超过 10 条的 Parallel 加价折进同一档（fast 每条 +1 单位，basic / advanced 每条 +0.2 单位），没有单独的 `result` 档。
- 千帆没有用量字段：按目录价记、标估算（不知道这一次是否抵了免费次数，宁可多记）。
- DeepSeek 搜索结果的日期是 UTC，照原样取前 10 位（记进 `docs/design.md` §14）。
- 搜索一节编为 §15（不插在 §11 后面重编号：别处引用 §12–14）。

### 留给审核看的

- `search_net.rs` 里 DeepSeek 没结果、千帆也没成时交回 DeepSeek 的空结果加原因；千帆要问时不换、照实写。
- Parallel 的 `usage` 只认 `sku_search`，别的 SKU 按报价估算、取较大值。
- `rates` 放清单顶层（钉旧 tag 的 App 读新清单不丢工具），`cost` 是默认那一档（Parallel fast）。

## 测试

2026-12-15：

- `./scripts/check.sh core web cli`（沙箱外，带 PDFium）：全部通过。之后改了默认开关和一条测试，`cargo test -p engine-cli --test callers`、`cargo fmt --check`、`cargo clippy -p engine-cli` 过。
- 真跑（经 release 的 `engine` 1.5.0，临时底里打开开关，花费抄进共用账本）：中文问题走 DeepSeek（$0.00075）、英文走 Parallel fast（$0.001）、指定千帆（估 $0.005）、`web_tavily`（1 点 $0.008），四个都对。第 1 期直接调接口的实测另花约 $0.012。**这一轮合计约 $0.026**（Parallel $0.010、Tavily $0.008、千帆估 $0.005、DeepSeek $0.0023、OpenAlex $0.001），上限 $1。
- Pomelo `pnpm check`（`ENGINE_BIN=<本仓库>/target/release/engine`）：样式、类型、模拟都过；Rust 831 过、0 失败（第一遍只挂了上面那条旧测试，改后整套重跑）。

## 已知问题

- 读回只认清单里的那些属性；改了别的（字距、底纹、表格边框、表格条件格式）指纹不变，读回当成没改。
- 指纹变了、清单又列不出（只改了超链接地址、域代码）时，摘要请 Agent 问站主改了什么。
- 「重新编号」只验了带 `startOverride` 的写法，没在 Word 界面里点过（`ROADMAP.md`「用户验收清单」）。
- Parallel `fast` 的摘录开头常带网页的导航字（`basic` 干净些）。
- 开关不是安全边界；几个进程同时调同一个付费服务时各自按调用前的账本算门槛，没有预占。

## 等站主

- **推本仓库的 `main` 和 tag `v1.4.0`**（还没推的话；先推本仓库，Pith 再推）。
- 开关文件里站主若给某个调用方开过旧的 `web_search`（Tavily），现在落到新 `web_search` 上；要 Tavily 的话在 Pith「引擎工具」页给那一家打开 `web_tavily`。
- 亲自看的在 `ROADMAP.md`「用户验收清单」。

## 要留意的

- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找）。**装着的 `engine` 还是 1.4.0**，这一轮没重装（Pith、Pomelo 的正式版都还读它）。
- Codex 沙箱里绑不了本机端口（`tests/ureq.rs` 四条）、本机识别会 `ocr_failed`：这几条在沙箱外跑。
- 两家的锁文件换本机包后要 `cargo update -p engine-core …` 才真的用上本机的包。
- 全量检查、两家的检查别和别的大编译挤在一起跑。

## 下一步

- **第 3 期**：`web_fetch` 加 Parallel Extract、DeepSeek Fetch（有 Tavily 密钥只用 Tavily）；OpenAlex 四个工具（清单草案在 `docs/plans/web-tools/`，设计在 `docs/plans/web.md` 第六、七节）。等站主说进下一期。
