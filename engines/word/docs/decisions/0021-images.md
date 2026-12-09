# 0021 图片：`word_outline` 列出，`word_image` 换、插、删；新图的图题写成题注域

> `word_image` 的 `index` 1.2.0 第 15 期改叫 `image`，`replace`、`delete` 加了 `was`，见 `0031`。

2026-12-08，agent-engine 1.2.0 第 11 期。站主定三样（开工时提问），其余本机 Claude 定。代码在 `src/images/`（`mod.rs` 列出和认文件头、`edit.rs` 改、`check.rs` 独立核对）、`src/tool_image.rs`；改了设计稿 §12.5 草案的地方都写在这里。

## 站主定的

- **列出并进 `word_outline`，`word_image` 只管换、插、删**（「一个工具要么只看、要么改」）。草案里「不给 `ops` 就列出」不要了：不给 `ops` 报 `bad_args`，提示先 `word_outline`。
- **新图的图题写成 Word 的题注域**（「图 」后面是 `SEQ` 域，引擎数好前面的填上结果）；文档里已有的图题是普通字的，照它写普通字。图题段由第 11 期共用的 `caption::build` 写，`word_image` 不另写一份。
- **不做 `track: true`**：图片只直接改，要先看用 `check_only`。

## 做法

- **列出**（`images::list`）：DrawingML 的 `pic:pic`（嵌入 `wp:inline`、浮动 `wp:anchor`）和 VML 的 `v:imagedata`（`w:object` 里的不算图片）。顺序照「读」：正文（含表格、文本框）、脚注、尾注、页眉页脚、批注，部件里按文档顺序；`mc:Fallback` 里的兼容副本不重复列。每张给 `index`、`para`、`container`、`label`、`kind`、`width_cm` / `height_cm`（`wp:extent`，0.01 cm）、`pixels`、`format`（读媒体部件的文件头）、`alt`（`docPr` 的 `descr`，没有用 `title`）、`linked`、`part`、`shared`（同一个媒体部件别处也在用）、`caption`、`fixed`（不能改的原因：旧式 VML、组合图形里的）。
- **图题认法**：紧跟的下一段能被 `caption::recognize` 认成「图 N」的；不是就看样式是题注、字短的。下一段不是时看上一段（图题在图上面的写法），但上一段的再上一段是图片段时不看（那是前一张图的图题）。
- **`word_outline`**：有图片才多「图片」一节（每张一行，最多 50 行）和 `data.images`、`charts`、`smartart`、`objects`；没有图片的文档结果和以前一字不差。旧的 `figures` 个数不变。
- **认文件头**（`images::probe`）：PNG（`pHYs` 的 DPI）、JPEG（JFIF 的密度，单位 0 时看 EXIF 的 `XResolution`）、GIF、BMP 读像素和 DPI；另认 TIFF、EMF、WMF、WebP、HEIC、SVG 的格式名（列出用）。DPI 没写按 96。`create.rs` 的 `image_ext` 挪进来共用。新图只收 PNG、JPEG、GIF，别的报 `bad_image`（新错误种类），最大 50 MB。
- **换**：总是新建一个媒体部件，`a:blip` 改指它；老部件没人用了删掉（`patch::prune_media`），别处还在用就留着，所以共用的只换这一处。框的大小：`box`（默认）放进原来的框、保持新图比例；给了 `width_cm` 就照它（清单会把 `fit` 的默认值 `box` 填进每一处，所以不拿 `fit` 挡 `width_cm`）；`original` 按新图 DPI 原大、宽过版心缩到版心。`wp:extent` 和 `a:xfrm/a:ext` 一起改；原来的裁剪（`a:srcRect`）、调色效果、`svgBlip` 去掉，结果里提醒。文本框里的图连 `mc:Fallback` 里那份一起换。
- **插**：只插在正文和表格格子的段后面，新起一段：样式用文档的「图」「图片」「Figure」样式（没有不套），居中、首行缩进 0、单倍行距（固定行距会把图裁掉），带图题时加「与下段同页」。宽默认按 DPI 原大，宽过版心（在格子里是格子宽）缩到版心宽。`docPr` 的 id 比全文 `docPr`、`cNvPr` 的都大。只有图片、公式、空的段后面能插；在域、内容控件、修订、合并格子里的段，和段里套着文本框的段后面不插（文本框的段编号排在它后面，插的段编号算不准）。
- **删**：段里只有这张图就连这一段删（正文、表格格子）；段里还有书签、批注、域、分节符，或是格子、正文最后一段时留一个空段。浮动图、文本框、页眉页脚、脚注里的只去掉图（文本框连兼容副本）。紧跟的下一段是这张图的图题时一起删（`with_caption: false` 不删），删的是 `SEQ` 图题时提醒后面的编号要在 Word 里更新域。
- **一批**：编号都按改之前的文档算；同一张图两处改动、在要删的段后面插图，整批不做（`bad_range`）；别的一处不行照做其余的（`rejected`）。一次插几个带图题的，编号各按原文算，提醒全选 F9。段落编号的变化给 `shifts`。
- **核对**：先过 `patch::verify_change`（没说好的段一字不差、没碰的部件逐字节一样、元素个数的差和换下、写进的片段数出来的一样）；再走另一条路（`images/check.rs`，只读新文件）：重新列出图片，和「改之前的列表 + 说好的改动」逐张比个数、先后、段号、容器、嵌入浮动、大小、格式、像素、替代文字、图题，换的插的那张媒体部件的字节就是交来的文件；包里改到的部件每个 `r:` 属性都指得到关系、没有新的没人用的媒体部件、新部件都有内容类型。数片段时把片段所在处的命名空间都补上（真实文件常把 `a:`、`pic:` 声明在 `a:graphic` 上）。

## 本机 Claude 定的

- 错误种类：`bad_image`（不认的格式、坏的图）、`not_editable`（链接的、VML、组合图形、文本框里插、带修订的段）、`para_mismatch`、`bad_range`、`verify_failed`。
- 换图的大小核对按 0.01 cm 比（和列出的精度一样），差一两个 EMU 查不出来，不影响显示。
- 链接的外部图只列（`linked`），换、删都不做：没有字节可核对，换成嵌入的又改了用户的做法。
- 样本 `v11-images.docx`（`samples::build_image_doc`）把八种情况放在一份里；新图文件在 `samples/images/`（`tests/images.rs` 核对和生成的一样，`WORD_WRITE_SAMPLE_IMAGES=1` 重写）。

## 没做的

- 写成修订；浮动图新插；页眉页脚、脚注、文本框里新插。
- 换 VML 图、组合图形里的图、图表、SmartArt、嵌入对象（只报个数）。
- 新图的格式转换（App 先转成 PNG）；按像素裁剪、旋转、调色。
- 插图以后顺延后面已有图题的编号（`SEQ` 的让 Word 更新域，普通字的提醒）。
