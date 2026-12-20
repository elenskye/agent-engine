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
- 六种可调形状在极端调整值下的写字区照规范的公式算，没在 PowerPoint 里逐个核。
- `word_pages` 对一份 75 页的真实论文第一次报「Word 没能打开」，紧接着重试就好了，没再出现，原因没查。
- 「编辑数据」没在界面里点：样本在 `local/ppt/acceptance/charts.pptx`，列在 `ROADMAP.md`「用户验收清单」。
- `WithLinks.ppt`（网上的样本）会弹修复框，真机测试跳过它。
- `src/sys/` 以外的非 macOS 分支只交叉 clippy 过，没在 Linux 上真跑。

## 等站主

- **看 1.7.0 的计划**（`ROADMAP.md` 的分期表、`docs/plans/1.7.0.md`），说可以再开第 1 期。
- 1.7.0 要的样本（不急，第 2 期、第 6 期前要）：自己的 1–2 份 1 小时左右的录音放 `local/audio/samples/`（一份中文、一份英文，其中一份 2–4 人）；竖拍的 HEIC、长截图、书页或白板照片、豆包或即梦直接下载的 AI 图各几张放 `local/image/samples/`；百炼的 Key 是北京的还是新加坡的。
- `main` 上 tag `v1.6.0` 之后的提交（上一轮的交接、这一轮的计划）还没推。
- **Pith 3.5.0 的会话要做的**：钉 `v1.6.0`、重装 `engine`、工具快照重写；`pith_report_readback` 的 `after` 加可选的 `files`；指纹前缀 `wfp2:` → `wfp3:`；接住预占被拒的 `denied`（`CHANGELOG.md` 1.6.0「App 升级要改什么」第 2–4 条）。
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
