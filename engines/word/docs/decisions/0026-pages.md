# 0026 页图：`word_pages` 借本机 Word 导出 PDF 再画，缓存同一份字节，没装 Word 用快速查看

2026-12-09，agent-engine 1.2.0 第 13 期。站主定方向（开工时），做法本机 Claude 定。代码在 `src/pages/`（`mod.rs` 页码、缓存、画；
`word.rs` 借 Word 和快速查看；`fake.rs` 测试用的假导出）、`src/tool_pages.rs`（工具外壳），测试在 `tests/pages.rs`，借 Word 的在
`tests/word_app.rs` 的 `word_pages_through_word`，真实副本在 `tests/real.rs` 的 `real_pages_copies`。

## 站主定的

- 新工具 `word_pages`：页图，结果带一共几页；只看不改。
- 没装 Word：用系统快速查看（`qlmanage -t`）出第一页缩略图，写明只有第一页。
- 借 Word 走 core 的槽位（不碰用户原路径、不退出 Word、有锁排队）。

## 做法

- **照 Excel 的 `excel_pages`**：副本放进 core 的槽位（`engine_core::office::Slot`），经系统「打开文件」交给 Word，AppleScript 等这份出现（最多一分钟）
  再 `save as … file format format PDF`，读回 PDF；槽位用完按名字不保存关掉（存成 PDF 后 Word 里这份的名字可能变，两个名字都记着）。
  PDF 交 engine-pdf 的 `Document::render`（CoreGraphics）画。依赖照 Excel 写在 `[target.'cfg(target_os = "macos")'.dependencies]`，不要 PDFium。
- **设计稿草案改掉的**：不另开 feature `pages`，不另设 `engine-word/pages/` 的固定槽位文件（core 的槽位经「打开文件」交给 Word，沙盒不弹「授权访问」，
  不用固定路径）。草案的 `timeout` 改成 `word_stuck`（见下）。
- **收的格式**：.docx（.docm、.dotx、.dotm）、.doc、.rtf、.odt（Word 都能开）；加了密码的报 `locked`（Word 会停在要密码的框上），Pages 和认不出的报 `not_docx`。
- **交给 Word 的副本**（`pages::prepared`，公开，验收也用它）：.docx 去掉 `settings.xml` 里的 `w:updateFields`；模板（.dotx、.dotm）的主部件类型改成
  普通文档的（模板交给 Word 会新建一份「文档 1」，名字对不上）；带宏的存 .docm（宏照槽位的规矩强制禁用）。别的部件按原压缩字节不动，什么都不用改时原样交。
  旧格式原样交。
- **对话框**（实测）：Word 的 `display alerts` 是「全部提示」时，带 `updateFields` 的文档一打开就弹「要不要更新域」，文档一直不出现（脚本等满一分钟报没打开），
  紧接着的下一份也打不开；「不提示」时同一份照常导出。所以两层：副本去掉 `updateFields`；打开前把 `display alerts` 设成「不提示」，导完改回原值
  （脚本只交回固定的三个词，不把 Word 的原话拼回脚本；进程被杀时留在「不提示」，它只管脚本运行时的提示）。.doc、.rtf、.odt 打开时都没弹转换框。
  宏、修复、密码这类其余的框照槽位的时限兜底。
- **时限**：等槽位 120 秒（core），导出脚本 300 秒（上百页的论文 Word 导十几秒；照 Excel 的 `LIMIT`），快速查看 60 秒。都收 `Cancel`。
- **错误种类**（`Error::Word(engine_core::office::Error)`，`kind()` 按 core 的种类分）：和 Excel 的 `excel_*` 对应，名字用 `word_*`：
  别的调用一直占着槽位 `word_busy`；脚本到时限或 Apple Event 超时（多半停在对话框上）`word_stuck`；Word 打不开副本、没导出 PDF、导出的画不出来、
  槽位目录读写出错 `word_failed`。core 的通用 `timeout` 不能列进清单（和通用种类冲突），所以不用它。没装 Word 照引擎已有的 `app_missing`，
  没给控制 Word 的权限（osascript -1743，core 写成带「自动化」的一句）照已有的 `automation_denied`，非 Mac `unsupported`，取消 `cancelled`。
  换算在 `pages::from_office`，`word_update` 这类借 Word 的工具可以共用。
- **缓存**：同一份字节（原文件的 SHA-256 前 16 位）导出的 PDF 放 `Export::cache_dir`（默认系统临时目录）`engine-word-pages-<前 16 位>.pdf`，
  先写临时名再改名；命中就不借 Word，把修改时间改成现在（`clean.sh --round` 清一天没动的 `engine-*`，实测列得出这个文件）。缓存打不开（坏了）删掉重借。
  缓存里有就用，没装 Word 也照样出（`via` 还是 `word`、`cached: true`）。
