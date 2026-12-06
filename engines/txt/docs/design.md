# engine-txt 设计稿

> 写的是现在的样子（v0.3）。站主定的事见 `decisions/0001`、`0006`，引擎准则见 `CLAUDE.md`「一」；工具清单、调用、命令行、find、编码识别的类型是 engine-core 的（`engine-core/docs/design.md`）。工具的参数和结果见 `docs/toolkit.md`，和三家旧实现的对照见 `docs/compare-*.md`，能做到什么、还缺什么见 `docs/txt-capabilities.md`。

## 0. 三家原来的读法（接入时对照）

| | txt | Markdown | EPUB | 其他 |
| --- | --- | --- | --- | --- |
| **Pith** `research/content.rs` | `decode`：BOM → 声明的编码 → UTF-8 → 退到 GB18030；整份交回，太长截断 | 当 txt | **concept-engine `epub.rs` + `markup.rs`**：容器 → OPF → 目录（nav / ncx）→ 页码表（四种来源）→ 每份正文的块（文字、id、段内分页点、注释引用） | HTML 用 scraper 自己走树（属 engine-web） |
| **Pomelo** `youzi/files.rs` | `decode`：UTF-8，或带 BOM 的 UTF-16；GBK、Big5 拒收（「另存为 UTF-8」） | `split_text`：代码块外的 `#` 标题开新节，每节每 6000 字切一段；标签、柚子链接在 `modules/tags.rs`、`links.rs` | 不收 | RTF 不收；.doc 用 `textutil` |
| **Peck** `files.rs`、`harness/tools/fs.rs` | 只认 UTF-8，读文件工具用 `from_utf8_lossy`（GBK 成乱码） | 当 txt | 不收 | — |

搬什么、怎么核对：

- **EPUB**：整套从 Pith concept-engine 的 `epub` + `markup` 搬（§3.3）。夹具和真书逐块一致（`docs/compare-epub.md`）。
- **编码**：照 Pith `decode` 的顺序，补上没声明编码时的猜测。UTF-8、带 BOM 的、GBK 和两家结果一致；Big5、日文、没有 BOM 的 UTF-16 从乱码变对（`docs/compare-decode.md`）。
- **Markdown**：节的边界和 Pomelo `split_text` 一样，Pomelo 判错的四种写法除外；标签、柚子链接和 Pomelo 一样（`docs/compare-markdown.md`）。
- **Peck** 不搬，接入时把文字文件的读取换成 engine-txt：UTF-8 的结果一致，GBK 从乱码变对。
- **字幕、RTF**：三家都没有，新写。
- 哪些留在 App 见 `docs/toolkit.md`「三家各自怎么接」。

## 1. 工具清单

五个工具 `txt_info`、`txt_outline`、`txt_read`、`txt_find`、`txt_edit`（1.2.0），清单在 `tools/*.json`（照 engine-core §1，一个工具一份），参数、结果、出错和接线见 `docs/toolkit.md`。全是本机、不联网、`cost: local`、`confirm: never`；前四个只看（`writes: none`），`txt_edit` 是改（`writes: new_bytes`，§8）。

- **说明**分两层（engine-core §1.1，1.2.0）：`description` 一两句（能做什么、什么时候用、和哪个工具分工），其余的（各格式的位置写法、做不到什么、找不到怎么办）在 `details`；参数也一样。短版里看不到的规矩靠出错时的 `hint` 带回正路。
- **说明**里写清：PDF、Word、Excel、PPT、网页要用别的引擎的工具（`pdf_read`、`word_read`、`web_extract`……）；EPUB 只读没加密的。
- 出错除 engine-core 的通用种类外有 `not_text`、`unknown_encoding`、`other_engine`、`drm`、`damaged`、`bad_range`；`txt_edit` 另有 `read_only_format`、`read_only_encoding`、`verify_failed`（`Error::kind`、`hint`、`retry` 直接映射成 engine-core 的 `ToolError`）。

## 2. Rust 接口

全部同步，`Document` 读完就是普通数据（`Send + Sync`）。代码在 `src/types.rs`、`src/loc.rs`、`src/read.rs`、`src/error.rs`。

```rust
let doc = engine_txt::open(path, &Options::default())?;   // 或 from_bytes(bytes, Some("名字.txt"), &opts)
doc.format;      // Format::{Text, Markdown, Subtitles, Rtf, Epub}
doc.meta;        // 下面的 Meta
doc.outline;     // Vec<OutlineItem { title, level, loc, children }>：Markdown 的标题、EPUB 的目录、txt 认出来的章回（§3.1）
doc.units;       // Vec<Unit>：按原文顺序
doc.chars();     // 字数（不算空白）

pub struct Options { pub encoding: Option<String>, pub max_bytes: u64 /* 默认 200 MB */, pub cancel: Cancel }

pub struct Meta {
    pub title, creators, language, publisher, date, identifier,   // 书名、作者……；Markdown 从 front matter 或第一个一级标题来
    pub encoding: Option<Encoding>,       // engine-core 的 { name, by: DetectedBy, bom, replaced }；EPUB、RTF 是 None
    pub newline: Option<Newline>,         // Lf | Crlf | Cr | Mixed；读出来的文字一律是 \n
    pub front_matter: Option<FrontMatter>,// Markdown 开头那一块：raw、顶层的 fields、起止行
    pub page_source: Option<PageSource>,  // EPUB 页码从哪来：Nav | Ncx | PageMap | Anchors；label() 给人看
    pub bytes: u64, pub lines: u32,
    pub tags: Vec<String>,                // Markdown 的 #标签（§3.7）
    pub outline_guessed: bool,            // txt 的目录是按章回标题认出来的（§3.1）
    pub warnings: Vec<String>,            // EPUB 读的时候跳过、没对上的，一条一句中文
}

pub struct Unit {
    pub loc: Loc,
    pub kind: UnitKind,          // Paragraph | Heading { level } | Code | Table | ListItem | Quote | Cue | Callout { callout }
    pub text: String,            // 原样的文字（只统一换行）
    pub source: Source,          // 都是 Text
    pub breaks: Vec<PageBreak>,  // EPUB 段内分页点 { at: 字节位置, page }
    pub ids: Vec<Anchor>,        // EPUB 的 id、Markdown 标题的 {#id}、srt 序号、vtt 的 cue id { id, at }
    pub noterefs: Vec<NoteRef>,  // EPUB 注释引用 { at, marker, target: "文件#id" }（不进正文）
    pub links: Vec<Link>,        // Markdown 的 { at, kind: Wiki | Embed | Link | Image, target, text }（§3.7）
    pub html: Option<HtmlHints>, // EPUB 才有，照 Pith 的 Block：{ tag, ancestors, semantics, emphatic }
    pub key: String,             // 段落的稳定编号（v0.3.3）：engine-core `stable_id` 按这个单元的 text 算，8 个字母数字，重复的加 -2、-3
}
unit.locate(byte_range) -> Loc;  // find 命中后收窄位置：行号按前面的换行数推，EPUB 页码取前面最近的分页点

pub enum Loc {                   // 序列化带 "kind"；label() 是给模型和人看的写法（§4）
    Lines { first: u32, last: u32 },                                        // txt、RTF
    Section { path: Vec<String>, paragraph: u32, first: u32, last: u32 },   // Markdown；标题本身 paragraph = 0
    Epub { spine: u32, file: String, chapter: String, paragraph: u32, page: Option<String> },
    Cue { index: u32, start_ms: u64, end_ms: u64 },
}
```

