# HANDOFF

更新于 2026-12-23。发着的是 **1.7.0**（tag `v1.7.0`，88 个工具）：图片引擎、音频引擎、三家 Office 接图片、Excel 和 PDF 的改工具瘦身。没有在做的版本。

Pith 已接好 1.7.0（没装正式版，等 Pomelo 一起），Pomelo 还没接，由它的会话做：要改什么见 `docs/plans/1.7.0-apps.md` 和 `CHANGELOG.md` 1.7.0「App 升级要改什么」。

## 测试

- 检查：`./scripts/check.sh` 全过（`cloud` 的 Linux clippy 因缺交叉编译器跳过）。
- 真实文件（本机，手动跑）：44 份 Word 文档 20 组核对都过；两两对比做成 167 对，另 13 对因新稿带着修订照规矩不做；真 Word 打开对比出来的文件过；真实照片和图片样本过。
- 长录音四份（真模型）：错字率、时间和上一版相同，中途强杀两次能接上。之后接缝又改过，用留底的各片结果离线重放，和旧稿只差一个真听到的「呃」。
- 云端真接口（公开语料）：百炼长文件、百炼直传、OpenAI 各跑完一场会议，准头和 `engines/audio/docs/decisions.md`「云端的基线」相当；中途强杀过，在途的那片报「结果不明」，同意后只重做那一片。之后改的只有少字的提醒，用模拟服务测过。

## 下一步

- 照 `ROADMAP.md`「以后」的先后。两家接 1.7.0 时发现引擎的毛病，修了发 1.7.1。
- 定了不修的两条小的：接缝两边拆词不同（「3.」「5元」对「3.5」「元」）时多留一份并标 `seam`；付费任务的时长和 token 分两次补报时，账按先到的那份估。

## 要留意的

- 这台 Mac 装着的 `engine` 是 1.6.0，两家 App 在用，**两家都接好 1.7.0 之前不要覆盖**（参数改了，会弄坏 Pomelo 存着的旧卡片）。开发版装在 `local/bin/engine`：`ENGINE_AUDIO_DIR=$PWD/local/audio/engine ENGINE_BIN_DIR=$PWD/local/bin ./scripts/install.sh`（不给 `ENGINE_AUDIO_DIR` 会把转写模型装进 `~/.local/share/engine/audio`）。用开发版转写也要给 `ENGINE_AUDIO_DIR`。
- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找）。
- 音频的真录音、标注和核对程序在 `local/audio/`（`checks/long.sh` 重跑长录音验收，约 6 分钟；`checks/stream/` 照真实速度推流，云端的会花钱；`checks/tune.sh` 比切段参数；`checks/pcm/` 比解码偏移）。解码的时间对不对只有真视频验得出，合成的抓不到。
- Codex 的沙箱用不了 AVFoundation、AAC、MP3 和 Vision，这几类测试要在沙箱外复跑。
- 识别改动前后对照要用**同名**程序：macOS 按程序名缓存识别模型，不同名字个别行会不一样；签名标识也要一样，不然互相换掉模型（`engines/pdf/docs/decisions.md`）。对照程序在 `local/pdf/checks/ocr/`，比对脚本在 `local/image/checks/ocr/`。
- 退 Excel 只用 `local/excel/checks/quit_if_idle.sh`；真机测试别和大编译同时跑；测借 Word 的脚本别中途掐断，先 `sh local/ppt/checks/word_reset.sh`。
- 两家 App 的副本放在 `local/` 下编时，Pomelo 的 `Cargo.toml` 要加空的 `[workspace]`，先 `cargo update -p flate2`；跑测试要 `ENGINE_BIN` 指 1.7.0 的开发版，不然被版本检查拦下。
- 云端真验收用 `local/audio/checks/cloud.py`（会花钱、记共用账本，名字「验收」），用法见那里的 `README.md`；`speakers.py` 算说话人归对占比。
- 百炼的 Key 文件里有 `.`：取 Key 只按空白切；Key 文件只许程序读。
- 会话压缩后开工钩子会清 `target/`（超过 3 GB 时）。清过重编以后，识别的测试可能整组报 `Ocr`（系统按程序名留着旧构建编的识别模型）：把 `~/Library/Caches/` 下 `ocr-<哈希>`、`engine_image-<哈希>` 挪开重跑就过。
- 改接缝合并（`engines/audio/src/merge/`）后，别只信造的例子：长录音各片的原始结果留在底里（`pieces.jsonl`），离线重放一遍和旧稿逐段比，很快，真毛病只在这里露头。
