# engine-word 设计稿

只写现状和代码里不容易看出的约定。参数、结果、错误种类、每种 op 的规矩和例子以 `tools/*.json`（`details`）为准；各模块怎么做写在它的文件开头；接线见 `docs/toolkit.md`；为什么见 `docs/decisions.md`。节号、节名有代码和别的文档指着，不重排。

## 0. 边界

底子（包、XML 树、原字节写回）、读的编号、排版和核对从 Pith 的 docx-engine 搬来；给模型读的写法和润色写回从 Pomelo 搬来。不在引擎里的见 `docs/decisions.md`「范围和边界」。

## 1. 工具

一个工具要么只看、要么改：批注、修订、脚注由 `word_read` 列；图片、题注、书签、交叉引用、超链接由 `word_outline` 列；公式由 `word_math` 列。写工具都收 `check_only`，结果都带逐段对照（§12.7）。有哪些见 `docs/toolkit.md`「有哪些工具」。

## 2. Rust 接口

全部同步；长任务收 `Cancel`。工具包 `tools::toolkit()` 建在各模块的公开接口上。

- `Display` 一句中文，只带部件名、不带路径；解析器原话在 `detail()`。
- 从 Pith 搬来的模块（`package`、`xml`、`outline`、`plan`、`verify`、`spec`、`format`、`structure`、`checks`、`report`）名字和 JSON 字段不改。
- Rust 请求类型的字段名和工具参数的 JSON 名不全一样（JSON 照「X N」改过名，Rust 没改），自己拼 JSON 的照清单写。

## 3. 中性文档和生成

App 交 `neutral::Doc`（JSON 写法见 `tools/schemas/neutral-doc.json`），写成真样式、真编号、真目录域的 .docx；Markdown 先转成中性文档。

- **样子**：引擎只自带「素净」；App 交 `Look`，或交模板 .docx（用它的样式、编号、主题、页面、页眉页脚，样式按内置名对上，缺的用素净补，编号接在模板后面）。
- **图片**由 App 交字节，和 `word_image` 一样处理（§12.5）。
- **公式**不算字（`plain` 不含）。块 `math` 只在块的位置，Markdown 里列表项、引用、脚注里的 `$$…$$` 降成行内公式。没有公式的文档不声明 `xmlns:m`，输出一字不差（对照测试）。

## 4. 读的编号和 find 的位置

- **Strict Open XML**：打开时映射成常规写法，只读工具都能用。写回只对不含样式、设置等附属部件且正文只用基础标记的最简形态成立；Word「另存为 Strict」出的常见 .docx 写回报 `unsupported`。
- **段落编号**：正文里每个 `w:p` 按文档顺序从 1 编号，表格、文本框里的也编，和 Pith `outline` 的 `index` 一致。脚注、尾注、页眉页脚、批注各自从 1 编。
- **「读」的写法**：每段一行「[编号]（说明）文字」；格式标记是 Markdown 的 `#`、`-`、`**`、`*` 加 `<u>`，字面的 `*` 写成 `\*`，行内公式 `$LaTeX$`。
- **不能改**：整段不能改（`fixed`）的是目录、参考文献表、页码、跨段的域、整段在内容控件里的、带修订的、独立公式段；段内的引文、交叉引用、题注编号、超链接、日期、插件的域和内容控件只锁里面的字（`locked`）。
- **纯文字**（`plain`）：域代码、删除的字、公式不算，插入的算。稳定编号 `key`（engine-core `stable_id`）按这一段纯文字算。
- **位置**：`WordLoc` = 容器 + 段号 + `key` + 标签 + 段内第几个 Unicode 字符（从 0 起）。

## 5. 润色写回

做法见 `src/edit.rs`、`src/edit_track.rs` 开头，哪些能改见 `word_edit` 的 `details`。

