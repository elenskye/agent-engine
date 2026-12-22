# engine-word

Word 引擎（Rust 库 + 给 Agent 的工具包，命令行是仓库根的 `engine`）。App 把 .docx 交进来，拿回带编号的正文、找到的位置、生成或改好的新文件；Word 处理只维护这一份，界面、文件权限、业务数据各 App 自己管。

能做的（工具清单见 `docs/toolkit.md`「有哪些工具」）：读、找、看结构；从 Markdown 生成；润色写回（可写成修订）；批注、修订、对比、清稿、读回；表格、图片、脚注、题注和交叉引用、公式、照模板填；按规范排版和数字数；借本机 Word 出页图、更新目录和域（Mac）。改文件的工具写出前独立核对，都能 `check_only` 预览。

Word 插件和引文留在 Pith。设计见 `docs/design.md`，接线见 `docs/toolkit.md`，为什么见 `docs/decisions.md`；接口变化见根 `CHANGELOG.md`，已知局限见根 `ROADMAP.md`。

## App 怎么引用

```toml
[dependencies]
engine-word = { git = "https://github.com/elenskye/agent-engine", tag = "v<版本>" }
```

## 开发

```bash
./scripts/check.sh word   # 在仓库根跑
```

样本文档（feature `samples`）写到 `samples/out/`：

```bash
cargo run --example word_samples --features samples
```

命令行见 `docs/toolkit.md`「命令行」。只看给模型的文字：

```bash
cargo run --example read -- <文件.docx> [从第几段起] [最多几段]
```

## 本机核对（不进 Git、默认不跑）

真实副本、公开样本、对照和核对脚本放仓库根的 `local/word/`（公开样本的来源在 `local/word/public/SOURCES.md`）。命令在 `engines/word/` 里跑，加测试名只跑一项：

```bash
ENGINE_WORD_REAL=$PWD/../../local/word cargo test --release --features samples --test real -- --ignored --nocapture
```

`real` 每个工具一项（见 `tests/real.rs`；`real_word_count` 要的 Word 数值由 `local/word/checks/word_counts.py` 借本机 Word 数）。润色写回另有 `--test edit`。

借本机 Word 打开生成、改过、排过的文件，更新目录、导出 PDF（Mac，一次一个）：

```bash
ENGINE_WORD_REAL=$PWD/../../local/word cargo test --features samples --test word_app --test word_review -- --ignored --nocapture --test-threads=1
```
