# engine-pdf

Mac PDF 引擎（Rust 库 + 给 Agent 的工具包，命令行是仓库根的 `engine`）：读取、查找、识别和交回编辑后的新文件。界面、文件权限、业务数据由调用方管。

## 能做什么

- **取字**：逐页取文字层，每页标明是原文、空白、没取到字（扫描页、图）还是读失败；页码是原文件的物理页码，另给页标签。默认每页附一张页图，看不看由模型决定。开了 `pdfium` 时补回 PDFKit 在部分期刊取丢的连字、换掉被切碎的文字层。文字层可能不是正文、本机识别可能不准时，结果会提示换工具（不自动识别、不自动花钱）。
- **查找**：简繁、全角半角、连字、行尾断词都能找到，整句没有时按同页的词找；交回原文、物理页码、页标签和每行的坐标框。扫描页用可搜索层或本机现做识别；同一份文件再查走内存缓存。
- **本机 OCR**：macOS Vision，断网也行；简体、繁体、英文，多栏按阅读顺序拼好，另给每行的置信度和位置。
- **可搜索扫描件**：在扫描页写入和原字对齐的不可见文字层，「预览」、PDF.js 里能搜、能复制。
- **Mathpix**：公式、表格这类难页先在本机报价，照花钱的规矩才问，只上传选中的页，结果映射回原页码，不管成败都删掉远端副本；可以分步续跑；转格式（Word、PDF、LaTeX、HTML）不收费。账本由引擎记、所有调用方共用。
- **编辑**：一张改动单表达页面重排、插入、旋转、抽页、目录、链接、文件信息、标注和表单值，交回新字节；另有烧平、设或去密码。在原文件的对象上改，没动到的原样保留。
- **对象编辑和涂黑**（feature `pdfium`）：移动、删除文字和图片，永久涂黑；只改那几条指令，交文件前核对别处不变。
- **新建**：照片打包成 PDF，几份 PDF 拼成带目录、链接的一份；拆出指定页。

只支持 macOS（PDFKit、Vision 经 objc2 在进程里调）；别的平台能编译，打开文档返回 `Error::Unsupported`。

## 怎么引用

钉 agent-engine 的 tag（整个仓库一个版本号）：

```toml
[dependencies]
engine-pdf = { git = "https://github.com/elenskye/agent-engine", tag = "v<版本>", features = ["pdfium"] }
```

每版接口变化见根上的 `CHANGELOG.md`。工具包怎么接（文件、密码、确认、价格、账本）见 [docs/toolkit.md](docs/toolkit.md)。

## 编辑示例

```bash
engine call pdf_edit '{"file":"samples/out/mixed.pdf","pages":[{"source":0,"page":4},{"source":0,"page":1}]}'
```

输出为两页 PDF 附件。标注、填表、目录等写法见 `engine describe pdf_edit`。

## 开发

PDFium 预编译静态库（libviprs 的 chromium/8085，macOS arm64）放在仓库根的 `local/pdf/pdfium/`，在仓库根跑：

```bash
mkdir -p local/pdf/pdfium
curl -fL https://github.com/libviprs/libviprs-dep/releases/download/pdfium-8085/pdfium-mac-arm64.tgz |
  tar -xz -C local/pdf/pdfium
./scripts/check.sh pdf
```

`check.sh` 默认把 `PDFIUM_STATIC_LIB_PATH` 指到这里；放在别处时把它指向 `libpdfium.a` 所在目录的绝对路径。调用方怎么克隆这份库见 `docs/toolkit.md`「PDFium、缓存和速度」。

## 样本和读取验证

```bash
cargo run --features samples --example pdf_samples        # 生成样本到 samples/out/
cargo run --release --example pdf_probe -- samples/out/mixed.pdf --pages 1-10 --ocr --text --render samples/out/probe
```

`pdf_probe` 逐页打印页码、标签、分类、字数和耗时：`--ocr` 为缺少可用文字层的页启用本机识别，`--text` 打印文字，`--render` 写出页图，`--labels` 只列页标签。调用方的测试可以开 `samples` feature 拿样本字节和已知文字。样本清单见 `docs/design.md` §7.1。

`cargo run --features samples --example make_scan -- <PDF> <页码>` 把真实论文的一页做成仿扫描件（写到 `local/pdf/scans/`），算 OCR 字错率用。

花钱的真跑只传生成样本的第 8 页（$0.005），凭据用环境变量 `MATHPIX_APP_ID`、`MATHPIX_APP_KEY`：

```bash
cargo run --release --example pdf_probe -- samples/out/mixed.pdf --mathpix 8 --text
cargo test --features samples --test mathpix_live -- --ignored
```

规则见根上的 `CLAUDE.md` 和本目录的 `CLAUDE.md`；设计 `docs/design.md`，决定 `docs/decisions.md`。
