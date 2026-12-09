# 0024 域重算：引擎自己算题注编号、章号、交叉引用的结果，Word 打开就对，不用 F9

2026-12-08，agent-engine 1.2.0 第 12 期。站主定方向（开工时），做法本机 Claude 定。代码在 `src/fields/`（`scan` 认域和书签、
`calc` 算、`check` 独立核对、`write` 插域和书签的零件、`mod.rs` 的 `refresh`），`wordcount::numbers` 给标题的编号，
测试在 `tests/field_refresh.rs`，样本 `samples::build_fields`（`src/samples/fields.rs`）。

## 站主定的

- **引擎重算** `SEQ`、`STYLEREF`、`REF`、`NOTEREF`，写工具在中间加删题注以后不再叫用户在 Word 里全选 F9。
- 页码、目录这类要排版才知道的（`PAGEREF`、`PAGE`、`NUMPAGES`、`TOC`）不算，列出来；第 13 期借 Word 做。
- 只换结果的字，域代码不动；结果没变的逐字节不动；写出前另一条路核对，不过报 `verify_failed`。
- 给 `word_ref`（插交叉引用）留零件：插域、包书签、列书签。

## 做法

- **认**（`scan`）：复杂域（`fldChar` begin / separate / end 加 `instrText`，可以跨 run、跨段、套着）和 `fldSimple`，在正文、表格、
  文本框、脚注尾注、页眉页脚里。按文档顺序走：脚注尾注的内容走到引用它的地方时接着走（每个注只走一次，没被引用的放最后），
  兼容副本（`mc:AlternateContent` 的 Fallback）照正本算、改也改，但不列进 `changes`、`pending`。删掉的修订（`w:del`、`moveFrom`）
  不算字。段落编号和 `word_read` 一样（`body` 下所有 `w:p` 的先序）。
- **算**（`calc`，规矩写在它开头）：
  - `SEQ`：名字不分大小写各数各的；`\r n`、`\c`、`\n`、`\s n`（遇到 1–n 级标题重新数）、`\h`（带 `\*` 数字格式时照显示）；
    `\*` 格式 ARABIC、roman、ROMAN、alphabetic、ALPHABETIC、CHINESENUM3（一、十一）、CHINESENUM2（壹、壹拾壹）、Ordinal，
    大小写 Upper、Lower、FirstCap、Caps；`\#` 只认全是 0 和 # 的；MERGEFORMAT、CHARFORMAT 不管。
  - `STYLEREF n`（数字、「heading n」「标题 n」或样式名）：正文里往前找最近的那一级标题，找不到往后找；`\s`、`\t` 取编号去掉前后的字
    （「第3章」→「3」），`\n` 取编号，`\r`、`\w` 只算编号写着全部上级的，都不带取标题的字。标题没有编号的：不改，提醒。
  - `REF`：书签里的字（里面的域先算好，有环的不算）；`\n` 取所在段的编号，`\r`、`\w` 只算编号写着全部上级的；`\p` 单用写「上方 / 下方」
    （英文的段 above / below），和编号一起用时接在编号后面（中文不空格、英文空一格）；书签不在写「错误!未定义书签。」（英文的段
    「Error! Bookmark not defined.」）并提醒。书签跨段、里面有公式、图片、脚注引用的不算。
  - `NOTEREF`：书签里第一个脚注、尾注引用的显示号，照这一节 `sectPr` 的 `footnotePr` / `endnotePr`、再照 `settings.xml` 的
    （格式、起始、每节重编）；每页重编的、自定义注号的不算。
- **写**：结果那段是「separate 后面到 end 前面的几个普通 run」（中间只许有书签、权限、校对标记这类空元素），换成一个 run，
  格式照原来结果的第一个 run（结果是空的就照 begin 那个 run）；separate、end 在同一个 run 里的只换中间的字。结果写法少见的
  （套着别的域、夹着修订、跨段）不改，列进 `pending`（`skipped`：「应该是「x」，可……，没改」），提醒在 Word 里 F9。
  `fldSimple` 换掉里面的内容，自闭合的补成一对标签。
- **核对**（`check`，自己的 roxmltree 读法）：没改的部件逐字节一样、没多部件；每个部件段数一样、去掉域结果以后每段的字一样；
  域代码按先后一个不少；结果只在说好的几处变、变成说好的字；算了的正文 `SEQ` 等于自己按顺序重新数的号；只取字的 `REF`
  等于书签里的字。
- **接进写工具**（`fields::after_edit`）：`word_table`（加删带表题的表）、`word_image`（加删带域的图题）、`word_math_edit`（正文的
  `SEQ` 域个数变了，就是删了编号是 `SEQ` 的公式）写好、过了自己的核对以后，对新文件重算全文。提醒里写「后面的编号和引用都已改好
  （题注编号 N 处、交叉引用 N 处……）」，`data.fields` 列每处（`part`、`para`、`label`、`code`、`before`、`after`），文字里列前 10 处；
  有要排版的域时提醒「页码、目录这类域 N 处要排版才知道，没重算：在 Word 里全选按 F9 更新」。

## 本机 Claude 定的

- **全文一起重算**，不只是这次动到的那个名字：Word 里 F9 也是全文，分开算反而对不上（例：引擎样本 `build_extras` 里 `SEQ 公式`
  存着「1.2」，Word 显示是「1」，`word_math_edit` 删了一个 `SEQ` 编号的公式以后一起改成了「1」）。代价是用户手改过的域结果会被改回，
  都列在 `data.fields` 里。只有加删了题注（或 `SEQ`）才重算；别的改动（改格子、换图片）不碰域。
