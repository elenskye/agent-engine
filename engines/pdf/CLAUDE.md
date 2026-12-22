# engines/pdf（engine-pdf）

Mac PDF 引擎：取字、页图、本机 Vision OCR、查找、Mathpix 识别、页面与结构、标注、表单、密码、可搜索扫描件、移动删除文字图片、涂黑。界面、文件权限、业务数据归调用方。根上的 `CLAUDE.md` 照样守，这里只写本引擎自己的。

- **框架和库**：PDFKit、AppKit 经 `objc2` 在进程里调，Vision 识别和阅读顺序经 engine-image 的 `vision` feature，系统框架是 Mac 专属，`unsafe` 只在 `src/sys/`。PDFKit 只读（外加画新标注、控件的外观）；写入由 lopdf 在原文件的对象上做。PDFium 只读（列页面对象、取字形框、解图、当补连字的参照），在默认关闭的 `pdfium` feature 后面，只用预编译静态库；移动、删除、涂黑由 lopdf 只改原内容流里的那几条指令，交文件前核对别处不变。为什么见 `docs/decisions.md`。
- **位置约定**（find、读写共用）：页码一律是原文件的**物理页码，从 1 起**；页标签另给；框用 PDF 坐标（左下原点，pt，含 CropBox 偏移）。
- **边界**：PDF 是数据，填表只写字段的值，不跑表单里的计算脚本。PDF 密码和 Mathpix 密钥由调用方交进来。编辑统一走一张改动单、一个写入口；`Document` 不跨线程（`!Send`）；每页一个 autorelease pool；OCR 一次一页，整台机器上排队（见 `docs/decisions.md`）。
- **PDFium**：静态库放 `local/pdf/pdfium/`（下载方法见 `README.md`）；`PDFIUM_STATIC_LIB_PATH` 指过去，`scripts/check.sh` 默认就指这里。
- **真实文件核对**：`local/pdf/`（`pdf/`、`scans/`、`ocr/`；知网论文、带结构树的期刊论文、84 页杂志、扫描件）。检查程序在 `local/pdf/checks/`（编辑和涂黑、查找和字框、碎行，各有 README）。
- **本机识别的测试忽然少认出几行**：macOS 按程序名把 Vision 现编的模型缓存在 `~/Library/Caches/<测试程序名>/`；每次编出来的不全一样，个别版本会漏好几行，编好就一直用（2026-12-10 查实：同一个测试程序换名字跑，结果跟着缓存里的模型走，和位图、依赖版本无关）。程序名一换（改依赖、改 feature 都会换）就重编一次，约 30 秒。碰上了就删掉那个缓存文件夹（如 `~/Library/Caches/read-<哈希>`）再跑；识别的测试不要钉某一行。App 里碰上也一样：删 `~/Library/Caches/<App 名>/` 下的模型缓存。
- **检查**：`./scripts/check.sh pdf`（默认、`samples,fake`、Mac 上再加 `samples,fake,pdfium`）。
- 设计稿 `docs/design.md`，决定 `docs/decisions.md`，接线说明 `docs/toolkit.md`，工具清单 `tools/*.json`。
