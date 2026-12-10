# 0031 · 接两家 App、审核第 8–14 期（1.2.0 第 15 期）

> 状态：有效。

2026-12-09 定。Pomelo 的柚子改 Word 换成引擎的工具，确认卡片用 `items`；Pith 接新工具、改开着的 Word 前给对照；同一期审核第 8–14 期（已知问题、功能、工具分工、代码、文档），参数理顺、`items` 能对回请求。两家怎么接见 `docs/toolkit.md`「两家怎么接」。

## 站主定的（2026-12-09 问的）

- **Pomelo**（并进它的 2.1.0）：柚子给七个写工具（`word_edit`、`word_create`、`word_table`、`word_comment`、`word_revise`、`word_fill`、`word_image`），都只出确认卡片（一回一张、里面分步、确认时从原文件重放，照 Excel 的 `0018`）；`word_pages`、`word_update` 只在真的运行方式里给；作者名「柚子」；自己的 `word.rs`、`pomelo_word` 退场；「保存为 Word」、速查卡走编进去的 `create`，Seeker 照模板写简历走 `fill` 的 `lines`；见字如面的导出 Word 这期不换。
- **Pith**（2.0.5）：新工具的接线和状态行；只有 Word 正开着的那份改之前出逐段前后对照的改动卡（点头时 Word 还开着就先不写），其余直接改、留一键撤销；调研报告导出 Word 换成 `create`，带图（PNG）加数据表；作者名 `Pith`。
- 给模型的工具两家都走装好的 `engine`；程序自己调的编进 `engine-word`，发版前用 `[patch]` 指本机路径。
- **`items` 要能对回请求**（Pomelo 的卡片要逐项去勾）：引擎补 `op`、`index`。

## 审核第 8–14 期的结论

五个方面各派了一个只读的子代理，报告留在本机 `local/runs/v1.2.0/phase15/`（不进 Git）。

- **功能**：ROADMAP 第 8–14 期拆开 41 项，代码里都做了、都有测试；设计稿和决定 `0014`–`0030` 说要做的没有漏。缺的是清单：`word_outline` 没写第 9、12 期加的修订条数和题注、书签、交叉引用、超链接四节，`word_format` 没写第 14 期的目录和四线表，这一期补了。CHANGELOG 漏写的几处行为变化（第 14 期目录、第 12 期写完全文重算域、第 13 期测试里怎么不开 Word）补进「App 升级要改什么」；「规范没写新字段时逐字节一样」说宽了，限定成没有目录或目录标题不带自动编号时。
- **工具分工**：21 个工具的切分不用改。会让模型用错的是参数：同一个意思几种叫法、同一个名字几种意思，加上 `ops` 不拒未知字段，写错的可选字段静默不生效。另有用户说的「表 2」「图 4」是题注号、引擎要的是全文第几个，`word_table` 加行、改格子不核对字，会静默改错表。都在下面「这一期改了什么」里改了。`word_check` 的名字让模型以为它查格式，只改说明（见下「没做的」）。
- **代码**：没有大问题（没有 `unsafe`，Mac 专属的都在 `cfg` 后面）；主要是几期并行写出来的重复（XML 转义、关系路径、UTC 时间、非法字符的口径各几份）、过期的 `allow(dead_code)`、早期写工具不收 `Cancel`。这一期清了，见下面「别的」。
- **文档**：`toolkit.md` 停在 v0.4、重复清单的参数和出错表，照 Excel 的样子重写（只写接线要知道的）；`design.md` §12 从「v0.5 草案」改成定稿，子节按主题排（节号 12.1–12.6、12.8 没动，代码注释指着它们），排版遗留并进 §6.1，过期的 §8 迁移、§11 改成现状；CHANGELOG 第 8–14 期各自的「App 升级要改什么」并进统一那一节；被改掉的决定开头补了「见 …」；SKILL 补「X N 从哪拿」的表和几处指路。