- **重算核对不过不挡这次改动**：交回没重算的文件，提醒在 Word 里全选 F9（真文件上一次都没走到，见验收）。
- **`\p` 的字**：中文段「上方 / 下方」、英文段「above / below」，照中文版、英文版 Word 的写法；书签和引用在同一段、不在同一处（正文、脚注）
  的不算。
- **`\h` 带 `\*` 数字格式时照显示**（Word 的做法），只带 MERGEFORMAT 的不显示，结果写成空的（结果 run 去掉）。
- **`STYLEREF \s` 去掉编号前后的字**：取第一个 `%n` 到最后一个 `%n` 那一截（「第%1章」→「1」，「%1.%2」→「1.2」）；`\s` 和 `\t` 一样处理。
- **SEQ 在页眉页脚里的、套在别的域代码里的**不算（前者要排版，后者是公式域的一部分，Word 也不单独显示）。
- **`refresh` 的结果**：`bytes` 空 = 没有要改的（原文件不用动）；`same` 是算了、本来就对的个数。
- **测试文件叫 `tests/field_refresh.rs`**：`tests/fields/` 已是 `edit_citations.rs` 的帮手模块，再建 `tests/fields.rs` 编不过。
- **`refresh_tampered`**（写出前动一下包）公开但不进文档（`#[doc(hidden)]`），只给测试核对用。
- **给 `word_ref` 的书签名**：用户给的要字母开头、不超过 40 字、只有字母数字下划线（汉字算字母）、不和已有的重（不分大小写）；
  不给用 `_Ref` + 9 位数字（Word 交叉引用自己的写法，和已有的不重）。新书签的 `w:id` 用 `patch::Ids::bookmark()`。

### 借 Word 实测后改的（主会话，2026-12-08）

`word_agrees_with_refreshed_fields` 第一次跑：46 个域里 3 个和 Word 自己更新的不一样，照 Word 改了两处，一处改测试：

- **脚注、尾注的编号格式只认分节里的**：只写在 `settings.xml` 的 `footnotePr` 里的 `numFmt`，Word 照样显示阿拉伯数字（问 Word 的 `footnote number style` 也是 arabic）。`NOTEREF` 和 `word_note` 的 `shown` 都不再看 settings 里的格式（起始号、重新编号仍看，没实测）。样本改成写在 `sectPr` 里，settings 里另写一个 Word 不管的格式。
- **`\p` 单用**：中文段 Word 写「见上方」「见下方」；和编号一起用的没实测，照旧。
- **书签不在的错误字**：Word 照自己界面的语言写（英文界面写「Error! Reference source not found.」），引擎不知道界面语言，照旧按段落的语言写；验收里两边都是错误字算对。

## 没做的

- `REF` 的 `\r`、`\w` 遇到编号只写本级的（「%2)」这类）：不算，列进 `pending`；`\d`（分隔符）、`\f`、`\t` 以外的开关同样。
- `SEQ` 带书签参数（取书签处的编号）、`\#` 复杂的数字图片（带小数点、千分位、文字）。
- 修订里的域、跨段的结果、套着域的结果：不改，列出、提醒 F9。
- 每页重编的脚注号、自定义注号；页眉页脚里的 `SEQ`、`STYLEREF`（要排版，第 13 期借 Word）。
- 插在中间的普通字题注（不是域）：后面的编号照旧不顺延，只提醒。
- `word_math_edit` 插的新公式编号还是写在公式里的字（`\tag`），不写 `SEQ`；和文档里 `SEQ` 编号的公式混着时会重号（已有的「编号重了」提醒）。

## 验收

- `tests/field_refresh.rs` 11 个：样本里 22 处故意写旧的结果逐处改对（每种开关、按章重编、中文数字和罗马数字、`\r` `\c` `\h` `\n`、
  `fldSimple`、`REF` 取字和 `\r` 取编号和 `\p`、指向带 `SEQ` 的书签、`NOTEREF` 照 `footnotePr` 小写罗马、没定义的书签中英文、
  脚注里的 `REF`、`STYLEREF` 取标题字）；跨段的目录域和 `PAGEREF` 列进要排版的；套在公式域代码里的 `SEQ` 不算；再算一遍一处不改、
  不交字节；没改的部件逐字节一样、对的 `STYLEREF` 结果字节不动；中间插一段图题以后后面的顺延、第 2 章不受影响、引用跟着；
  写出前把一个结果、一段正文、一个域代码改坏，核对都拦下；`insert` 包书签、插 `REF` 填好结果，坏书签名、重名、段号不对报 `bad_range`。
- 写工具：`tests/table_edit.rs` 中间插、删 `SEQ` 表题的表以后后面的表题和 `REF` 顺延；`tests/images.rs` 三个图题都是 `SEQ` 时中间插一张带图题的、
  再删掉，后面的编号跟着变；`tests/math_edit.rs` 删一个 `SEQ` 编号的公式，后面的顺延、不再提醒没顺延；`tests/caption.rs` 域的题注不再提醒 F9。
- `real_fields`（44 份真实副本，release）：40 份有域，算了 216 处（`SEQ`、`STYLEREF`、`REF`、`NOTEREF`），和 Word 存着的结果不一样的 0 处；
  要排版的 1086 处列出没算；没有算不了的；每份正文中间插一张带表题的表，重算没有退回 F9，结果再算一遍一处不改。
- `word_agrees_with_refreshed_fields`（`tests/word_app.rs`，要本机 Word，默认不跑、这一期没跑）：样本重算好的和中间插了表的两份，
  Word 打开逐个更新域，`SEQ`、`REF`、`NOTEREF`、`STYLEREF` 前后一字不差。