- `Cancel`、`Cancelled`、`Source`、`Encoding`、`DetectedBy`、`Newline` 是 engine-core 的，从本引擎根上再导出。公开的枚举都标 `#[non_exhaustive]`，以后加格式、加种类不算破坏接口。
- **读和 find 共用单元**：`txt_read` 按范围挑单元拼出文字；`txt_find` 把单元一个个交给 engine-core 的 `Finder`，命中后用 `Unit::locate` 收窄位置。
- **读一段**（`src/read.rs`、`src/read_epub.rs`；1.2.0 起 `Span`、`Excerpt`、`select_span`、`read_span` 只在包里用，对外是 `txt_read`；集成测试经 `samples` feature 下的 `engine_txt::testing`）：

  ```rust
  let span = Span::lines("10-200")?;            // 或 section("第一章 › 一、背景" / "2.1")、cues("1-50")、time("00:10:00-00:20:00")、pages("110-115")
  let span = Span::lines("1-1")?.at_column(2001); // 从一行的第 2001 个字起（Span::Column）
  let span = Span::resume("4:5", Some(范围))?.at_column(814); // EPUB 接着读（Span::Resume，decisions/0008）
  doc.select_span(&span)?;                      // -> Range<usize>：范围里的单元下标（txt_find 的范围也用它）
  let e = doc.read_span(Some(&span), READ_CHARS)?; // -> Excerpt { text, units, chars, next }
  ```

  - `text`：每个单元前一行位置标记（「〔第 12–14 行〕」「〔第 1 行，第 2001 字起〕」「#12 00:12:03,400 → 00:12:06,100」；EPUB 见 §3.3 第 8 条），单元之间空一行；Markdown 从一节中间读起时，开头先写「〔第一章 › 一、背景〕」。按行读时两头的单元只取范围里的行。
  - 超过 `max_chars`（默认 `READ_CHARS` = 20000，上限 `READ_CHARS_MAX` = 100000）就截在单元边上；一个单元就超了的截在行边上（EPUB 截在句子边上）。`next` 序列化成 `txt_read` 的参数（`{"lines": "201-500"}`、`{"lines": "1-1", "column": 2001}`、`{"cues": "51-80"}`、`{"pages": "102", "from": "4:5", "column": 814}`），接着读不重复、不漏（`tests/read.rs` 对每份样本顺着 `next` 读到底核对）。
  - 范围不对报 `BadRange`，说明写清一共多少（「第 9 行，一共 6 行」「没有标题「三」」「字幕没有行号，用 cues 或 time」「只有 EPUB 有纸书页码」）。
  - 标题路径可以只写后几级（「一、背景」），先找完全一样的，再找结尾一样的；目录序号「2.1」是第 2 个一级标题下的第 1 个子标题。
- **长文件**：单元一次全读进来；读取、切单元时逐单元查 `Cancel`。文件上限默认 200 MB，超了报 `too_large`。
- **错误**：`Error::{NotText, UnknownEncoding, BadEncodingName, OtherEngine(OtherFormat), Drm, Damaged, BadRange, TooLarge, Unsupported, Cancelled, BadQuery, ReadOnlyFormat, ReadOnlyEncoding, VerifyFailed, Io}`，`Display` 一句中文、不带路径；`kind()`、`hint()`、`retry()` 就是工具清单出错表的三列。`OtherFormat::{Html, Pdf, Word, Sheet, Slides, Image}` 带 `tool()`（读用的：`web_extract`、`pdf_read`……）、`edit_tool()`（改用的，§8.1）。
- **find**（`src/find.rs`，包里用，对外是 `txt_find`）：`find(&doc, &query, span, &cancel) -> Found<Loc>`，`Query`、`Found`、`Hit`、`Match` 是 engine-core 的；`query.regex` 时用 `Finder::regex`（§4），正则写错报 `BadQuery`（`bad_args`）；范围用 `select_span` 挑单元，按行的两头只看范围里的行。
- **工具包**（`src/tools.rs`）：`engine_txt::tools::{toolkit, manifest, call}`，命令行是仓库根的 `engine`（`cli/`）。

## 3. 各格式的细节

### 3.1 txt：编码和分段

**编码**的代码在 engine-core（feature `encoding`，它的设计稿 §8），txt、Markdown、字幕和 engine-excel 的 CSV 共用；本仓库 `src/encoding.rs` 只把它的错误换成本引擎的。顺序：指定（`given`）→ BOM（`bom`）→ 没有 BOM 的 UTF-16（`pattern`）→ 二进制（前 16 KB 里 NUL 超过 1%，`not_text`）→ 合法 UTF-8（`valid`；只有 7 位字节的再看 ISO-2022-JP、HZ）→ XML 声明（`declared`）→ chardetng 猜（`guess`，喂前 1 MB）。`guessed()` = `pattern` 或 `guess`。几处来由：

