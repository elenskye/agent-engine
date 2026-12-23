# engine-audio 接线说明

骨架、上下文和覆盖见 core/docs/design.md。清单和例子在 tools/，登记六件。

| 工具 | 影响 |
| --- | --- |
| audio_info | 只读音轨及留底概况 |
| audio_prep | 音频独立副本作附件，不标 revises |
| audio_transcribe | 本机转写、留底，完成交 VTT，partial 续做 |
| audio_transcribe_cloud | 云端转写（百炼、OpenAI），计费、联网；留底、VTT、partial 和本机那件一样 |
| audio_read | 只读稿件，next 续页 |
| audio_find | 只读稿件，交回时间和段号 |

全部按需加载。audio_transcribe_cloud 照通用的花钱门槛问，其余五件本机执行、免费、不问。默认 Pomelo 关闭 audio_prep，外部调用方（MCP、终端里的 Agent）关闭 audio_transcribe_cloud。

- 文件经 ctx.files 授权，优先交 local_path，只有字节时写临时文件。最多 4 GB、12 小时。info、prep、转写在 Mac 上能做。
- 时间为原媒体时间线；start / end 收秒或时钟写法。段号从 1 起。字幕读出的说话人保留原名。
- Rust 调用用 tools::toolkit_with(Audio { ledger, ..Default::default() })；命令行用 context.ledger，与账本同底。Ledger::Off 没有录音留底，超时不交 next，字幕照常读。
- 两件转写每次预算 8 分钟（进程造工具包起算），调用方应给 10 分钟。partial 时把 next 原样合并进原参数（fresh 为 false），取消后原样再调接上。完成的 VTT 附件供用户保存，别整份塞进上下文；页内放不下时 data 里有 read_after，交给 audio_read 的 after 就从断开处接着读同一版。进度经 ctx.progress 交回。
- audio_read 的 next 原样并入原参数。清掉稿件、文件或筛选变化后重新读。单段超过一页只给开头，该段带 `omitted_chars`。audio_find 的来源为 asr 或 text。
- audio_prep 交附件，裁切时附件名带原时间线毫秒起止。由调用方写回或另存。大文件通过 TempFile 交回。
- local-sensevoice 在 engine 默认编入，运行时从 ENGINE_AUDIO_DIR（默认 ~/.local/share/engine/audio）载入库和模型，可用 Audio.model_dir 指定。缺模型报 no_local_model，已完成稿仍可复用。取消在读文件、解码、推理、解析和查找时检查。
- 清理留底只经 engine transcripts，支持 --context 和 --json；clear 不加 --yes 只预览。`clear --yes`、`forget` 的结果分开给 `removed`（删了几份稿）和 `skipped`（跳过几份），跳过的带 `why`。`--quote-only`、`--max-usd` 只用于 `call`。

## 云端转写要交什么

- **密钥**：`bailian`（阿里云百炼）、`openai`，经 `ctx.keys` / context 的 `keys` 交。只查用得到的那家，缺了报 `auth`，不换家。
- **地域**：context 的 `audio: {"bailian_region": "beijing" | "singapore"}`，默认北京；Key 和地域要配对。Rust 里是 `Audio.region`。别的键报错。
- **单价**（美元，按 ¥7.2 = $1）：`bailian` 的 `second`（北京 0.0000306）、`second-singapore`（0.0000361），`openai` 的 `second`（0.000075）。用 `Prices` 改。
- **账本**：`<底>/engine-audio/bailian-ledger.jsonl`、`openai-ledger.jsonl`。请求发出前就记估值，有结果再补一行差额，`Book::entries` 交回并好的；别自己逐行加。
- **报价**：`engine call … --quote-only` 只交回报价，不执行。用户同意后加 `--yes --max-usd <报价>`，中途变贵会停下再问。要月上限的 App 先问报价再占额度。
- **接着做**：`partial` 时把 `next` 合并进原参数再调，直到 `done`。被强杀了原样再调就接上，不重复收费。每次调用各自报价、各过一次门槛；`usage` 是这一次的净花费，会是负数（补结上回多记的），加总照加。
- **`result_unknown`**：别自动重试。把哪一段、可能已收费告诉用户，同意了再加 `redo_unknown: "<编号>"`。
- **隐私**：`speakers: true` 时录音在百炼的临时存储留 48 小时，引擎删不掉；接这件工具的 App 要让用户知道录音会离开本机。
