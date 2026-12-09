# engine-word 设计稿

> v0.2.0–v0.4.0 的部分已定稿，v0.5 的是草案（§12，在它那一版的 Phase 里写定，收尾时并进各节）。范围见 `docs/decisions/0001`，开发准则见 `CLAUDE.md`「一」到「五」；工具清单、调用上下文、命中类型照 engine-core 的设计稿。每版接口的变化见 `CHANGELOG.md`，取舍见 `docs/decisions/`，这里只写结论。

## 0. 从哪来、什么留在 App

- 底子（包、XML 树、原字节写回）、读的编号、排版和核对取自 **Pith** `crates/docx-engine/`（v0.2、v0.4 原样搬来，和它逐字节一样）。
- 给模型读的写法（格式标记、不能改的原因）、润色写回取自 **Pomelo** `youzi/word.rs`（v0.3）。
- 生成把 Pith 报告、Pomelo 回复、见字如面三处合成一个中性文档模型（§3）。
- **留在 Pith**：引文（`cite/`）、Word 模板和宏（`vba.rs`、`template.rs`）、插件桥接（`src-tauri/src/word/`）、排版 Agent 的业务（从要求文档提炼规范、生成计划）。引擎给它们通用的接口：`package`、`xml`、规范和计划的格式。

## 1. 工具清单

所有工具都是本机的：`cost` 是 `local`，`confirm` 是 `never`。改文件的工具只交回新文件的字节（`writes: new_bytes`），写回原处还是另存由 App 定。参数、结果、错误的细节在 `tools/*.json` 和 `docs/toolkit.md`。

| 工具 | 版本 | 做什么 | 影响 |
| --- | --- | --- | --- |
| `word_read` | v0.2 | 按段落编号读，带格式标记；表格、脚注、页眉页脚、批注（带回复、已解决）、修订分开列；没读完给 `next` | 只读 |
| `word_outline` | v0.2 | 结构摘要：标题树、分节、表格、图片和公式的个数、样式用量；有图片时逐张列出（「图片 N」，1.2.0 第 11 期，`decisions/0021`）；有题注、书签、交叉引用、超链接时各列一节（「超链接 N」，1.2.0 第 12 期，`decisions/0025`） | 只读 |
| `word_find` | v0.2 | 找一个词或一句话：段落编号、所在容器、段内位置、前后文 | 只读 |
| `word_create` | v0.3 | 中性文档或 Markdown → 新的 .docx；Markdown 里的 `$…$`、`$$…$$` 写成真公式（1.2.0 第 8 期） | 新字节 |
| `word_edit` | v0.3 | 润色写回：只改不同的字；正文、表格格子、脚注尾注、页眉页脚，带引文、行内公式的段改它们以外的字；`track: true` 写成修订（1.2.0 第 9 期，`decisions/0015`） | 新字节 |
| `word_format` | v0.4 | 按规范排版（含结构类和新补五样），中文报告，核对不过不交文件 | 新字节 |
| `word_style` | v0.4 | 改样式和页面（只改样式，不对点名的段直接改格式，`decisions/0009`） | 新字节 |
| `word_check` | v0.4 | 只检查：摘要字数、关键词个数、参考文献条数和外文占比、图表按章编号、全文字数（和 Word 一样） | 只读 |
| `word_comment` | 1.2.0 第 9 期 | 在某段某几个字上加批注、回复、标已解决、删（列出归 `word_read`；§12.3，`decisions/0016`） | 新字节 |
| `word_revise` | 1.2.0 第 9 期 | 接受、拒绝修订：按编号、全部、按作者、按段（列出归 `word_read`；§12.8） | 新字节 |
| `word_compare` | 1.2.0 第 10 期 | 旧稿、新稿对比：以新稿为底、只比字，不同写成修订，另交改动清单（§12.9，`decisions/0017`） | 新字节 |
| `word_clean` | 1.2.0 第 10 期 | 清稿：接受或拒绝全部修订、删全部批注、去掉隐藏文字、清作者和元数据，各项可关（§12.10，`decisions/0018`） | 新字节 |
| `word_table` | 1.2.0 第 11 期 | 改表格：加删行列（删的编号 `which`，加列的字 `texts`）、改格子的字（`set_cells`）、插整张新表（默认三线表，可带表题）、删整张表（连表题）（§12.4，`decisions/0020`） | 新字节 |
| `word_image` | 1.2.0 第 11 期 | 换、插（可带图题）、删图片；列出归 `word_outline`，不给 `ops` 报 `bad_args`（§12.5，`decisions/0021`） | 新字节 |
| `word_note` | 1.2.0 第 12 期 | 加、整条换字、删脚注和尾注；列出归 `word_read`（§12.14，`decisions/0023`） | 新字节 |
| `word_ref` | 1.2.0 第 12 期 | 给表格、图片补题注和删题注，加删书签，插指向题注、书签、脚注的交叉引用，加改删超链接；插完重算全文的域（§12.16，`decisions/0025`） | 新字节 |
| `word_fill` | 1.2.0 第 12 期 | 照模板填：`values` 填 `{{key}}` 占位、`{{#key}}…{{/key}}` 区块和内容控件；或 `lines` 照模板第 N 段的样子写一串行（§12.13，`decisions/0022`） | 新字节 |
| `word_math` | v0.5 | 公式读成 LaTeX（读不准的标出来）（§12.2） | 只读 |
| `word_math_edit` | 1.2.0 第 8 期 | LaTeX 写成 Word 公式：插入（独立、行内、带编号）、替换、删、改编号（§12.2，`decisions/0014`） | 新字节 |
| `word_pages` | 1.2.0 第 13 期 | 页图和一共几页：借本机 Word（core 的槽位）导出 PDF，再交 engine-pdf 画；同一份字节的 PDF 缓存着；没装 Word 退回快速查看的第一页缩略图（§12.6，`decisions/0026`；Mac） | 只读 |
| `word_update` | 1.2.0 第 13 期 | 借本机 Word 更新目录、页码和域，数页数；只把结果搬回原件（目录整段、别的域的结果 run），对不上的列出来；.doc、.rtf、.odt 转成 .docx（§12.17，`decisions/0027`；Mac） | 新字节 |

所有写工具（交回新字节的）都收 `check_only`（照样生成、核对，不交文件），结果都带逐段对照 `data.items`（§12.11，`decisions/0019`）。

错误种类（engine-core 的通用种类之外）：`not_docx`、`damaged`、`locked`、`unsupported`（Strict Open XML、非 Mac 读旧格式）、`bad_doc`、`para_mismatch`、`not_editable`、`verify_failed`、`bad_spec`、`app_missing`、`automation_denied`、`timeout`、`bad_range`；v0.5 加 `bad_latex`（`word_math_edit`、`word_create` 的 `doc`）、`bad_image`（`word_image` 不认的图片格式）；1.2.0 第 13 期加借 Word 的 `word_busy`、`word_stuck`、`word_failed`（`Error::Word`，`decisions/0026`；`word_update` 共用）。什么时候报、给模型的下一步见 `docs/toolkit.md`「出错」。

## 2. Rust 接口

全部同步，纯 Rust 部分可以跨线程。

```rust
let doc = Document::open(&bytes)?;          // NotDocx / Damaged / Locked 分开报；sniff(&bytes) 只看文件头分流
doc.read(&ReadOptions { .. })?;             // Reading：按段落编号读（§4）
doc.find(&query, &Scope { parts, paras }, &cancel)?;   // Found<WordLoc>
doc.outline()?; doc.text()?;                // 结构；纯文字
legacy::open(&bytes, &cancel)?;             // .doc、.rtf、.odt 的文字，Pages 导出后读（Mac）

create::docx(&neutral::Doc, &create::Options { media, template })?;   // 生成（§3）
edit::apply(&doc, &[Edit])?;                // 润色写回（§5）
format::run(&doc, &Spec, &Plan)?;           // 排版：排、写出、读回、核对、报告（§6）
style::apply(&doc, &[StyleSet], Some(&PageSet))?;     // 改样式和页面
checks::run_in(doc.package(), &outline, kind, min, max)?;   // 只检查的项；全文字数用 wordcount（§7）
table_edit::apply(&doc, &[TableOp], &cancel)?;   // 改表格（§12.4）
images::list(&doc)?;                        // 列出图片：Listing { images, charts, smartart, objects }（§12.5）
images::apply(&doc, &[ImageOp], &media)?;   // 换、插、删图片；media 是 src → 字节，App 读好交来（§12.5）
notes::apply(&doc, &[NoteOp], &cancel)?;    // 加、改、删脚注和尾注（§12.14）
caption::build(&doc, at, &Caption { label, title, style })?;   // 写一个题注段，插在第 at 段后面（§12.12）
fields::refresh(&doc)?;                     // 重算 SEQ、STYLEREF、REF、NOTEREF 的结果：Refreshed { bytes, changes, same, pending, warnings }（§12.15）
fields::insert(&doc, &[fields::Insert])?;   // 正文里插 REF / NOTEREF 域、包书签，再重算（word_ref 的底子，§12.15）
fields::bookmarks(&doc)?;                   // 列出全文的书签（§12.15）
compare::run(&old, &new, &compare::Options { author, date })?;   // 对比，不同写成修订（§12.9）
clean::run(&doc, &clean::Options { .. })?;   // 清稿（§12.10）
preview::diff(Some(&doc), &new_bytes)?;     // 逐段前后对照，新建时 old 是 None（§12.11）
pages::pages(&bytes, stem, &PagesAsk { .. }, &pages::Local, &cancel)?;   // 页图：Printed { pages_total, pages, via, cached, images, next }（§12.6）

tools::toolkit()                            // engine_core::call::Toolkit<()>，命令行是仓库根的 engine（cli/）
```

- `Error` 枚举，`kind()` 和错误种类同名，`Display` 一句中文（只带部件名，不带路径），解析器原话在 `detail()`，另有 `hint()`、`retry()`。
- 从 Pith 搬来的模块（`package`、`xml`、`outline`、`plan`、`verify`、`spec`、`format`、`structure`、`verify_structure`、`checks`、`report`）名字和 JSON 字段不改，Pith 接入时只换路径。

## 3. 中性文档模型（v0.3）

