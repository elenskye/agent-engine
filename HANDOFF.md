# HANDOFF

更新于 2026-12-21。发着的是 **1.6.0**（tag `v1.6.0`，工具 76 个）。**1.7.0（图片引擎、音频引擎）拟好了计划，还没开工**，等站主看过。

## 这一轮（1.7.0 拟计划）做了什么

- **调研**（Codex Sol High，只读）：本机转写选型、云端转写（百炼、OpenAI）、Mac 上不靠 ffmpeg 的音频读写和 VAD、图片引擎选型（格式、C2PA、国标 AIGC 标识、SVG、Vision），外加三份仓库勘察（新增引擎要动哪里、`core` 能复用什么、两家 App 的接入点）。报告在 `local/runs/v1.7.0/plan/`（不进 Git）。
- **计划**：`docs/plans/1.7.0.md`（站主定的九件事、和简报不一样的地方、架构、十二件工具、十一期、风险）；分期表在 `ROADMAP.md`。两份简报原样收在 `docs/plans/image.md`（替掉原来三行的占位）、`docs/plans/audio.md`。
- **审核**：Astra High 只读审了一轮计划草稿（回报在 `local/runs/v1.7.0/plan/review.report.md`），九条「必须改」都并进了计划：留底不拿指纹当通行证、`.vtt` 之外另存结构化状态和锁、本机和云端转写拆成两件工具、`core` 要动四处而不是一处、预占 15 分钟失效盖不住长任务、百炼临时存储的边界照实写、后端要能声明切片长度和时间能力、Office 三家的换图逻辑要各自改、C2PA 只搬认得的结构。分期从九期改成十一期，音频选型实测提前到和图片并行。
- 改的文件：`docs/plans/1.7.0.md`（新）、`docs/plans/audio.md`（新）、`docs/plans/image.md`、`ROADMAP.md`、本文件。没动代码，版本号还是 1.6.0。

## 测试

- 这一轮只改文档，没跑 `./scripts/check.sh`。

## 已知问题

- **满载时冷启动的 Excel 不回应脚本**：验收里碰到两次（三份大编译同时跑、负载八十多）。事后加压重试（负载三十到六十多，冷启动，这一版的代码四轮、旧代码两轮）全过，没能再现，没定位到原因。引擎这时报「停在对话框上」、副本留着下次再关。记在 `ROADMAP.md`「已知局限」。
- **可调形状的写字区**（Pith 3.5.0 收尾时在真 PowerPoint 里量的，2026-12-21）：圆角矩形、三角、左右箭头、平行四边形共 68 个变体（调整值取两端和中间，宽框、窄高框各一遍），引擎算的写字矩形和 PowerPoint 实测差在 0.1pt 内，没有误报。**漏报一种，待修**：调整值把写字区调成零宽或零高时（箭头 adj1=0、adj1=100000 加 adj2 最大、平行四边形 adj 最大，13 个变体）字全在形状外面，体检不报：`engines/ppt/src/check/mod.rs` 的 `overflow()` 在 `frame.width() <= 0.0 || frame.height() <= 0.0` 时直接返回；框里有字、写字区宽或高不到 1pt 时该报一条装不下。六边形没量成：手写 `a:avLst`（`<a:gd name="adj" fmla="val …"/>`，带不带 `vf` 都一样）的六边形 PowerPoint 打开要修复，原因没查清，引擎的 `ppt_read` 和体检察觉不到；改用「让 PowerPoint 自己新建六边形再设调整值」的办法还没跑。
- `word_pages` 第一次报「Word 没能打开」、重试就好：2026-12-21 拿 48 页的真实论文冷启动 5 轮、热启动 3 轮（负载 2–3）全过，没复现；Word 从叫起到文档出现只要 2.3 秒，引擎等 60 秒（`engines/word/src/pages/word.rs` 的 `EXPORT`）。推测是 Word 停在对话框上、或启动卡住时 `open -g` 被丢掉（同一天在 PowerPoint 上见过：修复框挂着时后面的 `open` 都不理）。**待改**：`export()` 里等不到副本时再开一次、再试一次；错误说成「Word 一分钟内没打开副本（可能停在对话框上）」并标可重试，不说成文件打不开。
- 修复框挂着或刚取消时，PowerPoint 不理会后面的 `open`，退掉重开才恢复（2026-12-21 实测）。引擎这时会等到时限。
- 「编辑数据」没在界面里点：样本在 `local/ppt/acceptance/charts.pptx`，列在 `ROADMAP.md`「用户验收清单」。PowerPoint for Mac 的 AppleScript 字典里没有图表，脚本走不了这条路（`local/ppt/checks/t20_chart_parts.py` 的 edit 模式跑不通），只能界面上点。不借 PowerPoint 核过的：第 4、5 页的折线都在次轴（右边、`crosses max`），第 4 页格式 `0%`，内嵌工作簿和缓存一致。
- `WithLinks.ppt`（网上的样本）会弹修复框，真机测试跳过它。
- `src/sys/` 以外的非 macOS 分支只交叉 clippy 过，没在 Linux 上真跑。

