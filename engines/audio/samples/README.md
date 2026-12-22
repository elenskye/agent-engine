# 音频样本

两份短 M4A 由 macOS `say` 合成，交替使用两种声音。生成样本时补静音至 30 秒。

中文：

- 大家好，今天我们讨论图片引擎和音频引擎的开发计划。
- 好的，我先说一下转写这部分。本机和云端拆成两件工具。
- 那云端转写的费用怎么算？一小时大概要多少钱？
- 百炼大约一毛钱美元，按秒计费，带说话人标签。
- 明白了，那我们下周三之前把设计稿写完。

英文：

- Good morning everyone. Let's go through the plan for the audio engine.
- Sure, the local transcription and the cloud transcription are two separate tools.
- How much does an hour of cloud transcription cost?
- About 27 cents with the new OpenAI model, but it has no timestamps.
- Okay, then we cut the audio at silences and keep the segment times.

`out/` 由 `samples::generate` 生成，不进 Git。
