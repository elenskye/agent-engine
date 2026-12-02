# HANDOFF

更新于 2026-12-02。**1.0.0 第 2 期（命令行）做完**，等站主说「进入下一期」。计划在 Pith `docs/decisions/0053`，本仓库的期表在 `ROADMAP.md`。第 1 期（合并）做了什么见 git 的那两笔和 `CHANGELOG.md`。

## 这一期做了什么

- **`engine` 命令**（新包 `engine-cli`，`cli/src/main.rs`；骨架在 `core/src/command.rs`）：一个命令管全部 39 个工具。
  - `engine list`（一行一个，花钱的注明要调用方给密钥）、`describe <工具>`、`call <工具> '<JSON>'`、`tools`（全部清单 JSON，带版本、编进去的能力和每个工具属于哪个引擎）、`skills <文件夹>`、`version`。
  - `call` 默认打印给人和 Agent 看的文字：正文、没读完时接着取的参数、「附件：路径（类型）」、花了多少；`--json` 打印整个结果（App 用）。参数可以写 `@文件`。文字超过 25000 字（Claude Code 截输出的线以下）时全文写成附件、只印开头。`--progress` 把进度写到标准错误。第一下 Ctrl-C / SIGTERM 取消，第二下退出。
  - **调用方怎么交东西**：`--context <文件>` 或 `--context -`（标准输入）交一个 JSON：`app`、`keys`、`read`（允许读的文件和文件夹，按真实路径比，`..` 和链接绕不出去）、`out`、`ledger`、`prices`、`overrides`、`web`（`seen_urls`、`article`）。细则 `core/docs/design.md` §4.1。
  - **密钥只从 context 来，不读环境变量**：外面的 Agent 不交 context，花钱的工具一律报 `auth`（0053「外面的 Agent 只能用不花钱的」）。PDF 密码也走 context 的 `keys`。
  - 各引擎自己的命令行（`engine-pdf` 等五个）拿掉了。core 加了 `call::Kit`（不同状态类型的工具包放在一起）；`cli::run`、`LocalHost`（读环境变量里的密钥）留给各引擎的测试和示范引擎。
- **装**：`./scripts/install.sh`：编 release 版，Mac 上找得到 PDFium 静态库就带 `pdfium`，网页带 WebKit 渲染，放到 `~/.local/bin/engine`（先放新文件再换名）。**已经装好了**（`engine version --json` → pdf、pdfium、render 都是 true）。
- **给 Agent 的说明**（站主定：仓库里 + 抄进项目，不动全局）：`skills/engine-{pdf,web,word,txt,excel}/SKILL.md`：什么时候用、有哪些工具和常用参数、位置怎么写、注意什么，加一段共用的「怎么调」（退出码、附件、长结果、不改原文件、花钱的工具这里用不了、命令找不到怎么办）。文件夹名和 `name` 一样（Agent Skills 的格式要求）。本仓库 `.claude/skills`、`.agents/skills` 链到 `skills/`；说明编进 `engine`，`engine skills <文件夹>` 写进那个文件夹的 `.claude/skills/engine-*/`（Pith 初始化的项目里那是 `skills/` 的链接，就写进 `skills/`），只动这五个文件夹。
- **Claude Work（Cowork）跑不了本机命令行**：它的命令在 Mac 上的一个 Linux 虚拟机里跑，宿主的程序进不去（Anthropic 帮助中心「Claude Cowork architecture overview」，第三方指南也这么写）。`engine` 的 PDF 只在 macOS 上，照 0053「跑不了先不管」。
- **文档**：根 `CLAUDE.md`（开头一句「只是想用引擎」指到 skills；「命令行」「给 Agent 的说明」两条；仓库表加 `cli/`、`skills/`、`install.sh`）、`README.md`「命令行」、`core/docs/design.md` §4、各引擎 `README.md` 和 `docs/toolkit.md` 的命令（`cargo run --bin engine-x --` → `engine`，环境变量密钥 → context）、`docs/plans/web.md`（经命令行时缓存、站点间隔只在一次调用里、后备由 App 做）、`CHANGELOG.md`（含「App 升级要改什么」）、`THIRD_PARTY.md`（`ctrlc`）、`ROADMAP.md`。

## 验证

- `./scripts/check.sh`：全部通过（新加 `cli`：默认配置的测试和 clippy，Mac 上再加 `pdfium` 的 clippy）。
- `cli/tests/engine.rs` 10 个：子命令和清单；文字和 JSON 两种输出、`@文件`、错的参数；`read` 限读（含 `..` 绕出去）；环境变量里的 Tavily 密钥不算（报 `auth`、不发请求）；覆盖要求先问（退出码 3，加 `--yes` 过）和关掉工具；长文字落文件；`engine skills` 写进链接过的 `skills/`、不动别的 Skill；PDF 页图落到 context 的 `out`、加密 PDF 的密码从 context 交（输出里没有密码）；每份 SKILL.md 的名字和文件夹一样、提到的工具都真有。
- **照 Skill 当外面的 Agent 用一遍**（装好的 `engine`，真实文件）：英文论文 `pdf_info`、`pdf_read` 第 3 页（带印刷页码 793）、`pdf_find` 一句跨了行尾断词（inequa-lity）的原话找到第 3 页；Word 学位论文模板 `word_outline`；网页快照 `web_extract`；EPUB `txt_info`（纸书页码、目录）；加了密码的表格报 `locked`。另试了取消（`pdf_ocr` 中途 SIGTERM → `cancelled`）、`--progress`、报价流程、覆盖写错（退出码 2）。
- **没做**：在 Claude Code 里开一个新会话真让它读（不从这里启动别的 Coding CLI），放进 `ROADMAP.md`「用户验收清单」第 2 期那一条，站主自己点。

## 已知问题

- engine-web 的 `render::socks::tests::local_targets_are_refused_and_the_allowed_one_goes_through` 偶尔不过（合并前就有，端口重用撞上）。重跑就过，没修。
- 本机识别的测试忽然少认出几行：**这一期又碰到一次**（`tests/tools.rs` 的 `read_says_when_the_text_layer_is_fragmented`，测试程序 `tools-<哈希>`）。同一个程序复制到别处跑就过（33 s，现编模型；坏的那份 0.8 s 就交了），删掉 `~/Library/Caches/tools-<哈希>` 再跑过了。试了「第一次跑就几个测试并行」，没复现，原因还不知道。办法写在 `engines/pdf/CLAUDE.md`。装好的 `engine` 也按程序名缓存，名字是 `engine`。
- 读某些 PDF 时 macOS 往标准错误写一行「CoreGraphics PDF has logged an error」：系统框架打的，不影响结果。
- 经命令行调网页工具时，页面缓存和站点间隔只在一次调用里有效（`docs/plans/web.md`）；第 3 期接 App 时看要不要加缓存文件夹。

## 等站主

- 验收（`ROADMAP.md`「用户验收清单」）：在本仓库里打开 Claude Code，让它读一份 PDF 的某一页、找一句话。
- 第 3 期开头要站主在 GitHub 建 `agent-engine` 仓库、推 `v1.0.0`（到时会给命令）。

## 下一步

第 3 期：两个 App 改钉（`ROADMAP.md`）。Pith 这边是 Pith 2.0.0 第 1 期：对话里的引擎工具改成启动时读 `engine tools`、调用时起 `engine call --json --context -`（`CHANGELOG.md`「App 升级要改什么」）。