- **没有 BOM 的 UTF-16**：前 16 KB 按两种字节序各读一遍，九成以上是常见码位，且「锚点」（高字节为 0 的换行、空格、英文，和，。、：？！；）占 2% 以上，只有一种字节序过关才用。只看 0 字节不行：纯中文的 UTF-16 几乎没有 0 字节。只看「像不像汉字」也不行：GBK、Big5 的字节按 UTF-16 读大多也落在汉字区。它要排在二进制判定和 UTF-8 之前：英文多的 UTF-16 满是 0 字节，又是合法的 UTF-8。
- **HZ**（RFC 1843）：每个 GB 段都用 `~}` 关上、字节在 0x21–0x7E、GB2312 解得出才认；encoding_rs 不支持，engine-core 自己解。
- 指定的编码不对时照样交回，`replaced` 记着换成 U+FFFD 的字数，模型看得到；自己猜的替换符超过 1% 或含 NUL 报 `unknown_encoding`。不认识的编码名（含 encoding_rs 不支持的 ISO-2022-KR）报 `BadEncodingName`。
- 统一换行（`\r\n`、`\r` → `\n`），去掉开头的 BOM，其余一个字不改。

**段**（`src/text.rs`，用两版真实《红楼梦》定，来由见 `decisions/0005`）：

- 空行（只有空白，含全角空格）分块。
- 块里有两行以上段首缩进的（行首全角空格，或两个以上半角空格后接非 ASCII 的字），在每个缩进的行前分段，没缩进的行算上一段的折行。
- 中文硬折行的块（以汉字为主、折行宽度至少 20 字）里，哪怕只有一行缩进也分段；上一行比折行宽度短四分之一以上时，下一行另起一段（章回标题、「（本章完）」、单独一行的诗句）。折行宽度取块里十字以上的行最常见的长度。代码和英文的缩进、英文参差的右边不算。
- 一段超过 2000 字时切开：先按整行装，单独一行超过 2000 字的在 2000 字以内找最后一个句末切，找不到才硬切。切出来的每块都是原文里连续的一段，行号照原文。

**章回目录**（`src/chapters.rs`，v0.3.2，用两版《红楼梦》的五种编码和四本 Gutenberg 的英文书定）：

- **像标题的一行**：
  - 「第X回」「第X章」，也认节、卷、部、篇、集、册、折、幕，后面可以跟回目。X 是汉字数（含「两」「〇」「廿」，逐位写的「一一九」「一二零」）、阿拉伯数字、全角数字；
  - 「卷一」「卷之三」；
  - 「Chapter 12」「CHAPTER IV.」「Chapter One」「Book the First--Recalled to Life」「Part II」，英文的第一个字母要大写；
  - 楔子、引子、序、前言、尾声、后记、番外、Prologue、Epilogue（没有编号）；
  - 外面套的括号去掉（网上版写成 `[(第1章  回目)]`），跨段只剩一半的括号也去掉（「Chapter I.]」）。
  - 不算：中文 40 字、英文 80 字以上；回目里有句中标点（，。！？；、）——两版都有行首就是「第四回中既将……」的正文。半角的「?」「!」不算标点，是转码时丢的字。
- **单独一行**：单独成段的整段看；几行的段里，像标题的行要下一行是分隔线（「------」），或者（中文）是这一段的最后一行、第一行且下一行有段首缩进、回目有两句以上且在段首或上一行以句号收尾（Gutenberg 版有三回的标题和下一段连在一起，后面还粘着「話」「卻」，这一两个字不进标题）。
- **两行一段的标题**：第一行像标题、合起来又很短的整段是标题（「CHAPTER I.」下一行是章名，标题太长折成两行，「第五回」「------」下一行是回目）。
- **前后对一遍**：
  - 书前目录：三行以上都像标题的一整块是目录块；同一种标题紧挨着（中间只有分隔线、目录块），前一个是目录项；一串紧挨着的里、后文还有一模一样的标题的，也是目录项。卷名后面紧跟第一章、目录后面紧跟第一章，都留着。
  - 同一种、同一个编号紧挨着又出现的（中间不到 50 字），只留一个。
  - 编号要和同一种的前一个或后一个差 1 到 5，都接不上的不算；只出现一次的卷、部留着。
  - 整份认出 3 个以上带编号的才算有目录，不然单元一点不变。
- **交出来的**：标题单独成一个单元（`Heading`，卷 > 回、章 > 节，出现了的几层从 1 起排；楔子、尾声和前一个同级），单元的位置改成 `Section`（和 Markdown 一样：标题路径、本节第几段、行号），`meta.outline_guessed` 为真。`section` 能写目录序号、标题，也能写「第3回」「chapter 3」（和标题的章回号比，汉字数、罗马数字都对得上）。
- 速度：20 MB 的 GBK 小说（23 万行）release 下 0.5 秒，内存约 126 MB。

### 3.2 Markdown：按块切单元（`src/markdown.rs`）

- `pulldown-cmark`（表格、删除线、任务列表、脚注、标题属性、公式），用带原文偏移的迭代器，只看最外层的块。front matter 本引擎自己认：只认文件开头 `---` / `+++` 起、第二行不是空行、有一行关上的那一块，涂成空行再交给 pulldown-cmark（它会把文档中间两条 `---` 之间的正文也当成 front matter，`decisions/0009`）。
- 单元：标题、段落、代码块、表格、引用、提示框、HTML 块（算段落）、脚注（算段落）各一个；列表拆成每个最外层的项（嵌套的子项跟着父项）。分隔线不算。单元的文字是**原文里那一段**，起止行照原文。
- 标题路径：每个单元记着它上面各级标题（跳级的挂在最近的上一级下面）；`paragraph` 是本节里的第几段（从 1 起，代码、表格、列表项、引用都算一段），标题本身是 0。标题的 `{#id}`（VitePress、Hugo、pandoc 的写法）不进标题，放进 `ids`。目录是所有标题建成的树。
- front matter 放 `meta.front_matter`：`raw`、`fields`（顶层单行的 `键: 值` / `键 = 值`，去掉引号；嵌套的、列表不列）、起止行。`title`、`author`、`date`、`lang` 填进 `meta`；没有 front matter 时书名取第一个一级标题。
- **find 比的字**（`markdown::Plain`）：pulldown-cmark 再解一遍单元，只留文字、行内代码、公式和 HTML，块和格子之间留换行，每一小段记着原文的字节区间；再照原文的位置去掉见字如面的记号（§3.7）。所以 `有**粗体**和` 这种整句也能找到；交回的前后文也是这样的字，位置照原文换算。标题的字也这样取。

