# engine-pdf 设计稿

> 为什么这么做见 `decisions.md`，调用方怎么接见 `toolkit.md`，工具的参数、结果和例子以 `tools/*.json` 为准。§1–3 是读取、本机实现和 Mathpix，§4 是页面与结构编辑，§5 是 PDFium 级，§6 是工具包和 `pdf_find`，§7 是验收。

## 1. 库怎么用

### 1.1 总览

全部是**同步**接口：引擎不带运行时、不开线程；异步的调用方用 `spawn_blocking` 包。`Document` 包着 PDFKit 的 `PDFDocument`，不跨线程（`!Send`），在哪个线程打开就在哪个线程用完。只支持 macOS，别的平台能编译，打开返回 `Error::Unsupported`。

```text
engine_pdf
├── Document          打开、页数、页标签、单页文字层、页图、拆页、单页 OCR、页面对象
├── read / read_each  逐页读取 + 分类（§1.3、§2.4）
├── find              按物理页查找（§6.2）
├── pages::parse      "3"、"1-5"、"1,3-4"、"4-" → 页码
├── ocr               Vision 预热、可搜索扫描件（§5.3）
├── mathpix           本地报价 → 上传识别；分步续跑；转格式（§3）
├── edit              改动单 Plan → apply（§4、§5）
├── compose           照片打包、拼 PDF（§4.4）
├── tools             给模型的工具包（§6）
└── samples           （feature "samples"）测试样本生成器，调用方的测试也能用
```

`unsafe` 和 PDFKit、PDFium、lopdf 的细节都在 `src/sys/`，Vision 的系统调用在 engine-image。对外只露安全的 Rust 类型。

### 1.2 错误

`Error` 是枚举，调用方按种类分辨；`Display` 是一句简短中文，不带路径、密钥和服务原文。`BadPageSpec` 只给固定提示，不回显输入（防止粘进来的路径、密钥进提示）。前 1024 字节里有 `%PDF-` 就当 PDF（和 Acrobat、PDFKit 一样容忍前面的杂字节）。截断一半的报 `Damaged`；只坏了尾部目录的 PDFKit 自己修好照常读。只设了权限密码的照常读，打开密码用 `open_with_password` / `from_bytes_with_password`。

### 1.3 逐页读取

每页交回物理页码、页标签、内容和（要了才有的）页图。内容分六类：`Text`（文字层能代表这一页，PDFKit 原样不整理，含只有几个字的页）、`SearchableText`（引擎先前写入的本机 OCR，识别时的阅读顺序）、`Ocr`（这次本机识别的字、原因、置信度、每行文字和框）、`Blank`、`NoText`（有画面没取到能代表它的字，文字层那几个字放 `partial` 不丢）、`Failed`（这一页失败，其他页照常）。

- 按传入顺序处理，重复页照常；越界页交 `Failed` 后接着读。`read_each` 一页交一页、不攒在内存里，回调返回 `Flow::Stop` 就停。
- **默认每页附一张 1568px JPEG**（空白、失败的页除外，有文字层的也附）；不给模型看的场景把 `render` 设成 `None`。
- OCR 的框和 §4 的坐标同一约定，换回页面原旋转前的方向。

### 1.4 页码

- 页码一律是原文件的**物理页码，从 1 起**；有 `/PageLabels` 时另给页标签，没有就是 `None`（和 PDF.js 一样）。引用定位存物理页码，显示有标签时用标签；物理页码 = PDF.js 的 `pageIndex + 1`。Mathpix 的结果也映射回物理页码。
- `pages::parse` 排序去重，右端超出截到最后一页。`Document::split` 按传入顺序、允许重复，但任一页越界整个报错（要的是一份完整的 PDF）。

### 1.5 取消

`Cancel` 跨线程共享。读页、拆页、查找、识别、编辑在每页开始前检查，返回 `Error::Cancelled`；PDFKit 和 Vision 正在处理的单页会做完。

---

## 2. 本机实现

### 2.1 PDFKit

- 画页画 CropBox（阅读器显示的范围；知网等文件和 MediaBox 不同），带旋转，白底。
- 拆页在内存里新建文档，不落临时文件。
- 写入不用 PDFKit 整份重写，由 lopdf 在原文件的对象上写（§4.3）；PDFKit 只读，外加画新标注和表单控件的外观。

### 2.2 Vision：本机 OCR

