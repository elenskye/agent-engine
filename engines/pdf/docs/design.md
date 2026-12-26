# engine-pdf 设计稿

> 为什么这么做见 `decisions.md`，调用方怎么接见 `toolkit.md`，工具的参数、结果和例子以 `tools/*.json` 为准。

## 1. 库怎么用

### 1.1 总览

全部同步，不开线程。`Document` 不跨线程（`!Send`），在哪个线程打开就在哪个线程用完。`unsafe` 和 PDFKit、PDFium、lopdf 的细节都在 `src/sys/`，Vision 的系统调用在 engine-image。

### 1.2 错误

`BadPageSpec` 只给固定提示，不回显输入（防止粘进来的路径、密钥进提示）。前 1024 字节里有 `%PDF-` 就当 PDF（和 Acrobat、PDFKit 一样容忍前面的杂字节）。截断一半的报 `Damaged`；只坏了尾部目录的 PDFKit 自己修好照常读。只设了权限密码的照常读。

### 1.3 逐页读取

- 一页的内容分几类见 `read::Content`。`NoText` 是有画面没取到能代表它的字，文字层那几个字放 `partial` 不丢；一页 `Failed`，其他页照常。
- 按传入顺序处理，重复页照常；越界页交 `Failed` 后接着读。`read_each` 一页交一页、不攒在内存里。
- **默认每页附一张 1568px JPEG**（空白、失败的页除外，有文字层的也附）；不给模型看的场景把 `render` 设成 `None`。

### 1.4 页码

- 物理页码 = PDF.js 的 `pageIndex + 1`；没有 `/PageLabels` 时页标签是 `None`（和 PDF.js 一样）。Mathpix 的结果也映射回物理页码。
- `pages::parse` 排序去重，右端超出截到最后一页。`Document::split` 按传入顺序、允许重复，任一页越界整个报错（要的是一份完整的 PDF）。

### 1.5 取消

每页开始前检查；密排页识别时每块之间也查（`Document::ocr_cancellable`；`ocr` 不能取消）。PDFKit 正在处理的单页、Vision 正在认的那一块会做完。

---

## 2. 本机实现

### 2.1 PDFKit

- 画页画 CropBox（阅读器显示的范围；知网等文件和 MediaBox 不同），带旋转，白底。
- 写入不用 PDFKit 整份重写（§4.3）。

### 2.2 Vision：本机 OCR

- 准确模式、语言纠正；断网照常。置信度只有 0.3、0.5、1 三档。
- **补漏**（engine-image 的 `vision::read`）：整页识别后查找未被识别行覆盖的疑似文字区域，重叠切块识别并合并；长条图直接切块。细则见图片引擎 `docs/design.md` §8。
- **阅读顺序**（engine-image 的 `vision::order`）：Vision 不保证栏序。引擎递归切块：先找竖直栏缝（两边各有几行正文；跨过栏缝的只能是通栏标题或页脚），按「通栏标题、左、右、页脚」分开再递归；没有就在比一行字高还宽的横向空白处上下分开；都没有就从上到下、同一行从左到右。页面倒着、横着、歪着、镜像时识别前先转正、翻正（写文字层时只排先后）；细则见图片引擎 `docs/design.md` §8。
- **表格**（`pdf_ocr` 的 `tables`，engine-image 的 `vision::tables`）：同一张页图再认行列，做法见图片引擎 `docs/design.md` §8。一页一页认，跨页的表不合并：这页第一张从页头起、上一页最后一张到页尾、列数和左右边一样，就标 `continues`（表头要不要接、有没有断行，由模型看）。没开 engine-image 的 `documents` 时照旧给字，标 `tables_unavailable`。
- 系统第一次加载识别模型要 16–33 秒，之后每页约 0.1–0.6 秒。

### 2.3 一页怎么分类

文字层够数、不乱码、不碎就是 `Text`（碎行且开了 `pdfium` 时先换成 PDFium 的整行）；否则几乎全白的页是 `Blank`；其余没开 OCR 交 `NoText`，开了交 Vision。门槛是 `ReadOptions` 的字段，默认值在生成的边界页上校准过，`read` 和 `find` 共用。换 PDFium 的条件是它那页没碎、字数不少于 PDFKit 的九成（为什么见 `decisions.md`「碎行的页换 PDFium 的字」）。

### 2.4 给模型的两种提示

只在工具结果里加一句、data 里标一下，不改分类、不自动识别、不自动花钱（门槛见 `decisions.md`「给模型的提示只提示、不自动做」）。