## 这一期改了什么

### 参数改名（1.2.0 没发版，旧名字不兼容，写旧名字报 `bad_args`）

| 工具 | 现在叫 | 是什么 |
| --- | --- | --- |
| `word_ref` | op `add_caption`、`add_bookmark`、`add_cross_ref`、`add_link`（`delete_caption`、`delete_bookmark`、`edit_link`、`delete_link` 不变） | 统一成「加 add、删 delete」 |
| `word_ref` | `quote` | `add_bookmark`、`add_link` 圈的段里原样的字（和 `word_comment` 一样）；`edit_link` 的 `text` 仍是链接换成的新字 |
| `word_ref` | `caption_style` | `add_caption` 的题注样式（和 `word_table`、`word_image` 一样） |
| `word_ref` | `bookmark` | `add_bookmark`、`delete_bookmark` 的书签名（`add_link`、`edit_link` 的 `bookmark` 仍是链到的书签） |
| `word_ref` | `starts_with` | `delete_caption` 用 `para` + `starts_with`，和别的按段定位的一样 |
| `word_note` | `in` | 脚注还是尾注（和 `word_edit` 一样） |
| `word_image` | `image` | 「图片 N」的 N |
| `word_math_edit` | `math` | 「公式 N」的 N |
| `word_table` | `after_row`、`after_col` | `insert_rows`、`insert_columns` 插在第几行、列后面（是号，不是字） |
| `word_revise` | `only_author` | 只处理这个人的修订（别的工具的 `author` 是写入的作者） |

规则：指已有对象的字段名 = 「X N」里的 X。Rust 结构体的字段名没改，只改了 JSON 名（`serde(rename)`）。

### 别的

- **拒未知字段**（`src/op_fields.rs`）：各写工具的 `ops` 每项只收这种 op 用得上的字段；多写的、写错名字的、别的 op 才用的报 `bad_args`，说对的写法（如「replace 不收 caption：图题只在 insert 时写，已有的图补题注用 word_ref」）。清单填进去的默认值不算多写。
- **`was` 核对**：`word_table` 除 `create` 外各项可写 `was`（表题或第一行某格的开头），`delete` 必写；`word_image` 的 `replace`、`delete` 可写（图题或替代文字的开头）。对不上拒绝并说现在是什么。`word_outline` 的表格行带上表题，方便对上用户说的「表 2」。
- **`items` 带 `op`、`index`、`follow`**（`src/origin.rs`）：属于请求里哪一项、那一项的下标（从 0 起），跟着变的标 `follow: true`、挂在文档里前一条点名的项上。条目按文档顺序；字没变的改动（换图、只改格式）第 15 期没有条目，第 16 期补了（`before`、`after` 一样，`note` 写干了什么）。细则见 `docs/design.md` §12.7、`docs/toolkit.md`「确认卡片」。
- **几项共有的条 `shared`**：同一张表、同一段上的几项各说到真正动的地方（改格子是那几格、加行是哪一行后面），各认各的条；真分不开的（同一段里一条修订接受一条拒绝、同一段换两个公式）标 `shared: [{op, index}…]`，卡片上一起勾、一起去。Pomelo 接卡片时发现「同一张表给两项，条目都标成第一项」才补的；两家的卡片都照它做了（Pomelo `drafts::link_units`，Pith `chat/opened.rs` 的 `narrow`）。
- **取消**：早期的十个写入入口各多一个 `*_cancellable`，原入口转调、签名不变；工具都走带取消的。
- **代码清理**：删死代码和 37 处过期的 `allow(dead_code)`；XML 转义、节点小函数（新 `src/dom.rs`）、`find_nth`、关系路径、新图 id、测试助手各并成一份；`equations.rs`、`table_notes.rs` 改名 `equation_numbers.rs`、`table_note_style.rs`。行为只变一处：`word_image`、`word_note`、`word_ref` 的文字参数不再拒绝 U+007F–U+009F（和 `word_edit`、`word_comment` 同一个口径）。没做（改动面大）：`verify_*` 按模块搬成目录、「全部接受 / 拒绝」三套看法并一套、样本生成器去重、工具入口从 `tools.rs` 搬开。
- **说明和出错建议**：`word_check` 写明「数数，不查格式」、指向 `word_format` 的 `check_only`；`word_clean` 写明只想接受修订用 `word_revise`；`not_docx` 指向 `word_update` 转格式；指向不存在的 `ppt_read` 的建议删掉（txt 引擎的 `other_engine` 同样改成「请用户导出成 PDF 再用 `pdf_read`」）；`word_edit` 的出错建议取自己清单里的。

