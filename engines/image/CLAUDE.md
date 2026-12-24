# engines/image（engine-image）

图片引擎，也给三家 Office 引擎当插图前的清洗器（`office`）、给 PDF 供本机识别（`vision`）。根上的 `CLAUDE.md` 照样守，这里只写本引擎自己的。

工具见 `README.md`，设计见 `docs/design.md`，为什么见 `docs/decisions.md`，调用方怎么接见 `docs/toolkit.md`。

- **feature 分层**：默认只有 `sniff`（不解码、不加依赖）；`svg` 或 `vision` 单开时不许依赖 `codecs`；只有 `documents` 要 swiftc。`check.sh image` 各种配置各跑一遍，外加 Linux 目标的 clippy（非 Mac 能编译）。
- **位置约定**：转正以后的像素框 `{x, y, w, h}`，左上角为原点；给人看的方位是三行三列（`transform::position`）。多帧只处理首帧。
- **方向只转一次**：ImageIO 解出的位图不替你转正，方向一律由引擎按方向标记转；交回的图方向写 1。HEIC、AVIF 的方向、裁切照系统显示的（`docs/design.md` §2），改了拿 ImageIO 对。
- **上限**一处定义在 `src/limits.rs`；解码前先按文件头看像素数。
- **SVG**：画的时候外部资源一律不取、脚本不执行，列进 `blocked`；两道关见 `docs/design.md` §7。
- **元数据**：AIGC 标识哪种选项都不能丢；去位置、序列号的名单清理和核对各有一份，改一处两边都改（`docs/design.md` §6.3、§9）。
- **真实文件**：`local/image/samples/`（来源见 `local/image/SOURCES.md`），`ENGINE_IMAGE_LOCAL` 指过去；批量核对 `cargo test -p engine-image --features samples --test real_files -- --ignored --nocapture`。识别的真样本测试只在 Mac 上跑。
- **生成样本**：`cargo run -p engine-image --features samples --example samples`（写进 `samples/out/`，不进 Git）。
- **检查**：`./scripts/check.sh image`。