- **文字层可能不是正文**：文字层很少的页，文字层行框外像字的深色小块占整页超过门槛，提示用 `pdf_ocr` 或 `pdf_mathpix`。
- **本机识别可能不准**：最低一档置信度的行占比超过门槛，提示用 `pdf_mathpix`。

### 2.5 长文档与耗时

- 每页一个 autorelease pool。调用方想同时处理几份文件自己开几个阻塞任务；OCR 整台机器排队，同时跑两份不会更快。
- M3 Pro、Release：取字加分类每页约 2–10 ms，画 1568px JPEG 约 40 ms/页。

---

## 3. Mathpix

### 3.1 报价在本机，要不要问照花钱的规矩

`mathpix::quote` 只数页、算钱，绝不联网；`run` 用同一份报价（上传哪几页、记账单价都取自它）。

### 3.2 密钥、记账

- 可序列化的续跑任务不含密钥。
- 上传后失败的照实记，模拟服务不记。没上传成是 $0；上传成了但没拿到服务报的页数，按送去的页数记、标 `estimated`（宁多勿少）。

### 3.3 拆页、上传、下载

- 选全份传原件字节，否则在内存里拆页。上传文件名固定，固定带分页标记和 `improve_mathpix: false`；选页、分页标记、数据留存由引擎控制，别的选项可透传。
- Mathpix 的错误常是 HTTP 200 带 `error_info`，每次都看 body。`.mmd.zip` 返回 202 时按 `Retry-After` 重试。
- 不管成败，拿到过 `pdf_id` 就 `DELETE`，结果写进 `usage.remote_deleted`。
- **转格式**：`mathpix::convert` 走 `/v3/converter`，不报价、不问、不记账；某种格式报转不出来时只重交那几种一次，还不行就交回第一次的结果。

### 3.4 原页码映射

`mmd` 按 `\pagebreak` 切，段数等于上传页数就逐段配原页码（`Exact`）；对不上（Mathpix 偶尔合并空页）时有 `lines.json` 就按它的 `page` 重排，仍是 `Exact`，没有就整份挂在第一页、标 `Approximate`。

### 3.5 分步接口（续跑）

怎么调见 `toolkit.md`「不经工具包的 Mathpix 流程」。上传 Word 的结果只有整份 MMD、标 `Approximate`。

### 3.6 取消、失败怎么收尾

| 发生在 | 引擎做什么 | 收费 |
| --- | --- | --- |
| 上传前取消 | 不发请求，`Cancelled` | 无 |
| 上传没成（断网、密钥错、余额、太大、限流、5xx） | 不重试 | $0 |
| 上传成了，之后取消、超时、转换或下载失败 | 尽量 `DELETE`，交回错误 + `Usage` | 按送去的页数，`estimated` |
| 成功 | 下载 → `DELETE` | 按服务报的页数 |
| `DELETE` 没成 | 不算失败，`remote_deleted = Some(false)` | — |

服务原文只放 `Failure` 的 `detail`（截短、去掉密钥），给日志用。

### 3.7 HTTP 与测试替身

走 `Transport` trait（`Options::transport` 可注入）；构建关掉 `log` 的 TRACE（`decisions.md`「Mathpix」）。`Options::base` 除了官方地址只接受测试用的 `http://127.0.0.1`。`fake` feature 有 `FakeTransport`。

---

## 4. 页面与结构、编辑

目标是 macOS「预览」的水准。

### 4.1 读

- 目录的目标是物理页码和 PDF 坐标的高度；指向别的文件、跑脚本的动作不读（PDF 是数据）。
- 标注读回能重建；跳过表单控件和弹窗，弹窗随所属标注删除。
- 表单按全限定名称返回逻辑字段，一个字段可带多个控件。

### 4.2 改动单

`edit::apply` 交回新字节，原文件不动；空改动返回原字节。`Plan` 的 JSON 例子在 `tests/fixtures/plan/`；`Save`（烧平、设或去密码）只由 Rust 调用方给。

