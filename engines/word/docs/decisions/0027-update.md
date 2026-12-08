# 0027 借 Word 更新：`word_update` 让 Word 更新目录和域，只把结果搬回原件

2026-12-09，agent-engine 1.2.0 第 13 期。站主定方向（开工时），做法本机 Claude 定。代码在 `src/update/`（`mod.rs` 流程、副本、转格式；
`word.rs` 借 Word 的脚本；`scan.rs` 按字节位置扫段落、域、书签；`graft.rs` 配对、搬；`frag.rs` 把 Word 的一截 XML 改成原件的写法；
`check.rs` 独立核对；`fake.rs` 测试用的假 Word）、`src/tool_update.rs`（工具外壳）。测试在 `tests/update.rs`，借 Word 的在
`tests/word_app.rs` 的 `word_updates_fields`，真实副本在 `tests/real.rs` 的 `real_update_transplant`。

## 站主定的

- 新工具 `word_update`：借本机 Word 更新目录（含图表目录 `TOC \c`）、页码和所有域，数页数；.doc、.rtf、.odt 顺便转成 .docx。
- 借 Word 走 core 的槽位；对话框不能挡住，卡住的照 core 的时限报错。
- 只把**结果**搬回原件：目录整段换成 Word 新写的段，别的域只换结果的 run，别的逐字节不动；对不上的不搬、列出来。
- 搬完独立核对（roxmltree），不过报 `verify_failed`、不交文件。
- 引擎自己的 `fields::refresh` 不在这之后再跑；它算得了的几种和 Word 算的比，不一样的写进提醒。
- 参数：`file`、`what`（`toc`、`fields`，不写都做，`[]` 只数页数）、`skip`（默认日期时间这类）、`check_only`、`name`。

## 做法

- **借 Word**（实测过的 AppleScript，`word.rs`）：
  - 打开之前把 `display alerts` 设成「不提示」、做完改回原值（和 `word_pages` 同一个做法，`decisions/0026`）；副本去掉 `w:updateFields`。
    文档里关掉 `track revisions`（不然更新会记成修订）。
  - 域按「故事」走：`get story range d story type <种类>` 拿正文、脚注、尾注、文本框、六种页眉页脚，`next story range` 接着走
    （走到头时交回的是「没定义」，要 `try` 里 `get` 一下才认得出）；每个域 `update field`。变量名 `st` 是保留字，不能用。
  - 每个域只问种类（`field type`）再 `update field`，不读域代码：一个域一次 Apple Event 要几十毫秒（75 页的论文一次约 70 毫秒），
    头一版每个域读代码、走三遍，一份 270 个域的论文要 285 秒。一次拿全部种类（`field type of every field`）实测时有时无，不用。
  - 次序：题注编号（`SEQ`）→ 目录和图表目录整个 `update`（`table of contents`、`table of figures`，一次一个）→ 别的域 →
    目录页码 `update page numbers`。头一版「别的域一遍、目录、别的域一遍」时，排在题注前面的交叉引用拿到的是旧编号，
    再借 Word 更新一遍还会变；照现在的次序一遍就稳。
    副本里没有 `SEQ` 的（引擎先看一遍域代码）跳过头一遍，别的域那一遍连 `SEQ` 一起更新。
  - 不更新、不搬：会弹框、读别的文件或联网、引文插件、超链接（`ASK`、`FILLIN`、`ADDIN`（Zotero）、`INCLUDETEXT`、`INCLUDEPICTURE`、`INCLUDE`、
    `LINK`、`DDE`、`DDEAUTO`、`DATABASE`、`IMPORT`、`AUTOTEXT`、`AUTOTEXTLIST`、`MACROBUTTON`、`GOTOBUTTON`、`PRINT`、`EMBED`、`HYPERLINK`）。
  - 页数 `compute statistics d statistic statistic pages`（先 `repaginate`），字数 `statistic words`，每节最后一页
    `get range information (text object of section i of d) information type active end page number`。
  - 存：`save as d file name <槽位里预留的路径> file format format document`。转格式时先原样存一份当「底」（文档随之改名，两个名字都交给槽位，
    出错、用完都能按名字关掉），更新后再存一份。
  - 时限：脚本 600 秒（`with timeout of 580 seconds`），收 `Cancel`。错误照 `word_pages` 的那一套（`pages::from_office`）：`word_busy`、
    `word_stuck`（多半停在对话框上）、`word_failed`、`app_missing`、`automation_denied`；非 Mac `unsupported`。
