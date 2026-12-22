# engine-image 接线说明

> 骨架（清单、调用、上下文、覆盖、命令行）是 engine-core 的（`core/docs/design.md`）。参数、结果、出错、例子以 `tools/*.json` 为准；做法见 `docs/design.md`。

## 工具、费用和确认

| 工具 | 做什么 | 影响 |
| --- | --- | --- |
| `image_info` | 格式、原始和转正后的宽高、方向、色彩、透明、帧数、DPI、元数据概况 | 只读 |
| `image_prep` | 转正、裁剪、转 sRGB、缩放、转 PNG / JPEG，交回独立副本；不用动时原样交回 | 交回新文件的字节（不标 `revises`） |
| `image_crop` | 裁出局部给模型看（原分辨率，超模型上限才缩） | 只读（附件只给模型看） |
| `image_render_svg` | 把静态 SVG 画成 PNG | 交回新文件的字节（不标 `revises`） |
| `image_ocr` | 本机识别文字、按行给原图像素框和置信度，按 `after` 续取 | 只读 |
| `image_find` | 在识别文字中找词句，给位置和前后文 | 只读 |

全部本机、不联网、不花钱，确认方式是「不问」；不记账本。都按需加载（不进常驻）。

## 调用方要交什么

- **允许读的文件**：引擎只经上下文要文件的字节（单个文件最多 200 MB）。SVG 里引用的别的文件一律不读，所以不用为它放行路径。
- **取消**：解码、转色、缩放、编码之间都查。
- 不用密钥、价格、确认的结果。
- **元数据**：`image_prep` 按 `metadata` 搬运，返回搬运报告；不动像素时可只替换元数据。AIGC 原文一直保留（`image_render_svg` 也带），C2PA 仅搬 JPEG 来源且未验签。
- **附件**：`image_prep`、`image_render_svg` 的新图在结果的附件里（命令行写进 `--out` 或临时文件夹），存到哪、要不要问用户由调用方定；`image_crop` 的附件是给模型看的局部，不是给用户存的文件。
- **平台**：HEIC、AVIF、转 sRGB、CMYK 只在 Mac 上（系统的 ImageIO / CoreGraphics）；本机文字识别只在 Mac 上（Vision），别处报 `unsupported` 或照原样并说明。SVG 用系统字体，中文缺字按 PingFang SC → Hiragino Sans GB → Songti SC 补。
- 没有要克隆的大文件。

## 能覆盖什么

站主在 Pith 设置里按调用方关掉的工具（core `docs/design.md` §14）不在清单里、调了报 `disabled`。默认值：Pomelo 的「改文件的全关」管着 `image_prep`、`image_render_svg`（站主 2026-12-21 定照现有规则），Pith 和外部 Agent 六件都给；两件本机识别工具所有调用方默认开启。

照 engine-core 的覆盖，按工具名改说明、默认值（如 `image_prep.fit`）、上限（只能收紧）、确认方式，或关掉某个工具。结果的格式不改。

## Rust 库

feature 和各包怎么开见 `docs/design.md` §1：只要认格式用默认（`sniff::probe`、`sniff::image_format`、`sniff::recognize`）；要整理位图开 `codecs`；要画 SVG 开 `svg`；只用 Vision 开 `vision`，竖排中文再开 `documents`（编译时要 swiftc 和 macOS 26 的 SDK，没有就退到认不了；最后的程序要带 `-rpath /usr/lib/swift`，见 `cli/build.rs`），全部工具开 `tools`。给 Office 三家的插图前处理是 `office::prepare`，独立核对用 `verify`，要 `codecs` 和 `svg` 同开（`docs/design.md` §9）。
