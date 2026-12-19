# HANDOFF

更新于 2026-12-19。发着的是 **1.5.2**（tag `v1.5.2`，工具 67 个）。**在做 1.6.0（PPT 引擎），第 1、2 期做完**：读得了、找得到，还不能写。版本号没升、没打 tag、没重装 `engine`。

## 这一轮（1.6.0 第 2 期）做了什么

新包 `engine-ppt`（`engines/ppt/`），工具 67 → 69：

- **`ppt_read`**：不写页给全篇概览；写了给那几页的文字、表格、图表的数、备注、两种批注、元素编号，图片可以附上。没读完用 `next` 接着取，拼起来一字不差。
- **`ppt_find`**：正文、表格、图表、备注、批注、替代文字、链接、节名都找得到，给页码、元素和第几段或哪一格。
- **语义模型**（`src/model/`）：位置、字号、字体、颜色、填充、背景、项目符号照 PowerPoint 的规则一层层求出来，记着来自哪一层。规则有些规范没写或和规范不同，是拿真 PowerPoint 一条条试的，在 `docs/design.md` §4.3。
- **独立核对** `src/verify/`（另一套读法）和**代码生成的样本** `samples/out/`（九份，PowerPoint 都打得开）。
- 接线：`cli/`、`scripts/check.sh`、`skills/engine-ppt/`、`docs/toolkit.md`、`README.md`、`THIRD_PARTY.md`、`CHANGELOG.md`；两份清单从 `docs/drafts/` 挪进 `tools/`。
- 顺手清了 Pith 开发留下的磁盘占用：开发数据挪进 `~/Documents/Sandbox/`，编译缓存清掉（Pith 那边有一笔提交）。

## 自己定了什么

- 清单比草案少了 .ppt、.key 那几样（第 6 期才做得到），现在遇到就报 `unsupported`、请用户另存成 .pptx；`ppt_read` 多了 `after`（续取）。
- 文件里的字以 `#`、`[`、`备注：` 这类开头时，前面加 `\`，冒充不了引擎写的行；`data` 里是原文。
- 批注选中的字和记着的摘要对不上时，只说挂在哪个元素，不猜是哪几个字。
- 图表每组最多读 100000 个点，超了截断并写明。
- 新式图表（瀑布、漏斗）只读，图型写中文名。

## 留给审核看的

- Astra High 审过一轮（站主同意的），17 条：15 条照改；第 7 条有一半没采纳（实测证明现在对：版式的颜色覆盖在页上仍然有效）；第 9 条先改一部分，文字合并的比较口径归第 7 期。**修完没再请 Astra 看**，是我对着复现样本和真 PowerPoint 验的。
- 留给后几期的写在 `docs/plans/ppt.md` 分期表下面。
- 颜色的 `gray` 变换没推出准确公式，用近似。

## 测试

2026-12-19：

- `./scripts/check.sh`：全部通过（3436 过、0 败、142 条手动跑的跳过）。`ppt_read` 360、`ppt_find` 314 token，目录 1560（线是 2200）。
- 和真 PowerPoint 逐个比（`tests/live.rs`，手动跑）：13 份文稿 343 个元素的位置、296 处字的字号字体颜色，0 处不一样；另有 74 例专门测规则的夹具进了自动测试。
- 真实文件（手动跑）：18 份全打得开，文字 996/996 段都读得出；三份内置母版核对零问题。
- 生成样本在 PowerPoint 里打开、另存、导 PDF 都成功；另存前后引擎读出来的一样，只差自动日期和公式里的字形（PowerPoint 自己改写的）。
- 没花钱。

## 已知问题

- **读回的分页缺口**（2026-12-19 审 PPT 计划时查到，已对过代码）：`word_readback` 给模型的文字每节只列 20 条（`engines/word/src/tools/readback.rs` 的 `LIST`），续取要一节超过 300 条才给；一节 21–300 条时，只看文字的调用方（Pith 的对话）看不到第 21 条以后的，Pith 的闸门却记成读回过了。站主定并进 1.6.0 第 7 期修（Pith 那边 3.5.0 第 3 期）。
- 读回只认清单里的那些属性；改了别的（字距、底纹、表格边框、表格条件格式）指纹不变，读回当成没改。
- 指纹变了、清单又列不出（只改了超链接地址、域代码）时，摘要请 Agent 问站主改了什么。
- 「重新编号」只验了带 `startOverride` 的写法，没在 Word 界面里点过。
- Parallel `fast` 的摘录、Parallel Extract 的正文开头常带网页的导航字。
- 开关不是安全边界；几个进程同时调同一个付费服务时各自按调用前的账本算门槛，没有预占（要改账本格式，两家一起动，没排期）；账本读不了按没花过算。
- Strict 写回、批注落在插入修订上、真稿对比的附件，都没在 Word 界面里打开看过（`ROADMAP.md`「用户验收清单」）。
- `web_fetch` 的 `auto` 后备链在真接口上没走到（本机都取到了），只真跑过指定 `via: parallel`、`via: deepseek`。

## 等站主

- 说「进入第 3 期」就开。
- 推本仓库 `main` 和 Pith 的 `main`（都没有新 tag）。Pomelo 2.1.5、Pith 3.4.4 都钉 `v1.5.2`，不受影响。
- 亲自看的在 `ROADMAP.md`「用户验收清单」。

## 要留意的

- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找）。装着的 `engine` 是 1.5.2，外链和 `dirty` 的修复要到 1.6.0 发版重装才有；要先用就 `ENGINE_BIN` 指 `target/debug/engine`。
- 测借 Word 的脚本别中途掐断：框和副本会留在 Word 里，后面的全卡住。先 `sh local/ppt/checks/word_reset.sh`（只关 `engine-` 开头的）。
- Codex 沙箱里绑不了本机端口、`textutil` 联系不上帮手进程、本机识别会 `ocr_failed`：这几类测试在沙箱外跑。Codex 会整份改写 `HANDOFF.md`，任务书里要写「别动 HANDOFF」。
- 两家的锁文件换本机包后要 `cargo update -p engine-core …` 才真的用上本机的包。
- 全量检查、两家的检查别和别的大编译挤在一起跑。
- Codex 沙箱里别跑 `pnpm install`、`pnpm exec`、`npx`（会去下载、把 App 的 `node_modules` 弄空）；任务书里写明用 `node_modules/.bin/` 下的命令。
- 用 Codex 派活要看它日志的末尾：额度用完也是正常退出，回报是空的。
- `tests/live.rs` 比的数在 `local/ppt/live/`（不进 Git）；换了样本用 `local/ppt/checks/t11_live.py` 从 PowerPoint 重取。

## 下一步

- 1.6.0 第 3 期（模板和生成，一个 Opus 会话）：先读 `engines/ppt/CLAUDE.md`、`docs/design.md` §4、§7、§8、§10、§11，`docs/plans/ppt.md` 第 3 期那一行和下面「第 2 期留给后面的」。做 `ppt_template_info`、内置默认母版、`ppt_create`、体检。
- Pith 3.5.0 第 2 期等本仓库第 6 期。