### 3.3 EPUB：从容器到块（`src/epub.rs`，`decisions/0006`、`0007`）

整套从 Pith concept-engine 搬（`markup.rs` 504 行、`epub.rs` 857 行）：`markup`（容错 XML：认 HTML 实体、自闭合、没关上的标签，从不失败）原样搬；`epub` 搬过来，结果换成本引擎的单元。哪块是正文、旁注、注释、导读，段落号怎么编（Pith `text.rs`）留在 Pith。

1. 压缩包（`zip`，只读、deflate）→ `META-INF/container.xml` → OPF。一个文件最多解 `ENTRY_MAX`（64 MB），总量不超过 `Options::max_bytes`，超了报 `too_large`（防压缩炸弹）；每份正文前查取消。
2. OPF：元数据（书名、作者、语言、出版者、日期，标识取 `unique-identifier` 指的那个）、清单、书脊（`linear="no"` 的不读，照 Pith）。
3. 目录：EPUB 3 的 nav，没有就 EPUB 2 的 ncx → `outline`（层级照目录，`loc` 是目录项指到的那一块）。
4. 页码表，按这个顺序取：EPUB 3 `page-list` → ncx 的 `pageList` → EPUB 2 `page-map.xml` → 正文里的分页锚点（`id="page_12"` 这类）；`meta.page_source` 记从哪来。拆分过的文件名（calibre 的 `*_split_NNN`）照 Pith 的办法对上；对不上的进 `meta.warnings`。
5. 每份正文 → 块 → 单元：文字（空白合并，照 Pith 的 `Builder`；`pre` 里的换行和缩进照留）、`ids`、段内分页点（`breaks`）、注释引用（`noterefs`：上标的「［1］」不进正文，记下位置、标记和指向），位置按字节。单元种类：`h1`–`h6` 是标题，`li` 列表项，`blockquote` 引用，`pre` 代码，表格的格子按 Pith 的读法，别的是段落。正文不是 UTF-8 时照 XML 声明或 `<meta charset>` 解。
6. 位置 `Loc::Epub { spine, file, chapter, paragraph, page }`：`spine` 是书脊第几项（从 1 起，`linear="no"` 的不算）；`chapter` 是这一块之前最近的目录项，带上级的路径（「第一部 › 一」；目录之前是空的，`label()` 换成文件名）；`paragraph` 是这一章里第几块（标题、没有字的块是 0）；`page` 是这一块开头所在的纸书页码，命中后按段内分页点精确到命中处。块和单元一一对应，没有字的块（只剩分页点的 `#page`、只带 id 的）也留着。目录项指到没有字的锚点块时，取同一份正文里后面第一块有字的。
7. 版权保护和坏文件：
   - `META-INF/encryption.xml` 里加密了正文、目录、OPF → `drm`（地址照百分号编码解开、不分大小写对文件名）；正文本身像密文（去掉 BOM 和空白后不是 `<` 起头，开头 1 KB 有 NUL 或不是 UTF-8）也 `drm`，认 Kobo 这类不写 `encryption.xml` 的。
   - 只混淆了字体（IDPF、Adobe 两种）不算，照常读；加密了别的（图片）照读，进 `warnings`。
   - 不是压缩包、没有 container、OPF 读不到、书脊是空的 → `damaged`。
   - Apple Books 把导入的书存成文件夹（名字照旧以 `.epub` 结尾）：有 `META-INF/container.xml` 的文件夹按 EPUB 读，不跟随符号链接；`meta.bytes` 是读了多少字节。
   - 和 Pith 故意不一样的地方都在 `decisions/0007`、`docs/compare-epub.md`。
8. 读和找（`src/read_epub.rs`，`decisions/0008`）：
   - `section` 按目录读：目录序号或标题路径，最后一级可以只写开头；一节到下一个同级或上级目录项为止，含小节。
   - `pages`（纸书页码，如 `"110-115"`、`"iv-x"`）按分页点的顺序挑，两头的单元在段内分页点截开；最后一页后面没有分页点时读到那一份正文的末尾；没有页码表报 `bad_range`（「这本书没有纸书页码，用 section」）。
   - `txt_read` 的样子：章变了先写「〔第一部 › 一〕」，标题写成 `#`，每段前「〔第 14 段，第 110 页〕」（从段中间起加「第 N 字起」），段中间换页处插「〔第 111 页〕」。
   - 接着读：`next` 是原来的范围加 `from`（书脊项:块），从块中间停下时加 `column`。
   - `txt_find` 认 `section`、`pages`、`from`，命中页精确到命中处。`txt_info` 给书名、作者、出版者、目录项数、页码来源和第几页到第几页；`txt_outline` 给目录和起始页码。

### 3.4 字幕（`src/subtitles.rs`）

- 开头是 `WEBVTT` 的按 vtt，别的按 srt。编码同 3.1。
- 按行找含 `-->` 的时间行，每个开一条（真实的《Tears of Steel》中文 srt 在序号、时间、文字之间都空一行，按空行分块会拆错）。vtt：文字是时间行下面连着的非空行，紧挨着时间行上面的一行是 cue id；`NOTE`、`STYLE`、`REGION` 块里没有时间行，自然跳过；表头 `WEBVTT - 标题` 的标题填 `meta.title`。srt：文字是到下一条为止的所有非空行，下一条时间行上面最近的非空行是纯数字的算它的序号（放 `ids`）。
- 时间：`HH:MM:SS,mmm`、`HH:MM:SS.mmm`、`MM:SS.mmm`，小时不限位数，毫秒不足三位按小数补；cue 设置不管。
- 去掉 `<i>`、`<b>`、`<font …>`、`<c.xxx>`、`<00:00:03.500>`、`{\an8}` 这类标记，保留文字和换行；`<v 说话人>` 写成「说话人：」；`<rt>` 注音去掉；实体换回字。
- 单元一条一个，`Loc::Cue { index, start_ms, end_ms }`，`index` 是文件里的第几条（从 1 起，不用 srt 自己写的序号）；去掉标记后没字的那条不出单元，序号照算。一条时间行都没有的 srt 报 `damaged`。

### 3.5 RTF（Mac 专属，`src/rtf.rs`）

