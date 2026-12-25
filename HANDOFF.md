# HANDOFF

更新于 2026-12-25。发着的是 **1.7.1**（tag `v1.7.1`，88 个工具）：修毛病、合并重复代码、压文档，没有加功能。没有在做的版本。

两家 App 钉 1.7.1（Pith 算在 3.7.0 里，Pomelo 2.2.1），本机的 `engine` 也是它。

## 测试

- 检查：`./scripts/check.sh` 全过，Linux 的 clippy 不再跳过哪一项。
- 真 Word 验过：提示设置在做完、取消、强杀后都改得回，强杀留下的副本下次调用会关掉。Excel、PowerPoint 走的是同一段收拾残留的脚本，这一版只确认了能编译，没拿真软件强杀过。

## 下一步

- 照 `ROADMAP.md`「以后」的先后，头一件是三家的 OPC 底层并进 `core`。

## 要留意的

- 开发版：`./scripts/install.sh --dev`，装在 `local/bin/engine`；用它转写要给 `ENGINE_AUDIO_DIR=$PWD/local/audio/engine`。
- 音频的真录音、标注和核对程序在 `local/audio/`（`checks/long.sh` 重跑长录音验收，约 6 分钟；`checks/stream/` 照真实速度推流，云端的会花钱；`checks/tune.sh` 比切段参数；`checks/pcm/` 比解码偏移）。解码的时间对不对只有真视频验得出，合成的抓不到。
- 改接缝合并（`engines/audio/src/merge/`）后，别只信造的例子：长录音各片的原始结果留在底里（`pieces.jsonl`），离线重放一遍和旧稿逐段比，很快，真毛病只在这里露头。
- 云端真验收用 `local/audio/checks/cloud.py`（会花钱、记共用账本，名字「验收」），用法见那里的 `README.md`；`speakers.py` 算说话人归对占比。百炼的 Key 文件里有 `.`：取 Key 只按空白切。
- Codex 的沙箱用不了 AVFoundation、AAC、MP3 和 Vision，这几类测试要在沙箱外复跑。
- 识别改动前后对照要用**同名**程序：macOS 按程序名缓存识别模型，不同名字个别行会不一样；签名标识也要一样，不然互相换掉模型（`engines/pdf/docs/decisions.md`）。对照程序在 `local/pdf/checks/ocr/`，比对脚本在 `local/image/checks/ocr/`。识别的测试整组报 `Ocr` 时，是系统留着旧构建编的识别模型：`./scripts/clean.sh`（不加 `--yes`）列得出是 `~/Library/Caches/` 下哪几个，删掉重跑。
- 退 Excel 只用 `local/excel/checks/quit_if_idle.sh`；真机测试别和大编译同时跑；测借 Word 的脚本别中途掐断，先 `sh local/ppt/checks/word_reset.sh`。
- 两家 App 的副本放在 `local/` 下编时，Pomelo 的 `Cargo.toml` 要加空的 `[workspace]`，先 `cargo update -p flate2`；跑测试要 `ENGINE_BIN` 指不比它钉的旧的开发版，不然被版本检查拦下。
