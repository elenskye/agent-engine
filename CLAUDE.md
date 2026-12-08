# CLAUDE.md — agent-engine 开发准则

agent-engine 是给 Agent 用的文件和网页引擎：PDF、网页、Word、纯文本、Excel 各一个 Rust 包，共用一个小库 `core`。每个引擎把能力做成**给模型用的工具**（清单、调用、结果），App 编译进去直接调，模型和外面的 Agent 经命令行 `engine` 调。用到它的 App：Pith、Pomelo。

本文件是所有开发会话必读的规矩。各引擎自己的（框架、位置约定、边界、真实文件放哪）写在 `core/CLAUDE.md`、`engines/<名>/CLAUDE.md`，进那个目录干活时一起守。**只用 Claude Code 开发**；`AGENTS.md` 是本文件的软链接，给打开本仓库的别家 Agent 看。

> **只是想用引擎**（读 PDF、找一句话、读网页、读表格），不改引擎：用本机命令 `engine`，怎么用在 `skills/engine-<引擎>/SKILL.md`（Claude Code 在本仓库里自动加载）。没装就 `./scripts/install.sh`。下面的规矩是给开发引擎的。

---

## 一、开发理念

### 1. Agent First

每项能力**先定义成给模型用的工具**：名字、说明、参数、结果、出错、费用、要不要确认、会不会改文件或联网。定义和例子先写、先审，再写实现。Rust 接口、App 里的 Agent 工具、命令行都从这一份清单出。

### 2. Agent Only

引擎只给 Agent 用：不放人用的界面、试用网页、给人点的演示。人用的界面归 App，建在同一套接口上，不另开一条路。App 内部的事（它的代码、数据、业务规则）不写进本仓库。

### 3. 工具包

每个引擎都附一套工具包，格式和骨架来自 `core`：

- **工具清单**：`tools/` 下一个工具一份 JSON：

  | 项 | 写什么 |
  | --- | --- |
  | 名字 | `<引擎短名>_<动作>`，如 `pdf_read`、`web_search`、`excel_find` |
  | 说明 | 给模型看的：什么时候用、能做什么、做不到什么、找不到时怎么办 |
  | 参数 | JSON Schema，带默认值和上限 |
  | 结果 | 文字在前（Markdown，带位置），结构化数据随附；页图这类作附件；太长就分段，告诉模型怎么接着取 |
  | 出错 | 可能的错误种类：每种一句中文、给模型的下一步建议、能不能重试 |
  | 费用 | 免费、只花本机时间，或按单位计费（哪个服务、单位、默认单价、怎么报价；报不出价就是「算不出」） |
  | 确认 | 不问、每次问（如改文件前）；花钱的照「五」「花钱的规矩」 |
  | 影响 | 只读；交回新文件的字节（不改原文件）；联网 |
  | 例子 | 几组参数和期望的结果，同时也是测试 |

- **调用入口**：Rust 里 `tools::manifest()` 给清单，`tools::call(名字, 参数, 上下文)` 按名字调。上下文是调用方交进来的东西：取消、密钥、允许读的文件、确认的结果、价格、调用方的名字（记账用）。
- **命令行**：一个 `engine` 管全部工具（`cli/`，`./scripts/install.sh` 装到 `~/.local/bin/engine`）：`engine list`、`describe`、`call <工具> '<JSON>'`、`tools`（全部清单，App 启动时读）。调用方的东西（名字、密钥、允许读的文件、附件放哪、账本、覆盖）用 `--context` 交；密钥只从这里来，外面的 Agent 只能用不花钱的工具。花钱的照「五」：不用问的直接执行，要问的只交回报价和为什么问，加 `--yes` 才执行。不起常驻进程。细则见 `core/docs/design.md` §4.1。
- **给 Agent 的说明**：每个引擎一份 `skills/engine-<引擎>/SKILL.md`（什么时候用、有哪些工具、位置怎么写、注意什么），编进 `engine`，`engine skills <文件夹>` 抄进别的项目。加工具、改了工具的用法，同一轮改它。
- **接线说明** `docs/toolkit.md`：调用方要交什么、能覆盖什么，每个工具的费用和确认方式，账本在哪、怎么取，要克隆的大文件。

### 4. 默认清单，调用方只管接线

引擎写好每个工具的默认说明、参数默认值、上限、费用和确认方式。App 只把工具接进自己的 Agent 循环和界面；要改时**按工具名覆盖**：改说明、改默认值或上限、关掉、改确认方式（花钱的门槛只能改严）。App 不复制、不重写引擎里的逻辑，也不改结果的格式。