- 字节从标准输入交给 `/usr/bin/textutil -stdin -format rtf -convert txt -encoding UTF-16 -stdout`，不写临时文件；一次性子进程，等的时候查取消，取消就杀掉。为什么不用 AppKit 见 `decisions/0004`。
- 写 UTF-16 而不是 UTF-8：UTF-8 装不下 RTF 里没配对的代理（`\u-10187`），textutil 会直接失败；没配对的换成替换符。textutil 把每个 RTF 段落写成一行，所以**一行一段**，`Loc::Lines` 的行号指转出来的文字；`meta.encoding` 是 `None`。
- textutil 读坏文件时退出码也是 0：没有输出、stderr 有话就报 `damaged`。非 macOS 报 `unsupported`。
- 只交文字，不留粗体、颜色；文本框（`\shp`）里的字 textutil 不转。

### 3.6 本机 HTML 文件

引擎不解析：`.html`、`.htm`、`.xhtml`（不在 EPUB 里的）交 `other_engine`，`hint` 写「用 web_extract」。没选「开 feature 依赖 engine-web」：两个引擎的版本会绑在一起，还会带上 HTTP 那一套。EPUB 里的 XHTML 照 3.3 自己读（要 id 和分页锚点，通用取正文给不了）。

### 3.7 Pomelo 的 Markdown 写法（`src/pomelo.rs`，`decisions/0009`）

站主的笔记以 Pomelo「见字如面」的写法为准：CommonMark 加 Bear 的几样。规则照抄 Pomelo（`src-tauri/src/modules/tags.rs`、`modules/links.rs`、`src/modules/articles/bear.ts`，只读参考）；哪里是代码照 pulldown-cmark。所有 Markdown 都这样读。

| 写法 | 例子 | engine-txt 怎么读 |
| --- | --- | --- |
| 标签 | `#读书`、`#读书/小说` | `meta.tags`：`#` 在开头或空白后、到空白或 `#` 为止，尾部 `/` 去掉，非空、不超过 50 字、不以 `/` 开头、没有 `//`；代码和 front matter 里的不算；去重、按出现顺序。`# 标题`（有空格）是标题 |
| 柚子链接 | `[[摸鱼读读/夜航西飞]]`、`[[目标\|字]]` | `Unit.links`（`Wiki`）：`target` 是目标原样（转义去掉），`text` 是显示的字；find 比显示的字。模块名怎么对上东西、改名、反向链接归 Pomelo |
| 嵌入 | `![[念念不忘/2026-11-02 21:14]]` | `Unit.links`（`Embed`） |
| 链接、图片和附件 | `[书摘](夜航西飞读后/书摘.pdf)`、`![](图%202.png)` | `Unit.links`（`Link` / `Image`，地址原样）；光写的网址不算 |
| 高亮 | `==重点==`、`==🟢重点==`（🟢🔴🔵🟡🟣） | find 比的字、标题去掉 `==` 和色块 |
| 下划线、删除线 | `~下划线~`、`~~删除~~` | 去掉记号，字照留 |
| 提示框 | `> [!NOTE]`、`[!TIP]`、`[!IMPORTANT]`、`[!WARNING]`、`[!CAUTION]`，可以跟 `+` / `-` | `UnitKind::Callout`（备注、提示、重要、注意、小心）；find 比的字去掉 `[!NOTE]` |
| 公式 | `$E=mc^2$`、`$$…$$` | find 比的字是公式原文（不带 `$`） |
| 折叠记号、图标 | 行尾 `<!-- {"fold":true} -->`、`:pm-star:` | 不进标题、不进 find 比的字 |

- `Link.at` 是记号（`[[`、`![[`、`[`、`![`、`<`）在单元文字里的字节位置。`txt_read` 交原文，记号照留；`txt_info` 列标签和各种链接的个数。

## 4. 位置约定和 find

| 格式 | `Loc` | 给模型的写法 | 给人回跳 |
| --- | --- | --- | --- |
| txt、RTF | `Lines { first, last }` | 第 120 行 / 第 120–135 行 | 行号 |
| Markdown、认出章回的 txt | `Section { path, paragraph, first, last }` | 第一章 › 一、背景，第 3 段（第 40 行） | 行号 |
| EPUB | `Epub { spine, file, chapter, paragraph, page }` | 第二章，第 14 段，第 110 页 | `file` + 最近的 id |
| 字幕 | `Cue { index, start_ms, end_ms }` | #12 00:12:03,400 → 00:12:06,100 | 时间点 |