三处生成合成一份 `neutral::Doc`，App 交内容和样子，引擎写成 Word 认的 .docx（真样式、真列表编号、真目录域）。类型在 `src/neutral.rs`，JSON 写法在 `tools/schemas/neutral-doc.json`，写出在 `src/create.rs`，取舍见 `decisions/0007`。

```text
Doc    { title, meta: { subtitle, byline, date, tags, author }, blocks: [Block], look: Look }
Block  = heading { level 1–6, inlines, bookmark? } | para { inlines, align?, bookmark? }
       | list { ordered, start?, items: [{ level 0–8, inlines, ordered?, done? }] }
       | quote { inlines, label?, tint? } | code { lines, lang? }
       | table { head?, rows: [{ cells: [inlines], bookmark? }] }
       | picture { src, width_pt, height_pt, caption?, alt? } | note { inlines }
       | rule | toc { title? } | page_break | math { latex, number? }
Inline = text { text, bold, italic, underline, strike, code, sup, sub, highlight?, color? }
       | link { url, inlines } | ref { to, inlines } | bookmark { name } | footnote { inlines }
       | picture { src, width_pt, height_pt } | math { latex }
Look   = fonts、colors、size_pt、line、title_align、page（纸张、横向、页边距）、header、header_on_first_page、page_numbers、toc
```

- **样子**：引擎只自带「素净」（正文宋体 / Times New Roman，标题黑体 / Arial，五号字、1.25 倍行距，A4）；App 交 `Look`，或交模板 .docx（用模板的样式、编号、主题、页面、页眉页脚，样式按内置名对上，缺的用素净补，编号接在模板后面）。
- **图片**由 App 交字节（PNG、JPEG、GIF；别的格式 App 先转）。
- **公式**（1.2.0，`decisions/0014`）：行内 `math` 写成 `m:oMath`，标题、列表项、表格格子、引用、脚注里都能放；块 `math` 是独立公式一段（正文样式、缩进 0，`m:oMathPara`），带 `number` 的照 §12.2 写成 Word 自己的编号（编号在公式里，和 `word_math_edit` 共用 `math::tag_latex`）。`number` 要是「(3.1)」这样 v0.4 认得出的写法，写了 `number` 的 LaTeX 里不能再有 `\tag`（`bad_doc`）；LaTeX 不认报 `bad_latex`。块 `math` 只在块的位置；Markdown 里列表项、引用、脚注里的 `$$…$$` 降成行内公式，编号跟在后面写成字；粗体里的行内公式套 `\boldsymbol`（Word 里选中加粗也是 `m:sty=bi`），标题里的不加（标题样式已经粗了）；正文里成对的 `$$` 没被认成公式（花括号不配对）时字照留、进 `warnings`。公式不算字（`plain` 和「读」一样不含公式）。只在真有公式时给 `document.xml`、`footnotes.xml` 的根加 `xmlns:m`，没有公式的文档和以前一字不差。核对多一步：`math::list` 读回正文的公式，个数、LaTeX（按记号）、独立、编号逐个比；脚注里的公式在 `footnotes.xml` 里按先后读回，个数、LaTeX 逐个比。
- **大纲级别直接写在段落属性里的标题**（样式是正文、`w:pPr/w:outlineLvl`）：改成正文时写 `outlineLvl` 9，改成标题时去掉直接写的级别、交给标题样式；文档里没有那一级标题样式的那一处不改。
- **写出前核对**：每个部件解析一遍，用引擎自己的「读」读回来，每段的字、标题级别、列表、脚注、表格个数都对才交文件。
- 三处怎么换：Pith 报告 `tests/convert/mod.rs` 的 `from_pith_report`，见字如面 `from_article`，Pomelo 回复 `neutral::from_markdown`；和旧代码的差别在 `tests/fixtures/baseline/v0.3/DIFF.md`。

## 4. 读的编号和 find 的位置

- **段落编号**：正文里每个 `w:p` 按文档顺序从 1 编号，表格里的也编，和 Pith `outline` 的 `index` 一致（Pith 排版计划的锚点不用改）。脚注、尾注、页眉页脚、批注各自从 1 编。
- **「读」的写法**（`src/read.rs`）：每段一行「[编号]（说明）文字」，说明是在哪（表格格子、文本框）、段里有的东西、不能改的原因。格式标记照 Pomelo：`# ` 标题、`- ` / `1. ` 列表、`**粗**`、`*斜*`、`<u>下划线</u>`，字面的 `*` 写成 `\*`。
- **不能改**：整段不能改的只有目录、参考文献表、页码、跨段的域和整段在内容控件里的段（`fixed`）；段内的引文、交叉引用、题注编号、超链接、日期、插件的域和内容控件只锁里面的字（`locked`，`decisions/0006`、`0008`）。
- **纯文字**和 `outline` 一样（域代码、删除的字、公式不算，插入的算）；`mc:Fallback` 里的兼容副本编号照算、列的时候跳过（`copy`），find 也跳过。
- **分页**：到 `limit` 段或 `max_chars` 字就停，不拆段；停在表格中间时读完表格。脚注、批注跟着引用它们的正文走（`decisions/0004`）。
- **稳定编号 `key`**：engine-core `stable_id::assign` 按这一段的纯文字算，只在结构化数据里。
- **`WordLoc`** = 容器（`Body`、`Table { table, row, col }`、`TextBox`、`Footnote`、`Endnote`、`Header`、`Footer`、`Comment`）+ `para` + `key` + `label`（「表格 2 第 3 行第 1 格（第 52 段）」）+ `chars`（段内第几个字，Unicode 字符，从 0 起）。find 的单元是「读」的一段，交给 engine-core 的 `Finder`。

## 5. 润色写回（v0.3）

照 Pomelo `edit_docx`，取舍见 `decisions/0008`：

- 新旧文字按字求差，差异映射到 run 上：没改的字留在原来的 run 里，插入的字跟旁边的字同一个格式，粗、斜、下划线变了才拆 run。
- 正文段能改标题、列表（样式从文档自己取）、加段（空行）、删段（有书签、批注、图片、分节符的不删）；表格格子、脚注尾注、页眉页脚只改字和粗斜下划线。
- 不改的那一处（别的照改，`partial`）：碰到引文、段内的域、内容控件里的字，制表符、换行变了的。
- **默认直接改**：不给前后对比。写出前核对：只有点名的段落文字变了，别的段落、故事部件逐字相同，不该动的部件逐字节相同；不过就不交文件。
- **写成修订**（1.2.0，`track: true`，`edit::apply_with`；取舍见 `decisions/0015`）：明说才写，不写和以前逐字节一样；文档自己开着修订（`w:trackRevisions`）而没写时提醒一句。写法照 Word：删掉的字 `w:del` + `w:delText`（原 run 属性），插入的字 `w:ins`（旁边的格式），一处替换先删后插，落在 run 中间就切开；粗斜下划线变了记 `w:rPrChange`、标题列表变了记 `w:pPrChange`（各自是 `rPr`、`pPr` 的最后一个子元素）；加段时第 N 段和前面几个新段的段落标记是插入的，最后一个新段带着 N 原来的段落标记；删段时 run 都包进 `w:del`、段落标记标删除，段落编号不变。作者默认 `Agent`（最长 60 字，转义，控制字符、制表符、换行拒绝），时间是现在的 UTC（库入口给的时间要是真实的日期和时刻）；`w:id` 比全文每个带 `w:id` 的元素都大。格子、脚注、页眉页脚照样只改字和粗斜下划线。不做：原来就带修订的段（先 `word_revise`）、表格前和文档末尾的段整段删（Word 删不掉那里的段落标记）、段末带分节符的段后面加段（拒绝以后分节符会挪位置）、注音这类套着的结构里的字、有字落在 `mc:AlternateContent` 这类结构里的段整段删。删段时空的 `<w:t/>` 一并改成 `w:delText`。写成修订的段下次 `word_edit` 改不了，结果里提醒。核对走另一条路（`verify_track`，只用 roxmltree）：「全部接受」每段的字和粗斜下划线是要改成的、标题列表用「读」读回比；「全部拒绝」的字、粗斜下划线、段数、段落属性是原文；改了的段以外逐字节一样，修订元素只多说好的几个，新 id 不重、作者时间对。
- **带公式的段**（1.2.0，`decisions/0015`）：有字又有行内公式的段能改字。公式是段里不能动的一处、不占字：「读」的 marked 字里写成 `$LaTeX$` 放在原处，`plain` 里没有（find、字数照旧），`locked` 列出它（「公式」、`$…$`、前面有几个字）。求差时公式是一个不能跨过的记号：新文字里写了 `$…$` 的按记号（`math::tokens`）对上公式，一个 `$` 都没写的按公式两边的字对位：两边没改的字还挨着就放中间；公式两边各一个空格、新文字里合成了一个，公式留在原处、空格补回；别的（紧挨着的字删了或换了、段首段尾旁边换成标点、两个公式之间的字变了、中间插了字）拿不准，那一处不改，原因让模型把 `$…$` 写在该在的位置。`$…$` 里面原样比、不按 Markdown 解析；有公式的段写不了字面的 `$`（落单的 `$` 那一处不改）。删了、改了、挪了公式的那一处不改（原因指向 `word_math_edit`），别的照改；新加的段里不能写 `$…$`，有公式的段不整段删。核对另一条路读回每段公式的个数、LaTeX、前面有几个字。独立公式（`m:oMathPara`、单独成段、带编号的排法）、嵌入对象、公式不直接在段落下、段里本来就有 `$` 的，照旧整段不能改。写成修订时一样。

## 6. 排版（v0.4）

