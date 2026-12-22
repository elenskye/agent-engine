# engines/image（engine-image）

图片引擎：认格式、读信息、整理（转正、裁剪、转色、缩放、转 PNG / JPEG）、看局部、画 SVG；支持元数据搬运、本机识别和找字，给三家 Office 引擎当插图前的清洗器（`office`）。根上的 `CLAUDE.md` 照样守，这里只写本引擎自己的。

**现在有的**（1.7.0 第 5 期）：六件工具 `image_info`、`image_prep`、`image_crop`、`image_render_svg`、`image_ocr`、`image_find`（清单在 `tools/`）。设计见 `docs/design.md`，为什么见 `docs/decisions.md`，调用方怎么接见 `docs/toolkit.md`。

- **feature 分层**：默认只有 `sniff`（不解码、不加依赖）；`codecs`、`svg`、`vision` 各管一块，`documents` 在 `vision` 上加竖排识别（一小段 Swift，只有它要 swiftc），`tools` 全开；`svg` 或 `vision` 单开时不许依赖 `codecs`。PDF 只开 `vision`，Office 三家开 `codecs` + `svg`（这样才有 `office`）。`check.sh image` 七种配置各跑一遍，外加 Linux 目标的 clippy（非 Mac 能编译）。
- **位置约定**：转正以后的像素框 `{x, y, w, h}`，左上角为原点；给人看的方位是三行三列（`transform::position`）。多帧只处理首帧。
- **方向只转一次**：ImageIO 解出的位图不替你转正，方向一律由引擎按方向标记转；交回的图方向写 1。HEIC、AVIF 的方向、裁切照系统显示的（`docs/design.md` §2），改了拿 ImageIO 对。
- **上限**一处定义在 `src/limits.rs`；解码前先按文件头看像素数。
- **Mac 专属**：HEIC、AVIF 解码、带 ICC 的转 sRGB、CMYK 经 ImageIO / CoreGraphics（`src/sys/`，`unsafe` 只在这里）；非 Mac 报 `unsupported` 或照原样并说明。本机 OCR 只在 macOS 上经 Vision 识别，生成样本的真识别测试也只在 Mac 上跑。
- **SVG 两道关**：解析关（外部实体、上限、解析不了 → 拒）和矢量关（白名单，决定 Office 里留不留矢量）；画的时候外部资源一律不取、脚本不执行，列进 `blocked`。
- **真实文件**：`local/image/samples/`（来源见 `local/image/SOURCES.md`），`ENGINE_IMAGE_LOCAL` 指过去；批量核对 `cargo test -p engine-image --features samples --test real_files -- --ignored --nocapture`。
- **生成样本**：`cargo run -p engine-image --features samples --example samples`（写进 `samples/out/`，不进 Git）。
- **检查**：`./scripts/check.sh image`。
