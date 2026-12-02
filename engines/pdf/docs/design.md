# engine-pdf 设计稿

> 选型见 `docs/decisions/`，App 怎么接见 `docs/toolkit.md`，每版的接口变化见 `CHANGELOG.md`。§1–3 是读取、本机实现和 Mathpix，§4 是页面与结构、预览级编辑，§5 是 PDFium 级，§6 是工具包和 `pdf_find`，§7 是验收，§8 是实测结论。

## 1. 库怎么用

### 1.1 总览

全部是**同步**接口：引擎不带运行时、不开线程；异步的 App 用 `spawn_blocking` 包。`Document` 包着 PDFKit 的 `PDFDocument`，不跨线程（`!Send`），在哪个线程打开就在哪个线程用完。

```text
engine_pdf
├── Document          打开、页数、页标签、单页文字层、单页页图、拆页、单页 OCR
├── read / read_each  逐页读取 + 分类（文字层 / OCR / 空白 / 没取到字 / 失败）
├── find              按物理页查找（§6.2）
├── pages::parse      "3"、"1-5"、"1,3-4"、"4-" → 页码
├── Cancel            取消令牌（engine-core 的，可克隆，跨线程）
├── Error             错误种类 + 一句中文
├── ocr               Vision 预热、识别类型、可搜索扫描件（§5.3）
├── mathpix           本地报价 → 上传识别；分步 submit / wait / fetch / delete；转格式（§3）
├── edit              改动单 Plan → apply：页面管理、标注、填表、目录、文件信息、密码、对象编辑、涂黑（§4、§5）
├── compose           照片打包成 PDF、把几份 PDF 拼成带链接和目录的一份（§4.4）
├── tools             给模型的工具包：清单、调用入口、命令行（§6）
└── samples           （feature "samples"）测试样本生成器和手写最小 PDF 的 raw_pdf，App 的测试也能用

web/                  无样式的 PDF.js 编辑套件（TS），界面的样子由 App 画（§4.5）
```

### 1.2 打开与错误

```rust
let doc = Document::open(path)?;        // 或 Document::from_bytes(&bytes)?
doc.page_count();                        // u32
doc.label(8);                            // Option<String>：第 8 页印的页码（/PageLabels），如 "vi"
doc.text(8)?;                            // String：PDFKit 原始文字层，扫描页为空字符串
doc.render(8, ImageFormat::Png, 1568)?;   // Image：白底，画 CropBox（阅读器显示的范围），带旋转，最长边 1568 像素
doc.page_box(8)?;                        // PageBox：CropBox 和旋转；.on_image(&rect) 把 PDF 坐标的框换成页图上的位置（左上原点、按比例）
doc.ocr(8, &OcrOptions::default())?;      // OcrText：主动使用 Vision 识别，why 为 Requested
doc.image_counts(&cancel)?;              // Vec<(u32, usize)>：有图片资源的物理页和数量
doc.split(&[8, 2, 8], &cancel)?;          // Vec<u8>：按指定顺序复制页面，允许重复
```

`Error` 是枚举，App 按种类给提示；`Display` 是一句简短中文（不带路径、密钥、服务原文）：

| 种类 | 什么时候 | `Display` |
| --- | --- | --- |
| `NotPdf` | 前 1024 字节里没有 `%PDF-`（和 Acrobat、PDFKit 一样容忍前面的杂字节） | 这不是 PDF 文件。 |
| `Damaged` | PDFKit 打不开 | 这份 PDF 已损坏，打不开。 |
| `Locked` | `isLocked`（要密码） | 这份 PDF 加了密码，打不开。 |
| `PageOutOfRange { page, total }` | 页码超出 | 这份 PDF 只有 {total} 页，没有第 {page} 页。 |
| `BadPageSpec(String)` | `pages::parse` 不接受的选页 | 引擎写的固定提示（格式、范围反向、超上限），**不回显输入原文**（防止粘进来的路径、密钥进提示） |
| `Render { page }` | 单页画不出 | 第 {page} 页画不出来。 |
| `Ocr { page }` | Vision 单页识别失败 | 第 {page} 页识别失败。 |
| `Cancelled` | 取消 | 已停止。 |
| `Unsupported` | 非 macOS | 只有 Mac 上能读 PDF。 |
| `Io(io::Error)` | 读文件 | 读不了这个文件。 |

`Mathpix(MathpixError)` 的种类见 §3.6，编辑、PDFium 级的错误见 §4.2、§5。打开密码用 `Document::open_with_password` / `from_bytes_with_password`；只设了权限密码（禁止复制等）的照常读。截断一半的文件报 `Damaged`；只坏了尾部目录的，PDFKit 会自己修好照常读。

### 1.3 逐页读取

```rust
pub struct ReadOptions {
    pub ocr: Ocr,                   // Off | Auto(OcrOptions)：文字层不够或是乱码的页，用 Vision 在本机识别
    pub render: Option<Render>,     // 页图：默认每页都附 1568px JPEG（空白、失败的页除外）；不给模型看的场景设 None
    pub text_min_chars: usize,      // 少于这么多个非空白字符，文字层不足以代表整页（默认 20）
    pub blank_max_dark_fraction: f64,  // 64px 灰度小图里深色像素（< 240）少于这个比例算几乎全白（默认 0.2%）
    pub garbled_min_fraction: f64,  // 可疑字符（替换符、私用区、控制字符）多于这个比例算乱码（默认 20%）
}

pub fn read(doc: &Document, pages: &[u32], opts: &ReadOptions, cancel: &Cancel) -> Result<Vec<Page>, Error>;
pub fn read_each(doc: &Document, pages: &[u32], opts: &ReadOptions, cancel: &Cancel,
                 on_page: impl FnMut(Page) -> Flow) -> Result<Summary, Error>;   // 长文档用：一页交一页，不攒在内存里
```

每页交回：

```rust
pub struct Page {
    pub index: u32,               // 原文件的物理页码，从 1 起。引用、映射、存库一律用它
    pub label: Option<String>,    // 页标签（印在页上的页码），显示用
    pub content: Content,
    pub image: Option<Image>,     // 要了才有：{ format, width, height, bytes }
}

pub enum Content {
    Text(String),                 // 文字层能代表这一页（PDFKit 原样，不整理）；也包括除了几个字别无他物的页（只有页码、一句话）
    SearchableText(String),       // 引擎先前写入的本机 OCR，使用识别时的阅读顺序
    Ocr(OcrText),                 // 本机 Vision 识别的字 + why（NoTextLayer / Garbled / Fragmented）+ 平均置信度 + 每行文字和框
    Blank,                        // 空白页：没有文字层，页面几乎全白（不跑 OCR）
    NoText { reason, partial },   // 有画面但没取到能代表它的字：OcrOff / Garbled / Fragmented / NothingRecognized；
                                  // partial 是文字层里那几个字（标题、图注）或原样的碎行，不丢；乱码时为空
    Failed(Error),                // 这一页读失败；其他页照常
}
```