- 从 Pith 原样搬：`spec`（规范，JSON 字段不改）、`format`（样式、页面、清冲突的直接格式、计划的样式映射、按文字认题注、受保护的分节）、`structure`（分区、页眉、页码、正文从奇数页起、三线表、脚注编号、标题紧跟）、`verify` / `verify_structure`（保真只放行该有的改动，规范逐项核对）、`checks`、`report`。**规范没写新补的五样时，排出的文件、报告、核对和 docx-engine 逐字节一样**（`format_baseline`、`real_format`），Pith 接入靠这条。
- **新补五样**（`decisions/0009`、`0011`）：目录（`toc.rs`：有的按现在的标题更新，没有的在计划的位置生成，页码交给 Word 更新域）、编号公式（`equations.rs`：同一段的、编号在下一段的、表格排的；1.2.0 第 14 期加两个公式中间有字的、手打点线的，Word 自己的编号写法认出来不改，`decisions/0028`）、四线表、表注（`table_notes.rs`）、脚注分隔线。规范、计划只加可选字段；独立核对在 `verify_extras.rs`。
- **改样式和页面**（`style.rs`，`decisions/0010`）：样式按内置名、显示名、别名、ID 找；清用这些样式的段落里冲突的直接格式；换方向时边距跟着纸转。
- 不做：挪段落、算页码（交给 Word）、修订、批注、文本框里的版式。

## 7. 全文字数（v0.4）

`src/wordcount.rs`：和 Word「字数统计」不勾「包括文本框、脚注和尾注」时一字不差。规矩借本机 Word 实测（`decisions/0010`）：东亚字一个算一个，中西文共用的字看 run 上的东亚提示，破折号当空白，自动编号、公式、MACROBUTTON 算进去，东亚字体是 Times New Roman 的 run 里中文也连着算。摘要字数默认照旧用 Pith 的算法（排版报告要和 Pith 一样），`method: word` 时照这里的算法（`decisions/0030`）。自动编号怎么数在 `src/numbering.rs`（目录条目也用它，`decisions/0029`）。

## 8. 迁移和回退

| 什么时候 | 做什么 | 怎么核对 |
| --- | --- | --- |
| v0.6 接 Pith | 排版 Agent、报告导出、正文读取、知识库读 Word 换成引擎；docx-engine 只留引文、宏、模板；Pith `CLAUDE.md` 规则 4 改成「润色直接改、不给前后对比」 | 排版 Agent 在真实论文上排出的文件和换之前逐字节一样；Word 插件、引文照常 |
| v0.7 接 Pomelo | 换 `word.rs`、`articles/docx.rs`、`office.rs` 的 .doc | 柚子读、改、生成照常；见字如面导出在 Word 里和以前一样 |

**回退**：引擎有问题，App 把 tag 改回上一版；接入本身有问题，装回 App 的上一版或 `git revert`。不在 App 里留新旧两套。

## 9. 样本和真实文件

- **生成的样本**（feature `samples`，能提交）：从 Pith 搬的 `build`、`build_real_like`、`build_thesis_like`；润色样本 `build_polish`；中性文档 `neutral_doc` / `neutral_look` / `neutral_media`；新补五样 `build_extras`；字数规矩 `build_wordcount`。
- **旧代码的对照**：`tests/fixtures/baseline/`（v0.2 读、v0.3 生成和润色、v0.4 排版）。
- **真实文件**（只在本机 `local/`，不进 Git）：Pith 的真实论文和规范副本（`local/real-thesis/`）、公开的论文模板和学位论文（`local/public/`，来源在 `SOURCES.md`）。批量核对标 `#[ignore]`，`ENGINE_WORD_REAL=local` 指过去，见 README。

## 10. Mac 专属

| 什么 | 怎么做 | 没有时 |
| --- | --- | --- |
| .doc（以及 .rtf、.odt）的文字 | 系统 `textutil`，60 秒时限 | 非 Mac 交 `Unsupported` |
| Pages 的文字 | 借装着的 Pages 导出 .docx 再读（`decisions/0003`），120 秒时限 | 没装：`app_missing`；没给权限：`automation_denied` |
| 页图（1.2.0 第 13 期） | 借装着的 Word 在 core 的槽位里导出 PDF（§12.6），再交 engine-pdf 画 | 没装 Word：系统快速查看的第一页缩略图；没给权限：`automation_denied` |

## 11. 还没定的

- Seeker 的简历模板填空归谁（v0.7）。


## 12. v0.5 草案

范围和分工见 `decisions/0013`，Phase 表见 `ROADMAP.md`。这里是接口的草案：实施时照这里写 `tools/*.json` 和 Rust 接口；要改草案的，在 `HANDOFF.md`「要本机 Claude 核对」里写清改了什么、为什么，不静默改。收尾时并进 §1、§2、§4–§7。

### 12.1 改文件的新工具共用的规矩

共用代码在 `src/patch.rs`（Phase 1），四个改文件的工具都用它，不各写一份。

- **位置**：段落用 `para` + `starts_with`（这一段开头几个字，对不上报 `para_mismatch`，和 `word_edit` 一样）；表格用 `table`（全文第几个表格，和 `word_read` 的「表格 N」一样）；批注用 `id`（`word_comment` 列出的）；图片、公式用 `index`（`word_outline`、`word_math` 列出的全文第几个）。
- **一次调用的几处改动都按改之前的文档定位**；同一个对象上互相打架的（删了一行又在它后面加行、删了一条批注又回复它）整次报 `bad_range`。
- **一处不行，别的照做**：结果里 `changed`、`rejected`（每处 `op`、`why`），全不行时报第一处的错误种类（同 `word_edit`）。
- **段落编号会变的**（加删段、表格加删行）：`text` 里写「第 N 段以后的编号 +k」，建议接着改之前重新读。
- **写出前核对**（`patch::verify_change`）：用「读」把新文件读回来，说好的段可以变、加、删，其余每段一字不差；说好的部件以外逐字节一样；改到的部件里域代码、修订、书签没少（照 `edit.rs` 的 `story_of`）。核对不过报 `verify_failed`，不交文件。
- **新 id**（批注 `w:id`、`docPr id`、`w14:paraId`、`w16cid:durableId`、书签）不和已有的重；新部件补关系和内容类型；没人引用的媒体部件删掉。
- 都是本机、不花钱：`cost: local`、`confirm: never`；交回新文件的字节（`writes: new_bytes`），参数 `name` 默认和原文件同名。列出归只读的工具（`word_read`、`word_outline`），改的工具不给 `ops` 报 `bad_args`。

### 12.2 公式：`word_math`（读）、`word_math_edit`（写）（`src/math/`）

1.2.0 第 8 期写定，取舍见 `decisions/0014`。读写共用一棵树：OMML → 树 → LaTeX（读）；LaTeX → 树 → OMML（写）。

- **树**（`ast.rs`）：一串元素；普通字（数字、字母、符号，带样式：斜体默认、正体、粗体、黑板体、花体、无衬线、等宽）、分数（含斜分数、线性）、上标、下标、上下标、左上下标、根号（带次数）、大型运算符（求和、积分……带上下限和限的位置）、括号（左右、中间分隔符、自动伸缩）、矩阵、方程组和对齐、函数（`\sin`、`\lim`……）、重音（帽、横、波浪、箭头、点）、上下划线、上下括号（`\overbrace`）、下限上限（`\lim_{x\to0}`）、方框、文字（`\text`）、空白。
- **符号表**（`symbols.rs`）：Unicode ↔ LaTeX 命令一份，读写共用（希腊字母、关系、运算、箭头、集合、逻辑、点、黑板体和花体字母）。
- **读**（`omml_read.rs`、`latex_write.rs`）：`m:r`、`m:f`、`m:sSup`、`m:sSub`、`m:sSubSup`、`m:sPre`、`m:rad`、`m:nary`、`m:d`、`m:m`、`m:eqArr`、`m:func`、`m:acc`、`m:bar`、`m:groupChr`、`m:limLow`、`m:limUpp`、`m:box`、`m:borderBox`、`m:phant`，外面是 `m:oMath` / `m:oMathPara`。不认的元素、符号写成 `\text{?}`，记进 `unsure`（第几处、元素名），不丢。嵌套最多读 110 层（`omml_read::MAX_DEPTH`，文件是别人给的），再深的那一截写成 `\text{?}`、记「嵌套太深」。`m:mcs` 没盖满所有列的矩阵，缺的列按居中补。MathType、老公式编辑器这类嵌入对象（OLE）读不出，列出来（`kind: ole`），建议看页图。
- **写**（`latex_read.rs`、`omml_write.rs`）：认树里有的；环境 `matrix`、`pmatrix`、`bmatrix`、`Bmatrix`、`vmatrix`、`Vmatrix`、`cases`、`aligned`、`gathered`、`array`（列对齐 `l c r` 写进 `m:mcJc`，读回 `array{lcr}`；全居中的读回 `matrix`），模型常写的外壳 `equation`、`align`、`gather`（带不带星号）；`\left … \right`、`\operatorname`、`\mathrm`、`\mathbf`、`\mathbb`、`\mathcal`、`\mathsf`、`\mathtt`、`\boldsymbol`、`\text`、`\textbf`、`\textit`（`m:nor` 加 `w:rPr` 的 `w:b`、`w:i`）、`\xrightarrow{…}`、`\xleftarrow{…}`（带 `m:opEmu` 的 `m:box` 里箭头在下的 `m:groupChr`）、`\,`、`\;`、`\quad`、`\qquad`；`\pmod`、`\bmod`（两边各一个 `\;`）、`\not` 加关系符号（有预组合字的 29 个）、`\substack`（写成方程组，读回是 `aligned`）。不认的命令、括号不配对报 `bad_latex`（第几个字、哪个命令），不猜。OMML 照 Word 自己写的样子（Cambria Math、`m:ctrlPr`），独立公式段是 `m:oMathPara`。
  - **限制**（都报 `bad_latex`，不猜）：嵌套最多 100 层（函数名的自变量、大型运算符的作用对象各算一层，`\sin\sin…`、`\int\int…` 一样受限；环境、`\left`、`\sqrt[…]` 每层栈用得多，各算两层）、公式最长 2 万字；`\\` 只能用在公式最外层和认行的环境里（`\frac{a\\b}{c}` 不行）；多行公式（`aligned`、`cases`、`gathered`、带 `\tag` 的）里写不了 `\&`、`\#`，`\tag{…}` 里面也一样；`array` 列格式里的 `|` 报错（Word 的矩阵不画竖线）；一对 `\left … \right` 里的几个 `\middle` 要同一个符号；`\\[…]` 方括号里是长度才当行距；`\text` 里不能有控制字符；不认 `\vphantom`、`\hphantom`、`\xrightarrow[…]{…}` 的下方参数。
  - **和 LaTeX 不一样的地方**（1.2.0 第 9 期借 Word 导出 PDF 看过以后定）：大型运算符的作用对象（Word 的 `m:nary` 要一个）这样取：后面是 `{…}` 就是它；不然一律贪心，一直取到关系符号、加减号、逗号分号、`\quad`、正文字、`\\`、`&`、右括号 / `\right` 或这一层末尾（细空白 `\,` 不截断；只拿一样的话 `\int f(x)\,dx` 在 Word 里 f 和 (x) 中间有缝）；`latex_write` 只在作用对象是一样东西、后面又正好截断时不加花括号，`math::tokens` 不去花括号，读回来记号一样；作用对象是空的、后面又不截断时写一个 `{}`（`\int_{0}^{1}{}fdx`），读回还是空的。函数名（`\sin`、`\log`，也包括没带上下限的 `\max`、`\lim` 这类）后面没跟花括号时取下一样东西当自变量写成 `m:func`（`\sin x` 读回 `\sin{x}`；Word 不给光秃秃的正体字加间距，会挤成「sinx」），后面是关系、运算符、标点、右括号时照旧是正体字；自变量是圆括号时后面的上下标挂在右括号上（`\sin(x)^2` 读回 `\sin{(x)^{2}}`）；不在 `m:func` 里的正体函数名后面跟着会被取走的东西时读回 `\mathrm{sin}`。`cases` 的值和条件之间（`&` 前面）补一个 `\quad` 宽的空白（Word 的 `m:eqArr` 里 `&` 只是对齐点），已写了逗号、空白的不补；读到没空白的左花括号方程组写成 `\left\{\begin{aligned} … \end{aligned}\right.`，左花括号加矩阵写成 `\left\{\begin{matrix} … \end{matrix}\right.`，读回来不会多出 `\quad`。几行各带编号的方程组（Word 自己写的）读成每行末尾 `\qquad \left(1\right)`（全角括号、带「式」的是 `\qquad \text{（1）}`），再写回去两遍稳定、字不丢（不是编号样子的行内编号读回来是那一行的内容）。方程组的行里有 `#`（Word 自己的编号）时写 `m:maxDist`：公式照独立公式的样子居中、编号靠右（不写时 Word 把编号挤在公式后面）。大型运算符后面紧跟关系符号、开头就是 `^2`、`\sin^2` 后面没有自变量这几种，Word 里会显示一个空的占位框。只有写成 `{…}/…`、`…/{…}` 的才是线性分数，`\mathbb{Z}/n\mathbb{Z}` 是普通斜杠。
