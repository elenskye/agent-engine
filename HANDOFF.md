# HANDOFF

更新于 2026-12-21 深夜。发着的是 **1.6.0**（tag `v1.6.0`，工具 76 个）。**在做 1.7.0**（图片引擎、音频引擎）：第 1 期（设计和清单）、第 2 期（遗留和瘦身）、**第 3 期（图片引擎骨架和基础处理）做完**，等站主说开第 4 期（图片元数据搬运）。

## 第 3 期做了什么

- **新包 `engines/image`**（engine-image）：feature 分层 `sniff`（默认，不解码）/ `codecs` / `svg` / `tools` / `samples`；四件工具 `image_info`、`image_prep`（不搬元数据）、`image_crop`、`image_render_svg`。接进 `engine`（工具 76 → 80）、`check.sh image`（四种配置 + Linux 目标 clippy）、`skills/engine-image/SKILL.md`、`THIRD_PARTY.md`（image、img-parts、kamadak-exif、resvg、flate2、objc2-image-io）、根 `README.md`、`core/docs/design.md` §14.2（Pomelo 默认不给 `image_prep`、`image_render_svg`，照「两读两关」）。`image_ocr`、`image_find` 的清单草案挪到 `engines/image/docs/drafts/`（第 5 期搬回）。
- **站主这期定的**（都写进 `engines/image/docs/decisions.md`）：SVG 带脚本、外链照常画、列进 `blocked`，只有外部实体、实体炸弹、解析不了才拒；超 5000 万像素 Mac 上不裁剪时边解边缩（原图到 2 亿）、裁剪时只画框里那块（原图到 1 亿）；照片一律出 JPEG（含存成 PNG 的），`fit: model` 时尺寸在限内的 PNG 照片也转。
- **实现**：栅格部分 Opus 写、SVG 部分 Codex Sol 写，我复核合并；再派 Opus 只读审核（`local/runs/v1.7.0/p3/review.report.md`），查出的都改了：Illustrator 的 `PUBLIC` 外部 DTD 被拒（改成不取、记一笔）、没写 `font-family` 的字找不到字体（usvg 的默认值要给真实字体名）、`blocked` 没有上限（每类 200 + 总数）、内嵌图像素合计没上限（8000 万）、`metadata` 和编辑器自己命名空间的元素刷屏、`.svgz` 信 gzip 自报大小（改成边解边数）、缩放透明图有色晕（先预乘）、长驻进程里 ImageIO 没有 autorelease 池、HEIC 带 clap 时宽高核对过严、存成 `.jpg` 的 PNG 原样交回时扩展名不对、「Linear sRGB」被当成 sRGB、清单写了第 4 期才有的元数据搬运和 AIGC / C2PA（第 4 期要改回的几段存在 `docs/drafts/phase4-manifests.md`）。
- **本机转写三路实测**（装了 CMake，下了 Whisper large-v3-turbo q5_0、SenseVoice int8；whisper.cpp v1.9.6 带 Metal、sherpa-onnx v2.0.4；SpeechAnalyzer 写了个 Swift 小程序）。程序和结果在 `local/audio/checks/`（`results.tsv`、`README.md`），模型在 `local/audio/models/`。字错率（中文按字、英文按词）：

  | | 中文对话 30 秒 | 英文对话 26 秒 | AISHELL-4 会议 5 分钟 | AMI 会议 5 分钟 | AMI 整场 58 分钟 | 速度（AMI 整场） | 内存峰值 |
  | --- | --- | --- | --- | --- | --- | --- | --- |
  | Whisper turbo（Metal） | 6.9% | 3.4% | 29.6% | 23.8% | 23.5% | 17 倍实时 | 1.5 GB |
  | SenseVoice（CPU） | 7.8% | 1.7% | **10.7%** | 26.6% | 21.2% | 58 倍 | 0.8 GB |
  | SpeechAnalyzer | 没测（中文资源没下） | 10.2% | 没测 | 22.0% | **19.5%** | **82 倍** | 23 MB（模型在系统里） |

  时间戳：Whisper 是整段的（AISHELL 第一句早了 6 秒）；SenseVoice 到字、约 60 毫秒一格，偏差 0.15 秒内；SpeechAnalyzer 每段带时间范围。对话两条的参考文本是代用的（原来 `say` 的脚本没留），只看相对高低。初步看：中文会议 SenseVoice 明显好，英文会议 SpeechAnalyzer 又快又准；第 7 期前补齐 SpeechAnalyzer 中文再定。