- `VNRecognizeTextRequest`，准确模式、语言纠正，默认简体、繁体、英文，多语言时开自动检测；输入是最长边 2400px 的白底灰度图。本机同步执行，断网照常。置信度只有 0.3、0.5、1 三档。
- **补漏**（engine-image 的 `vision::read`）：整页识别后查找未被识别行覆盖的疑似文字区域，重叠切块识别并合并；长条图直接切块。细则见图片引擎 `docs/design.md` §8。
- **阅读顺序**（engine-image 的 `vision::order`）：Vision 不保证栏序。引擎递归切块：先找竖直栏缝（两边各有几行正文；跨过栏缝的只能是通栏标题或页脚），按「通栏标题、左、右、页脚」分开再递归；没有就在比一行字高还宽的横向空白处上下分开；都没有就从上到下、同一行从左到右。
- 系统第一次加载识别模型要 16–33 秒，调用方可以启动时在后台调 `ocr::warm_up()`；之后每页约 0.1–0.6 秒。

### 2.3 一页怎么分类

```text
取文字层（碎行且开了 pdfium：换成 PDFium 的整行）
   ─ 正常字符够数、不是乱码、不是碎行 ─────────────────→ Text
   │否
   ├─ 64px 灰度小图几乎全白 ─ 有正常的字 ─────────────→ Text（只有页码、一句话的页）
   │                      └ 没有 ──────────────→ Blank
   ├─ 没开 OCR ─────────────────────────→ NoText { OcrOff、Garbled 或 Fragmented }
   └─ Vision 识别 ─ 认出字 ─→ Ocr(NoTextLayer、Garbled 或 Fragmented)
                  └ 没认出 ─→ NoText { NothingRecognized }
任何一步出错 ─────────────────────────→ Failed，接着读下一页
```

- 三个门槛（字数、几乎全白、乱码比例）是 `ReadOptions` 的字段，默认值在生成的边界页上校准过。`read` 和 `find` 用同一套门槛。
- **碎行**：只看文字，一两个字一行的碎片行占多数、平均每行很短才算（门槛见 `read::fragmented`）；开了 `pdfium` 且 PDFium 那页没碎、字数不少于 PDFKit 的九成就换成它，换不了的当扫描页。

### 2.4 给模型的两种提示

只在工具结果里加一句、data 里标一下，不改分类、不自动识别、不自动花钱（`decisions.md`「给模型的提示只提示、不自动做」）。

- **文字层可能不是正文**：文字层很少的页再画一张灰度图，文字层行框外像字的深色小块占整页超过门槛，就提示用 `pdf_ocr` 或 `pdf_mathpix`。照片、图表是大块，噪点太小，都不算。
- **本机识别可能不准**：最低一档置信度的行占识别出的字超过门槛，就提示用 `pdf_mathpix`。

### 2.5 长文档与耗时

- 引擎不并行，一次一页，每页一个 autorelease pool。调用方想同时处理几份文件自己开几个阻塞任务；不建议同时跑两份 OCR。
- 本机读取（M3 Pro、Release）：取字加分类每页约 2–10 ms，画 1568px JPEG 约 40 ms/页。

---

## 3. Mathpix

### 3.1 报价在本机，要不要问照花钱的规矩

```text
mathpix::quote(&doc, &pages)          ← 纯本机：只数页、算钱，绝不联网
照花钱的规矩定要不要问（options.book().approval(Some(usd))）
  ├─ 要问、没同意 → 不调 run（没有任何请求）
  └─ 不用问，或同意了 → mathpix::run(&doc, &quote, &keys, &opts, &cancel, &progress)
```

确认后用同一份报价：上传哪几页、记账单价都取自报价。单价默认 $0.005/页，调用方可改。

### 3.2 密钥、记账

- 密钥由调用方每次交进来（`Keys`，`Zeroizing`）；可序列化的续跑任务不含密钥。
- 每次真正上传，引擎记一行进共用账本（位置和改法见 `toolkit.md`「费用和确认」），上传后失败的也照实记，模拟服务不记。成功、失败都交回 `Usage`：没上传成是 $0；上传成了但没拿到服务报的页数，按送去的页数记、标 `estimated`（宁多勿少）。

### 3.3 拆页、上传、下载

