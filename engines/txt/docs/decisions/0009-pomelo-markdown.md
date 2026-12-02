# 0009 Pomelo 见字如面的写法怎么读

2026-11-28 本机 Claude 定（v0.3 Phase 5；读法是实现细节，不用问站主）。范围是站主定的（`0006`：Markdown 以 Pomelo 为基准，标签和链接单独交出来）。代码在 `src/pomelo.rs`、`src/markdown.rs`。

## 规则照抄 Pomelo，认代码照 CommonMark

- **标签**照 Pomelo `tags.rs` 的 `tokens`：`#` 在开头或空白后，到空白或下一个 `#` 为止，尾部 `/` 去掉；非空、不超过 50 字、不以 `/` 开头、没有 `//`。去重、按出现顺序，进 `meta.tags`。
- **柚子链接**照 Pomelo `links.rs` 的 `found_in`：`[[` 到后面第一个 `]]`，中间不能换行；第一个没转义的 `|` 前是目标（`\` 加 ASCII 标点是转义），后面是显示的字；前面紧挨着 `!` 是嵌入。显示的字照 `shown`：有 `|` 用后面的字，没有就是名字（`摸鱼读读/夜航西飞` 只留「夜航西飞」，五个模块名照 `KINDS`）。
- **不用 pulldown-cmark 自带的双链**（`ENABLE_WIKILINKS`）：它和 Pomelo 认得不一样，`[[A\|B|那篇]]` 它拆成目标 `A\`、字 `B|那篇`，`[[a [[b]] c]]` 它认 `b`、Pomelo 认 `a [[b`。
- **哪里是代码**用 pulldown-cmark 的结果（行内代码、围栏和缩进的代码块），不用 Pomelo 按行认的 `mask_code`。结果只在三种少见的写法上不一样（缩进代码块、front matter 里的 `#`、表格格子里反引号中间有 `|`），站主的 96 篇笔记一处也没碰到（`docs/compare-markdown.md`）。
- **Markdown 链接、图片**用 pulldown-cmark 的（`[字](地址)`、`<地址>`、`![说明](路径)`，引用式的也算），地址原样（`%20` 不解开）。和柚子链接重叠的（`[[x]](y)`）算柚子链接，Bear 也这样画。正文里光写的网址不算链接。
- **提示框**照 Bear 的 `QUOTE`、`CALLOUT`：引用第一行去掉 `>` 后以 `[!NOTE]`、`[!TIP]`、`[!IMPORTANT]`、`[!WARNING]`、`[!CAUTION]` 开头（不分大小写，后面可以跟 `+` / `-`），单元种类是 `Callout`。不用 pulldown-cmark 的 GFM 提示框：它不认 `-`、`+`。名字照 Pomelo：备注、提示、重要、注意、小心。

## find 比的字、标题

单元的文字照旧是原文。find 比的字（`markdown::Plain`）和标题在 pulldown-cmark 去掉行内标记之后，再照原文的位置改：

| 原文 | find 比的字、标题 |
| --- | --- |
| `[[摸鱼读读/夜航西飞]]`、`[[目标\|字]]`、`![[念念不忘/…]]` | 夜航西飞、字、时间（显示的字） |
| `==重点==`、`==🟢重点==` | 重点（Bear 的 `==(?=\S)(色块)?(.*?\S)==`，一行一行认） |
| `~下划线~` | 下划线（pulldown-cmark 不认单个 `~`） |
| `> [!NOTE]` | 去掉 `[!NOTE]` |
| `:pm-star:` | 去掉 |
| `<!-- {"fold":true} -->` | 去掉 |
| `$E=mc^2$`、`$$…$$` | 公式原文，不带 `$`（开 `ENABLE_MATH`，`_`、`\\` 不再被当成强调、转义） |

代码、公式里的记号不动。命中后位置照原文换算，落在柚子链接显示的字上时精确到那几个字。标题也这样取，所以 `## ==🔴Layout Attributes==【考点】` 的标题路径是「Layout Attributes【考点】」，和 Pomelo 画出来的一样。

## 顺手修的：front matter 只认文件开头

v0.2 开着 pulldown-cmark 的 `ENABLE_YAML_STYLE_METADATA_BLOCKS`，它把**文档中间**两条 `---` 之间的内容也当成 front matter：这段字不进单元，读不到也找不到，`meta.front_matter` 还被它盖掉。站主的笔记里 6 篇中招，一共 36 个单元（《Decision Tree》第 28–51 行等）。改成本引擎自己认：只认文件第一行的 `---` / `+++`、第二行不是空行、后面有关上的那一行；认出来的涂成空行再交给 pulldown-cmark，位置不变。开头有 front matter 的文档读出来照旧。

## 改之前的结果照旧

Phase 5 开工前把 121 份 Markdown（生成样本、本仓库文档、`local/md/` 的公开文档和 96 篇笔记）读出来的样子存下（`tests/baseline.rs`），改完比：单元数、每个单元的文字、id、起止行、第几段一律不变；种类只许引用变成提示框；标题和 find 比的字只在有 Pomelo 记号的地方变。结果见 `docs/compare-markdown.md`。

## 没选的

- 把柚子链接、高亮在 `txt_read` 里换成显示的字：读出来的就不是原文了，模型引用、App 回跳都要原文；原样的记号模型读得懂。
- 光写的网址算链接：Pomelo 自己的链接规则里没有，App 要的话自己认。
- 只对「像 Pomelo 导出的」文件开这套写法：没有可靠的认法；不是 Pomelo 写的 Markdown 里这些记号很少，碰到了照 Pomelo 读也不错（v0.2 文档里只有 ROADMAP 一处）。
