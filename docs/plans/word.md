# Word：还没做完的（原 engine-word v0.5.0 第 3–8 期）

第 1、2 期（共用的局部改动 `src/patch.rs`、v0.5 样本、公式读成 LaTeX、`word_math` 只读）做完，带进了 agent-engine 1.0.0。下面几期排进 agent-engine 1.0.0 之后的版本，开工时照根 `CLAUDE.md`「三」问程度、细化。工具和接口的草案在 `engines/word/docs/design.md` §12，范围的来由见 `engines/word/docs/decisions/0013`。**硬规矩**：已有的读、生成、润色、排版行为不变（`tests/fixtures/baseline/` 只加不改，真实副本核对照过）。

| Phase | 做什么 | 做完的样子 |
| --- | --- | --- |
| 3 LaTeX 写成公式 | LaTeX → 树（`bad_latex` 指出位置）、树 → OMML；`word_math` 加 `ops`：`insert`（独立 / 行内 / 带编号）、`replace`、`delete`；写进去的读回比对 | 论文常见写法的 LaTeX 用例至少 60 个（分数、根号、上下标、求和积分带限、矩阵、`cases`、`aligned`、括号伸缩、重音、字体）写进去再读出一样；**往返**：真实副本和公开样本里读得准的公式「读 → 写 → 再读」一样；带编号的独立公式和 v0.4 编号公式的排法一样（`verify_extras` 认得出）；不认的命令报 `bad_latex` |
| 4 批注 | `src/comments.rs`、`word_comment`：列出、加、回复、标已解决、删（§12.3）；缺的部件新建；`word_read` 的批注带回复和已解决 | 合成样本上每种操作各一组（老式批注上回复、标解决会补齐部件）；有批注的真实副本每份加三条、回复一条、标解决一条、删一条：读回来批在对的字上，正文一字不差，别的部件逐字节一样 |
| 5 表格 | `src/table_edit.rs`、`word_table`：增删行列、插整张新表（§12.4） | 样本上每种操作 × 三线表（两种写法）/ 全框线 / 合并格（切开的拒绝）；真实副本每份挑两张表各加一行一列、删一行，再插一张新表，读回对、核对过；`word_check` 的图表编号照数 |
| 6 图片 | `src/images.rs`、`word_image`：列出、替换、插入、删（§12.5）；PNG、JPEG、GIF 读文件头 | 样本上每种图（嵌入、浮动、表格里、页眉里、共用部件）换和删；插入带图题；有图的真实副本每份换一张、插一张、删一张，读回对、核对过；没人用的旧图片部件删了，还在用的留着 |
| 7 页图 | feature `pages`：依赖同仓库的 engine-pdf（路径依赖）；`./scripts/check.sh word` 加 `--features pages` 的配置，非 Mac 照样编得过（`engines/word/CLAUDE.md` 的依赖、`scripts/check.sh` 跟着改）；`src/pages.rs`、`word_pages`（§12.6）：槽位、锁、对话框、时限和取消、缓存、快速查看的退路；导出是 trait，测试用假的 | 假导出的测试过；真 Word（`word_app` 加一组）：样本和三份真实副本出页图，第一次每个槽位弹一次「授权访问」（站主点），之后不再弹；带「打开时更新域」的排好的文件不卡；缓存命中时不借 Word；快速查看的退路试过 |
| 8 v0.4 留下的排版问题 | §12.7：编号公式的另两种写法；几个正文目录、简单域的目录、夹分节符的目录；目录条目写上自动编号（`numbering.rs` 从 `wordcount.rs` 抽出）；四线表合计线粗细、脚注接续分隔线；摘要字数可选 Word 的算法。取舍记进 `decisions/` | `format_baseline`、`real_format` 照过（逐字节）；`real_word_count` 照过（抽 `numbering.rs` 没改字数）；南开（手打点线）和「两个公式中间有字」的样本认出来、排好；带两个目录、简单域目录的样本更新对；逐项改坏，核对查得出 |
| 收尾 | Word 里看（`tests/word_app.rs` 加一组：批注和回复成串、已解决、表格、图片、公式、页图和 Word 里看到的一样）；真实副本全量核对；`README.md`、`CHANGELOG.md`、`docs/toolkit.md`、设计稿 §12 并进正文 | 检查全过；真实副本全部通过 |

- **先后**：3 在 2 后面；4–8 互不依赖，次序可以换（站主说了算）。
- **不做**：写成 Word 修订、给前后对比；页眉页脚、文本框、脚注里的批注和表格；新插浮动图；SVG、TIFF 这类图（调用方先转）；读 MathType 公式；挪段落、算页码（交给 Word）。