- `read`、`read_each` 按传入数组的顺序处理，重复页照常处理；越界页交 `Failed(PageOutOfRange)` 后接着读（`pages::parse` 出来的本来就排序去重）。
- `read_each` 回调返回 `Flow::Stop` 就停，交回 `Summary`（已读页数、各类页数、附图数，其中 `ocr` 统计识别出的页）。
- **默认每页都附页图**（`decisions/0007`）：空白页、读失败的页除外，有文字层的页也附——页上的图表、公式、表格文字层表达不了，看不看由模型决定。做索引、存库这类不给模型看的场景把 `render` 设成 `None`。`Render::jpeg / png / gray(max_side)` 换格式和尺寸，`.at_most(n)` 限张数（默认不限）。`Gray` 是 8 位像素，左上起逐行、每行 `width` 字节，0 黑 255 白，空白判定和 OCR 直接用。
- `OcrText.lines` 的框在原 PDF 坐标系中（左下原点、单位 pt、包含 CropBox 偏移，并换回页面原旋转前的方向），和 PDF.js 的 `convertToPdfPoint` 同一坐标系，App 可以用来标示识别结果。`OcrText::uncertain()` 说这页识别得准不准（§2.4）。

### 1.4 页码

- `pages::parse(spec, total, max)`：`3`、`1-5`、`1,3-4`、`4-`，中文逗号也行，排序去重，右端超出截到最后一页。
- `Document::split` 也按传入顺序、允许重复，但任一页越界整个返回错误（要的是一份完整的 PDF）。
- `Page.index` 永远是原文件物理页码；Catalog 有 `/PageLabels` 时 `Page.label` 来自 PDFKit 的 `PDFPage.label`，否则是 `None`（和 PDF.js 一样）。**引用定位存 `index`，显示有标签时用 `label`**；引擎的 `index` = PDF.js 的 `pageIndex + 1`。
- Mathpix 的结果也映射回 `index`（§3.4）。

### 1.5 取消与进度

`Cancel` 跨线程共享。App 在任何线程调用 `cancel.cancel()`，本机读页、拆页、查找和图片计数在每页开始前检查，发现取消时返回 `Error::Cancelled`。PDFKit 和 Vision 正在处理的单页会做完；`read_each` 在单页 OCR 前后也检查，发现取消就停止交付。

---

## 2. 本机实现

### 2.1 为什么在进程里用 objc2

PDFKit、Vision、AppKit 经 objc2 在进程里直调（`decisions/0003`）：不起子进程、不另打包二进制，引擎静态链进各 App，「从自己的安装包调用」天然成立。绑定用 objc2 官方的框架 crate（0.3.x），缺的方法退回 `msg_send!`。所有 `unsafe` 收在 `src/sys/`，对外只露安全的 Rust 类型。

### 2.2 PDFKit

| 能力 | 做法 |
| --- | --- |
| 打开 | `initWithData`；先看前 1024 字节有没有 `%PDF-`，`isLocked` 报 `Locked` |
| 逐页取字 | `pageAtIndex` → `string`，每页一个 autorelease pool |
| 页标签 | Catalog 有 `/PageLabels` 才取 `PDFPage.label` |
| 画页 | 画 CropBox（阅读器显示的范围；知网等文件和 MediaBox 不同），带旋转；PDFKit 绘到 CoreGraphics 位图，AppKit 编码 JPEG / PNG，灰度直接交回像素 |
| 拆页 | 新建 `PDFDocument`，`insertPage(page.copy)`，交回 `dataRepresentation` 的字节，不落临时文件 |
| 哪些页有图 | CGPDF 数图片 XObject，忽略任一边不足 32 像素的 |
| 乱码 | 替换符、私用区、控制字符超过 20% |
| 碎行 | 一行被切成一两个字一行（§2.4）；开了 `pdfium` 换成 PDFium 同一页的字 |

写入不用 PDFKit 整份重写，由 lopdf 在原文件的对象上写（§4.3、`decisions/0017`）；PDFKit 只画新标注的外观。

### 2.3 Vision：本机 OCR

- `VNRecognizeTextRequest` 用准确模式和语言纠正。`OcrOptions` 默认 `["zh-Hans", "zh-Hant", "en-US"]`，调用方可指定语言。macOS 13 及以上为多语言请求开启自动检测，让 Vision 区分中文和拉丁文字。`VNImageRequestHandler(cgImage:)` 在本机同步执行，断网照常。
- 输入：页面用 CoreGraphics 画成白底灰度 `CGImage`，最长边 2400px。
- 输出：每个 `VNRecognizedTextObservation` 取 `topCandidates(1)`，得到文字、置信度、框；框从 Vision 的归一化坐标换成 PDF 坐标。置信度只有 0.3、0.5、1 三档。
- **阅读顺序**（`src/ocr/order.rs`）：Vision 不保证栏的顺序（知网双栏页、杂志四栏页实测都会左右行交错）。引擎递归切块：一块里先找竖直栏缝（两边各有几行正文、上下并排；跨过栏缝的只能是上面的通栏标题或下面的页脚），有就按「通栏标题、左、右、页脚」分开再各自递归；没有就在比一行字高还宽的横向空白处上下分开；都没有就是一块正文，从上到下、同一行从左到右（表格的一行格子接在一起）。
- 不用 macOS 26 只有 Swift 能调的 `RecognizeDocumentsRequest`：实测它会把左右栏的行并进同一段（`decisions/0005`）。
- 系统第一次加载识别模型要 16–33 s，App 可以启动时在后台调 `ocr::warm_up()`。之后每页 0.1–0.6 s。

### 2.4 一页怎么分类

```text
取文字层（碎行且开了 pdfium：换成 PDFium 的整行）
   ─ 正常字符 ≥ text_min_chars、不是乱码、不是碎行 ──────────→ Text
   │否
   ├─ 画 64px 灰度小图，深色像素 < 0.2% ─ 有正常的字 ───────→ Text（只有页码、一句话的页）
   │                                └ 没有 ──────────→ Blank
   ├─ ocr = Off ──────────────────→ NoText { OcrOff、Garbled 或 Fragmented, partial }
   │
   └─ Vision 识别 ─ 认出字 ─→ Ocr(why = NoTextLayer、Garbled 或 Fragmented)
                           └ 没认出 ─→ NoText { NothingRecognized, partial }
任何一步出错 ──────────────────────→ Failed(Error)，接着读下一页
```

三个阈值（20 字、0.2%、20%）在生成的边界页上校准过：0.195% 判空白、0.22% 不判；20% 可疑字符仍算文字、21% 算乱码；19 字不够、20 字够。

**碎行**（`read::fragmented`，v1.0.2）：Notion、Chrome 打印成的 PDF 用 Type3 字体逐字排，PDFKit 把一行切成一两个字一行，词也从中间断开（「t / he Trump administrat / ion」）；字都在、不成句。只看文字：有字的行至少 20 行，碎片行（只有一两个字、全是字母或汉字；表格里的数、符号不算）占 30% 以上，且平均每行不到 10 个字。Notion 的新闻页碎片 36%–44%、每行 6–7 字；真实论文 888 页碎片最高 20%（那页每行 31 字），每行不到 12 字的页碎片最高 15%。PDFium 的取字按位置连行，同一页是整的：开了 `pdfium` 时取字就换成它（没碎、字数不少于 PDFKit 的 90%），后面照常分类；换不了的当扫描页，转本机识别或标 `Fragmented`。只看文字、不画图，取字时每页多数一遍行。竖排的中文没验过。

