# HANDOFF

更新于 2026-12-22。发着的是 **1.6.0**（tag `v1.6.0`）。在做 **1.7.0**：第 1–5 期做完；**第 6 期（三家 Office 接图片引擎、图片审核、收尾）还差下面「第 6 期还剩」几件**。工具 82 个。

## 测试

- 检查（`./scripts/check.sh`）：`core`、`txt`、`web`、`excel`、`image` 全过；`ppt` 的测试过，它最后的非 Mac clippy 当时没过、修好后还没重跑完；**`word`、`pdf`、`cli` 没跑**（`word` 在接竖排之前单独跑过 `--features samples`，836 过）。续跑：`./scripts/check.sh ppt cli pdf word`。
- PDF 识别和改动前比（`local/pdf/checks/ocr/`）：28 份结果里 27 份一字不差，1 份去掉了重复的「Th」。
- 真 Word、Excel、PowerPoint：插照片（转正、去定位）、流程图、对比稿看过，正常。
- Pith 3.5.2 指本机引擎：主包只剩 3 条不过，都是第 11 期要改的（工具清单快照、`excel_edit` 的旧参数、残缺 GIF 的提示语）。
- Pomelo 2.2.0 指本机引擎：先要 `cargo update -p flate2`；主包剩 15 条不过，也都是第 11 期要改的（14 条 `drafts` 用着 `excel_edit`、`excel_format`、`pdf_edit` 的旧参数，1 条工具清单快照）。
- 两家跑引擎测试都要 `ENGINE_BIN` 指 1.7.0 的开发版（换个文件名），不然被版本检查拦下。
- 竖排：清楚的书页和毛笔扉页，正着、转 90°、180°、镜像，列序都对，每张错两到四个字。

## 第 6 期还剩

1. **识别偶发失败没修彻底**。原因（已坐实）：两个**同名、不同构建**的 `engine` 同时用，系统的识别模型被对方换掉，这个进程再认就报 `CRImageReaderError 1`；改个名就没事（0/20），只有一个构建时也没事（54 次全过）。已改成失败后用 CPU 再认、还不行报可重试的 `ocr_failed`（`engines/image/src/sys/vision.rs`），但新旧两版混跑时新版 7 次里仍失败 2 次。没试过的办法：整页持锁；`install.sh` 给固定的签名标识；CPU 那份也被换掉时等一下再试。复现：`local/image/checks/ocr/dup.py`（每换一次要现编约 10 秒）。
2. 竖排没验的：模糊图的镜像（原来认错，改过没重验）；没有页眉的干净竖排转 90° 可能倒序；`vision/documents/upright.rs` 没有单测；`engines/image/docs/design.md` 补「失败改用 CPU」。
3. 全量检查没跑完，见「测试」。跑完后重装 `local/bin/engine`、校 `CHANGELOG.md` 和验收画布的话。
4. 清理：`local/image/reality_1~4.jpg`（临时硬链接，原件在 `samples/photo/`）、`local/tmp/p6/`（报告已在 `local/runs/v1.7.0/p6/`）、工作副本 `agent-aec6b6030107f5fa5` 和它的分支（都已合进 main）、`backup-vertical-cc0207f`、`~/Library/Caches/` 下这一轮建的 `zzeng`、`zzdifa`、`zzdifb`、`zzpsix`、`engine-p6app`、`engine-p6v`（`zz_default` 不是这轮的，别删）。

## 下一步

- 第 6 期收完，再开第 7 期（音频：解码、字幕、留底）：照 `docs/plans/1.7.0.md` 和 `engines/audio/docs/design.md` 做；开工第一件是把两种 VAD（Earshot、Silero）比完。
- 第 8 期前要再找一份一小时以上、连续的公开英文录音。

## 已知问题

- **识别**：中文书页照片里「的」常漏或认成「钓」「昀」，没标问号的字也会错，逐字引用先 `image_crop` 核对；跨页弯得厉害的双栏，左右页个别行会连成一行；发糊的竖排书页错字很多，多数没标问号。
- **三处 AIGC 标识互相不一致**的 PNG 出 JPEG 时报 `metadata_unsupported`（JPEG 放不下三份）；真实文件里没见过。
- 非 Mac 只验了能编译（clippy），没跑测试。

## 要留意的

- 这台 Mac 装着的 `engine` 是 1.6.0，两家 App 在用，**1.7.0 发版前不要覆盖**（第 2 期改了参数，会弄坏 Pomelo 存着的旧卡片）。开发版装在 `local/bin/engine`：`ENGINE_BIN_DIR=$PWD/local/bin ./scripts/install.sh`。
- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找）。
- 识别改动前后对照要用**同名**程序：macOS 按程序名缓存识别模型，不同名字个别行会不一样。对照程序在 `local/pdf/checks/ocr/`，比对脚本在 `local/image/checks/ocr/`。
- 退 Excel 只用 `local/excel/checks/quit_if_idle.sh`；真机测试别和大编译同时跑；测借 Word 的脚本别中途掐断，先 `sh local/ppt/checks/word_reset.sh`。
- 两家 App 的副本放在 `local/` 下编时，`Cargo.toml` 要加空的 `[workspace]`。
- 百炼的 Key 文件里有 `.`：取 Key 只按空白切；Key 文件只许程序读。
- 会话压缩后开工钩子会清 `target/`（超过 3 GB 时）。
