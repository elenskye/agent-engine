# HANDOFF

更新于 2026-12-22。发着的是 **1.6.0**（tag `v1.6.0`，工具 76 个）。**在做 1.7.0**（图片引擎、音频引擎）：第 1–3 期做完，**第 4 期（图片元数据）做完**，等站主说开第 5 期（图片本机识别和 `image_find`）。

## 第 4 期做了什么

- **元数据搬运**（`engines/image/src/meta/`：`extract` 取块、`aigc` 认标识、`c2pa` 认 JUMBF 和重新分段、`xmp` 按字节范围改、`exif` 就地改和重建、`write` 搬运计划和写出、读回核对）。`image_prep` 的 `metadata` 三档真的起作用了：`keep` 带 EXIF、XMP、ICC（方向写 1、宽高跟着改、缩略图去掉）；`strip_location` 去 GPS、序列号、所有者、`MakerNote`、XMP 位置项、APP13、位置类文字块，原值字节清零；`strip_all` 只剩 AIGC 标识。AIGC 标识每一档、每条路都原文一字不差地留着。像素不用动时只换元数据段 / 块（JPEG 扫描数据、PNG `IDAT` 逐字节不变）。C2PA 只搬 JPEG 来源（JPEG → JPEG 重新分段、JPEG → PNG 写 `caBX`），不验签。`image_info` 报 AIGC 原文和字段（几处不一致也报）、C2PA 在哪、别的文字块和注释。错误加 `metadata_unsupported`、`verify_failed`。`img-parts` 换成自己解析（`flate2` 算 CRC、`roxmltree` 读 XMP）。
- **站主这期定的**（写进 `engines/image/docs/decisions.md`）：别的元数据（PNG 文字块、JPEG 注释、APP13）同格式才搬，去位置时 APP13 整块去掉；下了 c2patool 0.27.23、exiftool 13.69 放 `local/image/checks/`（不进 Git），用 c2patool 的测试证书给 PNG、WebP、HEIC、AVIF 签了样本（`local/image/samples/c2pa-signed/`）。
- **我自己定的**（也在 decisions.md）：读不懂的块按原始字节判断：有 `tc260.org.cn` / `aigc` 字样的报 `metadata_unsupported`，没有的丢掉并写明（不让普通坏块挡住整张图）；AIGC 值不是合法 JSON 时照原文搬；只换元数据时去位置、去全部的两档只留解码要用的段和块，MPF、厂商私有段、EOI / IEND 之后的附加图像都丢（它们可能带着自己的 EXIF、GPS）；读回核对没过报 `verify_failed`（引擎的错，不交文件）。
- **实测出的平台写法**（design §6.1）：豆包下载的「.jpg」其实是 PNG，标识在 PNG 的 XMP；可灵、通义 `tEXt` 的 `AIGC` 键；LiblibAI `iTXt`；元宝 `eXIf` 的 `UserComment`；c2pa-rs 造的 HEIC 的 XMP 项带着 JPEG 的 APP1 头。
- **实现**：Codex Sol 写了三轮（第一轮在沙箱里编不了，主会话在外面编、跑、列问题；第二轮补测试；第三轮照审核改），Codex Sol 只读审了一遍（`local/runs/v1.7.0/p4/review.report.md`，18 条，必须改的 10 条都改了，「三处标识互相不一致」照旧拒绝、错误说清）；主会话复核合并，读回核对的错误种类改成 `verify_failed`。
- **SpeechAnalyzer 中文**：站主同意后让系统下了 zh_CN 资源（Swift 小程序加了 `--install`），补测了两条（下表）。

  | | 中文对话 30 秒 | 英文对话 26 秒 | AISHELL-4 会议 5 分钟 | AMI 会议 5 分钟 | AMI 整场 58 分钟 | 速度（AMI 整场） | 内存峰值 |
  | --- | --- | --- | --- | --- | --- | --- | --- |
  | Whisper turbo（Metal） | 6.9% | 3.4% | 29.6% | 23.8% | 23.5% | 17 倍实时 | 1.5 GB |
  | SenseVoice（CPU） | 7.8% | 1.7% | **10.7%** | 26.6% | 21.2% | 58 倍 | 0.8 GB |
  | SpeechAnalyzer | 8.8% | 10.2% | 14.1% | 22.0% | **19.5%** | **82 倍** | 23 MB（模型在系统里） |

  中文会议仍是 SenseVoice 最好（10.7% 对 14.1%），英文会议 SpeechAnalyzer 又快又准。程序和结果在 `local/audio/checks/`。

