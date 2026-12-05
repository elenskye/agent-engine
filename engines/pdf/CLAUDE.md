# engines/pdf（engine-pdf）

Mac PDF 引擎：打开、取字、页图、本机 Vision OCR、Mathpix 识别、页面与结构、标注、表单、密码、可搜索扫描件、移动删除文字图片、涂黑。界面、文件权限、业务数据、费用确认归 App。Pith 的 PDF.js 阅读器网页套件由 Pith 保存，接线见 `docs/toolkit.md`。根上的 `CLAUDE.md` 照样守，这里只写本引擎自己的。

- **框架和库**：PDFKit、Vision、AppKit 经 `objc2` 在进程里调（`docs/decisions/0003`），全是 Mac 专属。写入由 lopdf 在原文件的对象上做（`0017`，经 `src/sys/objects.rs`）；PDFKit 负责读和画新标注的外观。PDFium 只读（列页面对象、取字形框、解图，当补连字的参照），在默认关闭的 `pdfium` feature 后面，只用预编译静态库；移动、删除、涂黑由 lopdf 只改原内容流里的那几条指令，交文件前核对别处不变（`0010`、`0019`、`0022`）。
- **位置约定**（find、读写共用）：页码一律是原文件的**物理页码，从 1 起**；页标签另给；框用 PDF 坐标（左下原点，pt，含 CropBox 偏移）。
- **边界**：PDF 是数据，填表只写字段的值，不跑表单里的计算脚本。PDF 密码和 Mathpix 密钥由调用方交进来。Mathpix 每页 $0.005，账本 `<底>/engine-pdf/mathpix-ledger.jsonl`。编辑统一走 `edit::apply`；`Document` 不跨线程（`!Send`）；每页一个 autorelease pool；OCR 一次一页。
- **PDFium**：静态库放 `local/pdf/pdfium/`（下载方法见 `README.md`）；`PDFIUM_STATIC_LIB_PATH` 指过去，`scripts/check.sh` 默认就指这里。App 用 `cp -c` 克隆一份到自己那边（根 `CLAUDE.md`「三」）。
- **真实文件核对**：`local/pdf/`（`pdf/`、`scans/`、`ocr/`；知网论文、带结构树的期刊论文、84 页杂志、扫描件）。检查程序：编辑和涂黑在 `local/pdf/checks/edit-redact/`，查找和字框在 `local/pdf/checks/find-bounds/`（各有 README）。
- **本机识别的测试忽然少认出几行**：macOS 按程序名把 Vision 编译好的模型缓存在 `~/Library/Caches/<测试程序名>/`，坏了会一直少认。把测试程序复制到别处跑一次能对上，就删掉那个缓存文件夹（如 `~/Library/Caches/read-<哈希>`）再跑。
- **检查**：`./scripts/check.sh pdf`（默认、`samples,fake`、Mac 上再加 `samples,fake,pdfium`）。
- 设计稿 `docs/design.md`，接线说明 `docs/toolkit.md`，选型 `docs/decisions/`，工具清单 `tools/*.json`。