- **带行内公式的段**：公式是段里不能动、不占字的一处。新文字写 `$…$` 按记号对位，不写按两边的字对位，拿不准的不改；这种段写不了字面的 `$`、不整段删。独立公式、嵌入对象、段里本来有 `$` 的段整段不能改。
- **写成修订**拒绝：原来带修订的段、表格前和文档末尾的段整段删、段末带分节符的段后面加段、注音这类套着的结构。
- **核对**：直接改的用「读」读回比；写成修订的另走一条只用 roxmltree 的路，「全部接受」= 要改成的、「全部拒绝」= 原文。

## 6. 排版

- 从 Pith 搬来。规范没写新补的几样、也没有带自动编号标题的目录、被固定行距压住的图时，排出的文件、报告、核对和搬来时逐字节一样（`format_baseline`、`real_format`）。
- **双面对称页边距**（`page.mirror_margins`）是整份文档一个开关（`settings.xml` 的 `w:mirrorMargins`）：`pgMar` 照旧写 left、right，Word 当内侧、外侧用，偶数页对调；装订线另加在内侧。版心宽不变，靠版心宽算的（目录、公式的制表位）不用管它。
- **排版前后的段号**：`Report::para_map`（`ParaMap`）。排版只有目录会加减段落，所以只记目录那几处；更新的目录整批重写，旧条目都算删掉、新条目都算插进，不逐条对。自己调 `apply_with_plan` 的，写出后可再调 `verify::check_para_map` 核对（`run` 已经核对）。
- 新补的（规范、计划只加可选字段，独立核对在 `verify::extras`）：目录、编号公式靠右、四线表、表注、脚注分隔线。各自认什么、不认什么见 `docs/decisions.md`「排版」。编号公式借 Word 导出量过：编号贴版心右边、公式中线在版心中线上。
- 有嵌入式图片（含 VML、OLE 公式的预览图）的段，生效的行距是固定值就在这一段写成同样磅值的「最小值」，标题、题注、格子里的一样；浮动的不算。核对另推一遍每段生效的行距。
- `word_style` 只改样式和页面，只清和这次改的项冲突的直接格式。设固定行距会裁掉图（图比一行高，连跟着继承的样式）时照样设，不替用户改行距，只提醒、建议「最小值」。

## 7. 字数

`wordcount` 和 Word「字数统计」（不勾文本框、脚注尾注）一字不差，规矩写在它开头。自动编号怎么数在 `numbering`（字数、题注章号、域重算、目录条目共用）。`word_count` 摘要字数默认照搬来的算法，`method: word` 照这里的。

## 8. 样本和真实文件

生成的样本在 `src/samples/`（feature `samples`），旧代码的对照在 `tests/fixtures/baseline/`；真实文件见 `CLAUDE.md`「真实文件」，命令见 `README.md`。

## 9. Mac 专属

有哪些见 `CLAUDE.md`「Mac 专属的」，借 Word 的见 §12.6、§12.16，没装、没权限时报什么见清单的 `errors`。

## 10. 核对的办法

每个写工具写出前独立核对，不过报 `verify_failed`、不交文件：

- **另一条路**：核对用 roxmltree 自己读新旧两份，不调写入的代码。
- **该不变的逐字节不变**：说好的部件和段以外一字不差，域代码、书签、修订这类元素个数正好是说好的增减。
- **改了的读回来比**。
- 单元测试把写出的文件故意改坏，核对要拦得下。

## 11. 还没定的

做不做、怎么做都要站主定；已知局限见根 `ROADMAP.md`「已知局限」。

- **公式编号和交叉引用**：`word_math_edit` 的编号是公式里的字（`\tag`），不进 `SEQ` 计数，混用会重号（只提醒）；`word_ref` 指不了公式。要改得把编号写成域、给公式包书签，并借 Word 验。
- **对比的格式差别**：只进清单，不写成 `w:rPrChange` / `w:pPrChange`；旧稿多的表格行不插回。要借 Word 验。
- **`word_update` 搬不了的**：目录块里夹的书签、批注范围、文本框，页眉页脚里每页不同的域，`HYPERLINK`。
- **英文界面的 Word**：目录域 `\t` 写的是样式名，中文样式名（「标题 1」）英文界面的 Word 不认，更新出来少几条；自定义样式在英文界面认不认没验。
- **目录编号格式**：天干超过 10、大写中文数字 10 起这类写不准的编号不写进条目。