## 等站主

- **看 1.7.0 的计划**（`ROADMAP.md` 的分期表、`docs/plans/1.7.0.md`），说可以再开第 1 期。
- 1.7.0 要的样本（不急，第 2 期、第 6 期前要）：自己的 1–2 份 1 小时左右的录音放 `local/audio/samples/`（一份中文、一份英文，其中一份 2–4 人）；竖拍的 HEIC、长截图、书页或白板照片、豆包或即梦直接下载的 AI 图各几张放 `local/image/samples/`；百炼的 Key 是北京的还是新加坡的。
- `main` 上 tag `v1.6.0` 之后的提交（上一轮的交接、这一轮的计划）还没推。
- Pith 3.5.0 收尾（2026-12-21）核过：`CHANGELOG.md` 1.6.0「App 升级要改什么」六条 Pith 都已照做（钉 `v1.6.0`、工具快照、`wfp3:`、`files`、`denied` 重问、PPT 只问 `same_content`）。真机里查出的两处（上面「已知问题」里标「待修」「待改」的）站主定并进 1.7.0，不发 1.6.1。
- 亲自看的在 `ROADMAP.md`「用户验收清单」。

## 要留意的

- **这台 Mac 上装着的 `engine` 是 1.6.0**。Pomelo 2.1.7 已钉 `v1.6.0`、装了正式版（带着 .pptx 时预带 `ppt_read`、`ppt_find`）。Pith 正式版还钉着 1.5.2 的包，装着的 `engine` 比它新，照常能用；PPT 那一半等 Pith 3.5.0。
- 发版清理把这一期的工作副本（`local/tmp/`，APFS 克隆，账面三百 GB）放进了废纸篓，清空废纸篓才真的腾出地方。
- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找）。
- **真机测试别和大编译同时跑**，一组一组串行；测借 Word 的脚本别中途掐断，框和副本会留在 Word 里。先 `sh local/ppt/checks/word_reset.sh`（只关 `engine-` 开头的）。
- 会话压缩后开工钩子会清 `target/`（超过 3 GB 时），有工作副本就从副本的 `target/` 用 `cp -cR` 克隆回来。
- Codex 沙箱里绑不了本机端口、`textutil` 联系不上帮手进程、本机识别会 `ocr_failed`：这几类测试在沙箱外跑。Codex 会整份改写 `HANDOFF.md`，任务书里要写「别动 HANDOFF」；额度用完也是正常退出，要看回报是不是空的。
- 两家的锁文件换本机包后要 `cargo update -p engine-core …` 才真的用上本机的包。
- Codex 沙箱里别跑 `pnpm install`、`pnpm exec`、`npx`；任务书里写明用 `node_modules/.bin/` 下的命令。
- `tests/live.rs` 比的数在 `local/ppt/live/`（不进 Git）；换了样本用 `local/ppt/checks/t11_live.py` 从 PowerPoint 重取。
- Codex 的会话读得太多（日志近 1 MB）以后写最终回报会一直断线重连、卡一个小时出不来：勘察类的任务拆小（一份十来个问题以内），回报限字数。

## 下一步

- 站主看过计划后开 1.7.0 第 1 期：两个引擎的设计稿、十二件工具的清单草案、`core` 的公共接口改动；量 feature 切法的编译时间和体积；百炼临时存储和 `gpt-transcribe` 各真跑一次短样本（用公开语料，几美分）。开工时把版本号改成 1.7.0。
- 这台机器还没装 CMake（Whisper 那一路实测要），装之前问站主；下载模型和语料之前也问。
- Pith 3.5.0（另一个会话）：照 `../pith/docs/brief-3.5.0.md`。
