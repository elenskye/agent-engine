# HANDOFF

更新于 2026-12-23。发着的是 **1.6.0**（tag `v1.6.0`）。在做 **1.7.0**：第 1–9 期做完（图片引擎、三家 Office 接图片、音频的读找裁、本机和云端转写），没打 tag，按计划第 12 期一起发。工具 88 个。

## 测试

- 检查：`./scripts/check.sh` 各包全过（分两组跑）；真模型的手动测试（对话样本、命令行中断再接）全过。
- 音频真文件：解码和 `afconvert` 比，MP3、FLAC、WAV、视频音轨头中尾都不偏；四份长录音（中文 39、84 分，英文 58、87 分）本机转完，错字率、时间、内存见 `engines/audio/docs/decisions.md`「语音检测」；87 分那份中途 SIGTERM、SIGKILL 各一次，再调都接上。
- 云端真接口（公开语料）：中文 39 分走长文件和直传，英文 58、87 分走 OpenAI 和百炼；中途强杀过，长文件接着查原任务、没重复付费，正在等回应的报 `result_unknown`、带编号重做接上，每个请求在账本里恰好结清一次。错字率、说话人归对占比见 `engines/audio/docs/decisions.md`「云端的基线」。
- 两家 App 指本机引擎，剩下不过的都是第 11 期要改的：Pith 3.5.2 三条（工具清单快照、`excel_edit` 的旧参数、残缺 GIF 的提示语）；Pomelo 2.2.0 十五条（14 条 `drafts` 用着 `excel_edit`、`excel_format`、`pdf_edit` 的旧参数，1 条快照）。

## 下一步

- 第 10 期（音频的流式接口，音频这一半的审核）：照 `docs/plans/1.7.0.md` 和 `engines/audio/docs/design.md` §9 做。开工先核实百炼、OpenAI 实时服务的计量单位和结束事件；花钱沿用 `core` 的 `begin_request` / `settle` / `renew`。

## 已知问题

- 百炼直传偶尔有一片等不到回应（87 分钟那场 19 片里 1 片），报 `result_unknown`，要用户同意后重做。单个请求的上限已从 90 秒放到 180 秒，之后没再碰到，样本还少。
- 识别认不准的几种情形见 `ROADMAP.md`「已知局限」。
- **三处 AIGC 标识互相不一致**的 PNG 出 JPEG 时报 `metadata_unsupported`（JPEG 放不下三份）；真实文件里没见过。
- 非 Mac 只验了能编译（clippy），没跑测试。

## 要留意的

- 这台 Mac 装着的 `engine` 是 1.6.0，两家 App 在用，**1.7.0 发版前不要覆盖**（第 2 期改了参数，会弄坏 Pomelo 存着的旧卡片）。开发版装在 `local/bin/engine`：`ENGINE_AUDIO_DIR=$PWD/local/audio/engine ENGINE_BIN_DIR=$PWD/local/bin ./scripts/install.sh`（不给 `ENGINE_AUDIO_DIR` 会把转写模型装进 `~/.local/share/engine/audio`）。用开发版转写也要给 `ENGINE_AUDIO_DIR`。
- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找）。
- 音频的真录音、标注和核对程序在 `local/audio/`（`checks/long.sh` 重跑长录音验收，约 6 分钟；`checks/tune.sh` 比切段参数；`checks/pcm/` 比解码偏移）。解码的时间对不对只有真视频验得出，合成的抓不到。
- Codex 的沙箱用不了 AVFoundation、AAC、MP3 和 Vision，这几类测试要在沙箱外复跑。
- 识别改动前后对照要用**同名**程序：macOS 按程序名缓存识别模型，不同名字个别行会不一样；签名标识也要一样，不然互相换掉模型（`engines/pdf/docs/decisions.md`）。对照程序在 `local/pdf/checks/ocr/`，比对脚本在 `local/image/checks/ocr/`。
- 退 Excel 只用 `local/excel/checks/quit_if_idle.sh`；真机测试别和大编译同时跑；测借 Word 的脚本别中途掐断，先 `sh local/ppt/checks/word_reset.sh`。
- 两家 App 的副本放在 `local/` 下编时，Pomelo 的 `Cargo.toml` 要加空的 `[workspace]`，先 `cargo update -p flate2`；跑测试要 `ENGINE_BIN` 指 1.7.0 的开发版，不然被版本检查拦下。
- 云端真验收用 `local/audio/checks/cloud.py`（会花钱、记共用账本，名字「验收」），用法见那里的 `README.md`；`speakers.py` 算说话人归对占比。
- 百炼的 Key 文件里有 `.`：取 Key 只按空白切；Key 文件只许程序读。
- 会话压缩后开工钩子会清 `target/`（超过 3 GB 时）。