**给模型的两种提示**（站主 2026-11-30 定门槛）：只在工具结果里加一句、data 里标一下，不改分类，不自动识别、不自动花钱。

- **文字层可能不是正文**（`read::hidden_text`）：扫描页上盖了一两行字（JSTOR 那种「This content downloaded from…」）时，字数够 20，照上图算 `Text`，正文其实在图里。文字层少于 500 个字的页，再画一张 1024px 灰度图：文字层每行的框（四边各放宽 1 像素）之外、像字的深色小块（灰度 < 128、四邻接、外框高不到 24 且宽不到 160 像素、至少 3 个像素）占整页 2.5% 以上，就提示用 `pdf_ocr` 或 `pdf_mathpix`。照片、图表是大块，噪点太小，都不算。每页约多 10 ms。
- **本机识别可能不准**（`OcrText::uncertain`）：最低一档（0.3）的行占识别出的字 15% 以上，就提示用 `pdf_mathpix`。中文清晰扫描常是 0.5 一档，错字并不多，所以不按平均置信度。

门槛的实测见 §8。

### 2.5 长文档与耗时

- 页图随回调逐页交出，`read_each` 不攒结果；`read` 只给页数少的场景（工具一次最多 20 页）。每页一个 autorelease pool。
- 本机读取（M3 Pro、Release）：真实论文取字加分类每页约 2–10 ms，画 1568px JPEG 约 40 ms/页；生成的 300 页样本取字加分类共约 35 ms，中途取消在下一页前停下。
- Vision：首次加载模型 16–33 s；之后生成样本每页 0.1–0.3 s、真实扫描页 0.4–0.6 s。
- 引擎不并行：一次一页。App 想同时处理几份文件自己开几个阻塞任务；资源约束下不建议同时跑两份 OCR。

---

## 3. Mathpix（`decisions/0004`）

### 3.1 报价在本地，要不要问照花钱的规矩

```text
App: mathpix::quote(&doc, &pages)        ← 纯本地，只数页、算钱，绝不联网
App: 照花钱的规矩定要不要问站主（`decisions/0023`）
     ├─ 要问、站主没同意 → App 不调 run，流程结束（没有任何请求）
     └─ 不用问，或站主同意了 → mathpix::run(&doc, &quote, &keys, &opts, &cancel, &progress)
```

`Quote` 的 `service()`、`pages()`、`price_per_page()` 和 `usd()` 用于确认框。页码升序去重，单价默认 $0.005，`quote_with_options` 用 App 给的 `Options::price_per_page`。确认后继续用同一份报价，上传哪几页、记账单价都取自报价；`run` 只上传 `quote.pages`。

花钱的规矩：一次超过 $0.5、或算不出要花多少、或所有 App 最近 24 小时合计加上这一次超过 $5，才要问。判断用 `options.book().approval(Some(usd))`，工具包里是 `prepare` 交回的 `needs_confirm()` 和 `why()`。确认框里显示什么、怎么措辞，是 App 的事。

### 3.2 密钥、记账

- **密钥**：App 从自己的钥匙串取出来，构造 `Keys::new(app_id, app_key)`（`Zeroizing`）交进来。可序列化的续跑任务不含密钥。
- **记账**：每次真正上传，引擎记一行进所有 App 共用的账本 `<底>/engine-pdf/mathpix-ledger.jsonl`（`Options::ledger`，默认共用；`Options::app` 是记账用的名字），上传后失败的也照实记，模拟服务不记。App 不另记，要报告花了多少读 `Options::book().entries(起点)`。成功、失败都交回 `Usage`：

```rust
pub struct Usage {
    pub pdf_id: Option<String>,        // 上传成功才有
    pub pages_billed: u32,             // Mathpix 报的 num_pages；没报或中途失败就按送去的页数
    pub usd: f64,
    pub estimated: bool,               // 不是 Mathpix 报的数就为 true
    pub remote_deleted: Option<bool>,  // 上传过才有：Mathpix 那边的原件和结果删没删掉
}
```

### 3.3 拆页、上传、下载

