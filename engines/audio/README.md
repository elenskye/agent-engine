# engine-audio

读取录音或视频音轨信息、裁切和转换音轨、本机或云端转写、读取和查找已有逐字稿及 VTT、SRT 字幕。

| 工具 | 能力 |
| --- | --- |
| audio_info | 音轨、编码、时长、元数据、章节及已有稿件 |
| audio_prep | 裁切、抽取音轨，出 16 kHz 单声道 WAV 或 M4A |
| audio_transcribe | 本机转写，完成时交 VTT，长录音可接着做 |
| audio_transcribe_cloud | 云端转写（百炼、OpenAI），计费；百炼能分说话人 |
| audio_read | 按段号、时间、说话人分页读稿 |
| audio_find | 找词句、定位原时间线和段号 |

info、prep 和两件转写需要 macOS。录音读稿需有留底，字幕可直接读。本机转写不联网、不花钱；云端转写要百炼或 OpenAI 的 Key，录音会传给那一家。

本机需要 [sherpa-onnx v2.0.4](https://github.com/k2-fsa/sherpa-onnx/releases/tag/v2.0.4) 的 macOS 动态库和 SenseVoice-Small int8 模型（[模型和词表](https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models)）。将 libonnxruntime.dylib、libsherpa-onnx-c-api.dylib 放入 local/audio/engine/lib/，model.int8.onnx、tokens.txt 放入 local/audio/engine/sensevoice/，按 models.sha256 核对。运行 scripts/install.sh 安装到 ENGINE_AUDIO_DIR（默认 ~/.local/share/engine/audio）。缺模型时准备好文件后重跑安装脚本。模型权重依 FunASR 模型许可使用，署名 SenseVoice-Small（FunASR / Alibaba SGLab）。

调用结果为 partial 时，将 next 原样合并入原参数继续；完成后用 audio_read 和 audio_find 读、找。

边录边转的流式接口（`stream` feature）只给 Rust 调用方，接法见接线说明。Rust 的工具包开 `tools` feature，本机转写另开 local-sensevoice。位置和留底规则见 [设计](docs/design.md)，调用方怎么接见 [接线](docs/toolkit.md)。

`engine transcripts list` 列留底，`forget <录音文件>` 清一份录音的稿，`clear [--older-than <天>] [--yes]` 批量清理（默认预览）。