- **自查**（`math::compile`）：树写成 OMML 再用读的那条路读回 LaTeX，和树自己写出的按记号比（空白、可省的花括号不算）；对不上、读回有读不准的报 `bad_latex`。结果里给的是读回的 LaTeX。查得出：写出的 XML 不合格、读不出的元素和符号、两边在 LaTeX 记号上看得出的结构不一致。查不出：只在 OMML 里不同的（上下限的位置、`latex_write` 不写的样式）、解析本身认错的（两边用同一棵树）、Word 里显示的样子；后两样靠 `tests/math_write.rs` 的用例表和骨架断言、借本机 Word 打开（`tests/word_app.rs` 的 `word_opens_written_formulas`）。
- **`word_read`**：段说明里的「公式」写成「公式 `$…$`」（长了截断，提示用 `word_math`）；段的纯文字不变，带公式的段 `word_edit` 不改。

**`word_math`**（只读）：`file`、`paras`（只列这些正文段里的）、`from`、`max`（默认 200，最多 2000；超了给 `next`）。`text` 每个一行「公式 3（第 52 段，独立，编号（2.1））：`$…$`」；`data.items`：`index`、`para`、`container`、`display`、`latex`、`number`、`unsure`、`kind`（`omml` / `ole`）。

**`word_math_edit`**（改，`src/math/edit.rs`）：`file`、`ops`、`name`。位置都按改之前的文档算；一处不行别的照做（`changed`、`rejected`）；同一个公式上两处改动、两处改到同一块字节整次报 `bad_range`。

| `ops` 每项 | 字段 | 做什么 |
| --- | --- | --- |
| `insert`（独立） | `para`、`starts_with`、`latex`、`number`（可选） | `starts_with` 一定要写：只有公式、没有字的段写空字符串，有字的段不能留空。在这一段后面加一个独立公式段（`m:oMathPara`，样式跟着前一段，标题、列表不跟，缩进 0）。带 `number` 的写成 Word 自己的编号（站主 2026-12-08 定，见 `decisions/0014`）：公式写成一行方程组（`m:eqArr`，带 `m:maxDist`），行末 `#` 后面是编号，编号是普通的字（不是域）：半角括号里只有数字和点的（`(3.2)`）写成公式里的括号，读回 `\tag{3.2}`；全角括号、带「式」、带字母、带连字符的（`(2-1)`，免得连字符排成减号）照原样当正文字，读回 `\tag*{（3.2）}`（`math::tag_latex`）；两种读回的编号都和写进去的一样。`number` 写 `auto` 时照前一个编号公式接着编（隔了一级标题章号往上加、序号从 1 起，并提醒）；「前一个」按这一批改完以后算：这一批删掉的不算，改了编号的按新编号。表格格子里不排编号；段落标记隐藏的公式段后面不加段。这一段带分节符时新段落在下一节，并提醒（和 `word_edit` 加段一样） |
| `insert`（行内） | `para`、`starts_with`、`latex`、`display: false`、`after` 或 `before`、`occurrence` | 插在段里这几个字的后面或前面（原样的字，第几处），都不写放在段末（段里所有东西的后面，原有的公式也在它前面）；落在 run 中间就切开，两半照抄 run 属性（`patch::put_at`）；引文、域、内容控件里面不插；独立公式和它的编号那一段里不插（多一个公式，v0.4 的编号排法就认不出了） |
| `replace` | `index`、`was`、`latex` | 换掉这个公式的 `m:oMath`；独立、行内、编号照原来的；原来写在公式里的 `\tag` 新的没写就照旧带上；原来的编号是公式外面的字（v0.4 的排法）时只换 `m:oMath`、段落别的不动，新的不能带 `\tag`（会出两个编号，改编号用 `number`） |
| `delete` | `index`、`was` | 行内的只去掉公式；独立公式整段删，编号在紧挨着的下一段的两段一起删（隔着表格、在另一个容器里的不算，拒绝）；段里有书签、批注、分节符，或删了会让格子空掉、两张表格连起来、正文以表格结尾的，留一个空段；编号在公式里（`#`）的就是这一段，整段删；表格排的编号公式拒绝 |
| `number` | `index`、`was`、`number` | 改已有公式的编号：写在公式里的（最外层方程组一行里 `#` 后面，整个公式只有一处）只换 `#` 后面那一截，公式别的字节不动；公式外面的字（同一段、紧挨着的下一段、表格另一格）改那几个字；编号是域的、几行各带编号的拒绝 |

- `was` 是这个公式现在的 LaTeX 的开头一截，按记号比，对不上报 `para_mismatch`。`latex` 两头的 `$`、`$$`、`\[ \]`、`\( \)` 去掉再认。
- **不改的**（`not_editable`）：嵌入对象；文本框（连它的兼容副本，两份要一起改）、内容控件、页眉页脚、脚注里的；带修订的段和公式（`w:ins`、`w:del`、移动、`w:pPrChange`、`w:rPrChange`：「读」的优先级里公式盖过修订，所以这里自己查）；夹着书签、超链接的。`m:oMath` 里是空的壳不算公式。
- **核对**：`patch::verify_change`（§12.1）之外，新文件每一段的公式读回 LaTeX，和说好的位置（段里第几个字处，同一处的几个连先后）、LaTeX、编号比；不过报 `verify_failed`。
- **提醒**（`warnings`）：新文件里重了的编号（括号全角半角、点和横线归一以后比）、删掉的带编号公式（后面的不顺延）、`auto` 跨了章、新段落在分节符后面。
- 结果：`text` 每处一行（位置、独立还是行内、编号、读回的 LaTeX），`data`：`changed`（`op`、`what`、`label`、`display`、`latex`、`number`）、`rejected`、`parts`、`shifts`、`warnings`、`name`、`bytes`。

**`word_create` 里的公式**：中性文档多一种块 `math { latex, number? }` 和一种行内 `math { latex }`；Markdown 的 `$…$`、`$$…$$` 默认换成它们（`$$…$$` 里的 `\tag{3.1}` 当编号），引擎不认的 LaTeX 原样留成文字（连美元号）并进 `warnings`，花括号不配对没被认成公式的 `$$` 也进 `warnings`（按整段算：落单的、和后面的 `$$` 错配成一对的都提醒；反斜杠转义的 `\$\$` 不算），粗体里的行内公式连 `\text{…}` 一起变粗（`neutral::from_markdown_noted`；`from_markdown` 签名不变、丢掉提醒）；没有字母、反斜杠、`^ _ = + - < >` 的不当公式（「$5 到 $10」）。`doc` 里写明的公式不认时报 `bad_latex`。带编号的写法同上（Word 自己的编号）。结果多 `formulas`（几个）、`warnings`。细则见 §3。

### 12.3 批注：`word_comment`（`src/comments.rs`）

1.2.0 第 9 期写定，取舍见 `decisions/0016`。列批注并进 `word_read`，`word_comment` 只管改（不给 `ops` 报 `bad_args`）。