## 12. 写工具

### 12.1 共用的规矩

共用代码在 `patch`。

- **位置**：段落用 `para` + `starts_with`（对不上报 `para_mismatch`）；已有对象用「X N」的 N，字段名就是 X（`table`、`image`、`math`、`comment`、`note`、`link`），可加 `was` 核对（`word_table` 的 `delete` 必写）。
- **一次调用的几处都按改之前的文档定位**；同一对象上互相打架的整次 `bad_range`。
- **批量**：除批注（整批原子，§12.3）外，一处不行别的照做（`changed`、`rejected`），全不行报第一处的错误种类；段号变了给 `shifts`。
- **新 id** 不和已有的重；新部件补关系和内容类型；没人引用的媒体部件删掉。

### 12.2 公式：`word_math`、`word_math_edit`（`math`）

- **读写共用一棵树**：OMML ↔ 树 ↔ LaTeX，符号表一份。读不认的元素写成 `\text{?}`、记进 `unsure`，不丢。写只认论文常见的 LaTeX，不认的、会写出不同意思的报 `bad_latex`。
- **读回是规范写法**，和输入可能不同；读→写→再读记号一样。
- **自查**（`math::compile`）写成 OMML 再读回按记号比；查不出 Word 里的样子，靠用例表和借 Word 打开（`tests/word_app.rs`）。
- **编号**：写成 Word 自己的写法（方程组 + `m:maxDist`，行末 `#` 后是编号）；半角括号里只有数字和点的读回 `\tag{…}`，其余当正文字（`\tag*{…}`）。`auto` 接前一个编号公式，隔了一级标题换章号。读和排版认的编号写法一样多（同一段、下一段、表格、中间有字、点线、`#`）。编号是域的拒绝改。
- **不改**夹着书签、超链接的（别的见 `details`）。

### 12.3 批注：`word_comment`（`comments`）

- **编号**「批注 N」按正文里引用的先后，正文没引用的接着往后编。
- **部件**按 `document.xml.rels` 的关系找，关系缺的补上；要哪几个、怎么连见 `src/comments.rs` 开头。
- **能批的**：`quote` 可以切开插入修订、跨过删除修订，匹配只看可见的字；引文、域、内容控件、带格式修订的 run 不从中间切。
- **批量整批原子**在工具层：先逐项计划，任一项失败整批不写附件（Rust 直接调 `comments::apply` 仍逐条）。返回形状见 `docs/toolkit.md`「结果」。

### 12.4 表格：`word_table`（`table_edit`）

见 `src/table_edit.rs` 开头和 `details`。加列总宽不变，删列总宽变窄；新行、新列照抄相邻的时去掉合并、修订、列表编号。

### 12.5 图片：`word_outline` 列出、`word_image` 换插删（`images`）

- 算哪些图、按什么顺序编号见 `src/images/mod.rs` 开头；怎么换插删见 `src/images/edit.rs` 开头。没有图片的文档 `word_outline` 的结果和以前一样。
- **新图**（`incoming`）经 engine-image 的 `office::prepare`（它的 `docs/design.md` §9），自然大小用它交回的，转了什么进提醒。
- **SVG 两个部件**：`a:blip` 指 PNG，`a:extLst` 里的 `asvg:svgBlip` 指 SVG，两条图片关系。换、删时两个都换、都回收，新图不是 SVG 就没有这个扩展；兼容副本（VML）只指 PNG，文本框里的连兼容副本一起换。
- **不改的**：链接的外部图、VML、组合图形里的、带修订的段（`not_editable`）。
- **核对**：§10 之外，重新列出图片，和「改之前 + 说好的改动」逐张比，换的、插的那张另从文件里找 `a:blip`、关系、部件、内容类型（`check::picture`）：原样放的字节和交来的一样，去掉过位置的读不出位置、像素数据一样（`engine_image::verify`）；转过的认得出、方向是正的、宽高比和原图转正后一样；矢量没有脚本、动画、外链。

### 12.6 页图：`word_pages`（`pages`，Mac）

