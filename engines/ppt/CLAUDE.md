# engines/ppt（engine-ppt）

演示文稿引擎：读、找、看模板、照模板生成、改页和文字、改元素和图表、借本机 PowerPoint 出页图、体检、读回站主改过什么。.pptx 可改；.potx 当模板；.pptm、.ppt、.key、Strict Open XML 只读。根上的 `CLAUDE.md` 照样守，这里只写本引擎自己的。

**现在有的**（1.6.0）：九件工具（清单在 `tools/`）：`ppt_read`、`ppt_find`、`ppt_template_info`、`ppt_create`、`ppt_edit`（页、换字、换备注）、`ppt_object`（元素）、`ppt_chart`（图表）、`ppt_pages`（页图、总览、体检）、`ppt_readback`；自带的默认模板、独立核对、生成样本、借软件读 .ppt 和 .key；Rust 接口 `readback::{fingerprint, same_content}`。设计见 `docs/design.md`，为什么这样选见 `docs/decisions.md`，调用方怎么接见 `docs/toolkit.md`。

- **位置约定**（读、find、改、读回共用）：
  - **页**：物理页码，从 1 起，隐藏的页也算。页内自动填的页码数字不当位置。
  - **元素**：`cNvPr` 的 `id`；组合里的写「组合编号/编号」。只在这一份文件的这一页里有效，改的时候要再对 `expect`。
  - **格子**：`B3`，列字母、行号从 1 起。**段**：元素里第几段，从 1 起。
  - **版式、占位符**：用名字；重名、没名字时写引用，版式 `M2/L3`，占位符 `#idx`。
  - 一批改动的页码、编号都按改之前读到的写。
- **三样值分开**：写在文件里的、求值后的、自动排版的。比较、指纹只用求值后的；缩字比例从不当手改，`spAutoFit` 的框高跟着字变的才不当手改。
- **该跟主题的不写死**：填进占位符的字不写字号、颜色、字体、位置；新元素用主题色和主题字体。有测试守着。
- **改字要连批注一起改**：锚点的起点和上下文摘要照 `docs/design.md` §4.7、§7 重算。
- **改已有文稿都走 `src/edit/session.rs`**：只在原文上打补丁，动了哪里要 `touch`，没说的地方读回来有一处不一样就不交。改了 `src/edit/{session,retext,anchors}.rs`，拿真实文稿跑 `cargo test --release -p engine-ppt --features samples --test edit -- --ignored --nocapture real_files`；改了 `src/edit/pages*`，`--test edit_pages` 也这样跑；改了 `src/edit/change*`，`--test object` 也这样跑。改了 `src/edit/chart.rs`，`--test chart` 也这样跑；改了换版式的配对，用 `local/ppt/checks/t23_layout_match.py` 和真 PowerPoint 比。
- **改文件**：只交回新文件的字节；一批一起过，有一处被拒绝就不交。没动到的部件逐字节不变。核对在 `src/verify/`，用另一套读法，不许调写入器。
- **借 PowerPoint、Keynote**：走 `core::office` 的槽位；副本用随机名；输出先建空文件；打开前设强制禁用宏；副本里的外部关系（超链接除外）先换掉，它打开就会去取；只按名字关自己的；不点任何框。真机的表现都在 `docs/design.md` §4.6。
- **求值的规则只认 PowerPoint**：规范没写清的先拿它测，记进 `design.md` §4.3，夹具加一例。改了求值，先跑 `tests/{inherit,eval}`，再照 `tests/live.rs` 开头的说明拿真实文稿逐个比。
- **改了读回**：跑 `cargo test -p engine-ppt --features samples --test readback` 和 `cargo test --release -p engine-ppt --features samples --test readback -- --ignored --nocapture`，真实另存和手改样本核对仍需逐项比。
- **生成样本**：`cargo run -p engine-ppt --features samples --example ppt_samples`；改了写出器，每份都要过 `verify`，再在 PowerPoint 里打开、另存一遍。
- **生成**：改了 `src/edit/`、`src/template/builtin.rs`，编开发版 `engine`，跑 `local/ppt/checks/t14_create.py`（每个版式一页，PowerPoint 另存前后比读出来的，出总览图）和 `t15_residue.py`（示例页残留、写死的颜色字体、原生表格）、`t16_create_edges.py`（连接点、照片方向、怪字符、两百页），自带的和 `local/ppt/masters/`、`samples/poi/` 的真实模板各跑一遍，看页图。
- **量字**：改了 `src/check/measure.rs`，`tests/fixtures/measure` 的 180 处要全对。
- **真机测试**标 `#[ignore]`，在沙箱外串行跑，只开临时副本，跑之前先问站主（修复框会弹在屏幕上）。
- **真实文件**：`local/ppt/`（来源见 `local/ppt/SOURCES.md`）。实测脚本在 `local/ppt/checks/`，说明在各文件开头：`pp.py` 开、存、导；`pdiff.py`、`shapediff.py` 比两份；`t0*.py` 是设计稿 §4 各条；`drafts.py` 生成清单草案，`measure/` 量大小、过自检。