## 测试

- `./scripts/check.sh`：**全部通过**（2026-12-21 深夜，提交前最后一次，全部引擎一次跑完）。
- `cargo test -p engine-image --features samples`：raster 16、svg 11、工具例子、单元测试全过。
- 真实文件批量核对 `cargo test --release -p engine-image --features samples --test real_files -- --ignored --nocapture`：20 个文件全过（AI 出图 PNG、C2PA 样本、5100 万像素 HEIC、iPhone 方向 6、存成 `.jpg` 的 PNG、长截图……），每个都跑了 model / office 两档和中间四分之一的裁切。1024×1024 的 AI 出图 `fit: model` 从原样 1.36 MB 变成 JPEG 139 KB。
- 内存峰值（`engines/image/examples/peak.rs`）：5000 万像素 PNG 解码缩一半编 JPEG 846 MB；1 亿像素裁一块：JPEG 27 MB、0.06 秒，PNG 407 MB、0.33 秒；5100 万像素 HEIC 边解边缩 306 MB。

## 下一步

- 站主说开第 4 期后：元数据搬运（`keep` / `strip_location` / `strip_all`、AIGC 隐式标识原样保留、C2PA 的搬和不搬），规则在 `engines/image/docs/design.md` §6；清单照 `docs/drafts/phase4-manifests.md` 改回。

## 等站主

- 说开第 4 期。
- **SpeechAnalyzer 的中文资源**要系统下载（AssetInventory，几百 MB，从 Apple 下）才能测中文两条；没问过，没触发。
- C2PA 的公开样本只有 JPEG 带凭证；第 4 期前要别的格式的带凭证样本，可能要用官方的 `c2patool` 自己签，下载、运行之前问站主。
- `main` 上 tag `v1.6.0` 之后的提交还没推。
- **Pith 3.5.0 的会话要做的**：钉 `v1.6.0`、重装 `engine`、工具快照重写；`pith_report_readback` 的 `after` 加可选的 `files`；指纹前缀 `wfp2:` → `wfp3:`；接住预占被拒的 `denied`（`CHANGELOG.md` 1.6.0「App 升级要改什么」第 2–4 条）。
- 亲自看的在 `ROADMAP.md`「用户验收清单」。

## 要留意的

- **非 Mac 上带 ICC 的图**不转色，像素照原样、`steps` 里说明（`ColorSpace::Unconverted`）；Linux 只验了能编译（clippy），没跑测试。
- **百炼的 Key 文件里有 `.`**：取 Key 只按空白切。Key 文件只许程序读，不看内容。百炼的 Key 是北京的，旧网关 `https://dashscope.aliyuncs.com` 就通。
- 这台 Mac 上装着的 `engine` 是 1.6.0（没有图片工具；要试先 `./scripts/install.sh`）。Pomelo 2.1.7 已钉 `v1.6.0`；Pith 正式版还钉着 1.5.2 的包。
- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找）。
- **退 Excel 只用 `local/excel/checks/quit_if_idle.sh`**（只在开着的都是没存的新工作簿时退）；真机测试别和大编译同时跑；测借 Word 的脚本别中途掐断，先 `sh local/ppt/checks/word_reset.sh`。
- 会话压缩后开工钩子会清 `target/`（超过 3 GB 时）。
- Codex：任务书开头加「主会话主持、站主已同意」那段，不然会照 `CLAUDE.md`「只用 Claude Code 开发」拒做；这期栅格部分它还是拒了两次、审核也没做，转给 Opus。`-o` 写绝对路径；沙箱里绑不了端口、没网、没有 Metal、Vision 和 SpeechAnalyzer 不可用（在外面复跑）；任务书写「不 commit、别动 HANDOFF」；它会顺手加依赖，并之前看 `Cargo.toml`。AGY 周额度用完（12-22 / 12-23 重置）。
- 两家的副本放在本仓库 `local/` 下时，`Cargo.toml` 要加空的 `[workspace]`（Pith 的 `[patch]` 写在根 `Cargo.toml`），换本机包后 `cargo update -p engine-core …` 才真用上；两家第 11 期的改法在 `docs/plans/1.7.0.md` 第 11 期那段。