- **借 Word**：和 `excel_pages` 一样走 engine-core 的槽位（core 设计稿 §13）。
- **交给 Word 的副本**（`pages::prepared`）：.docx 去掉 `w:updateFields` 和域上的 `w:dirty`（两样都弹框问要不要更新域，不关就导不出、还挡住后面的），外链图片和远程模板改指不存在的文件，模板改成普通文档，带宏的存 .docm（宏照槽位强制禁用），别的部件逐字节不动；旧格式原样交。
- **页码**是 PDF 的物理页。没装 Word 时用快速查看的第一页缩略图，用 JavaScript for Automation 缩放转格式，不引图像库。

### 12.7 逐段对照和 `check_only`（`preview`、`origin`）

改之前和新文件各读一遍按段对齐，表格先对行再对行里的格子（加行又改格时不串到别的行）；编号会挪的东西不按编号比；样式定义、页面这类不在段里的格式不在对照里。字段和 App 怎么用见 `docs/toolkit.md`「确认卡片」。`word_compare` 例外：`items` 就是改动清单。`check_only: true` 照样生成、核对，不交文件。

### 12.8 修订：读、`word_revise`（`revisions`、`revise`）

- 认哪些、怎么编号见 `src/revisions.rs` 开头，照 Word 怎么接受拒绝见 `src/revise.rs` 开头，做不了的几种见 `word_revise` 的 `details`。文本框里的列出、改不了；批注部件里的不列。
- **核对**：另一条路的「全部接受」「全部拒绝」两种看法（`src/verify/revisions.rs`）。编号分组和写入共用 `revisions::scan`（同一人同一种分错编号查不出）。

### 12.9 对比：`word_compare`（`compare`）

做法见 `src/compare/mod.rs`、`compare/spans.rs` 开头。

- **新稿为底、只比字**，格式差别只记进清单；两份字一样时不出文件（`same: true`）。
- **跨段的域**（目录、参考文献表）：域的结构留在 `w:ins` 外面、只包字。全部拒绝以后每个域盖住的字和旧稿一样，域代码还是新稿的（`warnings` 写明）。配不上的（域是新加的、没了的，结构不在段自己的 run 里）拒绝以后换了边、换到另一个域里的段逐处列进 `warnings`。
- **分页**：`items` 按 `limit` 分，续取用 `after`（绑定两份原文件，同 §12.17 的 `files`），续取不再写修订文件。
- **核对**（看法同 §12.8）：全部接受 = 新稿，连域、公式、图、脚注引用的个数；全部拒绝 = 旧稿（清单里的例外除外，公式照新稿留着、不比）；两边都按每个跨段的域（套着的、挨着的各算各的）比它盖住哪几个字；再用 `revise` 各试一遍，做不了的修订和原因进 `warnings`。

### 12.10 清稿：`word_clean`（`clean`）

见 `src/clean.rs` 开头。先修订后别的，段号报改之前的。隐藏文字按 Word 的开关规则算（直接写的优先，字符样式和段落样式异或）。本来就干净的不交文件。

### 12.11 题注（`caption`）

`word_table`、`word_image`、`word_ref` 共用，见 `src/caption.rs` 开头。插在中间时 `SEQ` 的重算（§12.13），普通字的不顺延、只提醒。

### 12.12 题注、书签、交叉引用、超链接：`word_ref`（`refs`）

见 `src/refs/mod.rs` 开头。同一批里 `add_caption` 写在前面，后面的交叉引用按说法（「表 2」）引用，按段号引用不了。页码 `PAGEREF` 先写「?」交 `word_update`。

### 12.13 域重算（`fields`）

- **重算**（`fields::refresh`）：算哪些、怎么算见 `src/fields/mod.rs`、`calc.rs` 开头。结果写法少见的不改、列进 `pending`；要排版的（`PAGEREF`、`PAGE`、`TOC`）和页眉页脚里的 `SEQ` 不算。
- **接进写工具**（`fields::after_edit`）：写工具动了题注、`SEQ`、被引用的脚注以后对新文件重算全文，改了的域列进 `data.fields` 和 `items`（`follow`）；重算核对不过交回没重算的文件，提醒用 `word_update`。