- **`word_read` 的批注一节**：有线程信息（`commentsExtended.xml`）的文档，每条批注第一段的说明在「作者，批在第 N 段「…」」后面补日期（`w:date` 的年月日）、「已解决」（`w15:done="1"`）、「回复批注 K」（`w15:paraIdParent` 指到的那条）；`Para` 多 `resolved`、`reply_to`（只有带线程的批注写进 JSON）。原批注按 comments.xml 里的先后列，它的回复（回复的回复也算）按文件里的先后紧跟在后面。「批注 N」的编号：正文里引用的按出现的先后；正文里没引用的（只在脚注、页眉里引用，或哪儿都没引用）按 comments.xml 里的先后接着正文的最大编号往后编，不重号。「读」和 `word_comment` 一样按 `document.xml.rels` 的关系找批注部件，关系里没有才用默认名。没有 `commentsExtended.xml` 的老文档读出来和以前一样（连日期也不加）。
- **部件**：`comments.xml`、`commentsExtended.xml`（`w15:commentEx`：`paraId`、`paraIdParent`、`done`）、`commentsIds.xml`（`w16cid:durableId`）、`commentsExtensible.xml`（`w16cex:dateUtc`）、`people.xml`（`w15:person`），靠批注最后一段的 `w14:paraId` 连上。部件名照 `document.xml.rels` 的关系，没有用默认名。`comments.xml`、`commentsExtended.xml` 缺了就新建（补内容类型、关系）；后三个文档里本来有才跟着加删（加批注各加一行，删时 commentsIds、commentsExtensible 各删一行；people 只加不删，作者别的批注可能还用），没有不建。已有的部件按原字节只加、删自己那几行。
- **老式批注**（只有 `comments.xml`）：回复、标解决时给原批注最后一段补 `w14:paraId`（根上没声明 `w14` 就在根上声明），在 `commentsExtended.xml` 补它一行。新加的批注每段都带 `w14:paraId`，都在 `commentsExtended.xml` 里有一行。
- **正文里**：`commentRangeStart`、`commentRangeEnd` 包住批的字（落在 run 中间用 `patch::put_at` 切开），终点后面跟 `<w:r><w:rPr><w:rStyle w:val="CommentReference"/></w:rPr><w:commentReference/></w:r>`。整段：起点在段落属性后面，终点在段末。回复的起点紧跟原批注的起点，终点和引用 run 紧跟原批注的引用 run；原批注没有起止的回复只有引用 run。批注里的段：`CommentText` 段落样式、第一段开头一个带 `annotationRef` 的 run。样式按名字（annotation text、annotation reference）或 id（CommentText、CommentReference）找，文档里没有就不写样式引用、不往 `styles.xml` 加。
- **作者、日期**：参数 `author`（默认 `Agent`，App 按工具名覆盖，最长 60 字），`w:initials` 取第一个字；`w:date` 是现在的 UTC 时间（`2026-12-08T03:04:05Z`，从 `SystemTime` 换算，不用日期库）。库入口 `comments::apply(doc, ops, &Stamp { author, date })`，测试传固定的。
- **能批的**：正文的段、表格格子里的段。文本框（连带文本框的那一段）、脚注尾注、页眉页脚里的，整段是域（目录、参考文献表……）、在块级内容控件里、跨段的域里的，报 `not_editable`。`quote` 跨进引文、域、内容控件里面的拒绝（正好包住它们可以）。带公式的段可以批：`quote` 可以照 `word_read` 连 `$…$` 一起抄（公式整个包进批注；头尾落在公式中间的拒绝），不写 `$…$`、只抄字也行，结果的 `label` 会把公式写出来；没有字、只有公式或图片的段批整段时把它们包进去（真正的空段批在段首，`label` 写「（空段）」）。带修订的段：批注起止之间碰到插入、删除、移动、格式修订的 run 就拒绝（「请先接受或拒绝修订」），不碰的可以批。
- **编号按改之前的文档算**：`comment` 是「批注 N」，`was` 是那条批注开头的几个字（可不写，对不上报 `para_mismatch`）；一批里回复不了这一批新加的。`reply`、`resolve` 指到回复时回到线程的原批注上；`delete` 原批注连回复一起删，删回复只删它（和回它的）。同一条线程上打架的（删了又回复、删了又标解决、标两次、两处删重叠）整次 `bad_range`；标成本来就是的状态那一处 `bad_range`。正文以外（脚注、页眉）也有引用的批注不回复、不删（`not_editable`），能标解决；哪儿都没引用的孤儿批注能标解决、能删，不能回复。
- **防错**（`bad_args`，`comments::check`）：`text` 不能空、最长 5000 字；`author` 不能空、最长 60 字、不带控制字符和 XML 写不进的字（U+FFFE、U+FFFF 这类）；XML 写不进的控制字符拒绝；`quote` 不能是空字符串。
- **核对**（另一条路）：`patch::verify_change`（正文每段的 `plain` 一字不差、没碰的部件逐字节一样；`commentRangeStart`、`commentReference` 正好增减说好的个数，comments.xml 里的批注、段落个数照新写的和删掉的片段数）；再用 roxmltree 把批注部件和正文里的起止直接读成一张表（作者、日期、字、批的字、在第几段、回复谁、已解决、起止和引用的个数），和说好的比；几个部件之间 `paraId` / `durableId` 对得上、没有孤儿（原来就有的问题不算）；「读」读回的已解决、回复关系、所在段和表一样。不过报 `verify_failed`，不交文件。
- **结果**：`text` 每处一行（「在第 52 段「批的字」上加了批注 7」「回复了批注 3，新回复是批注 8」「批注 3 标成已解决」「删了批注 4 和它的 2 条回复」）、没做的和原因、提醒（加、删、回复以后后面的批注编号会变）；`data`：`changed`（`op`、`what`、`label`、`comment`）、`rejected`、`parts`、`warnings`、`name`、`bytes`。

| `ops` 每项 | 字段 | 做什么 |
| --- | --- | --- |
| `add` | `para`、`starts_with`（一定要写，没字的段写空字符串）、`quote`（原样，不写批整段）、`occurrence`（默认 1）、`text`（`\n` 分段） | 加一条批注 |
| `reply` | `comment`、`was`（可选）、`text` | 回复，回到线程的原批注上 |
| `resolve` | `comment`、`was`（可选）、`done`（默认 `true`，`false` 重新打开） | 标在线程的原批注上 |
| `delete` | `comment`、`was`（可选） | 删；原批注连回复；正文里的起止和引用一起去掉 |

### 12.4 表格：`word_table`（`src/table_edit.rs`、`src/tool_table.rs`）

1.2.0 第 11 期，细则见 `decisions/0020`。

| `ops` 每项 | 字段 |
| --- | --- |
| `insert_rows` | `table`、`after`（第几行后面，0 = 最前）、`rows`（每行各格的字） |
| `delete_rows` | `table`、`which`（第几行，可以几行） |
| `insert_columns` | `table`、`after`（按列宽表的列，0 = 最左）、`texts`（每行一格的字，可不写）、`width_cm` |
| `delete_columns` | `table`、`which`（按列宽表的列） |
| `set_cells` | `table`、`cells`（每项 `row`、`col`、`text`，`was` 可选） |
| `create` | `para`、`starts_with`、`head`、`rows`、`look`（`three_line` 默认、`grid`、`plain`、文档里的表格样式名）、`widths_cm`、`caption`、`caption_style` |
| `delete` | `table`、`was`（表题或第一行某一格的开头） |

- **定位**：`table` 是 `word_read` 的「表格 N」，行、格从 1 起；几处都按改之前的文档算，同一张表上的一起写（没动的行、格照抄原字节）。
- **新行、新列**照相邻的抄（去掉合并、修订、列表编号）；加列总宽不变、别的列按比例让；格子里写纯文字。
- **线**：画在格子上的三线表，换了第一、最后一行时顶线、底线跟着挪；线在表格或样式上的不管。
- **不做的**：切开合并格的、文本框里的、有修订的表格（`not_editable`）；格子里有公式、图片、域、批注这类的不整格换字；打架的整次 `bad_range`。不写成修订。
- **新表格**的表题由 `caption::build` 写（§12.12）；`delete` 连正上方的表题一起删。
- **核对**：`patch::verify_change`，再用 roxmltree 逐张比表格的行列数、每格的字、每行格数和列宽表、三线表的线。不过报 `verify_failed`。

### 12.5 图片：`word_outline` 列出、`word_image` 换插删（`src/images/`、`src/tool_image.rs`）

1.2.0 第 11 期，细则见 `decisions/0021`。

- **列出**（`images::list`，进 `word_outline`）：DrawingML 的嵌入、浮动图和旧式 VML 图，按「读」的部件顺序编「图片 N」；每张给 `index`、`para`、`container`、`label`、`kind`、`width_cm` / `height_cm`、`pixels`、`format`、`alt`、`linked`、`part`、`shared`、`caption`、`fixed`。图表、SmartArt、嵌入对象只报个数。没有图片的文档 `word_outline` 的结果和以前一样。
- **`word_image`**：`ops` 每项 `replace`（`index`、`src`、`fit`：`box` 默认 / `width` / `original`、`width_cm`、`alt`）、`insert`（`para`、`starts_with`、`src`、`width_cm`、`alt`、`caption`、`caption_style`）、`delete`（`index`、`with_caption` 默认 `true`）。不给 `ops` 报 `bad_args`。
- **新图**只收 PNG、JPEG、GIF，最大 50 MB（读文件头拿像素和 DPI，不引图像库），别的报 `bad_image`；`src` 经 `Ctx.files` 读。
- **换**：新建媒体部件，旧的没人用了删、共用的留着；原来的裁剪、调色去掉并提醒。**插**：只在正文和表格格子的段后面，新起一段嵌入式、居中，宽过版心缩到版心。**删**：段里只剩这张图连段删，紧跟的图题一起删。
- **不改的**：链接的外部图、VML、组合图形里的、带修订的段（`not_editable`）。不写成修订。
- **核对**：`patch::verify_change`，再走 `images/check.rs`：重新列出图片，和「改之前 + 说好的改动」逐张比，媒体部件的字节、关系、内容类型都对。不过报 `verify_failed`。

### 12.6 页图：`word_pages`（`src/pages/`、`src/tool_pages.rs`，Mac）

1.2.0 第 13 期写定，细则见 `decisions/0026`。