- **页面管理都是 `pages`**：每项是（来源、页、旋转），来源 0 是主文件。合并、插入、删除、重排、旋转（叠在原旋转上）、抽页、重复都是换这张表。
- **标注挂在（来源、页）上**：页挪到哪，标注跟到哪。
- **链接和目录**：按输出页序重映射；目标页重复时指向第一份，目标页不在输出里的链接删掉，原本就找不到目标的保留，目录标题保留为分组。明确传入的目录整棵替换；新目录和新链接的内部目标用**输出**物理页码。
- **坐标**：PDF 坐标，pt、左下原点、含 CropBox 偏移，和 OCR 的框、PDF.js 的 `convertToPdfPoint` 相同。从左上量的用 `Rect::from_top` 换。
- **表单**：页序和旋转不变时表单原样留着，调整页面时要 `Save.flatten` 先烧平；XFA 报 `UnsupportedForm`。
- **密码**：打开密码不能和权限密码相同；修改加密来源先用权限密码打开，并显式给出新密码或去密码。

### 4.3 一次写入的顺序

加密来源先导出明文、写表单值、烧平控件、对象编辑改原内容流（§5.4）→ lopdf 读入来源（读不了的交叉引用表扫描重建，缺 `/Length` 的流补回）→ 页序不变就在原对象上改，否则搬进新文件，链接、目录、页标签、结构树照 §4.2 接上（有一份来源没有结构树就都不带）→ 新标注由 PDFKit 在同样几何的空白页上画好再搬到输出页 → 目录、文件信息（改信息时写修改日期、去掉旧 XMP）、按最终页面涂黑（§5.5）、最后加密。

### 4.4 新建

- `compose::images`：NSImage 读 macOS 认的格式（含 HEIC），按 EXIF 转正，多页 TIFF 一帧一页；读不了的报第几张，不带路径。
- `compose::assemble` 内部就是 `apply`。

---

## 5. PDFium 级

### 5.1 分工

| 能力 | 谁读 | 谁写 |
| --- | --- | --- |
| 可搜索扫描件 | Vision 识别、定位到字 | lopdf 在原页上叠不可见文字（不要 `pdfium`） |
| 移动、删除文字和图片 | PDFium 列对象 | lopdf 只改对上的那几条指令 |
| 涂黑 | PDFium 列对象、取字形框、解图 | lopdf 删指令、换图、盖黑框；做不到就整页位图 |

### 5.2 接入

- PDFium 只读，文档只在要用时短暂打开。写入按 PDFium 的规则数出每个对象由哪条指令画出，和 PDFium 的清单逐个对上（种类、图片落点）才改；改完核对改动区外 PDFKit 画出的像素（容许万分之一的亚像素差）和 PDFium 取出的字都和原页一样。
- 关掉 `pdfium` 时，带对象编辑或涂黑的改动单报 `PdfiumUnavailable`；进程里 PDFium 已被别的代码绑定时也一样。

### 5.3 可搜索扫描件

- `ocr::searchable` 只处理选中页里无文字层或乱码的页；取消时不给输出，没有新增文字层时返回原字节。
- 页上另存一份 Vision 排好顺序的文字（`/EnginePDFOCRText` 流），`read` 用它交回 `SearchableText`；`Document::text` 仍交 PDFKit 原始取字。涂黑时删掉这份旧文字，整页位图后备可以写新的。

### 5.4 移动与删除文字、图片

- 页面对象页内编号从 1 起、只由文件内容决定（保存重开后对得上）。可见的文字和图片能改；路径、Form、不可见的 OCR 字只读。改主文档的原页，随页输出到每份副本。
- 移动图片包一层 `q cm … Q`；移动文字用只挪位置的 `TJ` 和字高 `Ts` 包住那一段，同一行后面的字不动。删除去掉那条指令（路径改成 `n`）；同一行后面还画字时按字宽表补回前进量，字宽拿不准（标准 14 字体没有 `/Widths`、非 `Identity-H` 的 CID 字体、竖排）报 `ObjectNotEditable`。对不上清单、页上有内联图片、或核对没过报 `ObjectEditFailed`。

### 5.5 涂黑