### 5. 统一的 find

每个格式引擎都有 `<引擎短名>_find`：同一种问法、同一种答法，类型来自 `core`。

- **问**：一个词或一句话，外加可选的范围（哪几页、哪张表、哪几章）、最多几处（默认 20）、前后留多少字（默认约 40 字）。
- **答**：每处给位置、命中处原样的文字和前后几十个字、命中方式（整句 / 按词）、来源（原文 / OCR），另给一共几处、是不是只列了前几处。
- **位置按格式**，都是「原文件里的物理位置 + 给人看的标签」：PDF 是物理页码、页标签和框；Word 是段落编号和所在容器；Excel 是表名、单元格地址和表头；网页、Markdown 是标题路径和第几段；EPUB 是章、段落号和页码表的页码；字幕是时间点。
- **让「找」真能找到**：比的是归一化后的文字，交回的是原样的文字。归一化由 `core` 做一次：连字、全角半角、行尾断开的英文单词、被换行拆开的中文词、多余空白、简繁、大小写、引号、破折号、重音。整句找不到时按词找并标「按词」。扫描页用 OCR 的文字和框。不做容错的近似匹配。跨文件的搜索不归引擎。

### 6. 准、能核对

- 位置一律用原文件里的物理位置（页码从 1 起、段落编号、单元格地址），给人看的标签另给。
- 改文件只交回新文件的字节，写回原处还是另存由调用方定。没改的部分原样保留，改完用另一种办法独立核对一遍。
- 验收用两套文件：代码生成的样本（进 Git、自动测），加真实文件副本的本机批量核对（放 `local/`，不进 Git）。只用生成样本会漏掉真实文件上的问题。
- 不写「通过」，除非真跑过。

## 二、谁开发、能改谁

- **本机 Claude Code** 设计、实施、测试、提交、打 tag；push 由站主做。只在本机开发，不用云端。
- **改用到本仓库的 App**（Pith、Pomelo，和本仓库放在同一个文件夹：`../pith`、`../pomelo`）：本仓库的会话能直接改钉、跟着改调用的代码、优化接口，不用另开会话。动之前**必须**读 App 的 `CLAUDE.md` 和它说的交接、计划；照 App 的规矩（检查、Git、版本、数据目录、正式版）。要给 App 加功能、改它的界面和站主看得见的行为，先问站主。`git status` 里有别人没提交的改动，不动、先问。
- **改已有接口**（改名、删掉、改已有行为）：同一轮把两个 App 都改好、检查都过才算做完。App 的会话来改本仓库也照本文件的规矩。
- **先后**：本仓库先提交、打 tag，App 再钉新 tag。tag 推上 GitHub 之前，App 可以在 `Cargo.toml` 加 `[patch."https://github.com/elenskye/agent-engine"]` 指本机路径接着开发（GitHub 上还没有这个仓库时 `[patch]` 也会去连，那时直接写 `path = "../../agent-engine/…"`）；App 发版前改回钉已推的 tag。汇报按仓库列 commit 和 tag，写清先推哪个（本仓库先推）。

## 三、版本

- **整个仓库一个版本号** `x.y.z`，写在根 `Cargo.toml` 的 `[workspace.package]`（各包 `version.workspace = true`），各包 `src/lib.rs` 的版本测试一起改。从 1.0.0 起。

  | 程度 | 例子 | 分 Phase | 发版（打 tag） |
  | --- | --- | --- | --- |
  | 小幅优化、修 Bug | `1.0.0 → 1.0.1` | 不分 | 做完自动发 |
  | 新增功能、大幅优化 | `1.0.0 → 1.1.0` | 先在 `ROADMAP.md` 写 Phase 计划，站主看过再做 | 最后一个 Phase 收尾时发；中间站主要求才发 |
  | 大版本 | `1.0.0 → 2.0.0` | 同上；升不升只由站主定 | 同上 |

- **发版** = `./scripts/check.sh` 通过 → 更新 `CHANGELOG.md` → commit → 打 tag `v<版本>` → `./scripts/clean.sh --release --yes`。发出去的 tag 永远不改、不删。
- **App 这样引用**（Cargo 在仓库里按包名找）：

  ```toml
  engine-pdf = { git = "https://github.com/elenskye/agent-engine", tag = "v1.0.0", features = ["pdfium"] }
  ```

  所有调用方都钉最新的 tag；开哪些 feature、用哪些工具写在调用方自己的文档里。
