# HANDOFF

更新于 2026-12-02。**1.0.0 第 1 期（合并）做完**，等站主说「进入下一期」。计划在 Pith `docs/decisions/0053`，本仓库的期表在 `ROADMAP.md`。

## 这一期做了什么

- **一个仓库**：`git init`，干净的第一笔（不带旧仓库的历史），MIT。Cargo 工作区 `core/` + `engines/{pdf,web,word,txt,excel}/`，引擎之间是本地路径依赖，整个仓库一个版本号 1.0.0（`[workspace.package]`），包名照旧（站主定）。各包从哪一版合过来、变了什么见 `CHANGELOG.md`。
- **engine-word**：带了没推的两笔（v0.5.0 第 2 期 `word_math`），没带那几个没进 Git 的文件夹（站主定）。
- **engine-pdf**：阅读器网页套件 `web/` 和试用页 `examples/studio` 没带（Pith、Pomelo 各存一份，第 3 期做）。
- **准则重写**：根 `CLAUDE.md`（`AGENTS.md` 链过去）：Agent First、Agent Only、只用 Claude Code、一个版本号、花钱的规矩、公开仓库不写私人内容。各引擎自己的规矩在 `core/CLAUDE.md`、`engines/<引擎>/CLAUDE.md`。去掉了 Codex 分工、三家 App 的接入顺序、每个引擎抄一份准则。
- **文档**：每个引擎带设计稿、接线说明、决定（站主定）；还没做的计划放 `docs/plans/`（word、excel、ppt、image、web）；人看的试用页都不带（站主定）。旧仓库的 `HANDOFF` / `ROADMAP` 没带：决定里写的「见 `HANDOFF.md`」「`ROADMAP.md` v0.x」指当时各引擎自己的那份；写的 `local/…` 指当时引擎目录下的，现在在仓库根 `local/<引擎>/`。
- **公开前过了一遍**：真名、本机路径、账本、App 内部的东西、真实文件的内容；收尾时又去掉了两处（一个券商名、一个学校名）。
- **真实样本**搬进仓库根 `local/<引擎>/`（不进 Git，约 750 MB）；每轮的中间产物放 `local/tmp/<引擎>/`。PDFium 静态库在 `local/pdf/pdfium/`。
- **检查**：`./scripts/check.sh` 一条命令跑完：`cargo fmt --check`，每个包每种 feature 组合的测试和 `clippy -D warnings`；`./scripts/check.sh pdf word` 只跑几个。最低 Rust 升到 1.88，`clippy --fix` 跟着改了 let 链这类写法（不改行为）。
- **清理**：`scripts/clean.sh` 装工作区自己的 `engine-clean`；`clean::plan` 也找各包目录下可重装的输出（`core/`、`engines/*/`），`.gitignore` 改成 `**/samples/out/`。
- **修了一个旧 Bug**（engine-web，合并前就有）：存下的网页前 4 KB 的末尾落在汉字中间时，`web_extract` 读文件会崩。真实快照里有 3 份这样（教育部、中文维基）。加了单元测试。**Pith 1.3.x 钉的 engine-web v0.6.1 也有这个 Bug**：导入这样存下的网页会崩；Pith 2.0.0 第 1 期改钉 agent-engine 时一起修掉。

## 验证

- `./scripts/check.sh`：全部通过（「已知问题」里那个测试偶尔不过，重跑就过）。
- **新旧对照**（`local/runs/v1.0.0/compare-old-new.py`：旧仓库和新仓库的命令行对同一批真实文件调同样的工具，比交回的 JSON）：
  - PDF：20 份（论文、扫描件、OCR 样本），`pdf_info`、`pdf_read`（前 3 页）、`pdf_find` 60 次调用全一样。
  - 网页：191 份快照的 `web_extract`，188 份一样；另 3 份新旧都崩（上面那个 Bug），修了以后能读。
- **真实文件的批量核对**（标 `#[ignore]` 的，在各自的 `engines/<引擎>/` 下跑，都过）：
  - Word：`ENGINE_WORD_REAL=$PWD/../../local/word cargo test --release --features samples --test real -- --ignored`（6 项：读、排版、工具、新补几样、字数、公式），`--test edit real_files_round_trip -- --ignored`。
  - txt：`ENGINE_TXT_LOCAL=$PWD/../../local/txt cargo test --release --features samples --test real_files --test legacy --test pomelo --test baseline --test compare -- --nocapture`：和 Pith 读 EPUB 逐块一致，和 Pomelo 认 Markdown 0 处不同；`baseline` 里标「可以变」的只是文档本身改了。
  - Excel：`ENGINE_EXCEL_REAL=$PWD/../../local/excel cargo test --release --features samples --test real -- --ignored`：读了 34 份（5 份是不支持或该报错的），和 calamine 逐格对 0 处不同，流式读和整张读 0 处不同。
- **没跑**：借 Word、Excel、Numbers 打开的验收（`word_app`、Excel 重算、`ENGINE_EXCEL_NUMBERS`）。Word 的固定槽位挪到了 `local/word/word-check/`，下次跑 Word 会对新路径再要一次「授权访问」。花钱的真跑（Mathpix、Tavily）这一期不跑。

## 已知问题

- engine-web 的 `render::socks::tests::local_targets_are_refused_and_the_allowed_one_goes_through` 偶尔不过（合并前就有）：关掉代理后马上重用同一个端口，有时撞上。重跑就过，没修。
- 本机识别的测试忽然少认出几行：macOS 按程序名缓存 Vision 编译好的模型，这次测试程序 `read-<哈希>` 那份缓存坏了，删掉 `~/Library/Caches/read-<哈希>` 就好（写进了 `engines/pdf/CLAUDE.md`）。

## 等站主

- 现在没有要做的。第 3 期开头要站主在 GitHub 建 `agent-engine` 仓库、推 `v1.0.0`。
- 验收：在仓库根跑 `./scripts/check.sh`，最后一行是「全部通过」（`ROADMAP.md`「用户验收清单」）。

## 下一步

第 2 期：一个 `engine` 命令（`cli/`）和 `skills/`，见 `ROADMAP.md`。
