# 0023 脚注、尾注：`word_note` 加、改、删

> `word_note` 的 `kind` 1.2.0 第 15 期改叫 `in`，见 `0031`。

2026-12-08，agent-engine 1.2.0 第 12 期。站主定两样（开工时），其余本机 Claude 定。代码在 `src/notes/`（`mod.rs` 定位、写出、核对的第一道，`number.rs` 显示的号，`check.rs` 独立核对）、`src/tool_note.rs`；样本在 `src/samples/notes.rs`。

## 站主定的

- **第 12 期三个新工具之一**：`word_note` 只管加、改、删脚注和尾注；列出仍归 `word_read`（「脚注 N」）。
- **引擎重算域的结果**：插、删脚注以后，指着脚注的 `NOTEREF` 显示的号由引擎按新的号重算（第 12 期共用的 `fields::after_edit`，`decisions/0024`），不用请用户按 F9。

## 做法

- **编号**：「脚注 N」和 `word_read` 一样，按正文里引用第一次出现的先后数，自定义标记的也占号；脚注、尾注各算各的。结果另给 `shown`（Word 里显示的号）：跳过自定义标记的和删除修订里的，照 `footnotePr` / `endnotePr` 的 `numFmt`、`numStart`、`numRestart`（`settings.xml` 的，分节的 `sectPr` 里有就照分节的）写。
- **加**（`add`）：`para`、`starts_with` 定段，`after` / `before` + `occurrence` 定字，都不写放段末。落在 run 中间就切开（`patch::put_at`，两半照抄原来的 `rPr`）。引用 run 是「脚注引用」字符样式 + `w:footnoteReference`；脚注本身照文档里第一条脚注抄段落格式和标记 run 的格式，第一段开头是 `w:footnoteRef` 和一个空格（字本身以空白开头就不再加），`\n` 分段。新 id 比部件里和正文引用里的都大。
- **没有部件就新建**：`word/footnotes.xml`（被占了就另起名），带 id -1、0 的分隔线和接续分隔线，补正文的关系、内容类型，`settings.xml` 里补 `footnotePr`（只列 -1、0，照 `CT_Settings` 的先后插）。样式「脚注文本」「脚注引用」（尾注同）按名字（中英文）或 id 认，没有才补，只补这次用到的那几个。
- **改**（`edit`）：整条换字。保留脚注元素的开头标签、第一段的段落格式和标记 run，字的格式照原来第一个字的 run。`was` 对不上报 `para_mismatch`。
- **删**（`delete`）：正文里的引用 run 和脚注一起去掉；run 里只有引用就整个 run 去掉，自定义标记连标记的字。引用被 `NOTEREF` 书签包着的照删，提醒那处会显示「错误！未找到引用源」。
- **一批**：都按改之前的文档定位；同一条脚注两处改动、两处改到同一块字节整次 `bad_range`；别的一处不行照做其余的（`rejected`）。
- **提醒**：插在中间、删了中间的，后面的显示号 Word 会自己顺延或往前补，不用改；编号变了要重新 `word_read`；文档里有 `NOTEREF` 又加删了脚注时，两层核对过了再重算全文（`notes::renumber`），结果列出改了的域（`data.fields`）。重算放在核对之后，核对比的还是没重算的字节，所以 `verify_change` 和 `check.rs` 不用为域结果放宽；重算有自己的核对，不过时交回没重算的文件并提醒 F9。删了被指着的那条时，重算算不出，那处留着原来的字（提醒说 Word 更新后会显示错误）。
- **核对**：先过 `patch::verify_change`（正文每段的字除了标记一字不差、没说好的部件逐字节一样、元素个数的差和片段数出来的一样）；再走另一条路（`notes/check.rs`，roxmltree 只读新文件）：说好的部件以外逐字节一样；正文段数、每段的字（引用和自定义标记不算）不变；每个 id 的引用个数加的 1、删的 0、别的不变；部件里条数正好增减，没动的每条原文一字不差，加的、改的读回来每段的字就是说好的、第一段有标记，id 不重；没有新的孤儿（引用了没有的、有了没引用的）；新部件有分隔线、关系、内容类型。不过报 `verify_failed`。

## 本机 Claude 定的

- 参数名：`op`（`add` / `edit` / `delete`）、`kind`（`footnote` 默认 / `endnote`）、`para`、`starts_with`、`after`、`before`、`occurrence`、`text`、`note`、`was`。一次最多 100 处，脚注的字最长 5000 字。
- 补的样式照英文版 Word 的默认：脚注文本 `snapToGrid 0`、段后 0、单倍行距、9 磅；脚注引用上标。新 id 先用 `FootnoteText` 这类，被占了加数字。
- **不加**的段：文本框里（Word 本身不让）、内容控件里、有修订的段、`patch::locate` 标了不能改原因的段（目录这类；空段、只有图片或公式的段、表格里的表格照加）、不在正文或表格格子里的（页眉页脚、脚注里）；跨段的域里面不放。
- **不整条换字**的脚注：里面有域（引文、交叉引用）、超链接、书签、图片或对象、表格、公式、内容控件、批注、另一条脚注的引用、修订。改几个字让模型用 `word_edit`。
- **不删**的：正文里引用了不止一次的、引用在文本框或修订里的、引用所在段有修订的、脚注里有批注（删了批注部件里剩孤儿）或修订的、引用写法少见（不在 run 里、自定义标记的 run 里夹着别的）。
- 每页重新编号（`eachPage`）的 `shown` 算不出，给 `None`；每节重新编号的按节算。
- 新建的部件只声明 `w`、`r` 两个命名空间（里面只有这两种元素）。
- `word_read` 读脚注只认 `word/footnotes.xml`、`word/endnotes.xml`；`word_note` 按关系找部件，找不到才用这两个名字。真实文件里没见过别的名字，`read.rs` 没跟着改。

- **编号格式只认分节里的**（借 Word 实测，主会话 2026-12-08 改）：只写在 `settings.xml` 的 `numFmt` Word 不管、照样显示阿拉伯数字，`shown` 也不看它；`notes-circled` 样本改成写在 `sectPr` 里。

## 没做的

- 写成修订（`track`）；要先看用 `check_only`。
- 在文本框、页眉页脚、脚注里加脚注；改分隔线；把脚注改成尾注；改编号格式（归 `word_style` 以后的事）。
- 尾注放在节末还是文末（`endnotePr` 的 `pos`）不管，照文档原来的。

## 验收

- `tests/notes.rs` 15 个、`notes` 模块的单元测试 9 个（核对拦得下写错的字、丢了的引用、删剩的脚注、正文变了、没动的脚注变了）、`tests/tools.rs` 跑清单的 7 个例子；`tests/word_app.rs` 的 `the_note_files_for_word_build` 造得出四份。
- `real_notes`（`tests/real.rs`，release，真实副本只读）：44 份上加脚注、加尾注、改第一条、删最后一条，做成 96 次、没做 0 次、核对不过 0 次，最慢约 2.2 秒；改好的几份存 `local/tmp/word/notes/`。
- 借 Word 打开（`word_opens_edited_notes`，数脚注、尾注条数和引擎读的比）还没跑，主会话最后串行跑。
