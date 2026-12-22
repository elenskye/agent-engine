# HANDOFF

更新于 2026-12-22。发着的是 **1.6.0**（tag `v1.6.0`）。在做 **1.7.0**：第 1–6 期做完（图片引擎、三家 Office 接图片、审核和收尾），没打 tag，按计划第 12 期一起发。工具 82 个。

## 测试

- 检查：`./scripts/check.sh` 各包全过（`core`、`web`、`word`、`txt`、`excel` 一次跑完，`ppt`、`image`、`cli`、`pdf` 补修以后分开跑）。`check.sh` 新加了 `pdf` 的非 Mac 编译检查。
- 识别：新旧几个构建同名混跑 74 次全过（签名标识固定以后）；竖排样本四个方向和镜像都对，已进自动测试。
- PDF 识别和第 5 期比（`local/pdf/checks/ocr/`）：28 份结果里 27 份一字不差，1 份去掉了重复的「Th」。
- 真 Word、Excel、PowerPoint：插照片（转正、去定位）、流程图、对比稿看过，正常。
- 两家 App 指本机引擎，剩下不过的都是第 11 期要改的：Pith 3.5.2 三条（工具清单快照、`excel_edit` 的旧参数、残缺 GIF 的提示语）；Pomelo 2.2.0 先 `cargo update -p flate2`，十五条（14 条 `drafts` 用着 `excel_edit`、`excel_format`、`pdf_edit` 的旧参数，1 条快照）。跑的时候要 `ENGINE_BIN` 指 1.7.0 的开发版，不然被版本检查拦下。

## 下一步

- 第 7 期（音频：解码、字幕、留底）：照 `docs/plans/1.7.0.md` 和 `engines/audio/docs/design.md` 做；开工第一件是把两种 VAD（Earshot、Silero）比完。
- 第 8 期前要再找一份一小时以上、连续的公开英文录音。

## 已知问题

- 识别认不准的几种情形见 `ROADMAP.md`「已知局限」。
- **三处 AIGC 标识互相不一致**的 PNG 出 JPEG 时报 `metadata_unsupported`（JPEG 放不下三份）；真实文件里没见过。
- 非 Mac 只验了能编译（clippy），没跑测试。

## 要留意的

- 这台 Mac 装着的 `engine` 是 1.6.0，两家 App 在用，**1.7.0 发版前不要覆盖**（第 2 期改了参数，会弄坏 Pomelo 存着的旧卡片）。开发版装在 `local/bin/engine`：`ENGINE_BIN_DIR=$PWD/local/bin ./scripts/install.sh`。
- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找）。
- 识别改动前后对照要用**同名**程序：macOS 按程序名缓存识别模型，不同名字个别行会不一样；签名标识也要一样，不然互相换掉模型（`engines/pdf/docs/decisions.md`）。对照程序在 `local/pdf/checks/ocr/`，比对脚本在 `local/image/checks/ocr/`。
- 退 Excel 只用 `local/excel/checks/quit_if_idle.sh`；真机测试别和大编译同时跑；测借 Word 的脚本别中途掐断，先 `sh local/ppt/checks/word_reset.sh`。
- 两家 App 的副本放在 `local/` 下编时，`Cargo.toml` 要加空的 `[workspace]`。
- 百炼的 Key 文件里有 `.`：取 Key 只按空白切；Key 文件只许程序读。
- 会话压缩后开工钩子会清 `target/`（超过 3 GB 时）。
