# 0002 对照怎么存、依赖版本跟 Pith 锁一致

2026-11-27，v0.2.0 Phase 1–2。真实副本由本机 Claude 从 Pith 复制、这一轮由本机 Claude 直接实施（不经 Codex），是站主定的；下面的做法是本机 Claude 定的。

## 对照

- 搬代码之前，用 Pith（`c723c11`）的 docx-engine 跑一遍，存成对照。旧仓库的 `tools/pith-baseline` 是单独的 Cargo 项目，通过路径依赖读取本机的 Pith 仓库。
- 每份对照：整份文件和各部件（解压后）的 SHA-256、读进来直接写回的 SHA-256、`outline` 的 JSON、`doc_text`、`verify::snapshot`、写回前后 `compare` 的结果。后三样给 Phase 3 用。
- 样本的对照仍随仓库保存，见本引擎的 `tests/fixtures/baseline/`。真实副本的对照只放本机的 `local/baseline/`，因为有正文。
- 合并时只保留了已生成的对照，`tools/pith-baseline`、`tools/old-baseline` 均未迁入。现有测试直接使用留存的对照。需要重做时，先从旧仓库取回对应的生成程序，确认它使用当时的 App 源码版本，再生成并核对结果。

## 依赖版本

- `zip`、`quick-xml`、`roxmltree` 和压缩后端（`flate2` 1.1.11 + `zlib-rs` 0.6.8）锁成和 Pith 的 `Cargo.lock` 一样（`Cargo.lock` 从 Pith 的复制再裁剪）。
- 原因：没改的部件按原压缩字节复制，和版本无关；但改过的部件、新生成的文件要重新压缩，压出来的字节取决于 `zip` 和压缩后端的版本。v0.4 搬排版、v0.5 接 Pith 都要求「排出的文件和 docx-engine 逐字节一样」，所以接 Pith 之前不升这几个；要升就和 Pith 一起升、重做对照。
- 只引用到的依赖：`regex`、`serde` 到用它们的 Phase 再引；`serde_json`、`sha2` 现在只在测试里。

## 代码排版

搬来的代码照本引擎的规矩用 `cargo fmt`（默认配置）重排，和 Pith 里的写法不一样；行为不变靠对照测试保证，不靠逐行比源码。
