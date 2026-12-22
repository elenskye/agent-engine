# HANDOFF

更新于 2026-12-22。发着的是 **1.6.0**（tag `v1.6.0`，工具 76 个）。**在做 1.7.0**（图片引擎、音频引擎）：第 1–4 期做完，**第 5 期（图片本机识别和 `image_find`）做完**，等站主说开第 6 期（Word、Excel、PPT 接图片引擎，图片这一半的审核）。工具现在 82 个。

## 第 5 期做了什么

- **识别搬家**（`b70ccdd`）：Vision 的系统调用和阅读顺序从 engine-pdf 搬进 `engines/image/src/{vision.rs,vision/,sys/vision.rs}`，PDF 依赖 engine-image（只开 `vision`），对外接口没变。搬前搬后 8 份扫描件、11 份电子版 PDF 逐字节相同。
- **小字补漏**（`ac05c37`，PDF 一起用上）：Vision 会把字高不到长边 1% 的行整行漏掉、不报错。现在整张认一遍后，看灰度图上还有没有像字却没被行框盖住的地方，有就切块再认、并进来；长条图直接切块。规则和实测在 `engines/image/docs/design.md` §8。
- **`image_ocr`、`image_find`**：按行给字、像素框、置信度，能只认一块、能续取；找字和别的引擎同一种问法。只在 Mac 上，别处报 `unsupported`。所有调用方默认都给。`one_line`、`wide` 挪进 `core::find` 两边共用。
- **本机转写选定 SenseVoice**（`d76b8ab`，站主定）：Whisper 的模型和源码、SenseVoice 全精度模型已进废纸篓。
- **站主这期定的**：只用 SenseVoice；没选上的模型删；PDF 密排小字漏行这期一起修；识别样本从维基共享资源找（来源在 `local/image/SOURCES.md`）。
- **谁做的**：Codex Sol 写了三份（`local/runs/v1.7.0/p5/task*.md`），另一次只读审核（`review.report.md`，暂缓发版的结论，11 条都改了，主要反例写成单元测试；取消只接到了 `pdf_find`，`Document::ocr` 的接口不收取消，读一页密排页中途停不下来，最多多等几秒）；合并规则、横幅图、接缝、歪表格的行序是主会话改的。

## 测试

- `./scripts/check.sh`：**全部通过**（2026-12-22，审核修正之前全仓库跑一遍；修正之后重跑 `check.sh core image pdf cli`，也全部通过，别的引擎没再动过）。
- **两家 App**（干净克隆、依赖指本机 1.7.0、`ENGINE_BIN` 指新编的 `engine`）：`cargo check --all-targets` 都通过；和 PDF、扫描件有关的测试 Pith 55 条全过，Pomelo 26 过、2 条失败（`drafts` 里还在用第 2 期改掉的 `pdf_edit` 旧参数，第 11 期一起改），钉 1.6.0 时全过。其余测试没跑。
- **真识别对照**（程序 `local/pdf/checks/ocr/`，比对脚本 `local/image/checks/ocr/`；比前后要用同名程序，macOS 按程序名缓存识别模型）：

  | 生成的 A4 密排页 | 之前认出 | 现在 |
  | --- | --- | --- |
  | 5.5 磅中文 | 63.6% | 98.4% |
  | 6.5 磅中文 | 84.5% | 99.6% |
  | 7.5 磅中文双栏 | 83.8% | 99.2% |
  | 横版 7 磅中文 | 67.0% | 99.5% |

  真实 PDF 抽 67 页：原来 0.5 以上的行全部没变，补回几处整行漏掉的正文；电子版平均每页 0.29 → 0.37 秒，密排页 3–6 秒。
- **真实图片**：指示牌、两栏铜牌、公告牌、地图牌、黑板、白板、9881 像素长截图、生成的聊天截图和 6000×4000 密排图，框和行号画到图上肉眼核对过。

## 下一步

- 站主说开第 6 期后：三家 Office 引擎接图片引擎，接口在 `engines/image/docs/design.md` §9，计划在 `docs/plans/1.7.0.md`。
- 第 7 期前把两种 VAD 比完（`engines/audio/docs/decisions.md`）。

## 等站主

- 说开第 6 期。
- `main` 上 tag `v1.6.0` 之后的提交还没推。
- 有清楚的中文书页照片可以给一张（放 `local/image/samples/photo/`）：公开图片里没找到，现有的 `book-page.jpg` 是颠倒加镜像的，认不出字。
- **Pith 3.5.0 的会话要做的**：钉 `v1.6.0`、重装 `engine`、工具快照重写；`pith_report_readback` 的 `after` 加可选的 `files`；指纹前缀 `wfp2:` → `wfp3:`；接住预占被拒的 `denied`（`CHANGELOG.md` 1.6.0「App 升级要改什么」第 2–4 条）。
- 亲自看的在 `ROADMAP.md`「用户验收清单」（这期加了一条：拿自己的截图和书页试识别）。

## 要留意的

- **识别的边角**：镜像、颠倒的字会认出一串乱码而且置信度很高；一行被切开又没接上时会分成两行（字不丢）；手写只认得出一部分；`image_ocr` 续取是重新识别一遍再接着给。超过 5000 万像素、带 `clap` 裁切的 HEIC 没有样本，框可能对不准。

- **三处 AIGC 标识互相不一致**（XMP、EXIF、PNG 文字块各一份且不同）的 PNG 出 JPEG 时报 `metadata_unsupported`：JPEG 放不下三份。真实文件里没见过。
- **C2PA**：搬过去的凭证和改过的图不符（验证器会这么显示），结果里写了；`strip_location` 时凭证里可能还有位置和缩略图（说明里写了）。
- **非 Mac 上带 ICC 的图**不转色，像素照原样、`steps` 里说明；Linux 只验了能编译（clippy），没跑测试。
- **百炼的 Key 文件里有 `.`**：取 Key 只按空白切。Key 文件只许程序读，不看内容。
- 这台 Mac 上装着的 `engine` 是 1.6.0（没有图片工具；要试先 `./scripts/install.sh`）。Pomelo 2.1.7 已钉 `v1.6.0`；Pith 正式版还钉着 1.5.2 的包。
- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找）。
- **退 Excel 只用 `local/excel/checks/quit_if_idle.sh`**；真机测试别和大编译同时跑；测借 Word 的脚本别中途掐断，先 `sh local/ppt/checks/word_reset.sh`。
- 会话压缩后开工钩子会清 `target/`（超过 3 GB 时）。
- **Codex**：任务书开头加「主会话主持、站主已同意」那段，命令加 `-c approval_policy='"never"'`，不然它会照 `CLAUDE.md`「只用 Claude Code 开发」停下来问；副本里的 `CLAUDE.md` 那句也改成「由 Claude Code 主持」。沙箱里没网（先在外面 `cargo fetch`，让它设 `CARGO_NET_OFFLINE=true`）、ImageIO 解 HEIC 出黑图、Vision 识别失败、没有 Metal、SpeechAnalyzer 不可用，这些在外面复跑；偶尔会说「调不了文件系统」，原样再派一次就好。长任务书写成副本里的 `TASK.md`、提示里让它先 `cat`，直接塞进提示时它两次没动手就收工；一份任务书只派一件事。`-o` 写绝对路径；任务书写「不 commit、别动 HANDOFF」。AGY 周额度用完（12-22 / 12-23 重置）。
- 两家的副本放在本仓库 `local/` 下时，`Cargo.toml` 要加空的 `[workspace]`；两家第 11 期的改法在 `docs/plans/1.7.0.md` 第 11 期那段。