- **段落的稳定编号**（`Unit::key`，v0.3.3，engine-core 设计稿 §11）：`open`、`from_bytes` 读完给每个单元按它自己的 `text` 算（Markdown 是原文、带记号；EPUB 只有分页点的空块也有）。文件别处增、删、改、挪，这一段的编号不变；这一段的字改了，编号就变，App 按内容再找。空白（换行、段首缩进、全角空格）、全角半角、编码、换行符不影响；一份文件之内不重。工具只在 `data` 里交（`txt_read` 的 `keys`、`txt_find` 每处的 `key`），不进给模型的文字、不多占 token。核对：《红楼梦》网上版改一段、插一段、删一段、挪一回后，3211 段里只有改了、删了的两段对不上；179 份真实文件、61,666 个单元没有撞号。
- `txt_find` 照 engine-core §5：查询和单元都归一化后比，先整句、找不到再按词（几个词在同一个单元里），交回原样的前后文。
- **按正则找**（1.2.0，engine-core §5.1 的 `Query.regex`，本引擎开 core 的 feature `regex`；`decisions/0012`）：`txt_find` 加参数 `regex`（默认 `false`）。为真时 `query` 是一条 Rust `regex`，在每个单元**原样的文字**上找（`txt_read` 读出的那份），不归一化、不按词退，命中的 `how` 是 `regex`，给模型的文字开头写「找到 N 处（按正则）」。各格式找的是：纯文本、认出章回的纯文本、RTF 转出来的字是原文；**Markdown 是带记号的原文**（不走 `markdown::Plain`，`\*\*.+?\*\*` 能找粗体，命中的字能直接当 `txt_edit` 的 `old`）；EPUB 是每一块的字；字幕是去掉 `<i>` 这类标记后的字。一处命中不跨单元（空行分开的段、一条字幕、EPUB 的一块），但一行太长切成的几块连起来找（`find_regex`，跨块的也找得到，位置给命中起点所在的那块）；范围从一行或一块中间起（`column`、`from`）时把起点前一个字一起交给正则当上文，`^`、`\b` 照原文判断、不在起点算行首，从那个字起的一处不算（命中要整个在范围里）；`^`、`$` 按行算，`.` 不跨行，空的匹配跳过（core 的 `Finder::regex` 默认开了 `multi_line`）。范围参数照旧先挑单元。正则写错、太大报 `bad_args`（说明和建议是 core 的）。位置照旧用 `Unit::locate` 收窄。
- 范围参数先挑单元再找：`lines`、`section`、`cues`、`time`、`pages`，EPUB 接着读的 `from`。
- **EPUB 补的**（v0.4.0，接 Pith）：`Meta::identifiers` 是 OPF 里的全部标识（原样、按出现顺序；`identifier` 照旧是 `unique-identifier` 指的那一个）；页码跨度、注释正文由调用方用 `Unit::breaks`、`Unit::noterefs` 自己算（1.2.0 去掉了没人用的 `page_span`、`note_target`）；`Unit::images` 是这个单元的图（`<img>` 的位置、压缩包里的完整路径、`alt`；只有图的空块，图记在下一个单元的开头，常是图注；正文末尾的记在最后一个单元末尾；很短的 alt 照旧当字），`epub_entry(压缩包, 路径)` 取图的字节（大小写对不上不分大小写再找，最多 `ENTRY_MAX`）。和 Pith 的对照照旧逐块一致，全部标识也一样。
- **切块**（`Document::chunks(最多几字)`，v0.4.0，给知识库、向量、聊天记录）：单元按原文顺序拼成不超过 N 字（不算空白）的块，N 由 App 定。标题开一块（标题在块的开头），换了一节（Markdown、认出章回的 txt 的标题路径；EPUB 的章，没有章名时按书脊项）也开一块；加上下一个单元就超了这一块收住；一个单元自己超了在句末切成几截（找不到句末在第 N 字处切；句末不到一半不在那里切）。只有分页点的空单元算进前一块。每块交起止单元（`units`，切开的另有 `part` 字节区间）、拼好的字（单元之间空一行）、起止两点的位置（`start`、`end`）和 `label()`（「第 120–135 行」「第一章 › 一、背景，第 3–5 段（第 40–52 行）」「第二章，第 5–8 段，第 22–23 页」「#12–#20 00:12:03,400 → 00:12:30,100」）。编号 `key` 是块里第一个有字的单元的 `key`，切开的第 2 截起加 `~2`、`~3`：块的第一段没改，重读以后编号不变，App 按它对回。

## 5. 样本和真实文件

**生成样本**（feature `samples`，`samples::generate()` 现拼，提交得了；`Expect` 写着每份该读出什么）：

| 格式 | 样本 |
| --- | --- |
| txt | UTF-8、带 BOM 的 UTF-8、UTF-16 LE / BE（有、无 BOM）、GBK、Big5、Shift_JIS、`\r\n` 换行、没有空行的长文、二进制；`chapters.txt`、`chapters-en.txt` 带章回（书前目录、楔子、卷、分隔线、重复的标题、行首像标题的正文；PART、两行的标题、Epilogue） |
| Markdown | ATX 和 Setext 标题、嵌套、代码块里的 `#`、表格、front matter、列表、引用；`pomelo-note.md` 是 §3.7 表里的每一样 |
| 字幕、RTF | srt、vtt（样式标记、`NOTE`、无序号）；手写的最小 RTF |
| EPUB（`src/samples/epub.rs`） | 照 Pith `fixture.rs` 现拼的三份（文字在 `samples/wealth/`）；`ncx-pagelist.epub`、`anchors.epub`（两种页码来源和各种块）；`font-obfuscation.epub`、`apple-fonts.epub`、`encrypted-images.epub`（照读）；`encrypted.epub`（Adobe ADEPT）、`drm-readium-lcp.epub`、`drm-apple-fairplay.epub`、`drm-kobo.epub`（报 `drm`）；`broken.epub`、`no-container.epub`、`empty-spine.epub`（报 `damaged`）；`sniff-epub`（没扩展名） |

**真实文件**（`local/`，不进 Git，测试用 `ENGINE_TXT_LOCAL` 指过去，没有就跳过；来源和许可证见 `local/SOURCES.md`）：

| 目录 | 有什么 |
| --- | --- |
| `txt/` | chardet 测试集的 26 份真实编码样本；两版《红楼梦》和转出的 GBK + CRLF、Big5、带 BOM 的 UTF-16 副本；Gutenberg 的《白鲸》《双城记》《傲慢与偏见》《爱丽丝漫游奇境》 |
| `md/` | Vue 中文文档、Rust 中文书、Rust 博客、CommonMark 的 README；`pomelo/` 站主 96 篇见字如面的笔记 |
| `epub/` | 站主的七本书、Pith 本机的两本《国富论》、两本加了页码表的中文书（造它们的 `examples/paged_epub.rs` 1.2.0 删了，见 `docs/compare-epub.md`） |
| `subtitles/`、`rtf/` | 《Sintel》《Tears of Steel》的社区字幕（GBK、UTF-16、UTF-8）和 WebVTT 测试文件；LibreOffice、pandoc 的 RTF 测试文件 |
| `compare/`、`baseline/` | 不是资料：和 Pith 对照的小程序（当时的，`tests/compare.rs` 1.2.0 删了，`docs/compare-epub.md`）、Phase 5 改之前的结果（`tests/baseline.rs` 用，`docs/compare-markdown.md`） |

`tests/real_files.rs` 核对：编码副本分出来的单元逐字一样；小说的章回数（《红楼梦》五份都是 120 回，《白鲸》135 章加尾声，《双城记》3 卷 45 章，《傲慢与偏见》61 章，《爱丽丝》12 章）、书前目录不算、每一回都能按章回号读到、字一个不丢，chardet 那些照旧没有目录；随机截段原文去找（含简体找繁体）都在原处整句找到；段中间的分页点前后各截一段，页码各是各的；字幕的时间行全认出来；每一节、每一页、整份顺着 `next` 都读得到底、不重不漏。给人看：`cargo run --example txt_probe -- local`（每份文件的格式、编码、单元数）、`cargo run --example dump -- <文件>`（元数据、目录、每个单元的位置和开头）。