### 修的已知问题

- 清稿认段落样式上的隐藏（直接写的优先，再看字符样式，再看段落样式）。
- `word_comment`：批注部件在、`document.xml.rels` 里没有关系时补上关系和内容类型（原来写进一个 Word 看不见的部件），核对只认有关系的部件。
- `word_math` 读得出中间有字的、手打点线的编号，`word_math_edit` 也能改它们。
- 两行的三线表（三条线一样粗）认得出，加删行时底线跟着挪。
- 目录条目写天干（1–10）、地支（1–12）、大写中文数字（1–9）的编号。
- `word_revise` 的核对不再和写入共用 `revisions::scan`，另一条路数修订。

## 本机 Claude 替站主选的（审时可改）

- **改名不留旧名字**：1.2.0 没发版、两家都只经 `engine` 清单调，旧名字直接报错。旧的 op 名由 core 的枚举校验报「不是允许的枚举值」，说不出新名字（字段名写旧的会说新名字）。
- **`items` 按文档顺序**（Excel 按请求顺序）：Word 的一项常改几处、几项会改同一段，按文档排才读得顺；`index` 照样对得回请求。跟着变的挂前一条点名的项，不能单独去勾。
- **`rejected`、`changed` 的 `op` 仍是下标**（`what` 是 op 名），和 `items` 的 `op`（名字）不一样：已有的结果字段不动，接线说明里写明。
- **`was` 在 `word_table` 只有 `delete` 必写**：加行、改格子写错表的风险靠 SKILL 劝「总写上」，必写会让每次调用多一步读。
- **隐藏的口径**：直接写的、字符样式、段落样式依次看，第一个写了的算；Word 对字符样式和段落样式都写了隐藏时按异或算，没照它做。
- **设计稿 §12 的子节号**：12.1–12.6、12.8 保持原号（代码注释指着它们），只把别的按主题挪。

## 没做的、留给站主定的

- **`word_check` 不改名**：叫 `word_count` 更清楚，但它是 1.0.0 前就有的旧工具、Pith 排版在用，改名是破坏性的；这期只改说明。
- **`word_compare` 的 `items` 是例外**：它是改动清单本身，不封顶、没有 `items_more`，`kind` 多 `format`、`unmarked`。大文档上可能几千条；要统一得加封顶。
- **Excel `0018` 末尾的两个接口缺口**（清单里给改文件的工具一个统一标记；图片像 `file` 一样按名字走调用方的清单）：这期没做，Word 同样没有。
- **还没修的已知问题**：`word_math_edit` 新公式的编号是字、不进 `SEQ` 计数，和 `SEQ` 编号的混着会重号（只提醒）；段落样式带隐藏、整段删不了的段落标记只提醒；同一批里先 `add_caption` 再交叉引用它仍要分两次调（报错说清了）。**第 16 期修了**原来列在这里的四条：清稿按 Word 的异或算隐藏；枚举报错列出允许的值（旧 op 名看得到新名字）；看不见的改动也出 `items` 条目；删掉还被引用的书签时所有写工具统一提醒。
- 设计层面还没定的（公式编号写成域、对比的格式差别写成修订、`word_update` 搬不了的几样）见 `docs/design.md` §11。
