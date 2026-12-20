# HANDOFF

更新于 2026-12-20。发着的是 **1.5.2**（tag `v1.5.2`，工具 67 个）。**在做 1.6.0（PPT 引擎），第 1–7 期做完**，只剩第 8 期（Fable 审核和收尾）。工具 76 个。版本号没升、没打 tag、没重装 `engine`。

## 这一轮（1.6.0 第 6、7 期）做了什么

- **`ppt_pages`**：借本机 PowerPoint 出页图（隐藏的页也出）、每张十二页的总览，或只做体检。
- **老格式**：.ppt、.key（含包目录）借 PowerPoint、Keynote 转了再读、找、出页图，只读；要密码的直接报 `locked`，不弹框。
- **`ppt_readback` 和指纹**：对照原样副本列出站主改过什么，PowerPoint 原样另存不算改动；Rust 接口 `readback::{run, fingerprint, same_content}`，指纹规则冻结成 `ppt1:`。
- **`word_readback` 的分页缺口修了**：列到哪条，续取游标就到哪条；一次正文约 2 万字，一条不裁。
- **借软件更稳**（`core/src/office.rs`）：存、关一律直接按副本的名字，不按序号；取消时副本还没露面的，等它露面再关；包目录先存快照再读。
- **最后审过一次**（站主批的，Astra High，只读，范围是这两期加第 3–5 期的修复）：列了 26 条和 1 条小事，全部改了；读回那 23 条每条先有失败的测试。报告在本机 `local/runs/v1.6.0/review2/astra-report.md`。

## 自己定了什么

- 读回分十二节；改了母版、主题、表格样式的归到「母版、版式和主题」说，不在每页重复。
- 整组加、删只报组合一条；删掉的页不再让「节」「自定义放映」多报一条；备注母版只报改了几处。
- 批注跟着改过的字走，不算换了位置；换到别的字上才算。
- 表格末尾加行，PowerPoint 会把原来的粗底线换成细线，这条照实列出来（站主没动手，但稿子确实变了）。
- 对不准的、没覆盖到的、没读全的单独标出来，不猜。
- 引擎开起来的 PowerPoint、Keynote 用完就退，站主开着的不动（站主定）；退出用 `saving ask`，那一瞬间新开的文稿不会被丢掉。

## 留给审核看的（第 8 期 Fable）

- 最后审核的 23 条读回修复由 Codex Sol 写，我逐处读过、跑过真实样本，**修完以后没有别的模型再审**。重点看 `engines/ppt/src/readback/{extras,diff,uniform}.rs`。
- 我自己改的三处没有别人看过：`core/src/office.rs` 的 `close_all`（等副本露面）、`readback/comments.rs` 的 `follows_text`、`readback/text.rs` 的边框收成一条。
- 真机手改样本 57 份里，有几份是改 XML 再另存做的，不是在界面里点的（`app_menu` 不让经菜单粘贴）。

## 测试

- `./scripts/check.sh` 全部通过（3785 过、0 败，157 个手动跑的跳过）。
- **读回的真实样本**（手动）：23 份文稿各另存两次，都判「内容一样」；57 份手改都检出，文字结果逐份看过；12 种改动两两同时做共 66 组，两处都在清单里；最大一份约 0.1 秒。
- **真 PowerPoint、Keynote**（手动，`--test office -- --ignored`）：16 份真实文件（.pptx、.ppt、.key）全部导出，12 个时刻取消都收得干净，用完没有残留、Keynote 自己退了。
- **`--test object` 的真实文件批量**：过（表格行高那处改过以后重跑的）。

## 已知问题

- PowerPoint 原来没开、引擎开起来又自动退出，这一条没在真机上单独验（站主的 PowerPoint 一直开着；Keynote 同一段代码验过）。
- 取消得特别早时，副本可能一直不露面，要等满 12 秒才交回。
- `WithLinks.ppt`（网上的样本）会弹修复框，真机测试跳过它。
- 读回对不准的情形列在 `engines/ppt/docs/design.md` §6 末尾。
- 「编辑数据」点过的是 `ppt_chart` 接口刚做好时的样本；最后写出来的文件只用真 Excel 打开核对过。列在 `ROADMAP.md`「用户验收清单」。
- 很深的缩放组合里整个换表格、又不写 `box` 时，旧框换成百分比可能超过上限被拒；写 `box` 就行。
- 没有文字标记的零长度格子批注，删那一格可能被拒（只在手工构造的文件上见过）。
- 体检没算：隐藏的母版图形、椭圆这类形状里更窄的写字区；手札体的行高低估一两成。体检的阈值照十几份文稿调的。
- `src/sys/` 以外的非 macOS 分支没在 Linux 上真编。
- `word_readback` 只认清单里的那些属性；改了别的（字距、底纹、表格边框、表格条件格式）指纹不变，读回当成没改。
- 指纹变了、清单又列不出（只改了超链接地址、域代码）时，摘要请 Agent 问站主改了什么。
- 「重新编号」只验了带 `startOverride` 的写法，没在 Word 界面里点过。
- Parallel `fast` 的摘录、Parallel Extract 的正文开头常带网页的导航字。
- 开关不是安全边界；几个进程同时调同一个付费服务时各自按调用前的账本算门槛，没有预占（要改账本格式，两家一起动，没排期）；账本读不了按没花过算。
- Strict 写回、批注落在插入修订上、真稿对比的附件，都没在 Word 界面里打开看过（`ROADMAP.md`「用户验收清单」）。
- `web_fetch` 的 `auto` 后备链在真接口上没走到（本机都取到了），只真跑过指定 `via: parallel`、`via: deepseek`。

## 等站主

- 说「进入第 8 期」就开（Fable 会话：通读、对简报验收、发版、Pomelo 改钉，和 Pith 3.5.0 的收尾同一个会话）。
- 推本仓库 `main`（没有新 tag）。Pomelo 2.1.5、Pith 3.4.4 都钉 `v1.5.2`，不受影响。
- 亲自看的在 `ROADMAP.md`「用户验收清单」，这轮加了「页图和老格式」「读回」两条。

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

- Pith 3.5.0 第 2 期（等第 6 期）、第 3 期起（等第 7 期）都可以开了，开发时用 `ENGINE_BIN` 指 `target/debug/engine`。
- 1.6.0 第 8 期见 `docs/plans/ppt.md` 那一行和「留给第 8 期的」。
