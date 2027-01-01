# HANDOFF

更新于 2027-01-01。**1.7.5** 做完、已提交，还没打 tag（上一个 tag 是 `v1.7.4`，88 个工具）：开着 fake-ip 代理时，核实真实地址后放行公开网站，见 `CHANGELOG.md`。

由 Pith 3.7.3 的会话派的子代理改的；两家 App 都还没改钉。

## 测试

- 1.7.5 只跑了 `./scripts/check.sh web`（2027-01-01）：716 项通过、0 失败、22 忽略。别的包只改了版本号，没跑；打 tag 前跑一遍全部。
- 真网络：四个 DoH 地址各问一次 example.com，都答对（`cargo test -p engine-web --features fake,render --lib -- --ignored live_doh`）。没在真开着 fake-ip 的机器上跑过整条链。
- `./scripts/check.sh`（全部包，1.7.4，2026-12-28）：6365 项通过、0 失败、247 忽略。
- 真实文件副本（`--ignored`，本机）：Word 23 项（含论文两两对比、借真 Word 的两项；6 份带文本框的，框里 70 段都改成了）全过；Excel 8 项、PPT、图片、文字是 1.7.2 时跑的，这一版没动它们。大表的速度都在上限内；「设一整列格式」3.6–3.8 秒（上限 4 秒），机器忙时会超。
- 真 Word：`tests/word_app.rs` 31 项都过。其中 `word_resave_reads_back_the_same` 连着跑时会不过：同一个 Word 开了二十分钟、几百份文件后，另存时把没套样式的表和不叫 `Normal` 的默认样式写成别的样子；退掉 Word 单跑就过。Strict 的外链图片、远程模板借真 Word 另存后都还原。

## 下一步

- 1.7.5：全部包检查过后打 tag，两家 App 改钉；站主开着 TUN 时读一个公开网站，看还报不报 `private_address`。

## 要留意的

- 开发版：`./scripts/install.sh --dev`，装在 `local/bin/engine`；用它转写要给 `ENGINE_AUDIO_DIR=$PWD/local/audio/engine`。
- 音频的真录音、标注和核对程序在 `local/audio/`（`checks/long.sh` 重跑长录音验收，约 6 分钟；`checks/stream/` 照真实速度推流，云端的会花钱；`checks/tune.sh` 比切段参数；`checks/pcm/` 比解码偏移）。解码的时间对不对只有真视频验得出，合成的抓不到。
- 改接缝合并（`engines/audio/src/merge/`）后，别只信造的例子：长录音各片的原始结果留在底里（`pieces.jsonl`），离线重放一遍和旧稿逐段比，很快，真毛病只在这里露头。
- 云端真验收用 `local/audio/checks/cloud.py`（会花钱、记共用账本，名字「验收」），用法见那里的 `README.md`；`speakers.py` 算说话人归对占比。百炼的 Key 文件里有 `.`：取 Key 只按空白切。
- Codex 的沙箱用不了 AVFoundation、AAC、MP3、HEIC、textutil 和 Vision，这几类测试要在沙箱外复跑。
- 识别改动前后对照要用**同名**程序：macOS 按程序名缓存识别模型，不同名字个别行会不一样；签名标识也要一样，不然互相换掉模型（`engines/pdf/docs/decisions.md`）。对照程序在 `local/pdf/checks/ocr/`，比对脚本在 `local/image/checks/ocr/`。识别的测试整组报 `Ocr` 时，是系统留着旧构建编的识别模型：`./scripts/clean.sh`（不加 `--yes`）列得出是 `~/Library/Caches/` 下哪几个，删掉重跑。
- 退 Excel 只用 `local/excel/checks/quit_if_idle.sh`；真机测试别和大编译同时跑；测借 Word 的脚本别中途掐断，先 `sh local/ppt/checks/word_reset.sh`。
- 两家 App 的副本放在 `local/` 下编时，Pomelo 的 `Cargo.toml` 要加空的 `[workspace]`，先 `cargo update -p flate2`；跑测试要 `ENGINE_BIN` 指不比它钉的旧的开发版，不然被版本检查拦下。
- 磁盘：各引擎的 `target/` 加几份副本很快上百 GB。副本里设 `incremental = false`、`debug = 0`。