- **Word 存的文件和原件不一样的地方**（实测，搬之前要抹平）：样式 id 按英文改名（中文 Word 的 `a`、`1`、`11` 变成 `Normal`、`Heading1`、`TOC1`）；
  `instrText` 拆成几个 run；`fldSimple` 改成复杂域；`_Toc` 书签全部重建（实测一份论文删了 25 个、加了 26 个）；加 `w14`、`w15` 的元素和属性；
  域出错时写英文（「Error! Reference source not found.」）；`SEQ \h` 写空结果。
- **配对**（`graft.rs`）：部件按关系配（正文；脚注、尾注；页眉页脚按「第几节、页眉还是页脚、哪一种」）。每个部件里最外层的域按顺序、按归一化的
  域代码（空白合并）做最长公共子序列；没配上的列进「没搬的」（部件、段号、代码、原因）。
- **目录**（和跨段的域）整块换：两边各自从开始的段到结束的段。要求：不套在表格、文本框里，开头结尾在同一层；目录所在的段里目录以外的字两边一样；
  字一样的不换（算「一样」）。原件块里的书签这类标记，在第一个字前的放回开头、最后一个字后的放回结尾；夹在中间的：另一头在块外的挪到
  靠那一头的边上，两头都在块里、中间没字的（空书签）放回开头，别的（书签里夹着目录的字、批注范围）不搬。原件块里夹着图片、文本框的不搬
  （实测：模板里锚在目录最后一段的批注框，Word 更新目录时连框删掉）。块里的分节属性
  （`w:sectPr`，常见于目录最后一段带着分节符）换回原件的那一份（页眉页脚的关系引用是原件的）。
- **目录指向的书签**：Word 新目录的 `w:anchor` 指向它新建的 `_Toc` 书签。按段落对照（去掉目录块后的段落键做最长公共子序列）找到原件里对应的标题段：
  那一段已有 `_Toc` 书签就把新目录里的名字换成它（先挑旧目录指着的）；没有就在那一段插一个新书签（id 接着原件的编）。页眉页脚、脚注里的目录
  指向原件没有的书签就不搬。
- **一段里的域**只换结果那几个 run：分隔符和结束符各自单独一个 run、在同一段同一层；原件那段结果有修订、套着的域代码两边不一样的不搬。
- **改成原件的写法**（`frag.rs`）：前缀按命名空间照原件；原件没声明、Word 标成可忽略的元素和属性去掉；`w14:paraId`、`textId` 去掉（免得和原件重）；
  样式按**名字**换成原件的 id，原件没有的（如「toc 3」「Hyperlink」）照 Word 的定义补进原件 `styles.xml` 的末尾；Word 的书签、批注范围、
  校对标记去掉。碰到脚注尾注批注引用、图片和嵌入对象、修订、自动编号、关系引用的不搬（原因写进「没搬的」）。
- **页眉页脚里每页不同的**（`PAGE`、`NUMPAGES`、`SECTIONPAGES`、`SECTION`、`STYLEREF`）不搬，计数 `per_page`：Word 存的只是某一页的值
  （实测「致 谢」的页眉存成了「1 引言」），搬回去反而错；Word 打开时自己按页算。
- **`skip`**：默认 `DATE`、`TIME`、`PRINTDATE`、`SAVEDATE`、`CREATEDATE`、`EDITTIME`（一更新就变成今天），计数 `kept`；写 `[]` 都搬。
- **核对**（`check.rs`，roxmltree 另读一遍）：部件集合一样，没动的部件逐字节一样；样式部件只多了插进去的 `w:style`；动过的部件里，目录块以外的段落
  （去掉域结果后的键）、域代码、最外层的域一个不少、一个不多；结果只在搬的地方变；原有书签都在，多出来的正好是计划加的。没搬任何东西时交回原件的
  字节（不重新打包）。
- **和引擎自己算的比**：`fields::refresh` 算得了的 `SEQ`、`REF`、`NOTEREF`、`STYLEREF` 和 Word 搬回来的比，不一样的写进 `warnings`（最多 10 条，
  两边都是出错文字的不算）。照 Word 的搬。
- **转格式**：.doc、.rtf、.odt 没有原件可搬，Word 先原样存一份 .docx 当底，更新后的照样搬到底上；交的是搬好的整份（`data.converted`），读回来要有段落。
  带宏的 .doc（OLE 目录里有 `Macros` / `_VBA_PROJECT`）不交给 Word，报 `unsupported`。
- **宏**：.docm、.dotx、.dotm 交给 Word 的副本去掉 `vbaProject.bin`、`vbaData.xml` 和指着它们的关系，主部件类型改成普通文档；搬回去的是原件的字节，
  宏照样留着，名字和类型不变。