- **借 Word**：照 Excel 的 `excel_pages`，走 engine-core 的槽位（`engine_core::office`，core 设计稿 §13）：副本放进槽位、经系统「打开文件」交给 Word（沙盒放行，不弹「授权访问」）、AppleScript 存成 PDF（不存 .docx）、槽位用完不保存关掉；锁排队，不退出 Word。PDF 交 engine-pdf（只在 Mac 上依赖，CoreGraphics 渲染，不要 PDFium）的 `Document::render` 画。不另开 feature、不另设槽位目录（草案里的 `pages` feature 和 `engine-word/pages/` 槽位不要了）。
- **收的格式**：.docx（.docm、.dotx、.dotm）、.doc、.rtf、.odt；加了密码的 `locked`，别的 `not_docx`。
- **交给 Word 的副本**（`pages::prepared`）：.docx 去掉 `w:updateFields`，模板的主部件类型改成普通文档（带宏的存 .docm，宏照槽位强制禁用），别的部件逐字节不动；旧格式原样。
- **对话框**：副本去掉「打开时更新域」，打开前把 Word 的 `display alerts` 设成不提示、导完改回原值（实测：全部提示时带 `updateFields` 的文档一打开就弹框，导不出来，还挡住后面的打开）。导出时限 300 秒，收 `Cancel`；到时限报 `word_stuck`，槽位不保存关掉打开过的。
- **缓存**：同一份字节（SHA-256 前 16 位）导出的 PDF 放系统临时目录 `engine-word-pages-<前 16 位>.pdf`，命中不借 Word、修改时间改成现在；`clean.sh --round` 清一天没动的（实测列得出）。缓存坏了删掉重借。
- **没装 Word**：`qlmanage -t` 拿第一页缩略图，系统的 JavaScript for Automation（AppKit）铺白底、缩到 `max_side`、转格式；`text` 和 `data.via` 写明「快速查看、只有第一页」，没有 `pages_total`。要第 2 页以后的、快速查看也给不出的报 `app_missing`。
- **导出可换**：`pages::Export`（`word`、`pdf`、`thumbnail`、`cache_dir`），本机是 `Local`，测试用 `Fake`（feature `samples`，代码写的 PDF）；工具用的那份测试里可以换一次（`use_for_tools`），清单的例子不装 Word 也能跑。

| 参数 | 说明 |
| --- | --- |
| `file` | |
| `pages` | `"1"` 默认、`"2-4"`、`"3-"`、`"1,3"`；物理页，一次最多 5 页，多的给 `next`；起始页超出报 `bad_range`（写一共几页），结束页超出按最后一页算 |
| `max_side` | 默认 1568，200–4096 |
| `format` | `jpeg` 默认 / `png` |

结果：附件是页图（「文件名-页码.jpg」）；`text`「一共 12 页，这是第 2–4 页（借 Word 导出）」；`data`：`pages_total`、`pages`、`via`（`word` / `quicklook`）、`cached`、`images`（`page`、`format`、`width`、`height`、`attachment`），没交完时 `next`（`pages`）。错误：`not_docx`、`damaged`、`locked`、`bad_range`、`app_missing`（没装 Word 又要第 2 页以后的，或快速查看也不行）、`automation_denied`（没给 App 控制 Word 的权限）、`word_busy`、`word_stuck`、`word_failed`（和 Excel 的 `excel_*` 对应）、`unsupported`（非 Mac）。

### 12.7 v0.4 留下的排版问题

规范、计划只加可选字段；**规范没写新字段时和 Pith 逐字节一样**（`format_baseline`、`real_format` 照过）。

- **编号公式**：做了，见 `decisions/0028`。两个公式中间有字的（`Kind::Words`：段以公式开头、以编号结尾，公式和公式中间每处去掉空白最多 6 个字、没有句末标点和括号、不夹制表符；照同一段的排法排，中间的字和它前后的空白原样，`StructReport.equations_words`）；手打点线的（`Kind::Leader`：公式和编号之间只有「…」「．」「.」「·」和空白：删掉、换成制表符，`equations_leader` 记段落编号和删了几个字；保真核对只对这几段放行这四个字，`verify::Mask.dots`）；Word 自己的编号写法（`Kind::Native`：独立公式里只有一个方程组，行末 `#` 后面是编号）认出来、一点不改，列在 `equations_native`（不在 `equations` 里），核对排版前后独立公式一模一样，没写 `m:maxDist` 的提醒。借 Word 导出 PDF 量过：编号右边贴版心右边、公式中线在版心中线上（`word_lays_out_numbered_equations`）。
- **目录**：做了，见 `decisions/0029`。几个正文目录（`TOC \o`）一起排：条目一起挑、从后往前换，第一个的报告在 `toc`、别的在 `moreTocs`；简单域（`w:fldSimple`）换成复杂域（`converted`）；
  中间的分节符放在链到同一个标题的那一条（`sectionBreaks`）；夹表格的、收 TC 域（`\f`）的、只收书签里的（`\b`）不动、提示里说；图表目录不动。
- **目录条目写上标题的自动编号**：做了，见 `decisions/0029`。编号在 `numbering.rs`（从 `wordcount.rs` 抽出来，两边共用）；条目照 Word 更新域后的写法：编号去掉尾巴上的空格，
  跟制表符的写制表符（段落加一个估好的靠左制表位），别的写一个空格，再接标题的字；写不准的编号格式不写。借 Word 更新一遍，15 份样本 482 条的字一样。
- **四线表合计线**（做了，见 `decisions/0030`）：`structure.four_line_rule_pt`（可选，默认 0.75，要和 `four_line_tables` 一起写），合计行上边、倒数第二行下边都写这个粗细，栏目线照旧 0.75；`check_table` 分开认栏目线和合计线。**脚注接续分隔线**（做了，见 `0030`）：写了 `footnote_separator` 时，接续分隔线也去掉 Word 的线、改成下边框、同样粗细、版心全宽（右缩进 0）；`continuation: false` 不动；核对多一项「脚注接续分隔线」。
- **摘要字数**（做了，见 `0030`）：`word_check` 的 `abstract_zh_chars` 加可选 `method`（`pith` 默认 / `word`，`checks::run_with`；`word` 用同一批段落、按 `wordcount::paragraphs` 加起来）；规范顶层的 `abstract_zh_chars_method` 同样可选，排版不看，调用方照它数；默认不变，v0.6 接 Pith 时再定。

### 12.8 修订：读、`word_revise`（`src/revisions.rs`、`src/revise.rs`、`src/verify_revisions.rs`）

1.2.0 第 9 期。一个工具要么只看、要么改（站主 2026-12-08 定）：列出修订并进 `word_read`，`word_revise` 只管接受、拒绝。

- **认哪些**：正文、表格、脚注尾注、页眉页脚里的插入 `w:ins`、删除 `w:del`、移动 `w:moveFrom` / `w:moveTo`（范围标记按 `w:name` 配对）、段落标记的插入删除（`w:pPr/w:rPr` 里的）、格式修订（`rPrChange`、`pPrChange`、`sectPrChange`、`tblPrChange`、`tcPrChange`、`trPrChange`、`tblGridChange`、`numberingChange`）、表格行的插入删除（`w:trPr` 里的）、格子的 `cellIns`、`cellDel`、`cellMerge`。兼容副本（`mc:Fallback`）、公式控制属性（`m:ctrlPr`）里的不算；文本框里的列出、改不了；批注部件里的不列（`word_revise` 的结果会提一句还有几处，`Revised.in_comments`）。元素名后面跟换行、制表符的写法也认。
- **编号「修订 N」**：部件按「读」列的顺序（正文，然后脚注、尾注、页眉页脚），部件里按文档顺序，从 1 编。几块算一条：
  - 同一个人、同一种（插入 / 删除 / 移走 / 移到）、紧挨着的算一条。紧挨着 = 同一段里中间没有别的字（字、制表符、换行、图、公式都算字；书签、批注起止、域的开头不算），或者一段末尾接段落标记的同种修订再接下一段开头。只有段落标记的一条是「段落标记」（删除：和下一段并成一段；插入：从这里分成两段），带了字的仍是插入 / 删除（说明写「含分段」「含并段」）。
  - 一删一插紧挨着算两条，按文档顺序（删在前就删除在前）。排位置用这一条里第一块不是段落标记的元素；只有段落标记的那条按段末排。
  - 移动有范围名的按名字：移走的一头一条、移到的一头一条，互相写明对方（「移到修订 7，第 7 段」）。
  - 被插入、删除的行一行一条；行里同一个人的同种修订（Word 删行时把格子里的字也标成删除）算进这一行。
  - 格式修订：字的格式（`w:r` 上的 `rPrChange`）同一个人紧挨着的合成一条；别的（段落、段落标记、节、表格、行、格子、列宽、编号）一处一条。格子的插入删除合并一处一条。
- **`word_read`**：`Parts` 加 `revisions`（`Parts::ALL` 含，`Parts::BODY` 不含；清单 `parts` 枚举加 `revisions`、默认全要）。结果多一节「修订」，每条一行「修订 7 · 张三 · 2026-12-01 · 删除 —— 第 52 段「被删的字」」，种类后面括号里是说明（格式改了什么：「加粗」「去掉斜体」「样式 正文 → 标题 1」，认不出写种类名；移动的另一头；行是插入还是删除），字截到 60 字。只列这次读到的段里的（脚注尾注里的跟着引用它的段，页眉页脚里的在第 1 段起的那次）；`parts` 只给 `revisions`、不带 `body` 时全部列出。行的修订、段落格式修订的字写全部接受以后的样子（删除的行写原来的字）。`Reading.revisions`（`index`、`kind`、`author`、`date`、`para`、`container`、`label`、`text`、`detail`），`counts.revisions` 是全文几条（0 时 JSON 里不写）。`Para.revisions` 是碰到这段的编号（空时不写），`has` 里加「修订 7–8」；带修订的段照旧 `fixed: 修订`（在被插入、删除的行里的段也算），段说明写「不能改：修订（修订 7、8，先用 word_revise 接受或拒绝）」。`plain` 照旧（插入的字算、删除和移走的不算）。不读修订一节时末尾提一句「修订 N 条」。`word_outline` 的 `data.revisions` 是条数，有修订时文字里加一句。没有修订的文档读出来和以前逐字节一样。
- **`word_find`**：命中落在插入（移到）的字里，标签后面加「（修订 7：张三插入）」「（……移来）」；有修订的文档结果里提一句删掉的字找不到。`core` 的类型不变。

**`word_revise`**（改，交回新文件）

| 参数 | 说明 |
| --- | --- |
| `file` | |
| `accept`、`reject` | 修订编号的数组 |
| `all` | `accept` / `reject`：其余全部接受或拒绝；点名的照点名 |
| `author`、`paras` | 配合 `all` 筛：只动这个人的、只动这几段里的（`find::paras` 的写法；脚注尾注里的按引用它的段，页眉页脚里的不算） |
| `name` | |

