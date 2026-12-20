# HANDOFF

更新于 2026-12-20。发着的是 **1.6.0**（tag `v1.6.0`，工具 76 个）。没有在做的版本。

## 这一轮（1.6.0 第 8 期：审核和收尾）做了什么

- **审核**：五路只读审核（Codex Sol 四路、Astra 一路）把第 1–7 期通读了一遍，报告和各包的补丁发版清理时进了废纸篓（原在 `local/runs/v1.6.0/p8/`）。查实的都改了，分七包修（读回交 Astra，其余交 Sol），每包先有失败的测试再改，回来的补丁逐个读过才合。
- **PPT 读回**：配对有了规模上限（超了报 `too_large`，不会卡死）；批注跟着改过的字和格子走；系列的分类单独列。
- **PPT 底座、读、找**：XML 展开、命名空间、名字长度、命中累计都有上限；找得到轴标题、SmartArt 里跨段的整句、空节；缩不了的图不带附件并说明。
- **PPT 改和体检**：深组合里换表格沿用原框；行高取本机字体的度量；可调形状按调整值估写字区；体检认「隐藏背景图形」；原有的包缺陷不再挡住无关的修改。
- **图表（Excel 和 PPT 共用）**：主次轴按轴的声明认；换图型保留带调整的纯色；内嵌工作簿、图表 XML 有上限；别的图表引用了要换的那块数据时拒绝。
- **借本机 Office**（`core/src/office.rs`）：一份文稿一份确认，关不成的留着、下次拿槽位先关；宏设置先记原值再改；关系目标按解码后的值认、UTF-16 的也认；读 Office 写出的文件前先看大小。
- **账本预占**（`core/src/spend.rs`）：同时调同一个付费服务不会一起越过日门槛；账本读不了改成要问。
- **`word_readback`**：多认字距、缩放、位置、底纹、边框、表格条件格式、格子底纹和边框；指纹前缀换成 `wfp3:`。真 Word 原样另存的验收从 6 份真实文件扩到 12 份，查出六种「原样另存被当成改过」（其中四种 1.5.x 就有），都修了、各有回归测试。
- **文档**：`docs/plans/ppt.md` 删了（内容进了 PPT 的设计稿和决定）；各设计稿、接线说明、清单、技能对着代码改了一遍；`CHANGELOG.md`、`ROADMAP.md` 收尾。

## 自己定了什么

- 读回的指纹前缀仍是 `ppt1:`（没发过版，值变了不影响谁）。
- 「隐藏背景图形」：版式的图形看页上的开关，母版的图形要页和版式都没关才显示（真 PowerPoint 出图核对过四种组合）。
- Word 读回里「等同」的几样（没写 `tblLook` = `04A0`、没写页眉 = 一个页眉样式的空段、嵌入对象只看预览图）都是照真 Word 的画面和另存结果定的，写在 Word 设计稿 §12.17。
- 空节的位置页码用 0（序列化时省略）；整格批注用长度 0 的文字锚点加格子地址。
- 槽位里关不成的副本不删：删了 Office 里就剩一份找不到文件的文稿，下次也认不出是谁的。
- 老问题里不打算在引擎里修的，归到 `ROADMAP.md`「以后」和「已知局限」，这里不再列。

## 测试

- `./scripts/check.sh`：全部通过（各包各 feature 的测试、clippy、fmt，约 22 分钟）。
- **真实文件批量**（手动，不开 Office）：PPT 九组全过（`read`、`open` 146 份都打开、文字都对得上；`edit`、`edit_pages`、`object`、`chart`、`check`、`create`、`live`；读回 4 过，`edit_pages`、`object`、`readback` 用 `--release` 跑，调试版要四十分钟以上）。Word `--test real` 19 过（`real_pages_copies` 的期望跟着改了：交给 Word 的副本会屏蔽关系里指到外面的模板）。
- **真 PowerPoint、Keynote**（`--test office -- --ignored`）：2 过（修复都合回以后又跑了一遍）；16 份真实文件导出；原来没开的 PowerPoint 由引擎开起来、用完自己退了；四个时刻取消都在 10 秒内交回。
- **真 Excel**（八组 `office*`，串行）：全过，冷启动、热启动都验过；负载三十到六十多时冷启动再跑 `--test office` 四轮也过。机器负载八十多时冷启动卡过两次，见「已知问题」。
- **真 Word**：`--test pages` 13 过；`word_review` 4 过；`word_app` 25 个全过（走槽位的 13 个；走固定路径的 12 个要站主先在 Word 的「授权访问」框里选一次 `local/word/word-check/`，这轮点过了）。其中原样另存读回的那个交 15 份（12 份公开的真实论文和模板），都判成「内容一样」。

## 已知问题

- **满载时冷启动的 Excel 不回应脚本**：验收里碰到两次（三份大编译同时跑、负载八十多）。事后加压重试（负载三十到六十多，冷启动，这一版的代码四轮、旧代码两轮）全过，没能再现，没定位到原因。引擎这时报「停在对话框上」、副本留着下次再关。记在 `ROADMAP.md`「已知局限」。
- 六种可调形状在极端调整值下的写字区照规范的公式算，没在 PowerPoint 里逐个核。
- `word_pages` 对一份 75 页的真实论文第一次报「Word 没能打开」，紧接着重试就好了，没再出现，原因没查。
- 「编辑数据」没在界面里点：样本在 `local/ppt/acceptance/charts.pptx`，列在 `ROADMAP.md`「用户验收清单」。
- `WithLinks.ppt`（网上的样本）会弹修复框，真机测试跳过它。
- `src/sys/` 以外的非 macOS 分支只交叉 clippy 过，没在 Linux 上真跑。

## 等站主

- `main` 和 tag `v1.6.0` 已推；tag 之后 `main` 上多一笔只改本文件的提交，还没推。
- **Pith 3.5.0 的会话要做的**（这一轮临时指到本机 1.6.0 验过：编得过，1101 个测试里 1068 过、3 个要跟着改，验完已还原、Pith 没有提交）：钉 `v1.6.0`、重装 `engine`；工具快照重写（多了 PPT 的工具）；`pith_report_readback` 的 `after` 加可选的 `files`（`CHANGELOG.md`「App 升级要改什么」第 4 条，对应测试 `report_readback_tool_handles_edited_locked_and_continuation`）；指纹前缀 `wfp2:` → `wfp3:`，存着的旧指纹从留底的原样副本重算基准（第 2 条，测试 `reports_keep_pristine_copies…` 里写死了 `wfp2:`）；自己调 `prepare` 再 `run` 的地方接住预占被拒的 `denied`（第 3 条）。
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

## 下一步

- Pith 3.5.0（另一个会话）：照 `../pith/docs/brief-3.5.0.md`。
- 引擎没有排好的下一版；候选在 `ROADMAP.md`「以后」。
