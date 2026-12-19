# HANDOFF

更新于 2026-12-19。发着的是 **1.5.2**（tag `v1.5.2`，工具 67 个）。**在做 1.6.0（PPT 引擎），第 1 期做完**：设计和实测，没写 PPT 的实现。版本号没升、没打 tag、没重装 `engine`。

## 这一轮（1.6.0 第 1 期）做了什么

**PPT 的设计**（`engines/ppt/`，新）

- `docs/design.md`：两层模型、支持边界表、十一条「开工前实测」的结论（§4）、指纹初版（§5）、差异的结构、生成和核对的规矩、九件工具的大小和按动作列的检查表（§11）。
- `docs/decisions.md`：为什么这样定；「图表参数：以后各引擎照这套」是 1.6.0 发版后重排 `excel_chart` 的底稿。
- `docs/drafts/*.json`：九份清单草案，各四到六个例子，过了 `core` 的自检。**最大的 `ppt_chart` 996**，`ppt_create` 965、`ppt_object` 952、`ppt_edit` 620，其余 161–328；目录 1510 → 1739（线是 2200）。
- `CLAUDE.md`：这个引擎的规矩。`docs/plans/ppt.md` 跟着改：八件变九件，第 4、5、6 期补了实测带出来的事。
- 本机的（不进 Git，来源见 `local/ppt/SOURCES.md`）：三份内置母版的样子（Pith 学术、Pomelo 分享、Peck 技术）、公开样本 22 份、实测脚本 `local/ppt/checks/`。

**修了两处已有的毛病**（站主当场定随 1.6.0 发，`CHANGELOG.md`「1.6.0（开发中）」）

- **借 Word、Excel 时会往外发请求**：文件里外链的图片、远程模板，Office 打开就去取、不问，对方能知道文件被打开了；清单却写着不联网。`core` 加 `office::without_remote`，交出去的副本先换掉。真机前后对比：Word 12 次 → 0，Excel 8 次 → 0。
- **`word_pages`、`word_update` 遇到带 `w:dirty` 的域会弹框卡住**：和 `updateFields` 一样从副本里去掉。原来要等人点掉才走，现在 8 秒、4 秒做完。
- 改的文件：`core/src/office.rs`、`engines/word/src/pages/mod.rs`、`engines/word/src/update/mod.rs`、`engines/excel/src/office.rs`、三份清单的 `details`、对应的设计文档。

## 自己定了什么

- **图表单拆成第九件 `ppt_chart`**（照站主写的退路，问过、站主点了头）：放进 `ppt_create`、`ppt_object` 两件都要 1370 上下。做带图表的稿子要两步。
- 元素不写 `kind`，写了哪种内容就是哪种；位置三种写法共用一份；`data` 首行系列名、首列分类，数用字符串、缺值写空字符串。
- 母版的中文字体由苹方换成微软雅黑：PowerPoint 认不到苹方，本来就画成微软雅黑，样子不变。
- 批注的锚点由引擎跟着字改（PowerPoint 不会替我们修）；摘要的算法试出来了，第 4 期做。
- 外部工作簿的链接不换（Excel 早已设成不更新，改了地址会改公式的字）。

## 留给审核看的

- `ppt_chart` 离 1000 只差 4，以后加参数要先腾地方。
- 没测到的：包目录的 .key（没有公开样本，第 6 期）；一段里有表情符号、软换行时批注锚点怎么数（第 4 期写之前）；修复框里写了什么（引擎看不到，进了用户验收清单）。
- .doc、.xls、.ppt、.rtf 是旧格式，副本里的外链换不了，原样交；没测它们会不会去取。

## 测试

2026-12-19：

- `./scripts/check.sh`：全部通过（3357 过、0 败、137 条手动跑的跳过）。分两次跑的：core、PDF、网页一次，Word、文字、Excel、命令行在改好一条测试的开关以后又一次；core、PDF、网页在那之后没动过。
- 新加的自动测试三条：关系部件怎么换、交给 Word 的副本安静又不联网、交给 Excel 的副本不去取。
- 真机：`local/ppt/checks/t06d`、`t06e`、`t06f`（Word、Excel、.odt、网上的外部工作簿、`IMAGE()`、图片域），都是 0 次连接；PowerPoint、Keynote 的实测在设计稿 §4。
- 设计稿经 Codex Astra Medium 审过一轮（问过站主）：十六条全部处理。没有花钱的真跑。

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

- **看设计稿和九份清单草案**：`engines/ppt/docs/design.md`（先看支持边界和 §11）、`engines/ppt/docs/drafts/`。点头了才开第 2 期。
- 推本仓库 `main`（没有新 tag）。Pomelo 2.1.5、Pith 3.4.4 都钉 `v1.5.2`，不受影响。
- 亲自看的在 `ROADMAP.md`「用户验收清单」（新加两条：三份母版、修复框）。
- PowerPoint 自己的临时目录里留下一份测试 PDF（`~/Library/Containers/com.microsoft.Powerpoint/Data/tmp/engine-a.pdf`，示例母版，1.4 MB），程序删不掉，想清就自己删。

## 要留意的

- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找）。装着的 `engine` 是 1.5.2，外链和 `dirty` 的修复要到 1.6.0 发版重装才有；要先用就 `ENGINE_BIN` 指 `target/debug/engine`。
- 测借 Word 的脚本别中途掐断：框和副本会留在 Word 里，后面的全卡住。先 `sh local/ppt/checks/word_reset.sh`（只关 `engine-` 开头的）。
- Codex 沙箱里绑不了本机端口、`textutil` 联系不上帮手进程、本机识别会 `ocr_failed`：这几类测试在沙箱外跑。Codex 会整份改写 `HANDOFF.md`，任务书里要写「别动 HANDOFF」。
- 两家的锁文件换本机包后要 `cargo update -p engine-core …` 才真的用上本机的包。
- 全量检查、两家的检查别和别的大编译挤在一起跑。
- Codex 沙箱里别跑 `pnpm install`、`pnpm exec`、`npx`（会去下载、把 App 的 `node_modules` 弄空）；任务书里写明用 `node_modules/.bin/` 下的命令。

## 下一步

- 站主看过设计稿 → 开 1.6.0 第 2 期（底座和读，一个 Opus 会话）：先读 `engines/ppt/CLAUDE.md`、`docs/design.md` §1–§5、§10，`docs/plans/ppt.md` 第 2 期那一行；清单从 `drafts/` 挪进 `tools/` 再注册。
- Pith 3.5.0 第 1 期（对话附件）同一个会话做完了；它的第 2 期等本仓库第 6 期。