1. 选的是全份就传原件字节，否则在内存里拆出这几页、核对页数。
2. `POST /v3/pdf`，文件名固定 `pages.pdf`，固定带分页标记和 `improve_mathpix: false`；选页、分页标记、数据留存由引擎控制，别的选项可以透传。
3. 每 2 秒轮询，最长等 `Options.max_wait`。Mathpix 的错误常是 HTTP 200 带 `error_info`，每次都看 body。
4. 下载 `.mmd`，按设置再取 `.lines.json`、`.mmd.zip`（ZIP 返回 202 时按 `Retry-After` 重试，可取消、有上限）。
5. 不管成败，拿到过 `pdf_id` 就 `DELETE`，结果写进 `usage.remote_deleted`。

**转格式**：`mathpix::convert` 把 MMD 交给 `/v3/converter`，逐个下载各格式（`CONVERT_FORMATS`）。不报价、不问、不记账；某种格式报转不出来时隔 `convert_retry_after` 只重交那几种一次，第二次还不行就交回第一次的结果。

### 3.4 原页码映射

上传件的第 k 页 = `quote.pages[k-1]`。`mmd` 按 `\pagebreak` 切，段数等于上传页数就逐段配原页码（`Exact`）；对不上（Mathpix 偶尔合并空页）时有 `lines.json` 就按它的 `page` 重排，仍是 `Exact`，没有就整份挂在第一页、标 `Approximate`。`lines.json` 的 `page` 逐个换成原页码。

### 3.5 分步接口（续跑）

拿到 `pdf_id` 就要存下来的调用方用 `submit` → 存 `Submitted` → `wait` → `fetch` → `delete`。上传 Word 用 `submit_file`（结果只有整份 MMD、标 `Approximate`；按估计页数记账，`wait` 拿到服务的页数后补记一次）。`Submitted::uploaded` 接着跑引擎之外上传的任务，不补记账。

### 3.6 取消、失败怎么收尾

| 发生在 | 引擎做什么 | 收费 |
| --- | --- | --- |
| 上传前取消 | 不发请求，`Cancelled` | 无 |
| 上传没成（断网、密钥错、余额、太大、限流、5xx） | 不重试 | $0 |
| 上传成了，之后取消、超时、转换或下载失败 | 尽量 `DELETE`，交回错误 + `Usage` | 按送去的页数，`estimated` |
| 成功 | 下载 → `DELETE` | 按服务报的页数 |
| `DELETE` 没成 | 不算失败，`remote_deleted = Some(false)` | — |

失败统一是 `Failure { error, usage }`，调用方不用猜收没收费。服务原文只放 `detail`（截短、去掉密钥），给日志用。

### 3.7 HTTP 与测试替身

- 同步 `ureq` 和系统 TLS，走 `Transport` trait，调用方可用 `Options::transport` 注入自己的；构建关掉 `log` 的 TRACE（`decisions.md`「Mathpix」）。生产固定 `https://api.mathpix.com`，`Options::base` 另接受测试用的 `http://127.0.0.1`。
- `fake` feature 的 `FakeTransport`：按脚本回应并记录请求，或 `echo()` 回显上传 PDF 的文字层（本地生成 MMD、行数据和 ZIP；没字有图的页交回一句模拟的话；Word、转格式也模拟；用量为零）。

---

## 4. 页面与结构、编辑

目标是 macOS「预览」的水准：标注、页面管理、填表、密码，另加目录书签、照片打包、拼 PDF。

### 4.1 读

- 目录的目标是物理页码和 PDF 坐标的高度；指向别的文件、跑脚本的动作不读（PDF 是数据）。
- 标注读回能重建：带可恢复的种类和 `MarkId`；跳过表单控件和弹窗，弹窗随所属标注删除。
- 表单按全限定名称返回逻辑字段，一个字段可带多个控件。

### 4.2 改动单

`edit::apply(doc, others, plan, save, cancel)` 交回新字节，原文件不动；空改动返回原字节。`Plan` 的 JSON 用 camelCase 和 `kind` 标签，例子在 `tests/fixtures/plan/`；`Save`（烧平、设或去密码）只由 Rust 调用方给，密码用 `Zeroizing` 持有。

