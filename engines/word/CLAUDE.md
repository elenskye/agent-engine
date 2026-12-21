# engines/word（engine-word）

Word 引擎，管 .docx（.doc、.rtf、.odt、Pages 只读文字）；能做什么见 `README.md`。Word 插件（模板、宏、桥接）和引文留在 Pith；界面、文件权限、业务数据归调用方。根上的 `CLAUDE.md` 照样守，这里只写本引擎自己的。

- **依赖**：`zip`（读写 OPC 包）、`quick-xml`（可编辑的 XML 树，没改的按原字节写回）、`roxmltree`（独立核对用的另一个解析器）、`regex`、`serde`、`serde_json`、`sha2`、`pulldown-cmark`。不引 `docx-rs` 这类会整份重写文件的库。升 `zip` 和压缩后端要重跑排版的对照（`docs/decisions.md`「原字节和依赖」）。
- **Mac 专属的**（`cfg(target_os = "macos")` 后面，非 Mac 交 `Unsupported`）：系统 `textutil` 读 .doc、.rtf、.odt 的文字，借 Pages 读 Pages；借本机 Word（core 的槽位）导出 PDF 再交 engine-pdf（只在 Mac 上依赖，CoreGraphics 渲染）画页图，没装 Word 用系统快速查看；借本机 Word 更新目录、页码和域再搬回原件。别的全是纯 Rust。
- **位置约定**（读、find、所有写工具共用，细节见 `docs/design.md` §4、§12.1）：段落编号按文档顺序从 1 起，表格、文本框里的也编；容器（表格、脚注、尾注、页眉页脚、批注）各自从 1 编；段内位置按 Unicode 字符从 0 起。改动带「段落编号 + 开头几个字」，已有对象用「X N」的 N、参数名就是 X（`table`、`image`、`math`、`comment`、`note`、`link`），可加 `was` 核对。
- **改文件**：只交回新文件的字节；没改的部件、标签、文字按原字节写回；写出前另一条路独立核对（核对在 `src/verify/` 和各写工具模块自己的 `check`），不过不交文件。所有写工具都能 `check_only`，结果带逐段对照，每条对回请求里哪一项。`ops` 每项只收用得上的字段，字段表在 `op_fields`，加字段两处一起改。
- **数数**：工具叫 `word_count`（原 `word_check`，2026-12-21 改名），查格式用 `word_format` 的 `check_only`。
- **借 Word 的测试**：测试和清单例子用假的（`pages::Fake`、`update::use_fake_word`，feature `samples`），不开真 Word。
- **真实文件**：`local/word/`（`real-thesis/` 真实论文和学校规范的只读副本、`public/` 公开的模板和学位论文、`baseline/` 真实副本的对照、`checks/` 本机核对脚本、`word-check/` 给 Word 打开的固定路径）。批量核对 `tests/real.rs`、借 Word 打开 `tests/word_app.rs`、`tests/word_review.rs`，都标 `#[ignore]`，`ENGINE_WORD_REAL` 指向 `local/word`。旧的借 Word 测试用固定路径，Word 的沙盒对每个新路径弹一次「授权访问」，路径不要改（仓库挪了位置、在 worktree 里跑都算新路径）；新写的走 core 的槽位（`engine_core::office`，不用授权）。**别拿故意弄坏的文件去问 Word**：它会停在对话框上，后面的测试都卡住。
- **检查**：`./scripts/check.sh word`（默认、`samples`；装了 `aarch64-unknown-linux-gnu` 再交叉 clippy 一遍）。
- 设计稿 `docs/design.md`，接线说明 `docs/toolkit.md`，为什么 `docs/decisions.md`，工具清单 `tools/*.json`。
