# HANDOFF

更新于 2026-12-22。发着的是 **1.6.0**（tag `v1.6.0`）。在做 **1.7.0**：第 1–5 期做完；**第 6 期（三家 Office 接图片引擎、图片审核、收尾）还差下面「第 6 期还剩」几件**。工具 82 个。

## 测试

- `cargo test -p engine-word --features samples`：836 过（`2d0afa2`）。
- 真 Word、Excel、PowerPoint：插照片（转正、去定位）、流程图、对比稿看过，正常。
- Pith 3.5.2 指本机引擎（`local/tmp/p6/apps/`）：主包只剩 3 条不过，都是第 11 期要改的（工具清单快照、`excel_edit` 的旧参数、残缺 GIF 的提示语）。
- **没跑**：第 6 期合完以后的全量 `./scripts/check.sh`；Pomelo 见 `local/tmp/p6/apps/pomelo.log`。

## 第 6 期还剩

1. **竖排识别**（Swift 垫片 `RecognizeDocumentsRequest`）没合：在工作副本 `.claude/worktrees/agent-aec6b6030107f5fa5`，合之前先看它的 `git status`，别清。备份分支 `backup-vertical-cc0207f` 合完再删。
2. **识别偶发报 `internal`**：`engines/image/src/sys/vision.rs` 把 `performRequests` 的错误吞成 `Error::Internal`。多个 `engine` 同时跑时出现（前 12 次里 5 次），闲时同图能过。疑点：不同构建、同名的程序互相换掉 `~/Library/Caches/<程序名>/` 的识别模型；没证实。CLI 测试 `pdf_tools_with_attachments_and_passwords` 偶发 `ocr_failed` 可能同因。**修好才算第 6 期完**。
3. 合完：竖排三张（和转 90°、180°、镜像）对照原图；PDF 识别和 `local/runs/v1.7.0/p5/f/` 比；全量检查；重装 `local/bin/engine`；校 `CHANGELOG.md`、`ROADMAP.md`「已知局限」和验收画布的话。
4. 清理：`local/image/reality_1~4.jpg`（临时硬链接，原件在 `samples/photo/`）、`local/tmp/p6/`（报告已在 `local/runs/v1.7.0/p6/`）、工作副本和它的分支。

## 下一步

- 第 6 期收完，再开第 7 期（音频：解码、字幕、留底）：照 `docs/plans/1.7.0.md` 和 `engines/audio/docs/design.md` 做；开工第一件是把两种 VAD（Earshot、Silero）比完。
- 第 8 期前要再找一份一小时以上、连续的公开英文录音。

## 已知问题

- **识别**：中文书页照片里「的」常漏或认成「钓」「昀」，没标问号的字也会错，逐字引用先 `image_crop` 核对；跨页弯得厉害的双栏，左右页个别行会连成一行。
- **三处 AIGC 标识互相不一致**的 PNG 出 JPEG 时报 `metadata_unsupported`（JPEG 放不下三份）；真实文件里没见过。
- 非 Mac 只验了能编译（clippy），没跑测试。
- Pomelo 有 2 条 `drafts` 测试因为还在用 `pdf_edit` 的旧参数失败，第 11 期改。

## 要留意的

- 这台 Mac 装着的 `engine` 是 1.6.0，两家 App 在用，**1.7.0 发版前不要覆盖**（第 2 期改了参数，会弄坏 Pomelo 存着的旧卡片）。开发版装在 `local/bin/engine`：`ENGINE_BIN_DIR=$PWD/local/bin ./scripts/install.sh`。
- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找）。
- 识别改动前后对照要用**同名**程序：macOS 按程序名缓存识别模型，不同名字个别行会不一样。对照程序在 `local/pdf/checks/ocr/`，比对脚本在 `local/image/checks/ocr/`。
- 退 Excel 只用 `local/excel/checks/quit_if_idle.sh`；真机测试别和大编译同时跑；测借 Word 的脚本别中途掐断，先 `sh local/ppt/checks/word_reset.sh`。
- 两家 App 的副本放在 `local/` 下编时，`Cargo.toml` 要加空的 `[workspace]`。
- 百炼的 Key 文件里有 `.`：取 Key 只按空白切；Key 文件只许程序读。
- 会话压缩后开工钩子会清 `target/`（超过 3 GB 时）。