- **页面管理都是 `pages`**：每项是（来源、页、旋转），来源 0 是主文件。合并、插入、删除、重排、旋转（叠在原旋转上）、抽页、重复都是换这张表。
- **标注挂在（来源、页）上**：页挪到哪，标注跟到哪。
- **链接和目录**：各来源的原目录和页内链接按输出页序重映射；目标页重复时指向第一份，目标页不在输出里的链接删掉，原本就找不到目标的保留，目录标题保留为分组。明确传入的目录整棵替换；新目录和新链接的内部目标用**输出**物理页码。
- **坐标**：PDF 坐标，pt、左下原点、含 CropBox 偏移，和 OCR 的框、PDF.js 的 `convertToPdfPoint` 相同。从左上量的调用方用 `Rect::from_top` 换。
- **表单**：只写值，不跑计算脚本；页序和旋转不变时表单原样留着，调整页面时要 `Save.flatten` 先烧平；XFA 报 `UnsupportedForm`。
- **密码**：设密码时打开密码不能和权限密码相同；修改加密来源先用权限密码打开，并显式给出新密码或去密码。
- 重写后数字签名会失效，调用方确认时说明。

### 4.3 一次写入的顺序

1. 加密来源先导出明文；写表单值；调页序且要烧平时先把控件画进来源页面；对象编辑改主文档的原内容流（§5.4）。
2. lopdf 读入用到的来源（读不了的交叉引用表扫描重建，缺 `/Length` 的流补回），删掉要删的标注和弹窗。
3. 页序不变（可带旋转）就在原文件的对象上改；否则把页对象搬进新文件，链接、目录、页标签、结构树照 §4.2 接上（有一份来源没有结构树就都不带）。
4. 新标注由 PDFKit 在同样几何的空白页上画好再搬到输出页；链接直接写字典。
5. 写目录和文件信息（改信息时写修改日期、去掉旧 XMP），按最终页面涂黑（§5.5），最后加密。

### 4.4 新建

- `compose::images`：NSImage 读 macOS 认的格式（含 HEIC），按 EXIF 转正，多页 TIFF 一帧一页；读不了的报第几张，不带路径。
- `compose::assemble`：把几份 PDF 拼成一份，加页内链接、网址链接、多层目录和文件信息；内部就是 `apply`。

---

## 5. PDFium 级

### 5.1 分工

| 能力 | 谁读 | 谁写 |
| --- | --- | --- |
| 可搜索扫描件 | Vision 识别、定位到字 | lopdf 在原页上叠不可见文字（不要 `pdfium`） |
| 移动、删除文字和图片 | PDFium 列对象 | lopdf 只改对上的那几条指令 |
| 涂黑 | PDFium 列对象、取字形框、解图 | lopdf 删指令、换图、盖黑框；做不到就整页位图 |

### 5.2 接入

- feature `pdfium` 默认关；用预编译静态库（准备方法见 `README.md`，选型见 `decisions.md`「PDFium」）。`check.sh` 多跑一种开 `pdfium` 的配置。
- PDFium 只读，文档只在要用时短暂打开。写入按 PDFium 的规则数出每个对象由哪条指令画出，和 PDFium 的清单逐个对上（种类、图片落点）才改；改完核对改动区外 PDFKit 画出的像素（容许万分之一的亚像素差）和 PDFium 取出的字都和原页一样。
- 关掉 `pdfium` 时，带对象编辑或涂黑的改动单报 `PdfiumUnavailable`；进程里 PDFium 已被别的代码绑定时也一样。

### 5.3 可搜索扫描件

`ocr::searchable(doc, pages, opts, cancel, progress)`：

- 只处理选中页里无文字层或乱码的页；越界在识别前报错，取消时不给输出，没有新增文字层时返回原字节。加密输入先经 `edit::apply` 去密码。
- 用引擎自带的占位字体，Unicode 由 `ToUnicode` 给；字的位置来自 Vision，缺的边界在相邻字间补齐，整行定位不了就按行宽放。
- 页上另存一份 Vision 排好顺序的文字（`/EnginePDFOCRText` 流），`read` 用它交回 `SearchableText`；`Document::text` 仍交 PDFKit 原始取字。涂黑时删掉这份旧文字，整页位图后备可以写新的。

### 5.4 移动与删除文字、图片