## 6. Mac 专属

只有 RTF（`textutil`）。其余在 Linux 上能编译能测：`cargo check --target aarch64-unknown-linux-gnu --all-targets`。

## 7. 接入之后留下的

- 两家 App 的模型工具从 agent-engine 1.0.0 起经命令行 `engine` 用 `txt_*`；§0 表里的 Peck 已退场，那一行是搬代码时的记录。
- App 自己的读法（Pomelo 的附件和知识库、Pith 的研究资料）还没换成引擎的 Rust 接口：Pomelo 的知识库收不收 EPUB、GBK 的 txt 会带出看得见的变化，换的那一版问站主。
- 搬过来时发现 Pith 读错的地方：引擎不跟着错，记在 `docs/compare-epub.md`。

## 8. 改文字文件（`txt_edit`，1.2.0）

改几处字，照原来的编码、BOM、换行写回，交回新文件的字节（`effects.writes = new_bytes`），不改原文件，写回原处还是另存由调用方定。为什么按原文定位、为什么整批一起过、按行重新编码见 `decisions/0011`。

### 8.1 接口

```rust
let req = EditRequest {
    edits: vec![TextEdit { old: "卖茶".into(), new: "卖凉茶".into(), lines: Some("5".into()), ..TextEdit::default() }],
    check_only: false,
};
let r = engine_txt::edit(&bytes, Some("小说.txt"), &req, &opts)?;   // -> Edited；opts.encoding 同读
r.bytes;      // Option<Vec<u8>>：整批通过、不是预览才有（不序列化）
r.format;     // 认出的格式
r.encoding;   // 写回用的 Encoding（name、by、bom）；r.newline 是原文的换行
r.changes;    // Vec<Changed>：每处一条，按原文顺序
r.rejected;   // Vec<Rejected>：有一条就没有 bytes
r.warnings;   // Vec<String>
```

- `TextEdit { old, new, all, lines, section, cues, time }`：范围是四个 `Option<String>`，最多给一种，写法同 `txt_read`（`pages`、`from`、`column` 不收），字段和工具参数一模一样，参数直接反序列化成 `EditRequest`。
- `Changed { edit, loc, lines, new_lines, old, new, before, after }`：`edit` 是第几处（从 1 起，对应请求里的顺序；`all` 换出来的几处同一个 `edit`）；`loc` 是命中处的 `Loc`（照命中的行找所在单元再 `locate`，落在单元之间的空行上用 `Lines`；字幕用所在那一条的 `Cue`），`label()` 是给模型的写法；`lines`、`new_lines` 是原文件、新文件里的起止行 `{first, last}`；`before`、`after` 是原文里前后各 20 字。
- `Rejected { edit, kind, loc, label, why }`：`kind` 是 `RejectKind::{NotFound, Ambiguous, Overlap, Unencodable, Unwritable, BadRange, BadText, TooMany}`（序列化成 `not_found` 这样），`loc` 能定的就给，`why` 一句中文、带位置和下一步。
- 请求（`EditRequest`、`TextEdit`）`Serialize` + `Deserialize`，结果（`Edited`、`Changed`、`Rejected`、`LineSpan`）`Serialize`，App 的确认卡片存请求、重放。
- 新的 `Error`：`ReadOnlyFormat(Format)`（EPUB、RTF）、`ReadOnlyEncoding(String)`（HZ）、`VerifyFailed`，还有一批超过 200 处的 `BadQuery`（`bad_args`）；`OtherFormat` 加 `edit_tool()`（Word → `word_edit`，表格 → `excel_edit`，PDF → `pdf_edit`，网页、幻灯片、图片 → `None`），`txt_edit` 的 `other_engine` 建议用它。
- 代码：`src/edit/mod.rs`（请求、找、排、结果）、`src/edit/write.rs`（按行拼字节、编码）、`src/edit/verify.rs`（核对）。`verify.rs` 不许用 `write.rs` 的东西，`tests/rules.rs` 守着（照 engine-excel）。

### 8.2 能改什么

| 格式 | 改不改 |
| --- | --- |
| 纯文本（`.txt`、`.log`、`.json`、代码、没扩展名的……，`decisions/0003`）、Markdown、字幕 srt / vtt | 改，照原文的字节改 |
| EPUB | 不改：`read_only_format`（压缩包里的 XHTML，要改得照 engine-web 那套写回，不值） |
| RTF | 不改：`read_only_format`（读的是 `textutil` 转出来的字，行号对不回 RTF 原文） |
| HTML、PDF、Word、表格（含 CSV）、幻灯片、图片 | `other_engine`，建议照 `OtherFormat::edit_tool()` |

- 格式照 `detect` 认，EPUB、RTF 在解析之前就拒（不读压缩包、不起 `textutil`），所以 Linux 上也是 `read_only_format`。
- 编码：encoding_rs 能编的都能改（UTF-8、UTF-16、GBK、Big5、Shift_JIS、EUC-JP、EUC-KR、windows-125x、ISO-8859-x……），ISO-2022-JP 靠 §8.4 的往返检查。HZ 没有编码器：`read_only_encoding`，建议另存成 UTF-8。编码是猜的（`DetectedBy::Pattern`、`Guess`）照改，`warnings` 写一条「编码 GBK 是猜的，读出来不是乱码才对」。
- 大小：文件不超过 `EDIT_MAX`（50 MB，超了 `too_large`，说明写上限）；一批最多 200 处（清单的 `maxItems`）；`all` 一条最多换 1000 处、整批合计 5000 处（多了 `too_many`）；`old`、`new` 各不超过 10 万字（多了 `bad_text`）。50 MB 的 GBK 解出来约 75 MB 的字，加上单元，峰值在几百 MB 以内。

### 8.3 找到要改的地方

在解出来的文字（换行统一成 `\n`、去掉 BOM，和 `txt_read` 一样）上找，所有位置按改之前的文件算：

