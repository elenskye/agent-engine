# HANDOFF

更新于 2026-12-20。发着的是 **1.5.2**（tag `v1.5.2`，工具 67 个）。**在做 1.6.0（PPT 引擎），第 1–3 期做完**：读得了、找得到、照模板做得出整份；还不能改已有的稿子。版本号没升、没打 tag、没重装 `engine`。

## 这一轮（1.6.0 第 3 期）做了什么

工具 69 → 71，都在 `engines/ppt/`：

- **`ppt_template_info`**（`src/template/`）：一份 .pptx、.potx 有哪些版式、什么时候用、占位符叫什么、大约放多少字，主题色和字体。
- **自带的默认模板**（`template::builtin()`）：十二个版式，站主选的深蓝；样本在 `samples/out/default.pptx`。
- **`ppt_create`**（`src/edit/`）：占位符里的字、表格、图片、形状、连接线、备注，三种定位；有错一次列全；写完独立核对、再读回来比，过了才交。
- **体检**（`src/check/`、`src/sys/`）：装不下、出界、重叠、空占位符、缺字体、看不清的颜色，随 `ppt_create` 的结果给。
- 接线：Pomelo 默认关这两件（`cli/src/defaults.rs`）；清单从 `docs/drafts/` 挪进 `tools/`；设计稿、决定、`toolkit.md`、技能、`CHANGELOG.md`、`ROADMAP.md` 跟着改。

站主这一轮定的：默认母版用深蓝；**SVG 先不收**。可以等做 engine-image 时补：新放 SVG 要配一张光栅图给老版本看，栅格化正是图片引擎的事；记在 `ROADMAP.md`「以后」，现在请调用方先转成 PNG。

## 自己定了什么

- 页码自动带（标题页不带），照模板的起始页码；页脚照抄版式上的字，提醒一次写的是什么（常是模板作者留下的）。
- 网格收进母版正文的上下，格子的缝从草案的 1.5% 放宽到 2.5%，中间放得下箭头。
- 强调色太浅时，形状里的字和表头改用看得清的主题色。
- 照模板新建时，主部件的关系走白名单；模板自己本来有的毛病放过，我们写的一处都不放过。
- 量字手写了 CoreText 绑定，没加依赖。

## 留给审核看的（第 8 期 Fable）

- **这一期没有别的模型审过**：Codex、AGY 的额度都用尽了（Carbon High 起了一次，一个字没写出来就断）。我自己读了 `src/edit/` 的写法、`src/sys/`、`src/check/measure.rs` 和 `fonts.rs`，再对着真 PowerPoint 验；`src/check/` 的 `scene.rs`、`contrast.rs`、`table.rs`、`mod.rs` 后半没细读。
- 重点看：`edit/create.rs` 的 `presentation.xml` 改写和关系白名单、`edit/package.rs` 的内容类型、`sys/coretext.rs` 的 `unsafe`。
- 体检的阈值照十几份文稿调的；「缩字的估算放宽 3%」只有两个框作依据。生成样本上报的那些（`long.pptx` 64 条）没和 PowerPoint 逐条对过。
- `src/sys/` 以外的非 macOS 分支只换掉 `cfg` 编过，没在 Linux 上真编。

## 测试

2026-12-20：

- `./scripts/check.sh`：全部通过（3500 过、0 败、147 条手动跑的跳过）；之后只改了连接点和它的测试，`check.sh ppt` 重跑通过。单件定义 `ppt_create` 965、`ppt_template_info` 161 token（线是 1000），目录没超。
- **真 PowerPoint 生成验收**（`t14_create.py`、`t15_residue.py`，手动）：自带的加十份模板（三份内置母版、一份转成 .potx 的、`bug59273.potx`、五份公开的真实文稿），各 14–17 页：打开另存不报错，另存前后引擎读出来一样；没有示例页留下的东西，没有写死的颜色字体，PowerPoint 数到的原生表格个数对。页图逐张看过。
- **边角**（`t16_create_edges.py`，手动）：连接点在 PowerPoint 里挪形状验，72 条线全对（先查出 chevron 两个点错了，已改）；四种拍摄方向的照片都正；表情、右起文字、没配对的星号原样；两百页 1 秒出，另存前后一样。
- 量字：行数和 PowerPoint 比，夹具 180/180，真实文稿 313/314。
- 没花钱。

## 已知问题

- 两份内置母版（peck、pith）的章节「编号」框、peck 的「数字」框比字矮，PowerPoint 会缩字；自带的默认模板已加高，那两份是站主的样本，没动。
- 体检没算：隐藏的母版图形、椭圆这类形状里更窄的写字区；手札体的行高低估一两成。

- **读回的分页缺口**（2026-12-19 审 PPT 计划时查到，已对过代码）：`word_readback` 给模型的文字每节只列 20 条（`engines/word/src/tools/readback.rs` 的 `LIST`），续取要一节超过 300 条才给；一节 21–300 条时，只看文字的调用方（Pith 的对话）看不到第 21 条以后的，Pith 的闸门却记成读回过了。站主定并进 1.6.0 第 7 期修（Pith 那边 3.5.0 第 3 期）。
- 读回只认清单里的那些属性；改了别的（字距、底纹、表格边框、表格条件格式）指纹不变，读回当成没改。
- 指纹变了、清单又列不出（只改了超链接地址、域代码）时，摘要请 Agent 问站主改了什么。
- 「重新编号」只验了带 `startOverride` 的写法，没在 Word 界面里点过。
- Parallel `fast` 的摘录、Parallel Extract 的正文开头常带网页的导航字。
- 开关不是安全边界；几个进程同时调同一个付费服务时各自按调用前的账本算门槛，没有预占（要改账本格式，两家一起动，没排期）；账本读不了按没花过算。
- Strict 写回、批注落在插入修订上、真稿对比的附件，都没在 Word 界面里打开看过（`ROADMAP.md`「用户验收清单」）。
- `web_fetch` 的 `auto` 后备链在真接口上没走到（本机都取到了），只真跑过指定 `via: parallel`、`via: deepseek`。

## 等站主

- 说「进入第 4 期」就开。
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

- 1.6.0 第 4 期（编辑，一个 Opus 会话）：`ppt_edit`、`ppt_object`。先读 `engines/ppt/CLAUDE.md`、`docs/design.md` §3、§4.7、§7、§10、§11，`docs/plans/ppt.md` 第 4 期那一行和「留给后面的」。页内对象直接用 `src/edit/object.rs`，包用 `src/edit/package.rs`。
- Pith 3.5.0 第 2 期等本仓库第 6 期。
