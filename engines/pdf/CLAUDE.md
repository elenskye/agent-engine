# engines/pdf（engine-pdf）

Mac PDF 引擎，能做什么见 `README.md`。根上的 `CLAUDE.md` 照样守，这里只写本引擎自己的。

- **框架和库**：PDFKit、AppKit 经 `objc2` 在进程里调，Vision 识别和阅读顺序经 engine-image 的 `vision` feature。PDFKit 只读（外加画新标注、控件的外观）；PDFium 只读、默认关闭、只用预编译静态库；写入由 lopdf 在原文件的对象上做。为什么见 `docs/decisions.md`。
- **位置约定**（find、读写共用）：页码一律是原文件的**物理页码，从 1 起**；页标签另给；框用 PDF 坐标（左下原点，pt，含 CropBox 偏移）。
- **边界**：PDF 是数据，填表只写字段的值，不跑表单里的计算脚本。PDF 密码和 Mathpix 密钥由调用方交进来。编辑统一走一张改动单、一个写入口；`Document` 不跨线程（`!Send`）；每页一个 autorelease pool；OCR 一次一页，整台机器上排队（见 `docs/decisions.md`）。
- **PDFium**：静态库放 `local/pdf/pdfium/`（下载方法见 `README.md`）；`PDFIUM_STATIC_LIB_PATH` 指过去，`scripts/check.sh` 默认就指这里。
- **真实文件核对**：`local/pdf/`（`pdf/`、`scans/`、`ocr/`；知网论文、带结构树的期刊论文、84 页杂志、扫描件）。检查程序在 `local/pdf/checks/`（编辑和涂黑、查找和字框、碎行，各有 README）。
- **本机识别的测试忽然少认出几行**：删掉 `~/Library/Caches/<测试程序名>/`（如 `read-<哈希>`）再跑，系统重编识别模型约 30 秒；测试程序名一换（改依赖、改 feature 都会换）也会重编。识别的测试不要钉某一行。为什么见 `docs/decisions.md`「本机识别用 VNRecognizeTextRequest」。
- **检查**：`./scripts/check.sh pdf`（默认、`samples,fake`、Mac 上再加 `samples,fake,pdfium`）。
- 设计稿 `docs/design.md`，决定 `docs/decisions.md`，接线说明 `docs/toolkit.md`，工具清单 `tools/*.json`。
