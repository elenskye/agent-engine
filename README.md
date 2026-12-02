# agent-engine

给 Agent 用的文件和网页引擎（Rust，主要在 macOS 上）。每个引擎把能力做成给模型用的工具：清单（名字、说明、参数、结果、出错、费用、要不要确认）、按名字调用、带位置的结果，加一个统一的 `<引擎>_find`。

## 引擎

| 包 | 目录 | 做什么 | 工具 |
| --- | --- | --- | --- |
| engine-core | `core/` | 共用小库：工具清单的格式和调用、命令行骨架、find 的归一化、取消、花钱的规矩和账本、文字编码识别、段落的稳定编号、清理 | — |
| engine-pdf | `engines/pdf/` | 打开、取字、页图、本机 OCR、Mathpix、页面与结构、标注、表单、密码、可搜索扫描件、移动删除文字图片、涂黑（只在 Mac 上） | `pdf_*` |
| engine-web | `engines/web/` | 搜索（Tavily）、抓取、取正文、离屏渲染脚本页 | `web_*` |
| engine-word | `engines/word/` | 读、生成、润色写回、排版、公式读成 LaTeX、独立核对 | `word_*` |
| engine-txt | `engines/txt/` | txt（猜编码）、Markdown、EPUB、RTF、字幕 | `txt_*` |
| engine-excel | `engines/excel/` | 读、查、找 Excel、CSV、Numbers、ODS | `excel_*` |

各引擎能做什么、位置怎么写见它的 `README.md`；还没做的（Word 的批注表格图片、Excel 的改与建、PPT、图片）在 `docs/plans/`。

## 怎么引用

整个仓库一个版本号。Cargo 在仓库里按包名找：

```toml
[dependencies]
engine-pdf = { git = "https://github.com/elenskye/agent-engine", tag = "v1.0.0", features = ["pdfium"] }
engine-web = { git = "https://github.com/elenskye/agent-engine", tag = "v1.0.0", features = ["render"] }
engine-txt = { git = "https://github.com/elenskye/agent-engine", tag = "v1.0.0" }
```

Rust 里 `engine_pdf::tools::manifest()` 给清单，`tools::call(名字, 参数, 上下文)` 按名字调；调用方要交什么见各引擎的 `docs/toolkit.md`。

## 命令行

现在每个引擎各有一个（在仓库根跑）：

```sh
cargo run -q -p engine-pdf --bin engine-pdf -- tools
cargo run -q -p engine-txt --bin engine-txt -- call txt_find '{"file":"engines/txt/README.md","query":"编码"}'
```

花钱的工具要问时只交回报价，加 `--yes` 才执行。下一版合成一个 `engine` 命令，装到 `~/.local/bin/engine`（`ROADMAP.md`）。

## 开发

```sh
./scripts/check.sh            # 全部：cargo fmt、各包各 feature 的测试和 clippy
./scripts/check.sh pdf word   # 只跑这几个
./scripts/clean.sh            # 列出能清的（加 --yes 才动手）
```

- Rust 1.88 以上；PDF 的 `pdfium` feature 要 PDFium 静态库，见 `engines/pdf/README.md`。
- 真实文件的批量核对标 `#[ignore]`，文件放 `local/<引擎>/`（不进 Git）。
- 开发规矩见 `CLAUDE.md`，第三方依赖见 `THIRD_PARTY.md`。

## 许可证

MIT，见 `LICENSE`。