三样都没给、同一条又接受又拒绝、`author` / `paras` 没配 `all` 报 `bad_args`；编号超出的那一条 `bad_range`（别的照做），筛完一条都没有报 `bad_range`（写出文档里的作者）；文档没有修订报 `no_revisions`。

- **怎么做**（照 Word）：插入接受去壳、拒绝连字删；删除接受连字删、拒绝去壳并把 `w:delText` → `w:t`、`w:delInstrText` → `w:instrText`；移动的移走当删除、移到当插入，两头的范围标记一起去掉，点了一头就带上另一头（`changed[].with`），一头接受一头拒绝两头都不做（`bad_range`）。段落标记删除的接受、插入的拒绝是并段：并出来的段用后一段的段落属性和 `w:p` 开始标签，前一段的字接在前面，两段之间的书签这类标记放在接缝处；碰到段末分节符、后面是表格或别的块、格子或部件的最后一段，这一条不做。格式修订接受去掉 `*PrChange`；拒绝把里面存的旧属性换回来（`rPr` 里的段落标记修订、`pPr` 里的 `rPr` 和 `sectPr`、`trPr` 里的行标记、`sectPr` 里的页眉页脚引用照留）；`numberingChange` 只存了旧编号的样子，拒绝不做；`tcPrChange` 的格子还有格子修订时拒绝不做。行的插入拒绝、删除接受删掉这一行，表格的行删光了连表格一起删；套在格子里的表格、行里有批注、行里有上下合并的格子不做。格子修订、文本框里的、公式 run 属性里的标记都不做（`not_editable`）。
- **会带走别的修订的不做**（`not_editable`，原因写明要一起处理哪几条；一起点到了就照做）：并段时前一段段落标记上还有别的修订（`pPrChange`、段落标记的 `rPrChange`、别人的段落标记修订）；要拿掉的字、要删的行里嵌着别人的修订；拒绝格式修订时同一层属性里还有别的修订；删最后一行会连表格一起删、而前一段段落标记上或表格属性上还有没一起做的修订。外层修订里面的都拿掉以后空了，整个去掉、不算进还剩几条。
- **删掉的东西里夹着的**：别的移动的范围标记、`customXml*Range*` 留在原处；书签、批注起止、带批注引用的 run 挪到原处留着（批注本身不删，`warnings` 提醒）；`fldChar` 按先后不成对的不做；批注引用和要删的字在同一个 run 里的不做；删掉了脚注尾注引用的提醒（脚注的字留在部件里）。
- **只改该改的**：按 roxmltree 的字节位置，只重写要动的元素和它们的祖先（开始、结束标签原样），别的字节原样；接受拒绝以后空掉的 `w:rPr`、`w:pPr`、`w:trPr` 留着。没碰的部件逐字节一样。
- **段落编号的变化**：并段一段（改之前第 N 段并进下一段：`after: N, by: -1`），删一行（行里每段 `after: 段号 - 1, by: -1`），照 `patch::Shift`。
- **核对**（`verify_revisions`，另一条路，不调写入的代码）：两种看法——每个部件「每条修订照给的决定以后」每段的字（插入接受才看得见、删除拒绝才看得见；段落标记看不见的段并进下一段，规则同上；行标记决定整行在不在），另数看得见的域、公式、图片、脚注尾注引用。新文件「全部接受」的看法 = 旧文件「点名的照点名、其余全接受」的看法，「全部拒绝」同理；全做完时新文件里不剩修订元素；没碰的段（不含要动的修订元素、不在有改动的表格里、前一段的段落标记不动）XML 按先后原样出现在新部件里；书签、批注引用一个不少，批注起止的个数不变；改了的部件以外逐字节一样，部件不多不少。另查：修订元素的条数 = 原来的 − 做了的 − 拿空去掉的外层；`w:delText`、`w:delInstrText` 只在删除、移走的修订里才算字，新文件里不在修订里的不能比原来多；属性外层（`rPr`、`pPr`、`sectPr`、`tblPr`、`tcPr`、`trPr`、`tblGrid`）照决定算出的样子在新部件里都找得到；每条做了的修订各块的作者、元素名一样。编号 → 元素的分组两边仍共用 `revisions::scan`（同一个人同一种修订被分错编号查不出）。不过报 `verify_failed`、不交文件。`revise::verify_revised` 公开给测试用（三种以上改坏法查得出）。
- **结果**：`text` 开头「改好了「x.docx」：接受了 5 条、拒绝了 2 条。」，每条一行「修订 N（种类，在哪，谁的）：接受」，没做的和原因，还剩几条，提醒，段落编号的变化；`data`：`changed`（`revision`、`action`、`kind`、`label`、`author`、`with`）、`rejected`（`revision`、`what`（种类）、`kind`（错误种类）、`why`）、`left`、`parts`、`shifts`、`warnings`、`name`、`bytes`。一条都没做时报第一条的错误种类。
- **样本**：`samples::build_revisions()`（`samples/out/v05-revisions.docx`），编号钉在 `tests/revisions.rs`；借 Word 打开原件、全接受、全拒绝、接受一半四份：`tests/word_app.rs` 的 `word_opens_revised_files`（`#[ignore]`）。

### 12.9 对比：`word_compare`（`src/compare/`、`src/tool_compare.rs`）

1.2.0 第 10 期，细则见 `decisions/0017`。

- **新稿为底、只比字**：格式、图、表照新稿；旧稿多的字写成删除修订，新稿多的写成插入修订（元素写法照 `decisions/0015`，作者 `author` 默认 `Agent`）。格式差别不写修订，清单里记「格式不同」。
- **对齐**：一个容器里的段和表格按块求差，字重合度 ≥ 0.5 的配成「改了的段」，段内按字（汉字一个、英文一个词）标不同；差别碰到域、公式、图、内容控件、脚注引用的段整段换写。两边对上的表格逐行逐格比；旧稿多的行、整张表格不插回，只列出。
- **只列出的**：脚注尾注、页眉页脚、文本框、块级内容控件里的不同，只有格式不同的段。
- **已有修订**：新稿有修订报 `not_editable`（先 `word_revise`）；旧稿的先在内存里全部接受再比。
- **结果**：带修订的新文件（默认「新稿名-对比.docx」；两份字一样时不出文件，`same: true`）和改动清单 `data.items`（`kind` 多 `format`、`unmarked` 两种，`para` 新稿段号、`old_para` 旧稿段号）、`counts`、`revisions`。
- **核对**（`compare/check.rs`，另一条路）：全部接受每段的字 = 新稿，全部拒绝 = 旧稿（清单里没写成修订的除外），正文以外的部件逐字节一样。不过报 `verify_failed`。

### 12.10 清稿：`word_clean`（`src/clean.rs`、`src/verify_clean.rs`、`src/tool_clean.rs`）

1.2.0 第 10 期，细则见 `decisions/0018`。

- **各项**：`revisions`（`accept` 默认、`reject`、`keep`）、`comments`、`hidden`、`properties`（默认都做）、`title`（默认不清）、`personal`（默认开 Word 的「存盘时去掉个人信息」，不能单独用）；全关报 `bad_args`。
- **先修订、后别的**：修订走 `revise` 的全部接受或拒绝，做不了的照实列出、留在文件里；后几步在修订以后的文件上做，段落编号报改之前的。
- **批注**全删（连回复和附属部件）；**隐藏文字**整个 run 去掉，整段都是隐藏字的段删掉（几种位置留成空段），段落标记上的隐藏只去掉隐藏、不并段；域、公式、文本框、修订里的隐藏字不动。**属性**清作者、最后修改者、公司、经理、模板路径、自定义属性这些，`was` 报原来的值。
- **本来就干净**：`clean: true`，不交文件。
- **核对**（`verify_clean`，另一条路）：接受、拒绝两种看法跳过隐藏文字以后每段的字一样；不剩批注；属性清空；说好的部件以外逐字节一样。不过报 `verify_failed`。

### 12.11 逐段对照和 `check_only`（`src/preview.rs`）

1.2.0 第 10 期，细则见 `decisions/0019`。

- **每个写工具都给**：改之前和新文件各整份读一遍，按容器分组、对齐，每个变了的段一条 `preview::Item`（`kind`：changed / added / deleted；`para`、`old_para`、`container`、`label`、`before`、`after`、`note`）。`data.items` 最多 200 条（多了 `items_more`），文字末尾「逐段对照」列前 20 条。样式的定义、页面、字体字号这类不在段里的格式不在对照里。
- **收尾都走 `preview::deliver`**；`word_compare` 例外，它的改动清单就是对照，只照这里换 `check_only` 的说法。
- **`check_only: true`**：照样生成、照样核对（不过照样报 `verify_failed`），不交文件；`data` 没有 `bytes`、有 `check_only: true`，文字开头「只预览「x.docx」，没交文件：」。

### 12.12 题注（`src/caption.rs`）

1.2.0 第 11 期，`word_table` 的表题、`word_image` 的图题共用，细则见 `decisions/0020`。

- **认**（`scan`）：按文字认「图 3-2」「表 1.1」「Figure 2」这类短段（规矩同 `checks` 的图表按章编号），另认带 `SEQ` 域的段。
- **写**（`build`）：照最近的同类题注（先前面、再后面、再另一类）抄标签、空格、章号和分隔符；那一个是 `SEQ` 域就写域（只换标识，结果填上数好的编号），是普通字就写普通字；一个都没有写「表 N」「图 N」加 `SEQ` 域。章号先看本章已有的题注，再看标题的自动编号、标题的字。样式：给的、已有题注的、「题注」，都没有就提醒。
- **插在中间**：`SEQ` 的由工具写好以后重算（§12.15），不提醒；普通字的不改，提醒没顺延、要用 `word_edit` 改。新题注读回要认得出是题注（核对的一部分）。

### 12.13 照模板填：`word_fill`（`src/fill/`、`src/tool_fill.rs`）

1.2.0 第 12 期，细则见 `decisions/0022`。两种填法一次给一种。