- `Document::objects(page)` 列出页面对象：页内编号从 1 起、只由文件内容决定（保存重开后编号对得上）。可见的文字和图片能改；路径、Form、不可见的 OCR 字只读。
- `Plan.objects` 的移动、删除改主文档的原页，随页输出到每份副本。
- 移动图片包一层 `q cm … Q`；移动文字用只挪位置的 `TJ` 和字高 `Ts` 包住那一段，同一行后面的字不动。删除去掉那条指令（路径改成 `n`）；同一行后面还画字时按字宽表补回前进量，字宽拿不准（标准 14 字体没有 `/Widths`、非 `Identity-H` 的 CID 字体、竖排）报 `ObjectNotEditable`。对不上清单、页上有内联图片、或核对没过报 `ObjectEditFailed`。

### 5.5 涂黑

- `Plan.redact` 收（原物理页、CropBox 里的框），在别的编辑之后、按最终页面涂，同一原页的每个输出副本都涂。工具层单列 `pdf_redact`（每次确认），`pdf_edit` 见到涂黑就拒绝。
- **先在原内容流上涂**：删掉整个落在框里的字、图片和路径；只沾到框、没有字形落进框的字，和两端都在框外的线条（表格线、底色块）不动；能安全改像素的普通图片把框内抹黑另存。最后在最上层盖黑框。
- **整页位图后备**：字形压在框边、框碰到 Form、斜放或带透明的图片、或核对没过时，这一页画成图再抹黑，用 Vision 补回框外的搜索层（跨框的行按字切开，只留框外的字）。黑白页存灰度。
- **共享图像**：原图别处仍有引用、或几个副本遮的范围不同时报 `RedactionSharedImage`，调用方调范围或页序后重试。框里有没烧平的表单控件报 `RedactionFailed`。
- **带结构树的页**：涂过的页上的结构元素连同上层去掉 `ActualText`、`Alt`、`E`；整页位图的页再去掉结构树里指向旧内容的引用。只有 `/StructParents`、没有结构树的页（知网）照常涂。
- **交文件前核对**：PDFium 的字形框和 PDFKit 的字框中心都不在框里，页图框内全黑，旧内容流、缩略图、`PieceInfo`、OCR 文字和原图都已不在文件里。不过就报 `RedactionFailed`，不交文件。
- 范围只是页面内容：文件信息、书签、附件可能另存了同一段内容。

---

## 6. Agent 工具包和 pdf_find

### 6.1 工具清单

`tools/` 一个工具一份 JSON（engine-core 的 `ToolSpec`），Rust 的 `tools::manifest` / `tools::call`、命令行、调用方导出的模型工具都从这一份来；例子在 `tests/tools.rs` 里逐个跑。接线、费用和确认见 `toolkit.md`。

| 用途 | 工具 |
| --- | --- |
| 读页与定位 | `pdf_info`、`pdf_read`、`pdf_render`、`pdf_ocr`、`pdf_find` |
| 数学识别 | `pdf_mathpix_quote`、`pdf_mathpix` |
| 看结构与对象 | `pdf_outline`、`pdf_annotations`、`pdf_fields`、`pdf_objects` |
| 写新 PDF | `pdf_edit`、`pdf_redact`、`pdf_searchable`、`pdf_compose_images`、`pdf_assemble`、`pdf_split` |

- **分层**：处理器（`src/tools/`）只做参数到 Rust 接口的转换和 Markdown 排版，业务逻辑都在原有模块里。
- **结果**：`text` 给模型（Markdown），`data` 给调用方，页图和新文件放 `attachments`；有 `next` 就原样作为同一工具的下一次参数。位置一律物理页码，页标签另给；越界页报 `bad_args`。
- **提示**：`pdf_read`、`pdf_ocr` 在那一页后面加一句（data 的 `note`），`pdf_find` 在末尾列页码（data 的 `notes`），判断见 §2.4。工具说明不提这些提示，结果自己说清换哪个工具。
- **文件和密码**：参数只收宿主授权的文件标识；密码、Mathpix 密钥都从调用上下文按键名取，不进参数。`Error`、`mathpix::Failure` 转成 `ToolError`（种类、中文说明、下一步、能否重试，不带路径和服务原文）。
- **改动单**：`pdf_edit` 顶层收 `pages`、`marks`、`fields`、`objects`、`outline`、`info`。工具层把数组坐标、十六进制颜色（#RRGGBB 或 #RRGGBBAA）、合并的增删标注和先序目录转成 Rust 的 `Plan`。文字标注的 rects 原样收 pdf_find 的 location.rects，每框转一个 quad，省略 rect 时取并集。调用方专用参数见 `toolkit.md`。目录 depth 从 0 起、最多 64；根和每个根的直属子项各最多 100 项，更深层不限项数。按动作检查必填字段、数组长度及层级，错误报 `bad_args`。
- **Mathpix**：`pdf_mathpix_quote` 免费、只在本机报价，结果带 `ask`、`why`；`pdf_mathpix` 照花钱的规矩确认（§3.1），报价和执行用同一处单价，两处都拒绝非正单价。

