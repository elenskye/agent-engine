# agent-engine

给 Agent 用的文件和网页引擎（Rust，主要在 macOS 上）。每个引擎把能力做成给模型用的工具：清单（名字、说明、参数、结果、出错、费用、要不要确认）、按名字调用、带位置的结果，加一个统一的 `<引擎>_find`。

## 引擎

| 包 | 目录 | 做什么 | 工具 |
| --- | --- | --- | --- |
| engine-core | `core/` | 共用小库：工具清单的格式和调用（短说明、长说明）、`engine` 命令的接线、find 的归一化和正则、取消、花钱的规矩和账本、文字编码识别、段落的稳定编号、起帮手进程、借本机 Office 的槽位、清理 | — |
| engine-pdf | `engines/pdf/` | 打开、取字、页图、本机 OCR、Mathpix、页面与结构、标注、表单、密码、可搜索扫描件、移动删除文字图片、涂黑（只在 Mac 上） | `pdf_*` |
| engine-web | `engines/web/` | 搜索（Parallel、DeepSeek、千帆、Tavily）、抓取（跨调用的缓存和站点间隔）、取正文、离屏渲染脚本页、OpenAlex 论文和引用 | `web_*` |
| engine-word | `engines/word/` | 读、找、生成、润色写回（可写成修订）、批注修订、对比清稿、表格图片、题注交叉引用脚注、照模板填、公式读写、排版；借本机 Word 出页图、更新目录和域 | `word_*` |
| engine-txt | `engines/txt/` | txt（猜编码）、Markdown、EPUB、RTF、字幕；改几处字（`txt_edit`，照原编码写回）、正则找 | `txt_*` |
| engine-excel | `engines/excel/` | 读、查、找；编辑 .xlsx、.xlsm、CSV、TSV（格子、行列、格式、条件格式、数据验证、筛选排序、工作表、图表、表格对象、透视表、图片），新建 .xlsx；借本机 Excel 算公式、出页图 | `excel_*` |
| engine-ppt | `engines/ppt/` | 读、找 .pptx、.pptm、.potx、.ppsx（含 Strict）；概览、表格、图表缓存、图片、备注及批注；看模板，照模板新建，改页、文字、表格、图片、形状和原生图表，读回用户的修改；借 PowerPoint、Keynote 读老格式、出页图和缩略总览；体检 | `ppt_*` |
| engine-image | `engines/image/` | 认格式、读尺寸方向和元数据；把 HEIC、TIFF、WebP、BMP 整理成转正的 PNG / JPEG（裁剪、转 sRGB、缩放）；裁局部给模型看；把静态 SVG 画成 PNG；识别图片文字及定位词句（HEIC、转色、识别只在 Mac 上） | `image_*` |

各引擎能做什么、位置怎么写见它的 `README.md`；各版改了什么在 `CHANGELOG.md`，以后的计划在 `ROADMAP.md`、`docs/plans/`。

## 怎么引用

整个仓库一个版本号。Cargo 在仓库里按包名找：

```toml
[dependencies]
engine-pdf = { git = "https://github.com/elenskye/agent-engine", tag = "v1.6.0", features = ["pdfium"] }
engine-web = { git = "https://github.com/elenskye/agent-engine", tag = "v1.6.0", features = ["render"] }
engine-txt = { git = "https://github.com/elenskye/agent-engine", tag = "v1.6.0" }
engine-excel = { git = "https://github.com/elenskye/agent-engine", tag = "v1.6.0" }
engine-ppt = { git = "https://github.com/elenskye/agent-engine", tag = "v1.6.0" }
engine-word = { git = "https://github.com/elenskye/agent-engine", tag = "v1.6.0" }
```

Rust 里 `engine_pdf::tools::manifest()` 给清单，`tools::call(名字, 参数, 上下文)` 按名字调；调用方要交什么见各引擎的 `docs/toolkit.md`。

## 命令行

一个 `engine` 命令管全部 82 个工具（非 Mac 有 65 个；PDF 的 17 件只在 macOS 上有，图片识别在非 Mac 上报 unsupported）。在仓库根装一次（发新版后再装一次），装到 `~/.local/bin/engine`：

```sh
./scripts/install.sh
```

```sh
engine list                                                        # 有哪些工具
engine describe pdf_find                                           # 一个工具的参数和例子
engine call pdf_find '{"file":"/某处/论文.pdf","query":"随机森林"}'    # 调用
engine callers                                                     # 各调用方开着哪些工具（App 的设置页用）
```

- 默认打印给人和 Agent 看的文字；页图、新文件写进临时文件夹（或 `--out`），打印路径；`--json` 打印整个结果。
- `engine` 给本机的 App（Pith、Pomelo）用；外部 Agent 经 Pith 的 MCP 拿工具。App 用 `--context` 交替谁调、名字、密钥、允许读的文件、账本和清单的覆盖；不交算「其他」，只能用不花钱的工具。站主在 Pith 设置里按调用方开关工具（`core/docs/design.md` §14）。细则见 `core/docs/design.md` §4.1。
- Claude Code 在本仓库里打开就能用：给 Agent 的说明在 `skills/`（`.claude/skills` 链过去）。

## 开发

```sh
./scripts/check.sh            # 全部：cargo fmt、各包各 feature 的测试和 clippy
./scripts/check.sh pdf word   # 只跑这几个
./scripts/clean.sh            # 列出能清的（加 --yes 才动手）
```

- Rust 1.89 以上；PDF 的 `pdfium` feature 要 PDFium 静态库，见 `engines/pdf/README.md`。
- 真实文件的批量核对标 `#[ignore]`，文件放 `local/<引擎>/`（不进 Git）。
- 开发规矩见 `CLAUDE.md`，第三方依赖见 `THIRD_PARTY.md`。

## 许可证

MIT，见 `LICENSE`。
