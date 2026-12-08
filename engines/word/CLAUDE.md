# engines/word（engine-word）

Word 引擎，管 .docx：读（段落、样式、表格、脚注、分节、公式，按编号给模型）；生成（一份中性文档 → .docx，带公式）；LaTeX 写成 Word 公式（插入、替换、删、改编号）；润色写回（只改不同的字，格式原样；可写成修订）；批注（加、回复、标已解决、删）、修订（列出、接受、拒绝）；两份对比写成修订；清稿；表格（增删行列、改格子、插删整表）；图片（换、插、删，列出在 `word_outline`）；脚注、尾注（加、整条换字、删）；题注、书签、交叉引用、超链接（加删改，列出在 `word_outline`）；新表题、图题写成题注域（SEQ），中间加删以后引擎重算题注编号和交叉引用（`fields`）；改样式和页面、按规范排版；用另一个解析器独立核对。页图（借本机 Word 导出，`word_pages`）；借本机 Word 更新目录、页码和域，只把结果搬回原件（`word_update`）。.doc、Pages 这类只读文字。Word 插件（模板、宏、桥接）和引文留在 Pith；界面、文件权限、业务数据归调用方。根上的 `CLAUDE.md` 照样守，这里只写本引擎自己的。

- **依赖**：`zip`（读写 OPC 包）、`quick-xml`（可编辑的 XML 树，没改的按原字节写回）、`roxmltree`（独立核对用的另一个解析器）、`regex`、`serde`、`serde_json`、`sha2`、`pulldown-cmark`。不引 `docx-rs` 这类会整份重写文件的库。
- **Mac 专属的**（`cfg(target_os = "macos")` 后面，非 Mac 交 `Unsupported`）：系统 `textutil` 读 .doc、.rtf 的文字（Pages 同一条路）；借本机装的 Word（core 的槽位）把 .docx 导出成 PDF，再交 engine-pdf（只在 Mac 上依赖，CoreGraphics 渲染）画页图（`src/pages/`）；没装 Word 时用系统快速查看拿第一页缩略图。借本机 Word 更新目录、页码和域再搬回原件（`src/update/`）。别的全是纯 Rust。
- **位置约定**（读、find、润色、批注共用）：
  - **段落编号**：正文里每个段落按文档顺序从 1 编号，表格里的段落也编；「读」给的编号和 find、改动用的是同一套。
  - **所在容器**：正文、表格（第几个表格、第几行第几格）、脚注、尾注、页眉页脚（第几节、哪一种）、批注，各自从 1 编号。
  - **段内位置**：按字（Unicode 字符）数，从 0 起。
  - 改动和计划都带「段落编号 + 开头几个字」，开头对不上就拒绝。
- **改文件**：只交回新文件的字节；没改的部件、标签、文字按原字节写回；写出前用 `verify` 独立核对，核对不过不交文件。润色默认直接改，`track: true` 写成 Word 修订（`src/edit_track.rs`，核对在 `src/verify_track.rs`）；批注、修订的核对各有独立的一条路（`comments.rs` 里读回、`verify_revisions.rs`）。所有写工具都能 `check_only`（照样生成、核对，不交文件），结果带逐段前后对照（`src/preview.rs`）。
- **边界**：引文（Zotero 引文域、citeproc、书目刷新）和排版的业务（从要求文档提炼规范、生成计划）留在 App；引擎给通用的接口：读写内容控件和域、包和 XML 树、规范和计划的格式。
- **真实文件**：`local/word/`（`real-thesis/` 真实论文和学校规范的只读副本、`public/` 公开的模板和学位论文、`word-check/` 给 Word 打开的固定槽位）。批量核对 `tests/real.rs`、借 Word 打开 `tests/word_app.rs`，都标 `#[ignore]`，`ENGINE_WORD_REAL` 指向 `local/word`。Word 的沙盒对每个新路径弹一次「授权访问」，槽位路径不要改（仓库挪了位置、在 worktree 里跑都算新路径）。1.2.0 起新写的借 Word 的测试走 core 的槽位（`engine_core::office`，不用授权），如 `word_opens_written_formulas`；`tests/word_review.rs` 让 Word 自己数批注和修订、全部接受和全部拒绝，和引擎的结果比。
- **检查**：`./scripts/check.sh word`（默认、`samples`；装了 `aarch64-unknown-linux-gnu` 再交叉 clippy 一遍）。
- 设计稿 `docs/design.md`，接线说明 `docs/toolkit.md`，选型 `docs/decisions/`，工具清单 `tools/*.json`。