### 6.2 pdf_find

逐物理页交给 engine-core 的 `Finder`，归一化、整句 / 按词都在 engine-core。`find::find_noted` 另交回 §2.4 的两种提示页。

- **每页用哪份文字**：
  1. 有引擎写的可搜索层 → 用存下的识别原文，来源 `ocr`；框依次从文字层选区、PDFium、现做的 Vision 里核实。
  2. 文字层够代表整页（和 `read` 同一门槛）→ 用文字层（开了 `pdfium` 时补过连字），来源 `text`。
  3. 开了 `pdfium` 且 PDFium 取得到整页没碎的文字（PDFKit 读不出的早期 OCR 层、切碎的页）→ 用它和它的字形框，来源 `text`。
  4. 其余：页面不是近乎全白且开着 `ocr` → 现做 Vision，来源 `ocr`；没识别出字再找文字层里那几个字。所选页大多有完整文字层时，只识别完全没字的页和碎行的页。
- **补连字**（开了 `pdfium`）：PDFKit 原文照旧，按 PDFium 同一页的词表把取坏的词换回来，记下替换前后的位置，选区和框仍按 PDFKit 原文取。每份文件看第一张有连字的页定要不要补。`read` 也用。
- **框**：按原文的 UTF-16 区间取 PDFKit 选区、核对选区文字，再按行给框，跨行的各行一个框。命中有中文、框明显偏高时，开了 `pdfium` 就按 PDFium 量的整行上下沿收紧。Vision 给词或字的框，给不出时用行框。核实不了的命中保留页码、框为空。
- **缓存**：按文件内容记住每页文字、PDFium 字框、是否扫描页、Vision 结果，只在进程里，满了丢最久没用的文件。
- **Markdown**：每处一行（页码、页标签、本机识别标记、前后文），中文之间的换行去掉；按词时先说是哪几页同时出现这些词。

---

## 7. 验收

### 7.1 样本

`samples` feature 用 CoreText + CGPDFContext 现场生成 PDF，源文字随生成器提供，能自动比对缺字和顺序。`cargo run --features samples --example pdf_samples` 写到 `samples/out/`（不进 Git）。

| 样本 | 验什么 |
| --- | --- |
| `text_en` / `text_zh` | 取字、缺字 |
| `two_column_en` / `two_column_zh` | 文字层的阅读顺序 |
| `mixed`（10 页：文字、英文扫描、空白、中文扫描、无字的图、公式和表格画成图……） | 页类型、断网 OCR、Mathpix 只传第 8 页 |
| `scanned_two_column` | OCR 的阅读顺序 |
| `labels` | 页标签、引用定位 |
| `outline`、`links` | 目录层级、重排后链接目标 |
| `form`、`annotated` | 控件值、标注外观和读回 |
| `locked` / `damaged` / `not_pdf` | 明确的错误 |
| `fragmented` | 碎行的判断和换 PDFium 的字 |
| 300 页（`mixed` 拆页重复） | 连续交付与中途取消 |
| `samples::raw_pdf` 手写的边界页 | 旋转、CropBox、只有页码或一句标题的页、扫描页上盖一行字 |

### 7.2 自动测和真实文件

- **自动测**（`./scripts/check.sh pdf`）：`mixed` 逐页类型固定；OCR 字错率英文 ≤ 2%、中文 ≤ 5%；Mathpix 用 `FakeTransport` 验报价零请求、只传选中的页、映射回原页码、各种收尾都 `DELETE`；工具清单的例子逐个跑。
- **真实文件**只放 `local/pdf/`（不进 Git）做本机批量核对，位置和检查程序见 `CLAUDE.md`。`samples::scan` 把任意一页画成只有图的仿扫描 PDF，`make_scan` 例子用它把真实论文的一页做成仿扫描件、原文字层当标准答案算字错率。
- 发版前用 `pdf_probe` 在样本和真实论文上过一遍、人看输出（用法见 `README.md`）。花钱的真跑只用样本。
