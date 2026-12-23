# engines/audio（engine-audio）

音频引擎。六件工具，另有只给 Rust 用的流式接口。设计见 `docs/design.md`，接线见 `docs/toolkit.md`。

- 默认纯 Rust，逐字稿和留底可跨平台用。tools 开 decode，系统解码、编码只在 macOS 上。
- 时间相对原媒体时间线，内部用 16 kHz 整数帧，输出用毫秒；段号从 1 起，只对同一版稿有效。
- 文件经 ctx.files 取授权路径或字节，录音指纹边读边算；留底与账本同底，清理用 engine transcripts。
- 本机转写开 local-sensevoice，运行时检查 ENGINE_AUDIO_DIR；完成稿可复用，partial 用 next 续做，不联网。
- 云端转写在 src/cloud/（客户端、`FakeCloud` 模拟服务）和 src/job/paid.rs（花钱的顺序，设计 §7）。改这两处要重跑 tests/cloud_job.rs 的强退矩阵；真接口核对用 local/audio/checks/cloud.py，会花钱。
- 流式在 src/stream/（feature `stream`）：`Session` 管切句、合并、记账和期限，`Live` 的几份实现只管连接和协议。测试用假时钟和 `FakeLive`；真接口和真模型核对用 local/audio/checks/stream/，云端的会花钱。
- 上限见 src/limits.rs。生成样本在 src/samples/，真实样本放 local/audio/samples/，不进 Git。
- 检查用 `./scripts/check.sh audio`。
