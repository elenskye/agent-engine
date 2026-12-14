# HANDOFF

更新于 2026-12-14。发着的是 **1.3.0**（tag `v1.3.0`）。**1.4.0 `word_readback` 的三期都做完了**（版本号已是 1.4.0），没打 tag：`CHANGELOG.md` 和 tag `v1.4.0` 留给 Pith 3.2.0 第 9 期（审核和收尾）的 Fable 会话（`ROADMAP.md`）。

## 这一轮（1.4.0 第 1–3 期）做了什么

- **第 1 期**：清单 `engines/word/tools/word_readback.json`、设计稿 `engines/word/docs/design.md` §12.17、决定 `engines/word/docs/decisions.md`「读回」。站主 12-14 看过清单，定了 Pomelo 默认不给。
- **第 2 期**：`engines/word/src/readback/`（文字、格式、样式、页面、批注、修订、全文统一候选、内容指纹）、工具外壳 `src/tools/readback.rs`、样本 `src/samples/readback.rs`、测试 `tests/readback.rs`（36 个）；`compare` 拆出对齐给读回共用（`word_compare` 行为不变）、`revise` 记接受前后段的对应、`spec::FONT_ALIASES` 补到 24 对中文字体别名。开关默认值 Pomelo 关 `word_readback`（`cli/src/defaults.rs`、core 设计稿 §14.2）。工具 61 → 62。README、`docs/toolkit.md`、`skills/engine-word/SKILL.md` 一起改。
- **第 3 期**：真实副本和借本机 Word 的核对（见「测试」），查出 Word 另存会改的六种写法，全都按同一个值算（决定写在 `engines/word/docs/decisions.md`「读回」）。

### 自己定了什么

- 内容指纹不单做工具：结果里给 `data.fingerprint`（`wfp1:` 开头），另有 Rust 接口 `readback::fingerprint` 给 Pith 排版前用。
- 参数叫 `file`（站主那份）和 `original`。
- 脚注尾注整组对齐（按正文里引用的先后），不按序号一对一：前面插一条脚注时，后面的不会错开一位去比。
- 样式按「同 id 同名 → 同名（内置样式中英文名归一）→ 对齐上的段投票 → 同 id」对上，比有效值；只列有段用到的样式。
- 带 SVG 的图只认 SVG 的字节；`HYPERLINK` 域当超链接算；写了悬挂字符数的段比「左缩进 − 悬挂」。
- 测试用的开关 `readback::fail_accept`（feature `samples`），用来造「内存里接受修订失败」的情况。

### 留给审核看的

- `readback/` 约 3000 行，Codex 写了初稿，Opus 审过一轮（7 条）、按 Word 实测又改了两轮；审核时重点看 `format.rs` 的叠法（开关属性按层取反、字符缩进）和 `text.rs` 的后备配对。
- 后备配对只按位置配两头：中间剩下的一块段数不等、又超封顶时还是整块加删（长文里几处插删段、每段又都改过的）。
- docDefaults 和段落样式都写加粗时 Word 显示什么没借 Word 核过；表格样式那一层没叠。
- 清单的 `details` 很长（读回规则多）；Pith 3.3.0 接的时候看要不要压。

## 测试

- `./scripts/check.sh`（12-14，第 2 期提交前）：全部通过（合计 3181 过、0 失败、136 忽略；clippy、fmt 过）。
- 真实副本：`ENGINE_WORD_REAL=$PWD/local/word cargo test -p engine-word --features samples --test real real_readback -- --ignored`：44 份全过（模拟 Word 另存，指纹不变、清单空；改一个字只列一处）。`real_format` 也过（排版对照没变）。
- 借本机 Word（`engines/word` 下，`--features samples --test word_app … -- --ignored`）：
  - `word_resave_reads_back_the_same`：样本、`create` 现做的报告、`public/` 里 6 份论文，Word 原样另存后 8 份都是 `same_content`。
  - `word_edits_read_back`：Word 里替换一个词、改几个字的字号、开着修订再改一处，读回列出「公开 → 参考」、「10.5 磅 → 14 磅（最后一轮复查）」，修订另列、文字改动带修订编号。
- 没跑：Pith、Pomelo 的检查（两家开发期间照旧钉 `v1.3.0`，这一版的代码进不去；发版改钉时跑）。

## 已知问题

- 读回只认清单里的那些属性；改了别的（比如字距、底纹、表格边框）指纹也不变，读回当成没改。
- 指纹变了、清单又列不出（只改了超链接地址、域代码）时，摘要请 Agent 问站主改了什么。
- 开关不是安全边界：终端里的 Agent 也跑得动 `engine callers set`（根 `docs/decisions.md`「工具开关」）。
- 几个进程同时调同一个付费服务时各自按调用前的账本算门槛，没有预占。

## 等站主

- **推本仓库的 `main`**：1.4.0 三期的提交都在本地（tag 等 Pith 3.2.0 第 9 期打）。
- **Pomelo 2.1.3 的引擎那一半还没装**：要等 Pomelo 的会话改回钉 `v1.3.0`、装正式版（正式版 Pomelo 读清单不交 `caller`，算「其他」）。
- 总览画布发在原来「agent-engine 架构图」的链接上；旧的「engine-word 示意图」「engine-excel 示意图」删不删。
- 亲自看的在 `ROADMAP.md`「用户验收清单」（1.4.0 加了一条）。

## 要留意的

- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找；直接 `cargo build --features pdfium` 不设就链接失败）。
- Codex 在沙箱里跑 `pnpm` 会因为没网把 `node_modules` 清空；给它的任务书里写明别跑 `pnpm install`，`pnpm check` 留在沙箱外跑。
- 全量检查、两家的检查别和别的大编译挤在一起跑：内存吃紧时测试进程会被系统杀掉，不是断言失败。
- 两家的锁文件换本机包后要 `cargo update -p engine-core …` 才真的用上本机的包。

## 下一步

Pith 3.2.0 第 9 期（Fable 会话）：通读 `v1.3.0..HEAD`，`./scripts/check.sh` 全过后写 `CHANGELOG.md` 的 1.4.0（新工具 `word_readback`、Rust 接口 `readback::fingerprint`、`FONT_ALIASES` 多了别名、开关默认值 Pomelo 关 `word_readback`；App 升级不用改代码），打 tag `v1.4.0`，重装 `engine`；站主推了以后两家改钉 `v1.4.0`、跑检查。Pith 的「读回」工具在 3.3.0 第 4 期接（参数 `file`、`original` 都是文件，Pith 的 `engines.rs` 要把 `original` 加进读文件的参数表）。
