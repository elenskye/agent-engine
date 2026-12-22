# engine-audio

读取录音或视频音轨信息、裁切和转换音轨、读取和查找已有逐字稿及 VTT、SRT 字幕。

| 工具 | 能力 |
| --- | --- |
| audio_info | 音轨、编码、时长、元数据、章节及已有稿件 |
| audio_prep | 裁切、抽取音轨，出 16 kHz 单声道 WAV 或 M4A |
| audio_read | 按段号、时间、说话人分页读稿 |
| audio_find | 找词句、定位原时间线和段号 |

前两件需要 macOS。录音读稿需有留底，字幕可直接读。转写工具将在后续阶段提供。

Rust 的工具包开 `tools` feature。位置和留底规则见 [设计](docs/design.md)，调用方怎么接见 [接线](docs/toolkit.md)。

`engine transcripts list` 列留底，`forget <录音文件>` 清一份录音的稿，`clear [--older-than <天>] [--yes]` 批量清理（默认预览）。
