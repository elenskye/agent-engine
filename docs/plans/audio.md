# 音频引擎（站主的简报）

> 站主 2026-12-20 给的开发简报，原样收在这里。排进 1.7.0，分期和开工时核对过、和下文不一样的地方见 `1.7.0.md`（以那份为准）。

状态：已定稿（2026-12-20）。存放 agent-engine 音频能力的讨论结论，作为简报发给 Claude Code。开工前照 agent-engine CLAUDE.md 规则确认开发程度，在 ROADMAP.md 拟定 Phase 计划，先出设计稿与工具清单草案再写实现。

## 一句话

在 agent-engine 中新增 engines/audio/，作为本机的语音基底，让 Pith、Pomelo 及外部 Agent 能像读文档一样读取、检索和分析 1 小时以上的长音频（纯中文、纯英文及少量说话人区分），采用「本机轻量离线模型 + 云端双引擎（阿里云百炼 + OpenAI）」双轨方案，并在 Rust 库层预留流式/分片转写接口供 Pomelo 新助手 Scriber 接入实时转写与翻译。

## 一、定位与边界

- 面向的核心场景：
- 长音频事后分析：1 小时以上的会议、课堂、访谈录音，转成带时间戳与可选说话人标签的结构化逐字稿，供 Pith / Pomelo 提炼要点并精准回链到 [MM:SS] 时间点。
- 实时转写与翻译底座：引擎在 Rust 库层预留流式/分片转写接口（不进 CLI 常驻进程），由 Pomelo 新增助手模块 Scriber 负责 macOS 麦克风/系统声音采集、实时字幕界面展示，并与 Pomelo 现有 Translator 模块联动实现实时翻译，结束后落盘音频与逐字稿。
- 语言与说话人范围：
- 主场景为纯中文和纯英文（不以重度中英混说为第一版硬指标）。
- 需要支持少量说话人区分（如 2–4 人会议/访谈）。
- 明确排除：
- 不做任何「说（TTS / 朗读 / 播客合成）」能力。
- 不做在线视频平台抓字幕或下载（如 YouTube / B 站 / yt-dlp）；仅处理本机已有音频文件及本机视频文件（MP4 / MOV）抽音轨。
- 遵循 Agent Only、不放人用界面、CLI 不起常驻进程、不改原文件。

## 二、双轨转写架构与选型

- 本机离线轨（默认免费、隐私优先、录音不出本机）
- 首选模型：Whisper Large-v3-Turbo（Q5 量化约 574 MB，配合轻量 Silero VAD 静音切分），通过 whisper.cpp / whisper-rs 走 Apple Silicon Metal 加速。理由：原生自带时间戳（满足 1 小时+ 长音频精准溯源和 audio_find）、纯中/纯英精度均衡、Apple Silicon 上可达十倍以上实时速度、MIT 协议且 Rust 绑定成熟、搭配 VAD 可抑制静音幻觉。
- 备选评估（Phase 1 拿中英真实样本实测确认）：SenseVoice-Small（int8 约 164–230 MB，极轻量但无原生时间戳且长英文偏弱）、Qwen3-ASR 0.6B（中英精度高但时间戳需另配对齐器、Rust 生态较新）。
- 大文件管理照 agent-engine CLAUDE.md 规矩：模型权重不进 Git，放 local/audio/，App 侧用 APFS 克隆（cp -c）复用。
- 外部 Agent 经 Pith MCP 调用时默认仅开放本机免费轨，不触碰付费 API Key。
- 云端增强轨（按需启用，解决说话人区分、高精度长音频与实时流）
- 中文主力：阿里云百炼（DashScope · Fun-ASR / Paraformer），单把 API Key 调用，支持说话人区分与实时流式识别，价格低廉。设计时须注意：百炼部分异步长文件接口要求传公网 URL，Phase 1 需优先评估免公网中转的分段/流式上传路线，避免强依赖对象存储。
- 英文主力：OpenAI API，单把 API Key 调用，英文准确度高、支持实时转写，且默认不拿 API 数据训练。设计时须注意：文件接口单次体积受限需由引擎自动按静音/时长切片拼接；另 OpenAI 新版 gpt-transcribe 未列原生说话人区分，因此后端须做成可插拔抽象，便于后续按需扩展 ElevenLabs Scribe 或 AssemblyAI。
- 密钥与费用：两家均只用单把 API Key，由调用方（Pith / Pomelo）从本机钥匙串读取并经上下文传入（Zeroizing 保护、不落日志）；费用统一接入 core 账本与 $3 / $20 门槛。