- **`values`**：`{{key}}`、`{{a.b}}` 换成值（正文、表格、页眉页脚、脚注尾注、文本框连兼容副本；拆在几个 run 里也认得，格式照第一个字，`\n`、`\t` 写成换行、制表符）。区块 `{{#key}}…{{/key}}` 按数组重复、真的出一次、空的去掉，`{{^key}}` 反过来；在一段里、跨几段（标记在段的开头或结尾，只有标记的段跟着去掉）、在表格里按行重复，能套，找不到的 key 往外层找。复制出来的段 id 换新、书签去掉；要重复的区块里有脚注批注拒绝。内容控件按 tag、再按标题对上：纯文本、富文本、复选框、下拉（要在列表里）、组合框、日期（照 `dateFormat` 显示）、重复区。没给值的原样留着（`unfilled`）或 `missing: empty` 填成空的；给了没用上的列在 `unused`。
- **`lines`**：把正文 `replace`（默认整个正文）换成一串行，每行照模板第 `like` 段写：段落属性、每列第一个字的格式（`\t` 分列）、`**粗**` 用粗体的格式、开头的项目符号。范围里有表格、图片、内容控件、域、脚注批注、修订、中间的分节符拒绝；最后一段的分节属性留在新的最后一段。
- **核对**：`values` 走 `fill/check.rs`（roxmltree）：别的部件逐字节一样、不剩该填的标记、值读得回来、内容控件读回来对、模板以外的段一字不差；`lines` 走 `patch::verify_change` 再看新段的样式和分节。
- **域**：核对过了、文档里有域时重算全文（`fields::after_edit`，§12.15），区块重复出来的 `SEQ` 题注接着编号，结果列出改了的域（`data.fields`）。

### 12.14 脚注、尾注：`word_note`（`src/notes/`、`src/tool_note.rs`）

1.2.0 第 12 期，细则见 `decisions/0023`。

- **`ops`** 每项 `add`（`para`、`starts_with`、`text`，可加 `after` / `before`、`occurrence`）、`edit`（`note`、`text`、`was`）、`delete`（`note`、`was`）；`kind` 是 `footnote`（默认）或 `endnote`。`note` 是 `word_read` 的「脚注 N」，结果另给 Word 显示的号 `shown`（跳过自定义标记，照编号格式写）。
- **加**在正文和表格格子的段里，照第一条脚注的格式写；没有部件、样式、`footnotePr` 就补上。**改**整条换字；**删**连正文里的引用 run。文本框、内容控件、有修订的不改（`not_editable`），打架的整次 `bad_range`。不写成修订。
- **`NOTEREF`**：加删了脚注、文档里有 `NOTEREF` 时，两层核对过了再重算全文（`fields::after_edit`，§12.15），结果列出改了的域（`data.fields`）。
- **核对**：`patch::verify_change`，再走 `notes/check.rs`：正文每段的字、引用个数、部件里的条数、没动的每条原文、新写的字和标记、孤儿、新部件的关系和内容类型。不过报 `verify_failed`。

### 12.15 域重算（`src/fields/`）

1.2.0 第 12 期，细则见 `decisions/0024`。

- **重算**（`fields::refresh`）：按文档顺序（脚注尾注里的按引用它的位置，兼容副本照正本）算 `SEQ`（`\r` `\s` `\c` `\h` `\n`，`\*` 的数字格式和大小写，简单的 `\#`）、`STYLEREF`（章号取标题的自动编号）、`REF`（书签里的字；`\n` `\r` `\w` 取编号，`\p` 上方下方）、`NOTEREF`（照 `footnotePr`）。只换结果那段 run 的字，格式照结果第一个 run，域代码不动；结果本来就对的逐字节不动。`PAGEREF`、`PAGE`、`NUMPAGES`、`TOC` 这类要排版的列进 `pending`。
- **核对**（`fields::check`，roxmltree 另读一遍）：除了域的结果每段一字不差、域代码一个不少，结果只在说好的几处变，算了的 `SEQ` 等于自己数的号，只取字的 `REF` 等于书签里的字。不过报 `verify_failed`。
- **接进写工具**：`word_table`、`word_image` 加删了带域的题注，`word_math_edit` 加删了 `SEQ` 域，`word_note` 加删了被 `NOTEREF` 指着的脚注，`word_fill` 填了带域的文档，`word_ref` 每次，写好以后对新文件重算全文（`fields::after_edit`），结果里列出改了的域（`data.fields`）；重算核对不过时交回没重算的文件，提醒用 `word_update` 借 Word 更新（§12.17）。
- **给 `word_ref` 的零件**：`put_field`（段内第几个字前插一个空结果的域）、`wrap_bookmark`（包书签）、`check_name`、`ref_name`（隐藏的 `_Ref` + 9 位数字）、`ref_code`、`noteref_code`、`bookmarks`；`insert` 把它们串起来再重算，是用法的示范。用法在 `src/fields/mod.rs` 开头。

### 12.16 题注、书签、交叉引用、超链接：`word_ref`（`src/refs/`、`src/tool_ref.rs`）

1.2.0 第 12 期，细则见 `decisions/0025`。

- **`ops`** 每项一种：`caption`（`table` 或 `image`、`title`，可加 `label`、`position`、`style`）、`delete_caption`（`para`、`was`）、`bookmark`（`para`、`starts_with`、`name`，可加 `text`、`occurrence`）、`delete_bookmark`（`name`）、`cross_ref`（`para`、`starts_with`、`to`、`show`，可加 `after` / `before`、`hyperlink`）、`link`（`para`、`starts_with`、`text`、`url` 或 `bookmark`，可加 `tooltip`）、`edit_link`、`delete_link`（`link` 是 `word_outline` 的「超链接 N」）。
- **题注**交给 `caption::build_in`（§12.12），**交叉引用**照 Word：题注的「标签+编号」外包隐藏书签 `_Ref…`（已有就用），插 `REF`；书签插 `REF`；脚注的引用外包隐藏书签，插 `NOTEREF`；上方下方 `REF \p`、页码 `PAGEREF`（先写「?」）。插完、删完重算全文（§12.15）。**超链接**套「超链接」字符样式，没有就补；网址加外部关系，没人用的旧关系去掉。
- 只改正文和表格格子里的段；文本框、页眉页脚、脚注、有修订、内容控件里的 `not_editable`，打架的整次 `bad_range`。
- **列出**归 `word_outline`（`refs::outline_sections`）：「题注」「书签」（隐藏的只给个数）「交叉引用」「超链接」，没有的不列。
- **核对**：`patch::verify_change`，重算以后再走 `refs/check.rs`（`refs/walk.rs` 另读一遍）：去掉域以后每段的字，书签成对不重，新引用指着在的书签、结果等于书签里的字 / 上方下方 / 自己数的号，新 `SEQ` 的号，超链接的字和目标、外部关系，别的部件逐字节一样。不过报 `verify_failed`。

### 12.17 借 Word 更新：`word_update`（`src/update/`、`src/tool_update.rs`，Mac）

1.2.0 第 13 期，细则见 `decisions/0027`。

- **借 Word**：和 `word_pages` 同一套（core 的槽位、打开前关提示、去掉 `w:updateFields`、错误种类 `pages::from_office`）。Word 按「故事」更新正文、脚注尾注、文本框、
  页眉页脚里的域：题注编号 → 目录和图表目录 → 别的域 → 目录页码（每个域只问种类，不读代码）；会弹框、读别的文件、引文插件的域和超链接不更新。数页数、字数、每节最后一页，存成 .docx。
  脚本 600 秒，收 `Cancel`。`update::Word` 可换（本机 `LocalWord`，测试 `fake::FakeWord`）。
- **只搬结果**（`graft.rs`）：部件按关系配对，最外层的域按归一化代码做最长公共子序列配对。目录（和跨段的域）整块换成 Word 的段，别的域只换结果 run；
  Word 的写法改回原件的（样式按名字对 id、原件没有的样式补上，前缀照原件，去掉 Word 自己的书签和 `w14` id，`w:sectPr` 换回原件的）；新目录指向的标题
  在原件里用现成的 `_Toc` 书签或补一个。对不上的不搬，列进 `skipped`（部件、段号、代码、原因）。页眉页脚里每页不同的（`PAGE`、`NUMPAGES`、`STYLEREF`……）
  不搬；`skip`（默认日期时间）不搬。没搬任何东西时交回原件的字节。
- **核对**（`check.rs`，roxmltree）：没动的部件逐字节一样；目录块以外的段落、域代码、最外层的域个数不变；结果只在搬的地方变；书签只多不少、多的正好是补的。
  不过报 `verify_failed`。引擎自己算得了的域（`fields::refresh`）和 Word 的比，不一样的写进提醒，照 Word 的搬。
- **转格式**：.doc、.rtf、.odt 让 Word 先原样存一份 .docx 当底，更新后的搬到底上；带宏的 .doc 报 `unsupported`。.docm 这类交给 Word 的副本去掉宏，搬回去的是原件。

| 参数 | 说明 |
| --- | --- |
| `file` | .docx 一类，也收 .doc、.rtf、.odt |
| `what` | `toc`、`fields`；不写都做，`[]` 只数页数（不交文件） |
| `skip` | 不搬的域种类；默认 `DATE`、`TIME`、`PRINTDATE`、`SAVEDATE`、`CREATEDATE`、`EDITTIME`，`[]` 都搬 |
| `name` | 默认和原文件同名（转格式的换成 .docx） |
| `check_only` | §12.11 |

结果：`text`「改好了「名字」：借 Word 更新了 N 个目录、M 处域的结果，一共 P 页（Word 数的）……」；`data`：`pages`、`sections`（`section`、`pages`、`last_page`）、
`words`、`tocs`（`part`、`para`、`code`、`paras_before`、`paras_after`、`entries`）、`fields`（`part`、`para`、`code`、`before`、`after`）、`skipped`（`part`、`para`、`code`、`why`）、
`same`、`kept`、`per_page`、`bookmarks`、`styles`、`converted`、`warnings`，加 §12.11 的 `items`。错误：`not_docx`、`damaged`、`locked`、`app_missing`、`automation_denied`、
`word_busy`、`word_stuck`、`word_failed`、`verify_failed`、`unsupported`（非 Mac、带宏的 .doc、Pages）。
