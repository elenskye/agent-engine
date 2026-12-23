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
- **单价**（美元，按 ¥7.2 = $1）：`openai` 的 `second`（0.000075）。百炼按 token 收：`second`（北京 0.0000052）、`second-singapore`（0.0000068）是报价用的上界，结清用 `input-token`、`output-token`（北京 0.000000111 / 0.000000375，新加坡 0.000000152 / 0.000000476）。用 `Prices` 改；改了 token 单价，报价的上界跟着变，另写的 `second` 只能抬高它。
- **账本**：`<底>/engine-audio/bailian-ledger.jsonl`、`openai-ledger.jsonl`。请求发出前就记估值，有结果再补一行差额，`Book::entries` 交回并好的；别自己逐行加。
- **报价**：`engine call … --quote-only` 只交回报价，不执行。用户同意后加 `--yes --max-usd <报价>`，中途变贵会停下再问。要月上限的 App 先问报价再占额度。
- **接着做**：`partial` 时把 `next` 合并进原参数再调，直到 `done`。被强杀了原样再调就接上，不重复收费。每次调用各自报价、各过一次门槛；`usage` 是这一次的净花费，会是负数（补结上回多记的），加总照加。
- **`result_unknown`**：别自动重试。把哪一段、可能已收费（错误里写了「已付费」的就是已收费）告诉用户，同意了再加 `redo_unknown: "<编号>"`。
- **隐私**：`speakers: true` 时录音在百炼的临时存储留 48 小时，引擎删不掉；接这件工具的 App 要让用户知道录音会离开本机。

## 流式接口（只给 Rust）

边录边转，给录音的 App 用；命令行没有。`engine-audio` 开 `stream`，要本机转写再开 `local-sensevoice`。行为细则见 `design.md` §9。

```rust
let options = Options { language: Some("zh".into()), longest: Duration::from_secs(2 * 3600), ..Default::default() };
let mut session = Session::cloud(cloud, options, cancel)?;   // 本机：Session::local(Box::new(SenseVoice::new(dir)?), …)
loop {
    // 录音线程经有界通道送来的 16 kHz 单声道 i16；停了就跳出去
    match audio.recv_timeout(Duration::from_millis(20)) {
        Ok(block) => {
            while let Err(PushError::Backpressure) = session.push(&block) {
                handle(session.poll());
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        Err(RecvTimeoutError::Timeout) => {}
        Err(RecvTimeoutError::Disconnected) => break,
    }
    loop { match session.poll() { Poll::Pending => break, Poll::Ended => return done(session.finish()), event => handle(event) } }
}
done(session.finish())
```

- **单独一个线程**：会话不能跨线程，在哪个线程开就在哪个线程用到底。录音回调里只把样本送进通道，别直接 `push`：本机认一片时 `poll` 会占几百毫秒。
- **静音也要推**，不推就是时间停了；暂停用 `finish`，恢复时另开一个，`start_ms` 填上一个的 `Finished.end_ms`，音频也从那里起推（推满 `longest` 的那一块可能只收了前面一部分）。断线也一样：引擎不重连，`Finished.gaps` 里是说了话却没拿到文字的时间段，可以录完后用文件转写补。
- **网慢**：发得比录得慢时 `push` 会一直报 `Backpressure`，录音在你这边越积越多。自己的缓冲超过一两分钟就 `finish`，从 `end_ms` 另开一个。
- **显示**：`Final` 追加，`Draft` 整个换掉上一次的（空的就收起来）。`Finished.segments` 是全部定稿。
- **花钱**：`stream::quote` 只算价；`Session::cloud` 过不了门槛时交回 `StartError::Ask`，一个字节都没发，用户同意后带 `approved: true` 再开。`longest` 填得越长报价越高，到点自己收尾。单价用 `Prices` 改：OpenAI 是 `second-realtime`、`second-live`；百炼是 `realtime-input-token`、`realtime-output-token`（照自己的地域填），报价跟着变，另写 `second-realtime` 只能把报价抬高。
- **选哪家**：百炼 `qwen-audio-3.1` 中英文都行、最便宜；OpenAI `Transcribe` 说完一片才出字；`Live` 边说边出字，贵近四倍，两个都是一场最长 55 分钟（更长的另开一个接上）；本机不联网、不花钱。
- **测试**：开 `samples`，`Session::simulated` 接 `stream::fake::FakeLive`，照脚本回话，不联网、不读不写账本，太贵的照样交回 `Ask`；例子和上面这个循环都在 `tests/stream_session.rs`。