1. **拆页**：`quote.pages` 是全份时直接传原件字节；否则用 PDFKit 拆出只有这几页的新 PDF（内存里，不落盘），核对页数等于 `quote.pages.len()`。
2. **上传**：`POST /v3/pdf`，multipart（`options_json` + `file`），文件名固定 `pages.pdf`（不带本机路径）。选项固定带 `include_page_breaks: true` 和 `metadata.improve_mathpix: false`。`Options` 可选行数据、裁图压缩包和公式分隔符；额外字段允许透传，选页、分页标记、数据留存和请求方式由引擎控制。
3. **等**：每 2 秒 `GET /v3/pdf/{id}`，读 `status`、`percent_done`、`num_pages`；最长等 `Options.max_wait`（默认 10 分钟）。Mathpix 的错误常常是 HTTP 200 带 `error_info`，每次都看 body。
4. **下载**：`.mmd` 必取。按提交时设置下载 `.lines.json`、`.mmd.zip`。行数据缺失时按可用结果映射。ZIP 返回 202 时按 `Retry-After` 或轮询间隔重试，等待可取消、有上限。见 [Mathpix PDF 接口文档](https://docs.mathpix.com/reference/post-v3-pdf)。
5. **删除**：不管成败，只要拿到过 `pdf_id` 就 `DELETE /v3/pdf/{id}`，结果写进 `usage.remote_deleted`。

**转格式**（`decisions/0011`、`0024`）：`mathpix::convert(mmd, formats, keys, opts, cancel)` 把 MMD 交给 `/v3/converter`，等每种格式转好、逐个下载（docx、pdf、latex.pdf、tex.zip、html.zip、md.zip、pptx，见 `CONVERT_FORMATS`）。转格式不收费：不报价、不问、不记账。某种格式 Mathpix 报转不出来时，隔 `Options::convert_retry_after`（默认 15 秒）只把那几种再交一次；第二次还不行就交回第一次的结果。

### 3.4 原页码映射

上传件的第 k 页 = `quote.pages[k-1]`。交回：

```rust
pub struct Recognized {
    pub pages: Vec<RecognizedPage>,   // 每页：index（原文件页码）、mmd（这一页的 Mathpix Markdown）、lines（这一页的 lines.json，page 字段已改成原页码）
    pub mmd: String,                  // 整份原文（含 \pagebreak），给要自己切块的 App
    pub mmd_zip: Option<Vec<u8>>,
    pub mapping: Mapping,             // Exact | Approximate
    pub usage: Usage,
}
```

- `mmd` 按 `\pagebreak` 切页；切出来的段数等于上传页数 → `Exact`，逐段配原页码。
- 段数对不上（Mathpix 偶尔合并空页）→ 有 `lines.json` 就按它的 `page` 字段重排出每页 mmd，仍是 `Exact`；没有就整份挂在第一页、标 `Approximate`，App 自己决定怎么说。
- `lines.json` 的 `page` 字段逐个换成原页码，`Recognized::lines_json()` 拼回整份。

### 3.5 分步接口（续跑）

每次上传都收费，所以要把 `pdf_id` 一拿到就存起来、之后只等和下载的 App（Pomelo 的 Pub2MD）用四步：

```rust
let mut sub: Submitted = mathpix::submit(&doc, &quote, &keys, &opts, &cancel)?;
// App 立刻把 sub 存进自己的任务文件
mathpix::wait(&mut sub, &keys, &opts, &cancel, &progress)?;
// App 保存已确认页数的 sub，之后可以继续下载
let r = mathpix::fetch(&sub, &keys, &opts, &cancel)?;
mathpix::delete(&sub, &keys, &opts);                                              // -> bool
```

上传 Word 用 `mathpix::submit_file(bytes, mime, estimated_pages, &keys, &opts, &cancel)`：结果保留整份 MMD 和可选 ZIP，原始页码为空、标 `Approximate`；上传时按估计页数记账，`wait` 拿到服务报的页数后补记多出来的（只补一次）。页数未知且服务没有返回时，`pages_billed` 为 0、`estimated` 为 `true`。`Submitted::uploaded(pdf_id, pages, opts)` 接着跑别处上传的，不补记账。

### 3.6 取消、失败怎么收尾

| 发生在 | 引擎做什么 | 返回 | 收费 |
| --- | --- | --- | --- |
| 确认前取消 | 什么也没发生（App 没调 `run`） | — | 无 |
| `run` 开始、上传前 `cancel` 已置 | 不发请求 | `Cancelled` | 无 |
| 上传没成（断网、401/403 密钥错、402 余额、413 太大、429 限流、5xx） | 不重试（每次上传都可能收费） | `Mathpix(Network / Auth / Quota / TooLarge / RateLimited / Service)` | `usage.pdf_id = None`，$0 |
| 上传成了，之后取消 / 超时 / 转换失败 / 下载失败 | 尽量 `DELETE` | 对应错误 + `Usage` | 按送去的页数记，`estimated = true`（宁多勿少） |
| 成功 | 下载 → `DELETE` | `Recognized` | 按 `num_pages`，`estimated = false` |
| `DELETE` 没成 | 不算失败 | `remote_deleted = Some(false)` | — |

失败统一是 `Failure { error, usage }`，App 不用猜收没收费。`MathpixError` 带种类和一句固定中文；服务原文只放 `detail`（截短、去掉密钥），给日志用，不直接给站主看。

### 3.7 HTTP 与测试替身

- 引擎自带同步 HTTP，用 `ureq` 3 和系统 TLS，走 `Transport` trait。构建时关闭 `log` 的 TRACE，避免原始 HTTP 字节进日志（`decisions/0006`）。App 有特殊网络需求可以自己实现 `Transport`，用 `Options::transport` 注入。
- `fake` feature 提供 `FakeTransport`：按脚本回应并记录请求，或用 `FakeTransport::echo()` 回显上传 PDF 的文字层（本地生成 MMD、行数据和 ZIP；没有字、有图的页交回「（模拟识别：第 n 页是图片）」；Word 用模拟文字；转格式也模拟；用量为零）。
- 生产请求固定用 `https://api.mathpix.com`；`Options::base` 另接受测试用的 `http://127.0.0.1`。续跑沿用任务的地址、输出设置和账单基准。

---

## 4. 页面与结构、预览级编辑

目标是 macOS「预览」的水准：高亮、批注、绘图、文本框、图片签名；合并、插入、删除、旋转、重排；填表、设密码；另加读写目录书签、照片打包、拼 PDF。改动单和 Web 套件的分工见 `decisions/0009`。

### 4.1 读

```rust
doc.info();                     // Info { title, author, subject, keywords, creator, producer, created, modified, encrypted, permissions }
doc.outline();                  // Vec<OutlineItem { title, target, children }>；target = Page { page, y } | Url | None
doc.annotations(8)?;            // Vec<Annotation>，包含可恢复的 MarkKind
doc.fields(&cancel)?;            // Vec<Field>，一个逻辑字段可带多个控件
```

- 目录的 `target.page` 是物理页码（从 1 起），`y` 是 PDF 坐标；指向别的文件、跑脚本的动作不读（PDF 是数据）。
- `InfoPatch` 可写标题、作者、主题、关键词和 Creator。`Info` 另读 Producer、创建与修改日期（Unix 秒）、加密状态及权限。改文件信息时写入修改日期，并去掉旧的 XMP 元数据。

### 4.2 改动单

```rust
pub struct Plan {
    pub pages: Option<Vec<Pick>>,          // 新文件的页序；None = 页不变
    pub add: Vec<Mark>,                    // 新标注，挂在 (source, page) 上：页挪到哪，标注跟到哪
    pub remove: Vec<MarkId>,               // 删掉已有的标注
    pub fill: Vec<Fill>,                   // 填表：字段名 → 值
    pub outline: Option<Vec<OutlineItem>>, // 整棵换掉；页码指新文件的页
    pub info: Option<InfoPatch>,
    pub objects: Vec<ObjectOp>,            // 移动、删除文字和图片（§5.4，要 pdfium）
    pub redact: Vec<Redaction>,            // 涂黑（§5.5，要 pdfium）
}
pub struct Pick { pub source: u32, pub page: u32, pub rotate: i32 }   // source 0 = 本文件，1.. = others[source-1]
pub struct Save { pub lock: Option<Lock>, pub flatten: bool, pub remove_password: bool }
pub fn apply(doc: &Document, others: &[&Document], plan: &Plan, save: &Save, cancel: &Cancel) -> Result<Vec<u8>, Error>;
```

- **页面管理都是 `pages`**：合并 = 两个来源的页接起来；插入 = 在中间放进别的来源的页；删除 = 不列；重排 = 换顺序；旋转 = `rotate`（90 的倍数，叠在原旋转上）；抽页 = 只列几页。重复列同一页也行。
- 各来源的原目录及页内链接随页序重映射。目标页重复时指向第一份，失去目标的页内链接删除，目录标题保留为分组。明确传入的目录替换原有目录。新增链接挂在原 `(source, page)`，内部目标与新目录都用输出物理页码。
- `Plan` 的 JSON 用 camelCase 和 `kind` 标签，见 `tests/fixtures/plan/`。`Save` 由 Rust 调用方提供，密码以 `Zeroizing` 持有。
- **标注种类**（PDFKit 都有对应的类型）：

  | 种类 | 存什么 |
  | --- | --- |
  | 高亮、下划线、删除线 | 每行一个四边形（quads）、颜色 |
  | 便签 | 位置、文字（弹出框） |
  | 文本框 | 框、文字、字号、颜色、边框 |
  | 绘图 | 若干笔画（点列）、粗细、颜色 |
  | 形状 | 矩形、椭圆、直线、箭头 |
  | 图片（签名、印章） | 框、PNG 或 JPEG 字节 |
  | 链接 | 框、去哪一页的哪个高度，或网址 |

  每个标注可带作者和批注文字。
- **坐标**一律是 PDF 坐标：pt、原点在页面左下（含 CropBox 偏移），和 OCR 的框、PDF.js 的 `convertToPdfPoint` 相同。从左上量的调用方用 `Rect::from_top(page_height, x, y, w, h)` 换。
- **表单**：文本、勾选、单选、下拉。`Fill.name` 是主文件字段的全限定名称。页序和旋转不变时表单原样留在文件里，调整页面时先烧平（`/Fields` 为空的不算表单）。计算脚本不执行，XFA 报 `Error::UnsupportedForm`（`decisions/0014`）。
- **密码**：`Lock` 设打开密码（可选）、权限密码及打印、复制、修改、加标注权限；打开密码不能和权限密码相同（`InvalidPasswordOptions`）。修改加密来源先用权限密码打开，并显式给出新 `lock` 或 `remove_password`。空改动返回原字节（`decisions/0015`）。
- **原文件不动**：`apply` 只交回字节。重写后数字签名会失效，App 的确认框里怎么说由 App 定。
- 错误照 §1.2 的规矩加种类（如 `WrongPassword`、找不到字段、找不到标注、页序越界），`Display` 一句中文。

### 4.3 一次写入的顺序

写法见 `decisions/0017`，代码在 `src/sys/write.rs`。

1. 没有改动时返回原字节。
2. 加密来源先用权限密码导出明文，再写表单值。调页序且要烧平时，先把控件画进来源页面。对象编辑在这一步之后改主文档的原内容流（§5.4）。
3. lopdf 读入用到的来源，删掉 `remove` 指定的标注和它的弹窗。
4. 页序不变（可以带旋转）时在原文件的对象上改。否则按 `pages` 把页对象搬进新文件，链接、目录、页标签、结构树照 `decisions/0017` 处理。
5. 新标注由 PDFKit 在同样几何的空白页上画好后搬到输出页。链接直接写字典，内部目标用输出物理页码。
6. 写目录和文件信息，存盘。按 `Save` 烧平，按最终页面涂黑（§5.5），最后加密。

处理在内存进行，每页检查 `Cancel`。

### 4.4 新建：照片打包、拼 PDF

```rust
compose::images(&[ImageSource], &Cancel) -> Result<Vec<u8>, Error>;                    // ImageSource = Path | Bytes
compose::assemble(parts: &[&[u8]], how: &Assembly, &Cancel) -> Result<Vec<u8>, Error>; // Assembly { links, outline, info }
```

- `images`：NSImage 读 macOS 认的所有格式（含 HEIC），按 EXIF 转正，多页 TIFF 一帧一页。读不了的图报错时说第几张，不带路径。
- `assemble`：把几份 PDF 依次拼成一份，加页内链接（去某页某高度）、网址链接（无边框）、多层目录、标题和生成者。内部就是 `apply`（`pages` 接起各来源，`add` 放链接，`outline`、`info`）。

### 4.5 PDF.js 编辑套件（`web/`）

- TS 包，严格模式；`pdfjs-dist` 6.5.x 由 App 提供（peer 依赖，已验 6.5.438）。不带样式、不依赖 React 等框架：交出状态和事件，App 用自己的设计系统画工具栏、缩略图栏、对话框。PDF.js 自己的 `pdf_viewer.css` 由 App 引入。
- 模块：

  | 模块 | 做什么 |
  | --- | --- |
  | `viewer` | `EditorViewer` 接收容器、PDF.js 本地资源路径和界面回调，提供页标签、缩放、查找、原生编辑和表单控件；`spotlight` 跳页亮框，`goToPoint` 回到读到的地方 |
  | `tools` | `EditorTools` 统一切换工具。文本框、绘图、图片、签名、批注和高亮接 PDF.js；下划线、删除线、便签、形状和链接由套件捕获 PDF 坐标并显示覆盖层；对象点选和涂黑草稿（§5） |
  | `capture` | 把编辑器里的内容换成 `Plan.add`、`Plan.remove` |
  | `marks` | `AppMarks`：App 自己存的标注画在页上，能选中、拖动、拉大小、跨页、在页上写字；画完交回草稿，不进 `Plan`、不写文件 |
  | `organizer` | 缩略图（PDF.js 画）、拖动排序、删除、旋转、从别的文件插入 → `Plan.pages` |
  | `forms` | PDF.js 表单层的值 → `Plan.fill` |
  | `outline` | 目录树的增、删、改名、挪位置 → `Plan.outline`；`readOutline` 只读目录 |

- **存**：App 调 `EditorViewer.capture(fields)`，合并 `EditorTools.add/remove`、`PageOrganizer.plan()` 和 `OutlineEditor.plan()`。改动单交给 Rust 的 `edit::apply`，新字节交回套件重开。自绘标注接入 PDF.js 的撤销和重做队列。文件保存由 App 负责。
- **已有标注**：App 提供 `Document::annotations` 的结果，套件把 PDF.js 标注 ID 映射到原物理页的 `MarkId`，编辑已有标注时生成删除和新增。套件保留页内链接导航，禁用外链、附件和表单动作。
- **签名**：`insertSignature` 接收打字、笔迹或图片，捕获时生成透明 PNG。跨文档复用签名由 App 存储和传入。
- `web/src/plan.ts` 与 Rust 的 `Plan` 用相同 JSON 字段，`tests/fixtures/plan/*.json` 两边都吃。
- **查找**：`ViewerOptions.search(query, signal)` 由 App 接到本机 `pdf_find`，套件用返回的物理页码和坐标框按当前 viewport 画高亮。接口、样式选择器、标注和跳页亮框的用法见 `docs/toolkit.md`。
- **App 怎么引用**：从与 Rust 相同的引擎 tag 构建并打包 `web/`，在 App 中安装本地包（`decisions/0016`）。PDF.js 编辑器的内部序列化格式会随版本变：套件钉 6.5 这一线，升 PDF.js 要过套件的测试。

### 4.6 试用页

先构建 `web/`，再运行 `cargo run --release --example studio -- [PDF]`。Rust 标准库服务绑定 `127.0.0.1` 的临时端口，接收同源的 PDF 字节、改动单和分开的密码选项。密码在浏览器中只留在当前会话，Rust 接收后用 `Zeroizing` 持有。保存结果写到 `local/runs/v<版本>/studio/`，浏览器自动重开，也能下载副本。

- 编辑区显示主文件原始页码，缩略图栏整理输出页序；插入页和旋转用于输出预览，保存重开后可直接编辑。
- 查找按 Enter 或点按钮运行，Studio 把当前主文件送给本机 `/api/find`；打开另一份文件或清空查询时取消旧查找。
- 可搜索副本单独选原始物理页；已有编辑时先保存，再在重开的文件上运行 OCR。
- 开 `pdfium` 时显示「选对象」和「涂黑」。对象清单按页向服务要；编号只由文件内容决定，保存时服务重新打开同一份字节，编号照样对得上。保存时确认涂黑草稿：取消保留草稿，确认后连同普通编辑交给引擎；确认窗口说明文件信息、书签和附件仍可能含同一内容。

---

## 5. PDFium 级

### 5.1 分工（`decisions/0010`、`0019`）

| 能力 | 谁读 | 谁写 |
| --- | --- | --- |
| 可搜索扫描件 | Vision 识别、定位到字 | lopdf 在原页上叠不可见文字（PDFKit 的 `SaveTextFromOCR` 实测不留文字层） |
| 移动、删除文字和图片 | PDFium 列对象 | lopdf 只改那几条指令（`sys/content.rs`） |
| 涂黑 | PDFium 列对象、取字形框、解图 | lopdf 删指令、换图、盖黑框；做不到就整页位图 |

### 5.2 接入

- Rust 绑定用 `pdfium-render`；feature `pdfium` 默认关，只有要的 App 打开。`check.sh` 多跑一种开 `pdfium` 的配置。
- 用 libviprs 的 PDFium chromium/8085 预编译静态库（macOS arm64，二进制约 +7.3 MiB）。构建参数和分发所需的上游通知见 `decisions/0010` 与 `THIRD_PARTY.md`；App 怎么克隆这份静态库见 `CLAUDE.md`「三」。
- PDFium 只读，文档只在要用时短暂打开。改动写在原内容流上：按 PDFium 的规则数出每个对象的指令，和 PDFium 清单对上才改（`decisions/0019`）。改完核对改动区外的像素和字不变（`sys/check.rs`）。
- PDFium 一个进程只能绑定一次：同进程别的代码先绑了，引擎当没有 PDFium，不崩。

### 5.3 可搜索扫描件

```rust
pub fn searchable(doc: &Document, pages: &[u32], opts: &OcrOptions, cancel: &Cancel, progress: &dyn Fn(u32)) -> Result<Vec<u8>, Error>;
```

- 不需要 `pdfium`。选页用原始物理页码，按传入顺序处理唯一页码，回调报告已处理的页（含跳过的页）。越界在识别前报错，取消时不给输出。空选择或没有新增文字层时返回原字节。
- 选定的无文字层或乱码页用 Vision 本机识别，lopdf 向当前页追加字体资源和不可见层，保留原内容、标注、链接和目录。乱码页外部阅读器可能一并复制原乱码。加密输入先由调用方用权限密码打开，经 `edit::apply` 明确去密码。
- Unicode 由 `ToUnicode` CMap 提供，用引擎自制的占位字体。字符位置来自 Vision，缺失的边界在相邻字符间补齐；整行无法定位字符时按行宽放置。文字矩阵用与 OCR 一致的 CropBox 和旋转。
- 页上的 `/EnginePDFOCRText` 流存放 Vision 排好顺序的 UTF-8 文本。`read` 和 `read_each` 返回 `Content::SearchableText`，`Summary::ocr` 计入此类页；`Document::text` 交 PDFKit 的原始提取结果。涂黑时移除原 OCR 文本流，整页后备的 OCR 可以写入新流。

### 5.4 移动与删除文字、图片

```rust
doc.objects(8)?;   // Vec<PageObject>，需启用 "pdfium"
```

- `PageObject` 带 `id`（页内序号，从 1 起，只由文件内容决定）、`kind`、`bounds` 和文字。可见的文字和图片能编辑；路径、Form 和不可见的 OCR 字是只读的。
- `Plan.objects` 支持 `Move { page, id, dx, dy }`（页面坐标）和 `Delete { page, id }`，改的是主文档的原始页，随页输出到每份副本。
- 移动图片包一层 `q cm … Q`；移动文字用只挪位置的 `TJ` 和字高 `Ts`，同一行后面的字不受影响。删除去掉那条指令；同一行后面还接着画字时按字宽表补回前进量，字宽拿不准就报 `ObjectNotEditable`。对不上清单、页上有内联图片、或改完页面别处会变时报 `ObjectEditFailed`。
- Web 调 `EditorTools.setPageObjects(page, objects)` 交对象清单，`select("object")` 后支持点选、框选、拖动预览、`deleteObjects()` 和撤销。保存时合并 `EditorTools.objects`。

### 5.5 涂黑

- `Plan.redact` 收 `{ page, rects }`，框在原物理页的 CropBox 里。先在原内容上删，删不干净就整页画成图再抹黑、补回框外的搜索层；执行顺序、共享图像和交文件前的核对见 `decisions/0018`。核对没过报 `RedactionFailed`，宁可不交文件。
- Web 用 `select("redact")` 画草稿框（`pendingRedactions`），App 用 `confirmRedactions(approve)` 说明范围、取得确认，保存时合并 `EditorTools.redact`。撤销确认时框回到草稿。
- 关掉 `pdfium` 时，带对象编辑或涂黑的改动单返回 `Error::PdfiumUnavailable`。

---

## 6. Agent 工具包和 pdf_find

### 6.1 工具清单

`tools/` 每个工具一份 JSON（engine-core 的 `ToolSpec`）：参数和结果的 Schema、默认值和上限、费用、确认、影响、错误、例子。Rust 的 `tools::manifest` / `tools::call`、命令行和 App 导出的模型工具都从这一份来；例子在 `tests/tools.rs` 里逐个跑（`decisions/0020`）。接线、费用和确认见 [toolkit.md](toolkit.md)。

| 用途 | 清单 |
| --- | --- |
| 读页与定位 | [pdf_info](../tools/pdf_info.json)、[pdf_read](../tools/pdf_read.json)、[pdf_render](../tools/pdf_render.json)、[pdf_ocr](../tools/pdf_ocr.json)、[pdf_find](../tools/pdf_find.json) |
| 数学识别 | [pdf_mathpix_quote](../tools/pdf_mathpix_quote.json)、[pdf_mathpix](../tools/pdf_mathpix.json) |
| 看结构与对象 | [pdf_outline](../tools/pdf_outline.json)、[pdf_annotations](../tools/pdf_annotations.json)、[pdf_fields](../tools/pdf_fields.json)、[pdf_objects](../tools/pdf_objects.json) |
| 写新 PDF | [pdf_edit](../tools/pdf_edit.json)、[pdf_redact](../tools/pdf_redact.json)、[pdf_searchable](../tools/pdf_searchable.json)、[pdf_compose_images](../tools/pdf_compose_images.json)、[pdf_assemble](../tools/pdf_assemble.json)、[pdf_split](../tools/pdf_split.json) |

- **代码**：`src/tools/mod.rs` 注册清单和处理器、取文件和密码；`read.rs`（读、结构、对象）、`find.rs`、`write.rs`（交回新 PDF）、`meter.rs`（Mathpix 报价和执行）各管一类。处理器只做参数到 Rust 接口的转换和 Markdown 排版，业务逻辑都在原有模块里。
- **结果**：模型读 `text`（Markdown），App 读 `data`，页图和新文件放 `attachments`。有 `next` 时原样作为同一工具的下一次参数（连续读每批 5 页，列表类按 `offset` / `limit`）。位置一律物理页码，页标签另给。越界页直接报 `bad_args`。
- **提示**：`pdf_read`、`pdf_ocr` 在那一页后面加一句（data 标 `note`：`hidden_text`、`fragmented` 或 `uncertain_ocr`），`pdf_find` 在末尾列出页码（data 附 `notes`），判断见 §2.4。工具说明不提这些提示，结果自己说清换哪个工具。
- **文件和密码**：参数只收宿主授权的文件标识；打开密码、新密码、Mathpix 密钥都从调用上下文按键名取。工具层的类型（`ToolError`、`Quote`、`Usage`、`Ctx`、`Files`、`Keys`、`Approve`、`Prices`、`Overrides`）都在 `engine_pdf::tools` 下，来自 engine-core；`Error`、`mathpix::Failure` 能转成 `ToolError`（种类、中文说明、下一步、能否重试，不带路径和服务原文）。
- **改动单**：`pdf_edit` 的 `plan` 和 Web、Rust 的 `Plan` 同一份 JSON，清单写全了每种标注、删除、填表、对象、目录、元数据要哪些字段。Schema 子集没有 `oneOf`，按种类要的字段写在说明里，类型错由 Rust 反序列化报 `bad_args`。永久涂黑单列 `pdf_redact`（每次确认），`pdf_edit` 见到 `plan.redact` 就拒绝。
- **Mathpix**：`pdf_mathpix_quote` 免费、只在本机报价，结果带 `ask`、`why`；`pdf_mathpix` 照花钱的规矩确认（§3.1），报价和执行用同一处单价（`Prices` 里 `Mathpix` / `page`，默认 $0.005），两处都拒绝非正单价。上传没成功按 §3.6 记 $0，重试照样走一遍规矩。

### 6.2 pdf_find

- **怎么找**：`find::find(doc, pages, query, options, cancel, progress)` 逐物理页交给 engine-core 的 `Finder`，归一化、整句 / 按词都在 engine-core（`decisions/0020`、`0021`）。`find::find_noted` 另交回 `Notes`（§2.4 的两种提示页）。每页取哪份文字：
  1. 有引擎写的可搜索层（`EnginePDFOCRText`）→ 用存下的识别原文，来源 `ocr`；框依次从文字层选区、PDFium、现做的 Vision 里核实。
  2. 文字层够代表整页（和 `read` 同一门槛：≥ 20 个字、不是乱码、不是碎行）→ 用文字层（开了 `pdfium` 时补过连字），来源 `text`；字少于 500 时看一眼是不是盖在扫描页上的几行（`notes.hidden_text`）。
  3. 开了 `pdfium` 且 PDFium 取得到整页文字、没碎（PDFKit 读不出的早期 OCR 层、PDFKit 切碎的 Notion 页）→ 用它和它的字形框，来源 `text`。
  4. 其余：页面不是近乎全白且 `ocr` 开着 → 现做 Vision，来源 `ocr`（识别不准的页进 `notes.uncertain_ocr`）；没识别出字再找文字层里那几个字（碎行也照原样找）。所选页大多有完整文字层时，只识别完全没字的页和碎行的页（字少的多半是插图、封面）。
- **补连字**（开了 `pdfium`，`decisions/0022`）：PDFKit 原文照旧，按 PDFium 同一页的词表把取丢连字的词换回来（`src/ligatures.rs`），记下替换前后的位置，选区和框仍按 PDFKit 原文取。每份文件看第一张有连字的页定要不要补，没丢就不再取参照。`read` 也用。
- **框**：PDFKit 按原文的 UTF-16 区间取选区、核对选区文字，再按行给框（`decisions/0021`）。命中有中文、框高超过字宽的 1.6 倍时，开了 `pdfium` 就按 PDFium 量的整行上下沿收紧。Vision 给词或字的框，给不出时用行框；核实不了的命中保留页码、`rects` 为空。坐标约定见 `CLAUDE.md`「六」。
- **缓存**：按文件内容记住每页文字、PDFium 字框、是否扫描页、是否盖了字、Vision 结果，约 64 MiB（`src/sys/cache.rs`），只在进程里；同一份文件再查不重取字、不重识别。
- **Markdown**：每处一行（页码、页标签、本机识别标记、前后文），中文之间的换行去掉；按词时先说是哪几页同时出现这些词。

---

## 7. 验收

### 7.1 样本

`samples` feature 用 CoreText + CGPDFContext 现场生成 PDF，供引擎和三个 App 的测试用。`cargo run --features samples --example pdf_samples` 写到 `samples/out/`（不进 Git）。源文字随生成器提供，能自动比对缺字和顺序。

| 样本 | 内容 | 验什么 |
| --- | --- | --- |
| `text_en` / `text_zh` | 3 页英文；3 页简体中文（中英数字标点混排） | 取字、缺字 |
| `two_column_en` / `two_column_zh` | 两栏，每段开头有编号 | 文字层的阅读顺序 |
| `mixed` | 10 页：1 文字、2 英文扫描（文字画成图）、3 空白、4 文字、5 中文扫描、6 无字的图、7 文字、**8 公式和表格（画成图）**、9 空白、10 文字 | 页类型、断网 OCR、Mathpix 只传第 8 页 |
| `scanned_two_column` | 两栏中文扫描 | OCR 的阅读顺序 |
| `labels` | 前 3 页标 i–iii，之后 1 起 | 页标签、引用定位 |
| `outline` | 多层目录，含页内和网址目标 | 目录层级、目标页和高度 |
| `form` | 文本、勾选、单选、下拉 | 控件值和阅读器兼容性 |
| `annotated` | 标注及其外观 | 存盘和画面比较 |
| `links` | 页内链接和网址链接 | 重排后跳到正确的页和高度，网址保持一致 |
| `locked` / `damaged` / `not_pdf` | 用户密码；截断的 `text_en`；一段纯文本 | 明确的错误 |
| 300 页 | `tests/read.rs` 里把 `mixed` 拆页重复 30 次 | 连续交付与中途取消 |
| 边界页 | `samples::raw_pdf` 手写：旋转、CropBox、只有页码或一句标题的页、扫描页上盖一行字 | 页图范围、短文字不丢、提示 |

### 7.2 自动测和真实文件

- **自动测**（`./scripts/check.sh`，Mac 上）：`mixed` 逐页类型是 `[Text, Ocr, Blank, Text, Ocr, NoText, Text, Ocr, Blank, Text]`；OCR 字错率英文 ≤ 2%、中文 ≤ 5%；Mathpix 用 `FakeTransport` 验报价、零请求、只传选中的页、结果映射回原页码、各种收尾都发 `DELETE`；损坏、要密码、不是 PDF 各有明确的错；工具清单的例子逐个跑。
- **真实文件**只放 `local/`（不进 Git）做本机批量核对，位置和检查程序见 `CLAUDE.md`「六」。`samples::scan(&doc, page)` 把任意一页画成只有图的仿扫描 PDF；`make_scan` 例子用它把真实论文的一页做成仿扫描件、原文字层另存成标准答案，算 OCR 字错率。
- 发版前用 `probe`（`--text` 看文字、`--render` 出页图）在样本和真实论文上过一遍，人看输出。花钱的真跑只用样本，见 `README.md`「样本和读取验证」。

---

## 8. 实测结论

**本机读取**

- 29 篇真实论文（中英文、单双栏）535 页，引擎的文字层和 Peck 旧的 JXA 读法逐字相同；接 Peck 时再比 399 页，398 页逐字一样，不同的一页旧版给乱码、引擎标没有可用文字并附图。
- 中文知网论文、英文双栏论文的文字层顺序正常；PDFKit 原样交出连字（`ﬀ`）和全角数字，整理归 App。
- 页标签：用 PDF.js 6.5.438 逐页对照 `labels` 和 28 份真实论文共 538 页，引擎只在 Catalog 有 `/PageLabels` 时给标签后全部一致。

**本机 OCR**

- 真实扫描图（《经济学人》两栏、四栏页，繁体中文长文）：栏序全对；繁体整段几乎无错（一页约 3 处，如「〇」认成「•」）。简体页不会被认成繁体，默认语言（简、繁、英）不用改。
- 仿扫描件按整页算字错率：英文约 3%，简体中文 9–11%。Vision 常漏「的」（一页 57 个漏 14 个左右），换分辨率、关语言纠正、关自动检测都一样，是 Vision 本身的限制；要逐字准确的页交给 Mathpix。
- 置信度和漏字（20 页真实论文按 2400、900、600 像素做成扫描件，比原文字层的相邻两字）：600 像素的中文页漏 22%–45%，最低一档的行占 22%–82%；2400 像素的清晰页漏 0%–11%，最低一档不到 4%（另有一页小字参考文献 Vision 整段没认出、漏 47%，置信度看不出来）；中文清晰页整页平均置信度也只有 0.69–0.87（0.5 一档多）。按「最低一档占 15%」报出 600 像素的中文页和 900 像素里漏 15%、53% 的两页，清晰扫描一页不报。

**盖了字的扫描页**

- 7 份真实扫描页各盖两行 JSTOR 声明（约 100 字）：都当 `Text`、只交回声明；文字层框外像字的小块占整页 5.0%–10.7%。
- 真实论文和样本 881 页（28 份 Zotero 副本、`local/pdf` 9 份、样本）：文字层少于 500 字的 52 页里最高 3.25%（Pargent 第 31 页，一张满是字的清单图，提示对它也成立），其余不到 1.3%；照片、广告页（《经济学人》）的深色大多是大块，不算。门槛 2.5% 下只报那张清单图。

**碎行**（v1.0.2，`local/checks/fragmented/`）

- 两份 Notion 导出的新闻（Pith 1.3.0 验收时导入的副本，7 页）：PDFKit 每页 60–419 行、碎片 36%–44%，7 页都判碎行。开 `pdfium` 换成 PDFium 的字，每页 6–38 行、没有碎片，和 PDFKit 的字一个不差（只差换行）；查「the Trump administration’s deployment of troops」落在第 1 页那两行上。不开 `pdfium` 时 7 页都是 `NoText(Fragmented)`，本机识别后和 PDFium 的整行字按词比相似 89%–96%，差的是弯引号认成直引号、破折号认成连字符和页眉（日期、图标）；查「Posse Comitatus Act」三页都找到（来源 `ocr`）。
- 不误报：真实论文、杂志、商业报告 38 份 903 页（28 份 Zotero 副本、`local/pdf` 10 份）读出来的分类和文字和 v1.0.1 逐字相同。
- 生成样本 `samples::fragmented()`：Helvetica 排的 24 行，字母 t、l 转 0.03 弧度，PDFKit 就切成 200 多行（「ru l / ed t / ha t」），PDFium 读成原样 24 行，本机识别整行认对 20 行以上（测试的门槛）。真的 Notion 文件是 Type3 字体在 PDFKit 里断行，手写的 Type3 字体没复现出来，所以样本用转角度这个办法造同样的症状。

**Mathpix**

- 真跑 `mixed` 第 3（空白）、5（中文扫描）、8（公式和表格）页：都精确映射回原页码，空白页交回空内容，公式是正确的 LaTeX，表格完整；远端已删。之后每版验收只真跑第 8 页（$0.005）。转格式（Word、PDF、LaTeX、HTML）三十来次，偶尔报转不出来，隔一会儿再要就好（引擎现在自己重试一次）。

**写入**

- PDFKit 整份重写会丢掉 `/PageLabels`、`/AcroForm`、结构树和内容流里的 `/ActualText`，补回后仍有论文过不了文字层核对，所以改成 lopdf 在原文件的对象上写（`decisions/0017`）。
- 38 份真实论文（含 5 份知网论文、4 份带结构树的期刊论文、84 页杂志）逐份跑：整份倒序、只转一页、倒序加复制再删页、加全套 13 种标注再删掉、读回的标注原样重建、设密码再去掉、和另一份合并，共 1,778 项检查通过。页序不变和单一来源调页序时，逐页文字层不变，页标签、目录、已有标注和链接保留；编辑 4–50 ms。没过的 6 项都是「有结构树的论文和没有结构树的合并」：这时整份不带结构树，按版面取字（和「预览」一样）。
- 知网论文的交叉引用表写成 `xref 0 133`，lopdf 读不了，引擎扫描对象重建；PDFKit 写的 CFF 字体流没有 `/Length`，引擎补回（否则「预览」里中文文本框画成乱码）。用压缩对象流的文件写回时展开，最大约 1.6 倍，其余 0.9–1.1 倍。
- 表单：普通表单与非零裁切原点、旋转 90° 的表单经 PDFKit 和 PDF.js 读回，文字、勾选、单选、下拉及中文外观正确；烧平用矢量层，文字层和导航链接保持。加密由 lopdf 写（128 位 RC4）、PDFKit 核对；设了打开密码的表单，Edge 新版阅读器一律不显示控件，是 Edge 的限制（`decisions/0015`）。

**PDFium 级**

- 可搜索副本在 8 份真实扫描件上：渲染逐像素不变，文件 +1.5–4.5%，一页 0.5–1 s；字框落在扫描图的原字上（中英文）；「预览」和 PDF.js 搜得到、高亮对位。
- 对象编辑和涂黑在 38 份真实论文各取第 2 页：移动 38/38、删图 4/4、涂黑 38/38 成功，编辑区外像素和取字不变（容许万分之一的亚像素差），框里零漏字（引擎核对 + 独立的 pypdfium2 再取字）。整页位图后备 13 份（框压到相邻行的字形或碰到 Form），黑白页存灰度，一页约 +0.5 MB。1.0 前在 47 份真实论文上复跑，涂黑报 `RedactionFailed` 的只有 1 份（知网论文第 2 页，核对没过、不交文件）。
- PDFium 整页重写（早先的做法）会让编辑区外的画面变（XGBoost 右栏下半截消失、Shore 整页字距变了），所以改成只改原指令（`decisions/0019`）。