## 三、第一版能力范围

### Agent 同步工具（CLI 与 Rust 统一清单）

- audio_info：读取音频/本地视频文件的时长、采样率、声道、编码与元数据。
- audio_prep / audio_clip：按起止时间（MM:SS）裁切音频、转码/重采样（16 kHz 单声道 WAV 等），以及从本机视频文件（MP4 / MOV）提取音轨（macOS 优先借原生 AVFoundation / afconvert，避免强绑 ffmpeg）。
- audio_transcribe：转写为带 [MM:SS] 时间戳和可选说话人标签（S1 / S2…）的结构化逐字稿。
- 1 小时以上长音频自动按静音/时长分段处理，支持进度回调与中途取消（Cancel），不把整段超长逐字稿一次性塞爆模型上下文。
- 支持指定路线（auto / local / cloud）及语言提示（zh / en）。
- audio_read：按时间范围或段落分页读取逐字稿（同时兼容读取已有的 .srt / .vtt 字幕文件）。
- audio_find：全引擎统一的查找工具（照 core 归一化规则查找），返回原样文字、前后上下文、精确 [MM:SS] 时间点及说话人标签。

### Rust 库层预留（供 Pomelo Scriber 接入）

- 提供流式/分片转写接口（支持本机滑动窗口/VAD 分片，以及阿里云百炼 / OpenAI 实时流式接入），不暴露为 CLI 常驻进程。
- 由 Pomelo 侧 Scriber 助手负责本机麦克风/系统声音采集、流式字幕 UI、与 Translator 联动实时翻译，以及结束后落盘音频与逐字稿。

## 四、参考分期（具体由 Claude Code 开工前确认）

- Phase 1：设计稿、选型实测与工具清单草案（tools/audio_*.json；拿中英真实录音实测 Whisper Large-v3-Turbo vs 备选轻量模型；核实阿里云百炼免公网 URL 的长音频/流式调用路径）。
- Phase 2：基础音频处理与本机离线轨（audio_info、audio_prep/clip、本地视频抽音轨、VAD 分段 + 本机模型转写 + audio_read + audio_find）。
- Phase 3：云端双引擎与说话人区分（接入阿里云百炼 DashScope 与 OpenAI API、单把 Key 上下文传入、core 账本与门槛、1 小时+ 长音频切片拼接与说话人标签合并）。
- Phase 4：Rust 库层流式转写接口与全量验收（供 Pomelo Scriber 后续接入的流式分片接口、1 小时+ 中英真实样本核对与 ./scripts/check.sh 全量通过）。

## 五、验收标准

- 1 小时以上的纯中文与纯英文真实录音可稳定分段转写、支持中途取消，产出带准确 [MM:SS] 时间戳的结构化逐字稿，audio_read 与 audio_find 可精准定位回原时间点。
- 多人（2–4 人）中文录音经阿里云百炼转写能正确输出说话人标签；英文录音经 OpenAI API 与本机轨转写准确可用。
- 本机视频文件（MP4 / MOV）可免 ffmpeg 抽出音轨并转写；已有 .srt / .vtt 文件可直接被 audio_read 和 audio_find 读取查找。
- 密钥全程走调用方上下文与 Zeroizing，不进日志；付费调用准确记入 core 账本并触发 $3 / $20 门槛校验。
- Rust 库层流式/分片接口具备清晰的模拟测试，可供 Pomelo Scriber 直接接入；agent-engine ./scripts/check.sh 全部通过。