1. `old`、`new` 先把 `\r\n`、`\r` 换成 `\n`。`old` 空、`old` 或 `new` 含 NUL、`new` 含替换符 U+FFFD（写不回原来的字节，不拦会在核对时整批 `verify_failed`）→ `bad_text`。`old == new` 不拒，进 `warnings`（「第 2 处新旧一样，没改」）。
2. 范围换成解出文字里的字节区间：`lines` 是这几行连着各自的行尾（最后一行有行尾也算，删一整行、改几行空行都指得到；行号自己按 `meta.lines` 核对，不走 `select_span`，否则全是空行的范围会被当成「之间是空行」）；`section` 是选中单元的第一行到最后一行（Markdown、认出章回的纯文本）；`cues`、`time` 是这几条字幕从时间行上面的序号或 cue id 到下一条之前（字幕读的时候另记每条的原文行，只在 crate 里用，不进公开类型）。范围不对 → `bad_range`，`why` 照读的说明（「第 99 行，一共 7 行」「字幕没有行号，用 cues 或 time」）。
3. `old` 原样比（不归一化：编辑要准），从左到右、不重叠地数，整段落在范围里的才算：
   - 0 处 → `not_found`。再用 core 的 `Finder` 按归一化找一遍整句（Markdown 比 `markdown::Plain`，和 `txt_find` 一样）：找到就把那里的原文原样附上（Markdown 连着两头紧挨的 `*`、`_`、`` ` ``、`~` 一起附，不会只抄半个记号），「原文里没有这段字；第 17 行有写法不同的「有**粗体**和`代码`」（记号、简繁、全半角或空白不同），照它原样抄进 old」；还找不到就说「先用 txt_find 找到在哪、txt_read 读出原文」。
   - 多于 1 处、没写 `all` → `ambiguous`，列前 10 处的位置：「原文里有 3 处（第 5 行），加 lines 缩小范围、多带几个字，或写 all: true」。
4. 各处的区间两两比：有重叠（挨着不算）→ 两处都 `overlap`，`why` 写和第几处重叠。
   有了不行的，照样查一遍 `new` 在原编码里写不写得出（`unencodable`），一次报全，省得改好一处又被下一处拦。
5. 每 256 处查一次取消。

### 8.4 写回：按行重新编码

原字节按行切开（一行 = 内容 + 行尾字节）：UTF-16 按两个字节一个单位找 `0x000A`、`0x000D`，别的编码按字节找 `0x0A`、`0x0D`（GBK、Big5、Shift_JIS、EUC 的后字节都在 `0x40` 以上，不会是这两个）。解出文字的第 n 行就是原字节的第 n 行。

- **改到的行重编**：一处改动落在第 a–b 行，就把这几行（含中间的行尾，不含第 b 行自己的行尾）换成新字的编码；同一行里有几处改动一起编。没改到的行、BOM 原字节照搬。
- **往返检查**：改到的那几行，原来的字解了再编，要和原字节一字不差；不一样（这几行有解不通的字节，或有几种写法的字，如 Shift_JIS 里 NEC 和 IBM 的重复字、Big5 的 HKSCS 字）→ `unwritable`：「第 12 行有按 Big5 写不回原样的字节，改了会动到它们；换一处改，或请用户另存成 UTF-8」。所以同一行里没改的字也逐字节不变。
- **写不出的字** → `unencodable`，列出最多 5 个写不出的字：「新字里有 GBK 写不出的字「😀」；换成写得出的字，或请用户先另存成 UTF-8」。
- **GBK**：encoding_rs 的 GBK 解码其实按 GB18030 解。编码先用 GBK，往返不过再试 GB18030（那一行原来就是四字节写法）；新字 GBK 写不出时，文件里已经有 GB18030 四字节写法的照 GB18030 写，没有就 `unencodable`（不悄悄把 GBK 文件变成 GB18030）。`€` 照 GBK 写成一个字节 `0x80`。
- **UTF-16** 自己编（encoding_rs 的 UTF-16 编码器交的是 UTF-8），字节序照原样；没有 BOM 的照旧没有。
- **换行**：`old` 里的第 k 个换行对应原文第 k 个行尾；`new` 里的第 k 个换行写成 `old` 里第 k 个行尾的字节；`new` 的换行比 `old` 多时，多出来的用 `old` 里最后一个行尾；`old` 里没有换行就用这一行自己的行尾；这一行没有行尾（文件最后一行）就用全文最多的那种（一样多取 LF）。所以 CRLF、LF、CR 混着用的文件，没改的行尾逐个照旧，改了的地方照近处的写。
- 每 1024 行查一次取消。

### 8.5 核对（另一种办法，根 `CLAUDE.md`「一」6）

`verify.rs` 只用 core 的 `decode`、字符串操作和自己的切行，不调 `write.rs`：

1. 新字节照原编码名（当成指定的）用 core `decode` 解：BOM 和原来一样，替换符的个数和原来一样。
2. 解出的文字等于预期：在原来解出的文字上，按改之前的位置从后往前 `replace_range` 算出来的那份（和写的那条路不同：一个拼字节，一个改字符串）。
3. 新旧字节各自按行切开：没改到的行逐字节一样、顺序一样，两次改动之间的行数对得上；改到的行，行尾照 §8.4 的规矩。
4. 新字节照原样再读一遍（`from_bytes`，同一个 `encoding`）：读得出、格式一样。不指定编码再认一次，认出来的编码和原来不一样时进 `warnings`（「改完不指定编码会认成 windows-1252，以后读这份加 encoding: gbk」；没有 BOM 的 UTF-16 改成英文多了最容易这样）。

不过 → `VerifyFailed`，不交文件。预览（`check_only`）也写、也核对，只是不交字节。

### 8.6 交给模型的文字

```text
改好了「gbk.txt」：1 处（GBK（猜的）· LF，照原样写回）
- 第 5 行：「老李堃在桥头卖茶」→「老李堃在桥头卖凉茶」

提醒：编码 GBK 是猜的，读出来不是乱码才对。
新文件在附件里。
```

- 预览：「只预览「crlf.txt」：1 处（UTF-8 · CRLF），没交文件。」下面照样列每处。
- 拒绝：「一处都没改，没交文件：2 处不行。」下面每处一行「- 第 1 处（「桥」）：原文里有 3 处（第 5 行）……」，最后「照原因改好，把整批重新提交。」
- 每处的 `old`、`new` 超过 40 字只写头尾各 20 字，中间「…」；最多列 50 处，多的写「另有 N 处，见 data」。`data` 里全列。
- 附件：文件名照原文件名，类型按格式（`text/plain`、`text/markdown`、`application/x-subrip`、`text/vtt`）。