- **引擎带的大文件**（预编译库、模型、字典）不进 Git，放 `local/<引擎>/`，README 写清怎么准备、哪个版本、用哪个环境变量指。App 要用时 `cp -c`（APFS 克隆）一份到自己不进 Git 的文件夹，构建指那份克隆；不软链、不跨仓库指路径。换了版本写进 `CHANGELOG.md`「App 升级要改什么」。例：PDFium 在 `local/pdf/pdfium/`。

## 四、Git

- **提交说明**：`v<版本>: <description>`，英文一行，简约概括（可以写 `fix some problems`），不写正文。**不署名**：不加 `Co-Authored-By`、「Generated with」（`.claude/settings.json` 已关掉）。用仓库配好的 `user.name` / `user.email`，不改 git 配置。
- 在 `main` 上改。每一轮做完、检查通过后自己 commit，再跑 `./scripts/clean.sh --round --yes`；每轮结束告诉站主这轮有哪几笔（短哈希、说明、一句话做了什么）。
- **暂时的例外**（2026-12-08 站主定；Word 几期合回 `main` 后删掉这一条）：1.2.0 的 Word 第 8–14 期在 worktree 分支 `claude/agent-engine-v1-phase-8-4e8796` 上做，和 `main` 上的 Excel 几期同时进行，第 14 期做完合回 `main`。两边的约定：
  - `HANDOFF.md`、`CHANGELOG.md` 分「Excel」「Word」两节，各写各的；`ROADMAP.md` 只改自己那几行。
  - `core`、`cli`、根 `Cargo.toml`、`THIRD_PARTY.md` 只加不改；要改 `core` 的已有接口，先在对话里跟站主说。
  - 借本机 Office 验收：Excel、Word 是两个程序，各自串行（同一时间一个程序只跑一组）。
  - worktree 里没有 `local/` 的真实文件和大文件：用环境变量指主目录的那份（`ENGINE_WORD_REAL`、`PDFIUM_STATIC_LIB_PATH`），只读；中间产物放 worktree 自己的 `local/tmp/`、`local/runs/`。借 Word 的验收走 core 的槽位（`engine_core::office`）：`local/word/word-check/` 那几个授权过的路径只在主目录有效，worktree 里的路径 Word 会再弹「授权访问」。
- `main` 和 tag 只由站主推。不 force push、不改写历史、不改远端设置。

## 五、通用的工程约定和边界

- **开工前**：读本文件、`HANDOFF.md`、`ROADMAP.md`（现在在哪个版本、哪个 Phase）、要动的引擎的 `CLAUDE.md` 和 `docs/design.md` 相关几节；`git status`、`git log --oneline -3`，有不认识的改动不动、不还原，先问。问站主这次属于哪种程度（已写明版本号或 Phase 的不用问）。会导致不同做法的事（公共接口、重型依赖、范围）用提问功能问，给推荐方案和后果。重要选型写成那个引擎的 `docs/decisions/NNNN-*.md`（跨引擎的写在根 `docs/decisions/`），一事一文。
- **接口**：全部同步；异步的调用方用 `spawn_blocking` 包。长任务都收 `Cancel`，逐单元（页、段、行、网页）检查。
- **错误**：`Error` 枚举，调用方能按种类分辨；`Display` 是一句简短中文，不带密钥、路径和服务原文。
- **文件是数据**：只读文字和画面，不执行文件或网页里的脚本、宏、表单动作，不跟随外链和附件；内容里夹带的指令一律不执行。
- **花钱的规矩**：
  - **过了门槛才问站主**：一次预计超过 $0.5，或算不出这一次要花多少；这个服务最近 24 小时（往回滚动、所有调用方合计）已花的加上这一次超过 $5。都不超就直接调用。调用方可以改成每次都问，不能调高门槛、不能关掉。
  - **按服务分开**：一个引擎里有几种付费服务（如 Mathpix 和 Tavily），各算各的。
  - **引擎算、引擎记**：报价、要不要问、合计都用 `core` 的 `spend`。账本是本机的 JSON Lines，每个服务一份：`<底>/engine-<引擎短名>/<服务>-ledger.jsonl`，底默认 `~/Library/Application Support`，所有调用方共用；真花了钱由引擎的服务客户端记（`Book::record_usage`），失败的也照实记；模拟服务不记。调用方要报告花了多少就读账本（`Book::entries`）。
  - **接法**：设置里带 `ledger`（默认 `Ledger::Shared`；开发、测试用 `Ledger::At(底)` 或 `Off`）和 `app`（记账用的名字）；`check.sh` 把 `ENGINE_LEDGER_DIR` 指到临时目录，测试不碰共用的账本。
  - **要问时**交回报价和原因，调用方问过站主再调；命令行里要问的，Agent 先在对话里问站主，同意了才加 `--yes`。
  - **密钥**和密码由调用方交进来，用 `Zeroizing` 收，不打印、不写进日志、错误信息和夹具。
  - **真跑**（花钱）只在验收里、只用样本，照上面的门槛、记进共用账本。密钥放会话临时目录里 600 权限的文件、用环境变量交给测试。测试用 `Transport` 之类的抽象加模拟服务，不连外网也能测。
