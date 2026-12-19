# HANDOFF

更新于 2026-12-20。发着的是 **1.5.2**（tag `v1.5.2`，工具 67 个）。**在做 1.6.0（PPT 引擎），第 1–5 期做完**：读、找、照模板做整份，改已有的页、字、备注、元素、图表。工具 74 个。版本号没升、没打 tag、没重装 `engine`。

## 这一轮（1.6.0 第 4、5 期）做了什么

都在 `engines/ppt/`，`excel_chart` 的底子在 `engines/excel/src/chart/`：

- **`ppt_edit`**：换字（全稿换词连备注一起）、换格子、换备注；加、复制、挪、删、隐藏页，换版式。批注选中的位置跟着字改。
- **`ppt_object`**：加、改、换、删表格、图片、形状、文本框、连线，换整张表的数据；连线跟着挪。
- **`ppt_chart`**：加、改样子、换数据、整张换原生图表；图、缓存、内嵌工作簿同一份数据。
- **`excel_chart` 两处旧毛病**（站主定这一轮修）：负数轴号的图能改了；换图型时系列颜色和标签跟着走。
- **第 3–5 期审过一次**（站主批的，Astra High，只读）：列了 25 条，24 条改了代码，1 条（同名系列按先后对上）照旧、只改设计稿。报告在本机 `local/runs/v1.6.0/review/astra-report.md`。
- **真机量出第 2 期留下的一个读错**：几层组合要从外往里算位置，原来是从里往外；中间层斜着、外层横竖缩放不一样时差几磅到近百磅。已改，`design.md` §4.3。

## 自己定了什么

- 换版式时谁接上谁照 PowerPoint 量出来的；接不上的留着并提醒，不加空占位符。
- 删页遇到别的页跳到它就拒绝；复制页遇到不认识的关系拒绝。
- 两页共用一张图、只改一页时，连工作簿一起复制（共用 PowerPoint 会要求修复）。
- 组合里的元素不能用 `area`；没有字的元素 `expect` 只认名字，图表另认标题开头。
- 表格说了多宽，列宽之和就写多宽（PowerPoint 不看外框）。
- 图表的数按 15 位有效数字读；一串引用最多 100000 个点，再多当读不了。

## 留给审核看的（第 8 期 Fable）

- 审出来的毛病由 Codex Sol 分三包修，我逐处读过、真机验过，**修完以后没有别的模型再审**。重点看 `excel/src/chart/rework.rs` 的 `stable_prefixes`（给图表重选前缀）、`ppt/src/edit/change/{fields,tables}.rs`。
- `src/sys/` 以外的非 macOS 分支没在 Linux 上真编。
- 体检的阈值照十几份文稿调的；`long.pptx` 报的 64 条没和 PowerPoint 逐条对过。

## 测试

- `./scripts/check.sh` 全部通过（3699 过、0 败，151 个手动跑的跳过）。量字 180 处全对。
- **真实文件批量**（手动）：`--test edit` 换字 1140 处、`--test edit_pages` 2206 批、`--test object`、`--test chart`、Excel `--test real`，都没有不对的。求值和 PowerPoint 逐个比（`--test live`）：343 个元素、296 处字，0 个不一样。
- **真 PowerPoint**：改过的 18 份都能打开，另存前后只差它自己刷新的页码和一张故意写坏的表的外框；几层组合量了 34 例，全对。
- **真 Excel**：图表内嵌工作簿 108 处引用和缓存一致；`--test chart excel_opens_charts_without_repair`、`--test office_visuals` 的两条图表测试通过；同文件两条图片测试这轮没跑（图片代码没动）。

## 已知问题

- **「编辑数据」点过的是接口刚做好时的样本**（组合图、散点图：改一个数，图跟着变，配色和次坐标轴没动）；`ppt_chart` 最后写出来的文件只用真 Excel 打开核对过，没再点一遍。列在 `ROADMAP.md`「用户验收清单」。
- 很深的缩放组合里整个换表格、又不写 `box` 时，旧框换成百分比可能超过上限被拒；写 `box` 就行。
- 没有文字标记的零长度格子批注，删那一格可能被拒（只在手工构造的文件上见过）。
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

- 说「进入第 6 期」就开。
- 推本仓库 `main`（没有新 tag）。Pomelo 2.1.5、Pith 3.4.4 都钉 `v1.5.2`，不受影响。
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

- 1.6.0 第 6 期，见 `docs/plans/ppt.md` 第 6 期那一行和「留给后面的」。Pith 3.5.0 第 2 期等它。
