# HANDOFF

更新于 2026-12-15。发着的是 **1.4.0**（tag `v1.4.0`，由 Pith 3.2.0 第 9 期「审核和收尾」的 Fable 会话打；`main` 和 tag 等站主推）。

## 这一轮（1.4.0 审核和发版）做了什么

通读 `v1.3.0..HEAD`，对 `word_readback` 做了一轮审核、两轮修复、一轮独立复核，然后发版。

- **审核查出并修掉的**（`engines/word/src/readback/`、`compare/`、`tools/readback.rs`、清单和文档）：
  - 开关属性（加粗这类）的叠法：借 Word 逐字核了 54 种组合，规则是「表格、段落、字符三类样式各取链上最近的声明，和文档默认不同的各反转一次；直接格式按绝对值」。原实现在三种组合上和 Word 不一样。
  - 悬挂缩进：有悬挂字符数时 Word 不用 `left` 的 twips，只比左缩进字符数（借 Word 实测 8 种写法）。
  - 主题色按 tint / shade 求 RGB；编号实例的覆盖生效；样式循环能结束；修订后的格式范围按原稿各来源段拆条。
  - 每节超过 `limit` 能续取（参数 `after`、结果 `next`，`counts` 始终是全量）；结果写明按哪种修订状态比的（`revision_view`）；批注带锚点和挪没挪。
  - 相似段大块插入不再整片错位（配对的带围着主对角线开）；前面加段、加字时批注不再误报「位置变了」、链接不再误报「范围变了」；表格属性按表、按格配对，加行、格首加段不再报假的列宽、合并。
  - 列表「重新编号」能读出来（认编号实例上的覆盖）。
  - Strict 格式的 .docx 报 `strict_ooxml`；文件坏了写明是哪一份。
- **指纹**：前缀 `wfp2:`（`wfp1:` 只在开发期间用过，没发过）。图片显示尺寸、裁切、表格列宽不进指纹（Word 另存会抖动：实测图片最多 0.65 磅、列宽 1 twip），只在清单里带容差比；`same_content` = 指纹相同且这几项在容差内。决定和实测记在 `engines/word/docs/decisions.md`「读回」。
- **发版**：`CHANGELOG.md` 1.4.0、`ROADMAP.md`、本文件；tag `v1.4.0`；重装了 `engine`（1.4.0）。

### 自己定了什么

- 「Word 另存会抖动的连续量不进指纹、带容差比」这条规矩和三个容差（图片 1 磅且 2%、裁切 2%、列宽 0.05 厘米）。
- 指纹前缀不再升（`wfp2:` 是第一个发出去的）。
- 「重新编号」只认覆盖，不算每段显示的号码（那样中间加一项，后面每项都会报）。

## 测试

2026-12-15，都在最终代码上跑的：

- `./scripts/check.sh`：全部通过（合计 3204 过、0 失败、137 忽略；clippy、fmt 过）。
- 真实副本：`ENGINE_WORD_REAL=$PWD/local/word cargo test -p engine-word --features samples --test real real_readback -- --ignored --exact`：44 份全过。
- 借本机 Word（`cargo test -p engine-word --features samples --test word_app <名字> -- --ignored --exact`）：
  - `word_resave_reads_back_the_same`（要 `ENGINE_WORD_REAL`）：9 份（样本、现做的报告、缩进和重新编号的现做样本、6 份论文）Word 原样另存后都是 `same_content`。
  - `word_toggle_matches_engine`：7 组开关属性的叠法和 Word 显示的一致。
  - `word_edits_read_back`：Word 里替换一个词、改字号、开着修订再改一处，读回都列得出。
- 没跑：Pith、Pomelo 的检查（改钉 `v1.4.0` 时跑；这一版对两家没有接口变化）。

## 已知问题

- 读回只认清单里的那些属性；改了别的（字距、底纹、表格边框、表格条件格式）指纹不变，读回当成没改。
- 指纹变了、清单又列不出（只改了超链接地址、域代码）时，摘要请 Agent 问站主改了什么。
- 「重新编号」只验了带 `startOverride` 的写法另存后保留，没在 Word 界面里点过「重新开始于 1」（记在 `ROADMAP.md`「用户验收清单」）；某个版本的 Word 要是用「复制一份抽象编号」的办法重新编号，认不出来。
- 开关属性「同一类样式沿 basedOn 就近取」只验了每类各一层，同类链上开、关叠加的没借 Word 核。
- 清单的 `details` 很长（读回规则多）；Pith 3.3.0 接的时候看要不要压。
- 开关不是安全边界：终端里的 Agent 也跑得动 `engine callers set`（根 `docs/decisions.md`「工具开关」）。
- 几个进程同时调同一个付费服务时各自按调用前的账本算门槛，没有预占。

## 等站主

- **推本仓库的 `main` 和 tag `v1.4.0`**（先推本仓库，Pith 再推）。推了以后 Pith 才能改钉 `v1.4.0`、装正式版。
- **Pomelo 2.1.3 的引擎那一半还没装**：要等 Pomelo 的会话改回钉 tag、装正式版（正式版 Pomelo 读清单不交 `caller`，算「其他」）。Pomelo 改钉 `v1.4.0` 不用改代码。
- 总览画布发在原来「agent-engine 架构图」的链接上；旧的「engine-word 示意图」「engine-excel 示意图」删不删。
- 亲自看的在 `ROADMAP.md`「用户验收清单」（1.4.0 一条）。

## 要留意的

- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找；直接 `cargo build --features pdfium` 不设就链接失败）。
- Codex 在沙箱里跑 `pnpm` 会因为没网把 `node_modules` 清空；给它的任务书里写明别跑 `pnpm install`，`pnpm check` 留在沙箱外跑。沙箱里 `textutil` 不通，旧格式转换的 4 个测试会挂，沙箱外过。
- 借本机 Word 的测试（`word_app`）必须在沙箱外跑；改了读回的格式规则以后一定重跑 `word_resave_reads_back_the_same`：合成样本测不出「Word 另存会改写法」这类问题。
- 全量检查、两家的检查别和别的大编译挤在一起跑：内存吃紧时测试进程会被系统杀掉，不是断言失败。
- 两家的锁文件换本机包后要 `cargo update -p engine-core …` 才真的用上本机的包。

## 下一步

- Pith 3.3.0 第 4 期接「读回」工具：参数 `file`、`original` 都是文件，Pith 的 `engines.rs` 要把 `original` 加进读文件的参数表；排版时留原样副本、先比 `readback::fingerprint`。
- 1.5.0（新搜索和 OpenAlex）跟 Pith 3.4.0，计划在 `ROADMAP.md`。