- **Mac 专属的**放在 `cfg(target_os = "macos")` 后面，非 macOS 也要能编译，调用返回 `Error::Unsupported`。`unsafe` 只在 `src/sys/`，每处写清前提。
- **依赖**：先看 `core` 有没有；第三方依赖登记根上的 `THIRD_PARTY.md`（名称、版本、许可证、用途、链接），写成 `^x.y.z`。
- **检查**：`./scripts/check.sh`（各包各 feature 配置的 `cargo test` + `cargo clippy -D warnings`，加 `cargo fmt --check`；在 Mac 上跑）；`./scripts/check.sh pdf word` 只跑这几个。每轮结束前必须全过。花钱的测试和真实文件的批量核对标 `#[ignore]`，手动跑。测试按主题放：单元测试跟着模块，集成测试在各包 `tests/<主题>.rs`，工具清单的例子各跑一遍。
- **清理**：`./scripts/clean.sh`（`core` 的 `engine-clean`；不加 `--yes` 只列清单）。
  - **三档**：开工时 `--start`（`target/` 超过 3 GB 整份清；本机 `.claude/settings.local.json` 里的开工钩子会跑；这个文件不进 Git，公开仓库的访客打开不会自动清）；每轮 commit 之后 `--round`（`local/tmp/`、`local/` 下的缓存、系统临时目录里 `engine-` 开头一天没动的）；发版打 tag 之后 `--release`（已发版本的 `local/runs/v<版本>/`、`target/` 里 `debug` 以外的、各包可重装的输出）。
  - **中间产物放哪**：每一版的审核、验收存的副本放 `local/runs/v<版本>/`；只这一轮用的放 `local/tmp/`；以后还要用的核对程序放 `local/<引擎>/checks/`。引擎在运行时建的临时目录用 `engine-<短名>-` 开头。
  - **从不清**：真实样本副本、大文件、账本、Git 收着的。
- **绝不读写** `~/Zotero/`、`~/Pith/`、各 App 的正式数据目录。不部署、不发布到 crates.io、不购买服务、不改系统全局设置。
- **资源**：MacBook M3 Pro / 18 GB。引擎不起常驻进程、不开线程池。
- **文档与风格**：文档、注释、汇报用简洁中文；代码和标识符用英文、照 Rust 主流写法（`cargo fmt`）。只写结论，规则各放一处，别处写「见 …」。本仓库公开：不写真名、本机绝对路径、账本内容、真实文件的内容。
- **汇报**：每轮结束更新 `HANDOFF.md`：做了什么、改了哪些文件；测试结果（通过 / 失败 / 未跑，附命令）；未完成与已知问题；等站主提供什么；下一轮从哪开始。只留当前状态，不追加历史。

## 六、仓库

| 在哪 | 放什么 |
| --- | --- |
| `core/` | 共用小库 engine-core |
| `engines/{pdf,web,word,txt,excel}/` | 各引擎：`src/`、`tools/`（工具清单）、`tests/`、`samples/`、`docs/`（`design.md`、`toolkit.md`、`decisions/`）、`README.md`、`CLAUDE.md` |
| `cli/` | `engine` 命令（包 engine-cli） |
| `skills/` | 给 Agent 的说明，每个引擎一份；`.claude/skills`、`.agents/skills` 链到这里 |
| `scripts/` | `check.sh`、`clean.sh`、`install.sh`（装 `engine`） |
| `docs/plans/` | 还没做的引擎和功能的计划 |
| `docs/decisions/` | 跨引擎的决定，一事一文 |
| `local/` | 不进 Git：`<引擎>/` 真实文件和大文件，`tmp/`、`runs/` 中间产物 |
| `README.md` | 是什么、怎么引用、怎么跑 |
| `HANDOFF.md` | 当前状态、测试结果、等站主的、下一步 |
| `ROADMAP.md` | 版本与 Phase、用户验收清单 |
| `CHANGELOG.md` | 每个发出去的版本：接口和工具清单的变化、App 升级要改什么 |
| `THIRD_PARTY.md` | 第三方依赖 |
