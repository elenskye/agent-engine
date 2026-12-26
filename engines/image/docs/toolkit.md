# engine-image 接线说明

> 骨架（清单、调用、上下文、覆盖、命令行）是 engine-core 的（`core/docs/design.md`）。参数、结果、出错、例子以 `tools/*.json` 为准；做法见 `design.md`。

## 工具、费用和确认

| 工具 | 影响 |
| --- | --- |
| `image_info`、`image_ocr`、`image_find` | 只读 |
| `image_crop` | 只读（附件只给模型看，不是给用户存的文件） |
| `image_prep`、`image_render_svg` | 交回新文件的字节（不标 `revises`） |

全部本机、不联网、不花钱，确认方式是「不问」；不记账本。都按需加载（不进常驻）。

## 调用方要交什么

- **允许读的文件**：引擎只经上下文要文件的字节（单个文件最多 200 MB）。SVG 里引用的别的文件一律不读，不用为它放行路径。
- **附件**：`image_prep`、`image_render_svg` 的新图存到哪、要不要问用户由调用方定（命令行写进 `--out` 或临时文件夹）。
- 不用密钥、价格、确认的结果；没有要克隆的大文件。取消在解码、转色、缩放、编码之间都查。
- **平台**：HEIC、AVIF、转 sRGB、CMYK、文字识别只在 Mac 上，别处报 `unsupported` 或照原样并说明。

## 能覆盖什么

照 engine-core 的覆盖（`core/docs/design.md` §3）和工具开关（同上 §14）。开关默认：Pomelo 的「改文件的全关」管着 `image_prep`、`image_render_svg`（站主 2026-12-21 定照现有规则），Pith 和外部 Agent 六件都给；两件本机识别工具所有调用方默认开启。

## Rust 库

只要认格式用默认（`sniff::probe`、`sniff::image_format`、`sniff::recognize`）；要整理位图开 `codecs`；要画 SVG 开 `svg`；只用 Vision 开 `vision`（文字 `vision::read`、条码 `vision::barcodes`、表格 `vision::tables`，都收灰度位图），竖排中文、表格再开 `documents`（编译时要 swiftc 和 macOS 26 的 SDK，没有就退到认不了；最后的程序要带 `-rpath /usr/lib/swift`，见 `cli/build.rs`），全部工具开 `tools`。给 Office 三家的插图前处理是 `office::prepare`，独立核对用 `verify`，要 `codecs` 和 `svg` 同开（`design.md` §9）。