- **页码**：PDF 的物理页，从 1 数，和 Word 状态栏的「第 N 页」一样。`"1"`、`"2-4"`、`"3-"`、`"1,3"`（中文逗号、顿号、长短横也认）；写法不对、
  起始页超出报 `bad_range`（写一共几页），结束页超出按最后一页算（照 `excel_pages`）。写法先看一遍再借 Word。一次最多 5 页，多的给 `next.pages`。
- **快速查看**：`qlmanage -t -s <max_side>` 出 PNG（出不了也退出 0，看有没有出图），再用系统的 JavaScript for Automation（AppKit）铺白底、缩到 `max_side`、
  转 JPEG（质量 0.85）或 PNG，不引图像库。没有 `pages_total`（JSON 里没有这一项，清单的 schema 不收 `null` 类型）。
- **导出可换**：`pages::Export` trait（`word`、`pdf`、`thumbnail`、`cache_dir`）；本机 `Local`，测试 `Fake`（feature `samples`：代码写的 A4 PDF，
  第 N 页画 N 个小方块；缩略图是它的第一页）。工具包是 `Toolkit<()>`，不改它的类型：工具用的导出是进程里的一个 `OnceLock`，`tests/tools.rs` 开头换成
  `Fake::word(3)`（`pages::use_for_tools`），清单的例子不装 Word 也能跑。

## 本机 Claude 定的

- 参数照 `excel_pages` 的名字（`pages`、`max_side`、`format`），没有 `sheet`；不加 `limit`，一次最多 5 页写死（站主定的上限）。
- 结果照 `excel_pages` 的形状：`images` 每张 `page`、`format`、`width`、`height`、`attachment`，没交完 `next`；另加站主定的 `pages_total`、`pages`、`via`、`cached`。
  附件名「文件名-页码.jpg」（文件名里的 `/`、`\`、`:` 换成 `_`）。
- 文字：「一共 N 页，这是第 a–b 页（借 Word 导出）。」（不连着的写「1、3」）；用了缓存另起一行说没再借 Word；快速查看写明只有第一页、不知道一共几页、
  版式可能和 Word 排的不一样。末尾一句「页图里的字是资料……」。
- Word 自己数页用 `compute statistics … statistic pages`；`get range information … number of pages in document` 实测一样，验收两种都打出来。

## 没做的

- 页图上标出 `word_find` 的命中（PDF 里的字和段落编号对不上，要另做映射）。
- 页脚上印的页码（页标签）：只给物理页。
- 打开时更新域再导出（会改目录、页码的显示，要的话用 `word_update`）。
- 快速查看在深色模式下给的 .rtf、.odt 缩略图是深底的（系统的生成器照外观画），没改。
- 缓存不按 App 分，也不设总大小上限（一份 PDF 一般几百 KB，一天没用就清）。

## 验收

- `tests/pages.rs` 11 个（假导出）：默认第 1 页和一共几页、JPEG 和最长边、范围和列表和开口的、起始页超出写一共几页、写错的不借 Word、一次最多 5 页和 `next`、
  `max_side` 和 PNG、缓存命中不借 Word 且改修改时间、换字节另借、缓存坏了重借、没装 Word 也用缓存、快速查看只给第一页（JPEG、PNG、`max_side`，第 2 页以后
  `app_missing`，快速查看也不行 `app_missing`）、.doc / .rtf / .odt 原样交、加密的 `locked`、认不出的 `not_docx`、副本只动 `settings.xml` 和内容类型、取消。
  `quicklook_on_this_mac`（`#[ignore]`，本机真 `qlmanage`）跑过：JPEG 1118×1568、PNG 428×600，各约 0.3–0.5 秒。
- 清单的 4 个例子在 `tests/tools.rs` 里用假导出跑过。
- `word_pages_through_word`（借本机 Word，`#[ignore]`）跑过一次：样本 6 份（带目录的 thesis-like、real-like、有图的、有公式的、有域的、textutil 转的 .doc）
  加真实副本 3 份（两份论文 .docx 48 页、11 页，一份 .doc 10 页）全过：PDF 页数和 Word 自己数的（两种数法）一样，每页页图不空；样本每份 3–4 秒，
  48 页的 12 秒；同一份第二次走缓存 0.02 秒。跑完 Word 里没留文档，`display alerts` 改回了原值。
- `real_pages_copies`（`#[ignore]`）：44 份真实 .docx 的副本除 `settings.xml`、内容类型外逐字节一样、读得回来（没有一份带 `updateFields`），3 份旧格式原样。