- **Word 可换**：`update::Word` trait；本机 `LocalWord`，测试 `fake::FakeWord`（feature `samples`）：照 `fields::refresh` 算、页码写死，目录照标题重写，
  顺便像 Word 一样改样式 id、拆域代码、`fldSimple` 改复杂域、重编书签、声明 `w14`。工具包用哪一个是进程里的开关（`use_fake_word`），清单的例子不装 Word 也能跑。

## 本机 Claude 定的

- 页眉页脚里每页不同的域不搬（见上）。
- `HYPERLINK` 也不更新、不搬（结果就是链接的字；Word 存回来时代码的写法会变，搬不上反而多一条「没搬的」）。
- 补进原件的样式在报告里写 id（`TOC1`、`Hyperlink`）。
- 结果的文字：「改好了「名字」：借 Word 更新了 N 个目录、M 处域的结果，一共 P 页（Word 数的），第 1 节到第 2 页……」，接着每个目录换前换后几段
  和前 8 条、变了的域前 20 处、没搬的前 20 处、按 `skip` 没搬的、每页不同没搬的、加的书签、补的样式、提醒；末尾提醒段号是更新之前的。
- `what: []` 只数页数：不存文件，结果只有 `pages`、`sections`、`words`，没有附件。
- `data` 不带 `items` 之外的大字段；逐段对照照 §12.11（以搬之前的原件为准，转格式的以 Word 存的底为准）。

## 没做的

- 原件块里夹着目录的字的书签、批注范围（如目录和「目录」二字在同一段、二字上叠着几十个旧 `_Toc` 书签）；块里有图片、文本框的；
  结果里带图片、脚注引用、自动编号的目录或域。都列在「没搬的」，原件那几处照旧。
- 速度：一个域一次 Apple Event（几十到一百多毫秒），几百个域的论文要一两分钟。没有 `SEQ` 的省掉头一遍。
- `SEQ \h` 这类 Word 写成空结果的（原件有结果、Word 没有分隔符）：列在「没搬的」。
- 页眉页脚里的 `STYLEREF`、`PAGE` 按页的值（Word 显示时自己算）。
- Pages 文稿：请用户先导出成 .docx。
- 打开时更新域的设置（`w:updateFields`）：原件里有的照留，只是不交给 Word。

## 验收

- `tests/update.rs` 15 个（假 Word）：目录和域的结果搬回、别的部件逐字节一样；补原件没有的目录样式；Word 改写了代码的域列进「没搬的」；
  页眉页脚（每页不同的不搬、`REF` 照搬）；目录最后一段带分节符的留原件的 `sectPr`；`skip` 默认留日期；只更新目录或只更新域；`what: []` 不交文件；
  核对拦下 4 种改坏的输出；.doc / .rtf / .odt 搬到 Word 存的底上；不收的输入；带宏的文档交给 Word 时去掉宏、交回的留着；目录里夹着图的不搬；
  跨目录边上的书签、空书签留着，书签里夹着目录的字的不搬。清单的例子在 `tests/tools.rs` 里用假 Word 跑过。
- `real_update_transplant`（`#[ignore]`，release）：44 份真实 .docx，25 份有目录、搬了 27 个目录；Word 原样交回时交回的逐字节就是原件，
  目录页码改过的只有目录那几段变、别的部件逐字节一样；约 8.5 秒。
- `word_updates_fields`（借本机 Word，`#[ignore]`）全过，一共 742 秒（每份更新两遍，第二遍要什么都不变）：

  | 文件 | 页数 | 结果 | 头一遍 |
  | --- | --- | --- | --- |
  | 过期的样本 | 2 | 目录 2→4 段、24 处域（交叉引用、题注、脚注引用、出错的引用）、`NUMPAGES` = 页数；`SEQ \h` 没搬 1 处 | 4 秒 |
  | 论文终稿 | 48 | 目录 29→27 段（真的更新了），加 1 个书签 | 8 秒 |
  | 学校模板（华科） | 45 | 目录 41 段换上、96 处域一样 | 18 秒 |
  | 学校模板（南开） | 37 | 目录 56 段换上 | 14 秒 |
  | 学位论文（微博） | 75 | 目录没搬：书签里夹着目录的字；38 处域一样 | 80 秒 |
  | 学校模板（国科大） | 45 | 正文目录 65 段换上；图、表目录没搬（夹着批注框） | 145 秒 |
  | 规范 1（.doc） | 10 | 转成 .docx，191 段 | 5 秒 |
  | 规范 2（.doc） | 12 | 转成 .docx，392 段 | 7 秒 |

  每份第二遍都是目录 0、域 0（一遍就稳）。跑完 Word 里没留文档。
