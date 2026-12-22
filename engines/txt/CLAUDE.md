# engines/txt（engine-txt）

纯文本引擎：txt、Markdown、EPUB、RTF、字幕；`txt_edit` 只改纯文本、Markdown、字幕，EPUB、RTF 只读。根上的 `CLAUDE.md` 照样守，这里只写本引擎自己的。

- **依赖**：编码识别、工具包、find、取消、稳定编号用 core；Markdown 用 `pulldown-cmark`；EPUB 用 `zip` 加自己的容错 XML 读法。
- **Mac 专属**：只有 RTF（借系统的 `textutil`），别处报 `unsupported`；其余是纯 Rust。
- **位置约定**见 `docs/design.md` §4.1。
- **改文件**：只交回新文件的字节；核对走另一条路，不用写回的代码（`tests/rules.rs` 守着）。
- **边界**：HTML、PDF、Word、表格、幻灯片、图片报 `other_engine` 指到对应引擎，录音、视频只说还读不了；EPUB 只读没加密的，有 DRM 报 `drm`，不尝试解。
- **真实文件**：仓库根 `local/txt/`（来源见 `local/txt/SOURCES.md`），测试用 `ENGINE_TXT_LOCAL` 指过去，没有就跳过。
- **检查**：`./scripts/check.sh txt`。
- 文档：设计 `docs/design.md`，接线 `docs/toolkit.md`，为什么 `docs/decisions.md`。
