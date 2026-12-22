# engine-image

图片引擎（Rust 库）：按文件头认格式、读尺寸方向和元数据概况；把 HEIC、TIFF、WebP、BMP 这些整理成转正的 PNG / JPEG（可裁剪、转 sRGB、按长边 / 总像素 / 体积缩）；裁出原分辨率的局部给模型看；把静态 SVG 画成 PNG（不取外链、不执行脚本）。识别整图或指定区域的文字，并按原像素定位词句。HEIC、AVIF、转色、本机识别只在 Mac 上。

```bash
engine call image_info '{"file":"/某处/IMG_0001.heic"}'
engine call image_prep '{"file":"/某处/IMG_0001.heic","fit":"model"}'
engine call image_crop '{"file":"/某处/长截图.png","region":{"x":0,"y":0.4,"w":1,"h":0.1}}'
engine call image_render_svg '{"file":"/某处/流程图.svg","width":1600}'
engine call image_ocr '{"file":"/某处/长截图.png"}'
engine call image_find '{"file":"/某处/长截图.png","query":"关键词"}'
```

- 工具：`image_info`、`image_prep`、`image_crop`、`image_render_svg`、`image_ocr`、`image_find`，清单在 `tools/`。
- 设计 `docs/design.md`，接线 `docs/toolkit.md`，为什么这样做 `docs/decisions.md`。

## 引用

```toml
# 只要认格式：
engine-image = { git = "https://github.com/elenskye/agent-engine", tag = "v<版本>" }
# 要解码、整理、画 SVG：
engine-image = { git = "https://github.com/elenskye/agent-engine", tag = "v<版本>", features = ["codecs", "svg"] }
```

## 开发

见 `CLAUDE.md`；检查 `./scripts/check.sh image`。
