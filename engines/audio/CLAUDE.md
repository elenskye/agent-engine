# engines/audio（engine-audio）

音频引擎。当前已接五件工具：audio_info、audio_prep、audio_read、audio_find、audio_transcribe。设计见 `docs/design.md`，接线见 `docs/toolkit.md`。

- 默认纯 Rust，逐字稿和留底可跨平台用。tools 开 decode，系统解码、编码只在 macOS 上。
- 时间相对原媒体时间线，内部用 16 kHz 整数帧，输出用毫秒；段号从 1 起，只对同一版稿有效。
- 文件经 ctx.files 取授权路径或字节，录音指纹边读边算；留底与账本同底，清理用 engine transcripts。
- 本机转写开 local-sensevoice，运行时检查 ENGINE_AUDIO_DIR；完成稿可复用，partial 用 next 续做，不联网。
- 上限见 src/limits.rs。生成样本在 src/samples/，真实样本放 local/audio/samples/，不进 Git。
- 检查用 `./scripts/check.sh audio`。
