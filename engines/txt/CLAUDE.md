# engines/txt（engine-txt）

纯文本引擎：txt、Markdown、EPUB、RTF、字幕；`txt_edit` 只改纯文本、Markdown、字幕，EPUB、RTF 只读。根上的 `CLAUDE.md` 照样守，这里只写本引擎自己的。

- **Mac 专属**：只有 RTF（借系统的 `textutil`），别处报 `unsupported`；其余是纯 Rust。
- **位置约定**见 `docs/design.md` §4.1。
- **改文件**：只交回新文件的字节；核对走另一条路，不用写回的代码（`tests/rules.rs` 守着）。
- **边界**：别的引擎管的格式（含录音、视频）报 `other_engine` 指到对应的工具；EPUB 只读没加密的，有 DRM 报 `drm`，不尝试解。
- **真实文件**：仓库根 `local/txt/`（来源见 `local/txt/SOURCES.md`），怎么跑见 `README.md`。
- **检查**：`./scripts/check.sh txt`。
- 文档：设计 `docs/design.md`，接线 `docs/toolkit.md`，为什么 `docs/decisions.md`。
