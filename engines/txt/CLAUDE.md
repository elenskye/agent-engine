# engines/txt（engine-txt）

纯文本引擎：读 txt（猜编码）、Markdown、EPUB、RTF、字幕 srt / vtt，交回带位置的文字、目录和元数据，并提供 `txt_find`（也认正则）；`txt_edit` 改纯文本、Markdown、字幕里的几处字，照原编码、BOM、换行交回新文件的字节（1.2.0，设计稿 §8），EPUB、RTF 只读。本机的 HTML 文件交给 engine-web。界面、文件权限、业务数据（知识库分段、段落角色、段落号怎么编）归调用方。根上的 `CLAUDE.md` 照样守，这里只写本引擎自己的。

- **依赖**：编码识别、工具包、find、取消用 core；Markdown 用 `pulldown-cmark`（带原文偏移）；EPUB 用 `zip` + 容错的 XML 读法（`src/markup.rs`：认 HTML 实体、自闭合、没关上的标签，从不失败）。
- **Mac 专属**：只有 RTF，借系统的 `textutil`；Linux 上交 `unsupported`。其余全是纯 Rust。
- **位置约定**（读、目录、find 共用）：
  - txt：行号（从 1 起），一段给起止行；
  - Markdown：标题路径（「第一章 › 一、背景」）+ 这一节里的第几段，另给起止行；
  - EPUB：书脊第几项和文件名、所在章（目录标题）、章里的第几段、页码表的页码（段内分页点精确到命中处）；
  - 字幕：第几条 + 起止时间（`00:12:03,400 → 00:12:06,100`）。
- **改文件**：只交回新文件的字节；改到的行重新编码、别的行原字节照搬；核对用另一种办法（`src/edit/verify.rs` 不用 `src/edit/write.rs` 的东西，`tests/rules.rs` 守着）。
- **边界**：HTML、XHTML 不自己解析，交 `other_engine` 错误，提示用 `web_extract`；PDF、Word、Excel、PPT 同样指到对应引擎。EPUB 只读没加密的；有版权保护的报 `drm`，不尝试解。
- **真实文件**：`local/txt/`（`txt/`、`md/`、`epub/`、`subtitles/`、`rtf/`，来源见 `local/txt/SOURCES.md`）。测试用 `ENGINE_TXT_LOCAL=$PWD/local/txt` 指过去，没有就跳过。
- **检查**：`./scripts/check.sh txt`（默认、`samples`）。
- 设计稿 `docs/design.md`，接线说明 `docs/toolkit.md`，和旧实现对照的当时结果 `docs/compare-*.md`，能力对比（调研记录）`docs/txt-capabilities.md`，选型 `docs/decisions/`。