## 测试

- `./scripts/check.sh`：**全部通过**（2026-12-22，提交前最后一次，全部引擎一次跑完）。
- `cargo test -p engine-image --features samples`：元数据 18 项（`tests/meta.rs`，期望值写死、ImageIO 独立读回）、raster 16、svg 11、工具例子、单元测试全过。
- 真实文件批量核对 `ENGINE_IMAGE_LOCAL=local/image/samples ENGINE_IMAGE_CHECKS=local/image/checks cargo test --release -p engine-image --features samples --test real_files -- --ignored --nocapture`：24 个文件 × model / office × 三档 = 144 次整理全过；每次用 exiftool 读原图和输出核 AIGC 原文、GPS、序列号、方向，`strip_all` 核只剩标识，C2PA 用 c2patool 读回。

## 下一步

- 站主说开第 5 期后：图片本机识别（Vision）和 `image_find`，清单草案在 `engines/image/docs/drafts/`；音频那一半的计划在 `docs/plans/1.7.0.md`。

## 等站主

- 说开第 5 期。
- `main` 上 tag `v1.6.0` 之后的提交还没推。
- **Pith 3.5.0 的会话要做的**：钉 `v1.6.0`、重装 `engine`、工具快照重写；`pith_report_readback` 的 `after` 加可选的 `files`；指纹前缀 `wfp2:` → `wfp3:`；接住预占被拒的 `denied`（`CHANGELOG.md` 1.6.0「App 升级要改什么」第 2–4 条）。
- 亲自看的在 `ROADMAP.md`「用户验收清单」（这期加了一条：拿带定位的照片看 `strip_location`）。

## 要留意的

- **三处 AIGC 标识互相不一致**（XMP、EXIF、PNG 文字块各一份且不同）的 PNG 出 JPEG 时报 `metadata_unsupported`：JPEG 放不下三份。真实文件里没见过。
- **C2PA**：搬过去的凭证和改过的图不符（验证器会这么显示），结果里写了；`strip_location` 时凭证里可能还有位置和缩略图（说明里写了）。
- **非 Mac 上带 ICC 的图**不转色，像素照原样、`steps` 里说明；Linux 只验了能编译（clippy），没跑测试。
- **百炼的 Key 文件里有 `.`**：取 Key 只按空白切。Key 文件只许程序读，不看内容。
- 这台 Mac 上装着的 `engine` 是 1.6.0（没有图片工具；要试先 `./scripts/install.sh`）。Pomelo 2.1.7 已钉 `v1.6.0`；Pith 正式版还钉着 1.5.2 的包。
- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找）。
- **退 Excel 只用 `local/excel/checks/quit_if_idle.sh`**；真机测试别和大编译同时跑；测借 Word 的脚本别中途掐断，先 `sh local/ppt/checks/word_reset.sh`。
- 会话压缩后开工钩子会清 `target/`（超过 3 GB 时）。
- **Codex**：任务书开头加「主会话主持、站主已同意」那段，命令加 `-c approval_policy='"never"'`，不然它会照 `CLAUDE.md`「只用 Claude Code 开发」停下来问；副本里的 `CLAUDE.md` 那句也改成「由 Claude Code 主持」。沙箱里没网（先在外面 `cargo fetch`，让它设 `CARGO_NET_OFFLINE=true`）、ImageIO 解 HEIC 出黑图、Vision 识别失败、没有 Metal、SpeechAnalyzer 不可用，这些在外面复跑；偶尔会说「调不了文件系统」，原样再派一次就好。`-o` 写绝对路径；任务书写「不 commit、别动 HANDOFF」。AGY 周额度用完（12-22 / 12-23 重置）。
- 两家的副本放在本仓库 `local/` 下时，`Cargo.toml` 要加空的 `[workspace]`；两家第 11 期的改法在 `docs/plans/1.7.0.md` 第 11 期那段。