- `Plan.redact` 在别的编辑之后、按最终页面涂，同一原页的每个输出副本都涂。工具层单列 `pdf_redact`（每次确认），`pdf_edit` 见到涂黑就拒绝。
- **先在原内容流上涂**：删掉整个落在框里的字、图片和路径；只沾到框、没有字形落进框的字，和两端都在框外的线条（表格线、底色块）不动；能安全改像素的普通图片把框内抹黑另存。最后在最上层盖黑框。
- **整页位图后备**：字形压在框边、框碰到 Form、斜放或带透明的图片、或核对没过时，这一页画成图再抹黑，用 Vision 补回框外的搜索层（跨框的行按字切开，只留框外的字）。黑白页存灰度。
- **共享图像**：原图别处仍有引用、或几个副本遮的范围不同时报 `RedactionSharedImage`，调用方调范围或页序后重试。框里有没烧平的表单控件报 `RedactionFailed`。
- **带结构树的页**：涂过的页上的结构元素连同上层去掉 `ActualText`、`Alt`、`E`；整页位图的页再去掉结构树里指向旧内容的引用。只有 `/StructParents`、没有结构树的页（知网）照常涂。
- **交文件前核对**：PDFium 的字形框和 PDFKit 的字框中心都不在框里，页图框内全黑，旧内容流、缩略图、`PieceInfo`、OCR 文字和原图都已不在文件里。不过就报 `RedactionFailed`，不交文件。

---

## 6. Agent 工具包和 pdf_find

### 6.1 工具清单

- 接线、费用、确认见 `toolkit.md`。处理器（`src/tools/`）只做参数到 Rust 接口的转换和 Markdown 排版；例子在 `tests/tools.rs` 里逐个跑。
- `pdf_edit` 的目录：根和每个根的直属子项各最多 100 项，更深层不限（Schema 表达不出，在 `src/tools/write.rs` 查）。

### 6.2 pdf_find

逐物理页交给 engine-core 的 `Finder`。

- **每页用哪份文字**：引擎写的可搜索层（来源 `ocr`）→ 够代表整页的文字层（和 `read` 同一门槛，来源 `text`）→ 开了 `pdfium` 且 PDFium 取得到整页没碎的文字（PDFKit 读不出的早期 OCR 层、切碎的页）→ 现做 Vision（页面不是近乎全白且开着 `ocr`；哪些页做见 `decisions.md`「查找」），没识别出字再找文字层里那几个字。
- **补连字**（开了 `pdfium`）：PDFKit 原文照旧，按 PDFium 同一页的词表把取坏的词换回来，记下替换前后的位置，选区和框仍按 PDFKit 原文取。每份文件看第一张有连字的页定要不要补。`read` 也用。
- **框**：按原文的 UTF-16 区间取 PDFKit 选区、核对选区文字，再按行给框。命中有中文、框明显偏高时用 PDFium 量的整行上下沿收紧。Vision 给词或字的框，给不出时用行框。核实不了的命中保留页码、框为空。

---

## 7. 验收

### 7.1 样本

`samples` feature 用 CoreText + CGPDFContext 现场生成 PDF，源文字随生成器提供，能自动比对缺字和顺序；写到 `samples/out/`（不进 Git）。结构类样本见 `samples/README.md`，其余：

| 样本 | 验什么 |
| --- | --- |
| `text_en` / `text_zh`、`two_column_en` / `two_column_zh` | 取字、阅读顺序 |
| `mixed`（10 页：文字、扫描、空白、无字的图、画成图的公式表格……） | 页类型、断网 OCR、Mathpix 只传第 8 页 |
| `scanned_two_column` | OCR 的阅读顺序 |
| `labels` | 页标签 |
| `locked` / `damaged` / `not_pdf` | 明确的错误 |
| `fragmented` | 碎行的判断和换 PDFium 的字 |

手写的边界页在 `samples::raw_pdf`；仿扫描件用 `samples::scan`，原文字层当标准答案算字错率（`README.md` 的 `make_scan`）。

### 7.2 自动测和真实文件

- 真实文件只放 `local/pdf/`（不进 Git）做本机批量核对，位置和检查程序见 `CLAUDE.md`。
- 发版前用 `pdf_probe` 在样本和真实论文上过一遍、人看输出（用法见 `README.md`）。花钱的真跑只用样本。

### 题录与圈码

`Document::bibliography()` 和 `pdf_info` 的 `data.bibliography` 保留各来源，先看非占位的 XMP 再看 Info。日期按 source 区分出版、创建和修改。Info 作者按分号、顿号和换行拆，保留姓后的逗号。加密文件跳过题录。XMP 只读目录 Metadata，只收原文或单层 Flate（无 DecodeParms），输入和解码缓冲区各限 1 MiB，拒绝 DTD 和自定义实体。

方正叠印圈码（只有合成样本，没在真的知网 PDF 上核过）按十位、个位合并。PDFKit 选区按两字原文取，PDFium 合并字形框。查找先逆推连字，再逆推圈码，最后转 UTF-16。

## 续取

页码和列表下标都认原 PDF 的字节。 续取约定见 `../../../core/docs/design.md`。
