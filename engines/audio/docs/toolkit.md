# engine-audio 接线说明

骨架、上下文和覆盖见 core/docs/design.md。清单和例子在 tools/，当前登记五件。

| 工具 | 影响 |
| --- | --- |
| audio_info | 只读音轨及留底概况 |
| audio_prep | 音频独立副本作附件，不标 revises |
| audio_transcribe | 本机转写、留底，完成交 VTT，partial 续做 |
| audio_read | 只读稿件，next 续页 |
| audio_find | 只读稿件，交回时间和段号 |

全部按需加载、本机执行、免费、不问。默认 Pomelo 关闭 audio_prep，其他调用方五件均开。

- 文件经 ctx.files 授权，优先交 local_path，只有字节时写临时文件。最多 4 GB、12 小时。info、prep、转写在 Mac 上能做。
- 时间为原媒体时间线；start / end 收秒或时钟写法。段号从 1 起。字幕读出的说话人保留原名。
- Rust 调用用 tools::toolkit_with(Audio { ledger, ..Default::default() })；命令行用 context.ledger，与账本同底。Ledger::Off 没有录音留底，超时不交 next，字幕照常读。
- audio_transcribe 每次预算 8 分钟（进程造工具包起算），调用方应给 10 分钟。partial 时把 next 原样合并进原参数（fresh 为 false），取消后原样再调接上。完成的 VTT 附件供用户保存，别整份塞进上下文；页内放不下时 data 里有 read_after，交给 audio_read 的 after 就从断开处接着读同一版。进度经 ctx.progress 交回。
- audio_read 的 next 原样并入原参数。清掉稿件、文件或筛选变化后重新读。audio_find 的来源为 asr 或 text。
- audio_prep 交附件，裁切时附件名带原时间线毫秒起止。由调用方写回或另存。大文件通过 TempFile 交回。
- 无需密钥、价格。local-sensevoice 在 engine 默认编入，运行时从 ENGINE_AUDIO_DIR（默认 ~/.local/share/engine/audio）载入库和模型，可用 Audio.model_dir 指定。缺模型报 no_local_model，已完成稿仍可复用。取消在读文件、解码、推理、解析和查找时检查。
- 清理留底只经 engine transcripts，支持 --context 和 --json；clear 不加 --yes 只预览。
