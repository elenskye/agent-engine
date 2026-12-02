# CHANGELOG

## 1.0.0（还没发）

八个引擎仓库合成一个 Cargo 工作区，一个版本号。各包从这些版本合过来，公共接口和工具清单都没变（Word 多了 `word_math`）：

| 包 | 原来的版本 | 变了什么 |
| --- | --- | --- |
| engine-core | v0.5.1 | `clean::plan` 也找工作区各包（`core/`、`engines/*/`）里可重装的输出 |
| engine-pdf | v1.0.3 | 不再带阅读器网页套件 `web/`（Pith、Pomelo 各存一份）和试用页 `examples/studio`；PDFium 静态库挪到 `local/pdf/pdfium/` |
| engine-web | v0.6.1 | 修：网页前 4 KB 的末尾落在多字节字符中间时 `web_extract` 读文件崩溃（找存网页时写的原网址那一步） |
| engine-word | v0.5.0 第 2 期 | 新工具 `word_math`（只读：正文、表格、文本框里的公式读成 LaTeX，带编号、独立 / 行内）；`word_read` 段说明带 LaTeX，MathType 这类嵌入对象不再算图片；新模块 `engine_word::math`、`patch` |
| engine-txt | v0.4.1 | — |
| engine-excel | v0.2.2 | — |

- 最低 Rust 版本统一成 1.88；包的例子改了名，免得在工作区里重名（`<引擎>_samples`、`pdf_probe`、`txt_probe`）。
- 许可证 MIT。

### App 升级要改什么

- `Cargo.toml` 里每个引擎换成 `{ git = "https://github.com/elenskye/agent-engine", tag = "v1.0.0", … }`，包名、feature、代码里的 `engine_pdf::` 都不变。只引用一个 tag。
- PDFium 的克隆脚本改指 `local/pdf/pdfium/`。
- PDF 阅读器网页套件不再从引擎同步，存一份在 App 里。