### 12.14 照模板填：`word_fill`（`fill`）

两种填法（`values`、`lines`）的写法和拒绝什么见 `details`。`{{.}}` 碰到对象、数组，写之前就报 `bad_args`，说出哪个 key 的第几项、该怎么写。

### 12.15 脚注、尾注：`word_note`（`notes`）

「脚注 N」按正文引用先后（和 `word_read` 一样），结果另给 Word 显示的号 `shown`（每页重编的算不出）。没有部件、样式、`footnotePr` 就补上。

### 12.16 借 Word 更新：`word_update`（`update`，Mac）

- **借 Word**：同 §12.6 的槽位和副本处理，次序和脚本的坑见 `src/update/word.rs` 开头。`update::Word` 可换（测试用 `FakeWord`）。
- **只搬结果**（`src/update/graft.rs`）：最外层的域按归一化代码做最长公共子序列配对。目录（和跨段的域）整块换，别的域只换结果 run；Word 的写法改回原件的（样式按名字对 id、命名空间前缀照原件，去掉 Word 加的 id、书签、校对标记，`w:sectPr` 换回原件的）。对不上的进 `skipped`。
- **转格式**：.doc、.rtf、.odt 让 Word 先原样存一份 .docx 当底；带宏的 .doc 报 `unsupported`。交给 Word 的副本去宏，搬回原件所以宏留着。

### 12.17 读回：`word_readback`（`readback`）

`original` 是 Pith 排版时留在 `.pith/` 的原样副本，`file` 是站主稿。只读，交回改动清单、内容指纹和白话摘要；比哪些、每条怎么列见 `details`。

- **修订**：两份都在内存里尝试接受；接受不了或来源对不上时按带修订的原样比，`warnings` 写明。
- **对齐**：沿用 `compare` 的 Myers 和相似度门槛；大间隙用围着主对角线的带内对齐，超预算退回窄带并标「对齐不可靠」。
- **容器**：页眉页脚按节及 default / first / even 分组，缺引用承接上一节；无引用的脚注尾注不比、不进指纹。
- **有效格式**：从文档默认依次叠表格样式、段落样式、字符样式和直接格式。开关属性（加粗、斜体、删除线、隐藏）照 Word 实测：三类样式各取链上最近的声明，和文档默认不同的各反转一次；直接格式是绝对值。表和表格样式都没写 `tblLook` 的当成 `04A0`（真 Word 验过）。主题字体写解析后的名字，主题色算成 RGB。列表认编号实例的覆盖（「重新开始于 1」），不认 `numId` 的值。
- **缩进与表格**：非零字符缩进优先于 twips；有效悬挂字符数不为 0 时左缩进只比字符数（原因见 `docs/decisions.md`「读回」）。表和格按表、格比，改动挂在第一对对上的段上。
- **样式归因**：几百段的共同改动归到链上最上游的样式。
- **续取**：游标的 `files` 绑定两份原文件（算法见 `details`），不符报 `stale_cursor`。
- **内容指纹**（`readback::fingerprint` = `data.fingerprint`，`wfp3:` + SHA-256，前缀变了从原样副本重算基准）：算哪些、忽略哪些见 `details`。
  - 真 Word 原样另存会改写、画面不变的归成一样（拿真实论文另存验过）：没写时间的批注和补成 `1900-01-01` 的；批注起点在段内开头和段间；没写页眉的节和只有一个页眉样式空段的；嵌入对象只纳入预览图和对象种类（OLE 文件每次另存都重写）；SVG 忽略 PNG 预览。
  - Word 另存会抖动的连续量（图片显示尺寸和裁切、表格列宽）不进指纹，清单里带容差比。只拖了这些时指纹不变、`same_content` 为 false。
- **核对**：样本 `src/samples/readback.rs`；真实副本用 `real_readback`；本机 Word 用 `word_resave_reads_back_the_same`、`word_edits_read_back`、`word_toggle_matches_engine`。
