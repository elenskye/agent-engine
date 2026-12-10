# engine-word

Word 引擎（Rust 库 + 给 Agent 的工具包，命令行是仓库根的 `engine`）。App 把 .docx 交进来，拿回带编号的正文、找到的位置、生成或改好的新文件；Word 处理只维护这一份，界面、文件权限、业务数据各 App 自己管。

能做的（接口变化见根上的 `CHANGELOG.md`，还没做的见根上的 `ROADMAP.md`）：

- **读、找**：段落、样式、表格、脚注、页眉页脚、批注（带回复、已解决）、修订按段落编号读，带格式标记和稳定编号 `key`；`word_find` 交回段落编号、所在容器、段内位置；.doc、.rtf、.odt、Pages 只读文字。
- **生成**：中性文档或 Markdown → 真样式、真列表、真目录的 .docx（`word_create`）。
- **润色写回**：只改不同的字，格式原样，别的逐字节不变；默认直接改，`track: true` 写成 Word 的修订；带行内公式的段也能改字（`word_edit`）。
- **批注、修订**：加批注、回复、标已解决、删（`word_comment`）；接受、拒绝修订，按编号、全部、按作者、按段（`word_revise`）；列出都在 `word_read`。
- **对比、清稿**：两份 .docx 对比，以新稿为底、不同写成修订，另交改动清单（`word_compare`）；交稿前接受或拒绝全部修订、删批注、去隐藏字、清元数据，各项可关（`word_clean`）。
- **表格、图片**：加删行列、改格子、插新表（默认三线表，可带表题）、删表（`word_table`）；换、插（可带图题）、删图片，列出在 `word_outline`（`word_image`）。新表题、图题写成题注域，插在中间以后引擎重算编号和交叉引用。
- **排版**：按规范排版（Pith 的排版原样搬来），加目录、编号公式、四线表、表注、脚注分隔线（`word_format`）；改样式和页面（`word_style`）；数数：全文字数（和 Word 一字不差）、摘要字数、各种条数（`word_check`；查格式用 `word_format` 的 `check_only`）。所有写工具改文件前都用另一个解析器独立核对，都能 `check_only` 先预览、交回逐段前后对照（`data.items`，能对回请求里哪一项）。
- **公式**：读成 LaTeX（`word_math`，`word_read` 的段说明里也带），MathType 这类嵌入对象列出来；LaTeX 写成 Word 公式（`word_math_edit`：独立、行内、带编号的插入（编号是 Word 自己的写法，在公式里、靠右），替换、删、改编号；`word_create` 的 Markdown 里 `$…$`、`$$…$$` 写成真公式），写进去的读回来比过。
- **脚注、尾注**：在某段某几个字后面加，整条换字，连正文里的引用删；没有脚注部件、样式就补上，结果给 Word 显示的号（`word_note`）。
- **题注、书签、交叉引用、超链接**：给已有的表格、图片补题注、删题注，加删书签，插指向题注、书签、脚注的交叉引用（照 Word 的隐藏书签 + `REF` / `NOTEREF`，插完重算），加改删超链接；列出在 `word_outline`（`word_ref`）。
- **照模板填**：`{{key}}` 占位、`{{#key}}…{{/key}}` 区块（按数组重复，一段里、跨段、表格行）、内容控件（按 tag 或标题），或照模板第 N 段的样子写一串行（`word_fill`）。
- **页图**：借本机 Word 导出 PDF 再画成页图，带一共几页；同一份文件导出过的不再借 Word；没装 Word 给快速查看的第一页缩略图（`word_pages`，Mac）。
- **更新目录和域**：借本机 Word 更新目录（含图表目录）、页码、交叉引用、题注编号，只把结果搬回原文件，别的一字不动；数一共几页；.doc、.rtf、.odt 顺便转成 .docx（`word_update`，Mac）。

Word 插件和引文留在 Pith。设计见 `docs/design.md`，接线见 `docs/toolkit.md`。

## App 怎么引用

```toml
[dependencies]
engine-word = { git = "https://github.com/elenskye/agent-engine", tag = "v1.2.0" }
```

## 开发

```bash
./scripts/check.sh word   # 在仓库根跑
```

样本文档（feature `samples`）写到 `samples/out/`：

```bash
cargo run --example word_samples --features samples
```

命令行（交回 JSON；改文件的工具加 `--out <目录>` 写出；更多例子见 `docs/toolkit.md`）：

```bash
engine tools
```

```bash
engine call word_read '{"file":"论文.docx"}'
```

只看给模型的文字：

```bash
cargo run --example read -- <文件.docx> [从第几段起] [最多几段]
```

## 本机核对（不进 Git、默认不跑）

真实副本、公开样本和对照放仓库根的 `local/word/`（`local/word/public/SOURCES.md` 写了公开样本的来源）。命令在 `engines/word/` 里跑。读、写回、find：

```bash
ENGINE_WORD_REAL=$PWD/../../local/word cargo test --release --features samples --test real -- --ignored --nocapture
```

`real` 里分几项（加测试名只跑一项）：`real_files`（读、原样写回、find）、`real_format`（排版和 Pith 逐字节一样）、`real_tools`（三个排版工具）、`real_extras`（新补五样）、`real_word_count`（全文字数和 Word 一样；Word 数的值由 `python3 -I local/checks/word_counts.py <文件>` 借本机 Word 数）。

润色写回（每段原样写回、随机改几处）：

```bash
ENGINE_WORD_REAL=$PWD/../../local/word cargo test --release --features samples --test edit -- --ignored --nocapture
```

公式读成 LaTeX（每份的每个公式读得出、一个不漏，全部写进 仓库根的 `local/word/math-real.md`）：`ENGINE_WORD_REAL=$PWD/../../local/word cargo test --release --features samples --test real real_math -- --ignored --nocapture`。

真实副本里批注、表格、图片、公式各几个的盘点脚本在 `local/word/checks/survey_v05.py`（本机，不进 Git）。

借本机的 Word 打开生成、改过、排过的文件，更新目录、导出 PDF（Mac；Word 沙盒只认已经授权过的几个路径，见 `tests/word_app.rs`）：

```bash
ENGINE_WORD_REAL=$PWD/../../local/word cargo test --features samples --test word_app -- --ignored --nocapture --test-threads=1
```

规则见根上的 `CLAUDE.md` 和本目录的 `CLAUDE.md`。
