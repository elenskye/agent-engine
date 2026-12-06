# Markdown：和 Pomelo 的对照

> 1.2.0 注：`tests/legacy.rs` 已删（代码在 1.1.1 及以前的 tag 里），`tests/baseline.rs`、`tests/pomelo.rs` 照旧能跑。下面是当时的结果。

本机 Claude。Pomelo 的代码只读，照抄进测试，不改一个字（排版照本仓库的 rustfmt）。

```bash
ENGINE_TXT_LOCAL=$PWD/local cargo test --features samples --test legacy --test pomelo --test baseline -- --nocapture
```

没设 `ENGINE_TXT_LOCAL` 时只比生成样本和本仓库的文档。

## 切节（v0.2 Phase 3；v0.3 Phase 5 加上站主的笔记）

`tests/legacy.rs` 照抄 Pomelo `src-tauri/src/youzi/files.rs::split_text`，比两边在哪些行开新节。Pomelo 按行看：去掉首尾空白后以 1–6 个 `#` 加空白开头、不在 ``` / ~~~ 围栏里的就是标题；engine-txt 用 pulldown-cmark。Pomelo 每节再按 6000 字切块，那是它知识库的事，留在 App。

| 文件 | 节数（engine-txt / Pomelo） | 只有 engine-txt 开新节的行 | 只有 Pomelo 开新节的行 |
| --- | --- | --- | --- |
| `notes.md`（生成样本） | 4 / 2 | 35、40（两个 Setext 标题） | 无 |
| 本仓库的文档 | 一样 | 无 | 无 |
| `local/md/` 的公开文档：Vue 中文文档两篇、Rust 中文书一章、Rust 博客一篇 | 一样（2–18 节） | 无 | 无 |
| `local/md/commonmark-readme.md`（整篇用 Setext 标题） | 6 / 0 | 6 个 Setext 标题 | 无 |
| `local/md/pomelo/` 站主的 96 篇笔记 | 一样 | 无 | 无 |

已知的差别（`where_pomelo_and_commonmark_differ` 每次都测），都是 engine-txt 照 CommonMark 对、Pomelo 按行判断错：

| 写法 | engine-txt | Pomelo |
| --- | --- | --- |
| Setext 标题（下一行是 `===` / `---`） | 标题 | 正文 |
| 缩进四格的 `# …`（缩进代码块） | 代码 | 标题 |
| front matter 里的 `# 注释` | 不进正文 | 标题 |
| HTML 块里的 `# …` | HTML 块 | 标题 |

接入 Pomelo 时这几种写法的节会变，影响很小，接入那一版写进它的对照。

## 标签和柚子链接（v0.3 Phase 5）

`tests/pomelo.rs` 照抄 Pomelo（`b35b3f6`，2026-11-24）的 `tags.rs`（`mask_code`、`tokens`、`tags_in`）和 `links.rs`（`target_of`、`found_in`），比 engine-txt 的 `meta.tags` 和单元里的柚子链接、嵌入（目标、显示的字、是不是嵌入）。

| 文档 | 标签 | 柚子链接和嵌入 | 不一样的 |
| --- | --- | --- | --- |
| 生成样本（`pomelo-note.md` 和别的 Markdown 样本） | 4 | 4 | 无 |
| `local/md/pomelo/` 96 篇笔记、`local/md/` 的公开文档、本仓库的文档，一共 119 份（2026-11-28） | 100 | 83 | 无 |

两边认代码的办法不一样（Pomelo 按行认围栏和反引号，engine-txt 照 CommonMark），下面三种写法会不一样（`where_code_is_read_differently` 每次都测），站主的笔记里一处都没有：

| 写法 | engine-txt | Pomelo |
| --- | --- | --- |
| 缩进四格的代码块里的 `#include` | 代码，不算 | 标签 |
| front matter 里的 `#注释` | 不算 | 标签 |
| 表格格子里反引号中间有 `\|`（`` `a\|b [[x]]` ``） | GFM 先按 `\|` 分格子，反引号配不上，`[[x]]` 是链接 | 代码，不算 |


## 改之前的结果（v0.3 Phase 5）

Phase 5 开工前，`tests/baseline.rs` 把 121 份 Markdown（3 份生成样本、本仓库的 17 份文档、`local/md/` 的 5 份公开文档和 96 篇笔记）读出来的单元、目录、元数据、find 比的字连原文一起存进 `local/baseline/markdown.json`。改完再读：

- **不是 Pomelo 写的文档**：单元、位置、目录、元数据逐字一样；find 比的字只有 ROADMAP 一处变了（上面表格里的第三种写法，`[[…]]` 换成了「…」）。
- **见字如面的笔记和样本**：单元数、每个单元的文字、id、起止行、第几段都一样；变的是：
  - 标题去掉 Bear 的记号，标题路径跟着变（如「==🔴Layout Attributes==【考点】」→「Layout Attributes【考点】」，5 篇笔记的目录变了）；
  - find 比的字：柚子链接换成显示的字，`==` 和色块、`~`、`:pm-…:`、`[!NOTE]` 去掉，公式留原文（不带 `$`，下标的 `_`、换行的 `\\` 不再被吃掉）；
  - 样本里的五个提示框从引用变成提示框单元。
- **修了 front matter 的 6 篇笔记**（`decisions/0009`）：v0.2 把文档中间两条 `---` 之间的正文当成 front matter 丢了。现在改之前的单元都还在，一共找回 36 个单元：《Decision Tree》9 个、《Logistic Regression》3 个、《数据清洗》2 个、知识星球三篇 3、6、13 个。开头有 front matter 的 4 份文档照旧。
