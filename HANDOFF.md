# HANDOFF

更新于 2026-12-21。发着的是 **1.6.0**（tag `v1.6.0`，工具 76 个）。**在做 1.7.0（图片引擎、音频引擎），第 1 期（设计和清单）做完，在做新插进来的第 2 期（1.6.0 的遗留和重工具瘦身）**，原第 2–11 期顺延成 3–12；版本号已改成 1.7.0。

## 这一期做了什么

- **两份设计稿**：`engines/image/docs/design.md`、`engines/audio/docs/design.md`，各配一份 `decisions.md`。和计划不一样的以设计稿为准。
- **十二件工具的清单草案**：`engines/image/tools/*.json`（6 件）、`engines/audio/tools/*.json`（6 件），Sol High 起草、我改。临时自检程序跑过（`check_all` 过，短版单件 101–457 token，都在 1000 以内）。例子里用的样本名（`samples/out/…`）第 2、6 期生成。
- **`core` 要动的四处**写进了 `core/docs/design.md`：context 的 `audio`（百炼地域）、`engine transcripts` 命令、`find::Source::Asr`、长任务预占的续期和扣减（先写新编号再划旧的，兼容旧版本 App）；「算不出」这一版不补。代码没动。
- **量了 feature 的编译和体积**（`local/tmp/p1-measure/`）：图片编解码和 SVG 约多 4.4 MB、冷编译多二十秒；Vision、ImageIO、AudioToolbox 走系统框架几乎不占。结论写在图片设计稿 §1。
- **云端真跑**（`local/audio/checks/probe/`，`say` 合成的 30 秒中英双人对话）：百炼临时存储 + `fun-asr` 带说话人、百炼 5 分钟直传、OpenAI `gpt-transcribe` 都通，合计约 $0.006，记进了共用账本（App 名「验收」）。发现写在音频设计稿 §6.3：百炼长文件只按有声部分计费、直传整段只回一句要自己断句、OpenAI 回整秒的 `usage.seconds`、百炼任务状态里带上传文件的临时签名链接（不能写进结果和留底）。
- **样本**：公开语料下到 `local/audio/samples/`（英文 AMI 四人会议 57 分钟、中文《阿Q正传》朗读 84 分钟、中文 AISHELL-4 多人会议 39 分钟、Sintel 预告片），图片到 `local/image/samples/`（站主给的四张豆包原图，加 iPhone HEIC、黑板和白板、长截图、C2PA、各平台 AI 图）；来源和许可在 `local/{audio,image}/SOURCES.md`。
- **两家 App 的勘察**（Terra，只读）：结论记进计划第 10 期那一段（两把 Key 两家都已有；调工具时限都是 10 分钟；Pith 的 HEIC 附件交给引擎的是转过的副本；新文件存哪要到时问站主）。
- **审核**：Astra High 只读审了设计稿、`core` 改动和清单（`local/runs/v1.7.0/p1/review.report.md`），十条必须改都改进了设计稿和清单：实测结果里漏掉的签名链接已清掉、上云不自动换家、报价按切片逐片取整、预占续期先写后划、结果不明的恢复协议（`redo_unknown`）、留底的两级锁和按片提交、稿件按设置指纹加版本、SVG 改白名单、去位置的范围写清、流式会话的结账。
- **站主这一期定的**：逐字稿留底一直留、手动清；`image_info` 给完整经纬度；转写一次最多做约 8 分钟、没做完交回一部分接着调；`strip_all` 连 C2PA 一起删。
- 改的文件：`Cargo.toml`、`Cargo.lock`、`core/src/lib.rs` 和六个引擎 `src/lib.rs` 的版本测试（1.7.0）；`core/docs/design.md`；`docs/plans/1.7.0.md`；`ROADMAP.md`；新增 `engines/image/`、`engines/audio/` 的 `docs/` 和 `tools/`；本文件。

## 测试

- `./scripts/check.sh`：全部通过（2026-12-21，提交前最后一次；新清单还没有包加载，不进 `check.sh`）。
- 清单自检：临时程序调 `engine_core::tool::check_all`，`OK (12 tools)`；程序随这一轮的 `local/tmp/` 清掉了，第 2 期建包后由各包的测试跑。

## 已知问题

- C2PA 的公开样本只有 JPEG 带凭证（`contentauth/c2pa-rs` 里 PNG、WebP、HEIC、AVIF 那几张是没签的底图）。第 3 期元数据前要别的格式的带凭证样本：可能要用官方的 `c2patool` 自己签，下载、运行它之前问站主。
- 审核改完没再请 Astra 复审；第 5、9 期的阶段审核会再看。
- 上一版留下的：满载时冷启动的 Excel 不回应脚本、`word_pages` 偶尔第一次打不开和体检漏报写字区为零的形状（两条并进 1.7.0 修，见 `ROADMAP.md` 1.7.0 一节）、六边形的调整值没在 PowerPoint 里量成、`WithLinks.ppt` 弹修复框、非 macOS 分支只交叉 clippy 过（见 `ROADMAP.md`「已知局限」）。

## 等站主

- **看第 1 期**：设计稿和清单（`engines/{image,audio}/docs/design.md`、`tools/`），说可以再开第 2 期。
- **本机模型三路实测**（第 2–5 期穿插做，第 6 期前定主选）要先装 CMake、下模型（Whisper turbo、SenseVoice），装和下之前问站主。
- `main` 上 tag `v1.6.0` 之后的提交还没推。
- **Pith 3.5.0 的会话要做的**：钉 `v1.6.0`、重装 `engine`、工具快照重写；`pith_report_readback` 的 `after` 加可选的 `files`；指纹前缀 `wfp2:` → `wfp3:`；接住预占被拒的 `denied`（`CHANGELOG.md` 1.6.0「App 升级要改什么」第 2–4 条）。
- 亲自看的在 `ROADMAP.md`「用户验收清单」。

## 要留意的

- **百炼的 Key 文件里有 `.`**：取 Key 只按空白切，别按「字母数字下划线横杠」切（探针第一次就因此报 `InvalidApiKey`）。Key 文件只许程序读，不看内容。
- 百炼的 Key 是北京的，旧网关 `https://dashscope.aliyuncs.com` 就通。
- 这台 Mac 上装着的 `engine` 是 1.6.0。Pomelo 2.1.7 已钉 `v1.6.0`；Pith 正式版还钉着 1.5.2 的包。
- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找）。
- **真机测试别和大编译同时跑**；测借 Word 的脚本别中途掐断，先 `sh local/ppt/checks/word_reset.sh`。
- 会话压缩后开工钩子会清 `target/`（超过 3 GB 时）。
- Codex 的 `-o` 回报路径写绝对路径（`-C` 换了目录时相对路径会落错地方）；沙箱里绑不了本机端口、没网；Codex 会整份改写 `HANDOFF.md`，任务书里写「别动 HANDOFF」。
- 两家的锁文件换本机包后要 `cargo update -p engine-core …` 才真的用上本机的包。

## 下一步

- 站主说开第 2 期后：建 `engines/image` 包骨架、接进 `engine` 和 `check.sh`、技能文档；`image_info`、`image_prep`（不含元数据搬运）、`image_crop`、`image_render_svg`；生成样本；依赖登记 `THIRD_PARTY.md`；`cli/tests/engine.rs` 里写死的引擎数和工具数跟着改。实现交 Sol High。
- 同时起本机模型的实测（先问站主装 CMake、下模型）。
