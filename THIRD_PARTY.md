# 第三方依赖

版本写成 `^x.y.z`，锁定的版本看 `Cargo.lock`。加依赖先看 `core` 有没有（`CLAUDE.md`「五」）。

## Rust 包

| 名称 | 版本 | 许可证 | 谁用 | 用途 | 链接 |
| --- | --- | --- | --- | --- | --- |
| `serde` | `^1.0.229` | MIT OR Apache-2.0 | 全部 | 工具清单、调用结果、位置和结构化数据的序列化 | [crate](https://crates.io/crates/serde) |
| `serde_json` | `^1.0.154` | MIT OR Apache-2.0 | 全部 | 清单、参数、结果和命令行的 JSON | [crate](https://crates.io/crates/serde_json) |
| `tempfile` | `^3.27.0` | MIT OR Apache-2.0 | core（cli、web、audio 的测试也用） | 自动清理临时文件附件和命令行输出暂存 | [crate](https://crates.io/crates/tempfile) |
| `unicode-general-category` | `^1.1.0` | Apache-2.0 | core | find 归一化：Unicode 标点分类 | [crate](https://crates.io/crates/unicode-general-category) |
| `unicode-normalization` | `^0.1.26` | (MIT OR Apache-2.0) AND Unicode-3.0 | core | find 归一化：带原文位置映射的兼容分解和重组 | [crate](https://crates.io/crates/unicode-normalization) |
| `unicode-script` | `^0.5.9` | MIT OR Apache-2.0 | core | find 归一化：汉字和拉丁字母的脚本识别 | [crate](https://crates.io/crates/unicode-script) |
| `zeroize` | `^1.9.1` | Apache-2.0 OR MIT | core、pdf | 清零密钥和 PDF 密码 | [crate](https://crates.io/crates/zeroize) |
| `encoding_rs` | `^0.8.35`（web、excel `^0.8.44`） | (Apache-2.0 OR MIT) AND BSD-3-Clause | core（feature `encoding`）、web、txt、excel | 认 BOM、解 GBK / GB18030、Big5、UTF-16、Shift_JIS 等 | [crate](https://crates.io/crates/encoding_rs) |
| `chardetng` | `^1.0.0` | Apache-2.0 OR MIT | core（feature `encoding`）、web | 没有 BOM、不是 UTF-8 时猜编码 | [crate](https://crates.io/crates/chardetng) |
| `lopdf` | `^0.42.0` | MIT | pdf | 在原文件对象上写出改动、拼页、读写表单、烧平外观层、加密权限 | [crate](https://crates.io/crates/lopdf) |
| `pdfium-render` | `^0.9.6` | MIT OR Apache-2.0 | pdf（feature `pdfium`） | PDFium 的 Rust 绑定 | [crate](https://crates.io/crates/pdfium-render) |
| `objc2` | `^0.6.5` | MIT | pdf、image（feature `codecs`、`vision`）、audio | Objective-C 对象生命周期和 autorelease pool | [crate](https://crates.io/crates/objc2) |
| `objc2-foundation` | `^0.3.2` | MIT | pdf、image（feature `codecs`、`vision`）、audio | NSData、NSString、NSDictionary | [crate](https://crates.io/crates/objc2-foundation) |
| `block2` | `^0.6.2` | MIT | audio | 系统回调 | [crate](https://crates.io/crates/block2) |
| `earshot` | `^2.0.0` | MIT OR Apache-2.0 | audio | 语音活动检测 | [crate](https://crates.io/crates/earshot) |
| `libloading` | `^0.9.1` | ISC | audio | 运行时载入本机转写库 | [crate](https://crates.io/crates/libloading) |
| `objc2-audio-toolbox` | `^0.3.2` | Zlib OR Apache-2.0 OR MIT | audio | 解码和编码音频 | [crate](https://crates.io/crates/objc2-audio-toolbox) |
| `objc2-av-foundation` | `^0.3.2` | Zlib OR Apache-2.0 OR MIT | audio | 媒体时间线和视频音轨 | [crate](https://crates.io/crates/objc2-av-foundation) |
| `objc2-core-audio-types` | `^0.3.2` | Zlib OR Apache-2.0 OR MIT | audio | 音频格式和缓冲 | [crate](https://crates.io/crates/objc2-core-audio-types) |
| `objc2-core-media` | `^0.3.2` | Zlib OR Apache-2.0 OR MIT | audio | 媒体时间和采样缓冲 | [crate](https://crates.io/crates/objc2-core-media) |
| `objc2-pdf-kit` | `^0.3.2` | Zlib OR Apache-2.0 OR MIT | pdf | 本机打开、取字、页标签、页面绘制和拆页 | [crate](https://crates.io/crates/objc2-pdf-kit) |
| `objc2-app-kit` | `^0.3.2` | Zlib OR Apache-2.0 OR MIT | pdf | JPEG 和 PNG 编码 | [crate](https://crates.io/crates/objc2-app-kit) |
| `objc2-core-foundation` | `^0.3.2` | Zlib OR Apache-2.0 OR MIT | pdf、image（feature `codecs`、`vision`）、audio | 页面坐标、样本的内存缓冲和富文本 | [crate](https://crates.io/crates/objc2-core-foundation) |
| `objc2-core-graphics` | `^0.3.2` | Zlib OR Apache-2.0 OR MIT | pdf、image（feature `codecs`、`vision`） | 位图绘制、图片资源计数和样本 PDF 生成 | [crate](https://crates.io/crates/objc2-core-graphics) |
| `objc2-core-text` | `^0.3.2` | Zlib OR Apache-2.0 OR MIT | pdf（feature `samples`） | 样本的系统字体和中英文排字 | [crate](https://crates.io/crates/objc2-core-text) |
| `objc2-vision` | `^0.3.2` | Zlib OR Apache-2.0 OR MIT | image（PDF 共用） | 本机文字识别 | [crate](https://crates.io/crates/objc2-vision) |
| `image` | `^0.25.10` | MIT OR Apache-2.0 | image（feature `codecs`） | 解码 PNG、JPEG、GIF、WebP、TIFF、BMP，Lanczos 缩放，编 PNG、JPEG；不开 `rayon` | [crate](https://crates.io/crates/image) |
| `kamadak-exif` | `^0.6.2` | BSD-2-Clause | image（feature `codecs`） | 读 EXIF（方向、拍摄时间、设备、经纬度） | [crate](https://crates.io/crates/kamadak-exif) |
| `objc2-image-io` | `^0.3.2` | Zlib OR Apache-2.0 OR MIT | image（feature `codecs`） | Mac 上解 HEIC、AVIF，读属性，样本里编 HEIC | [crate](https://crates.io/crates/objc2-image-io) |
| `resvg` | `^0.51.0` | Apache-2.0 OR MIT | image（feature `svg`） | SVG 解析（`usvg`）和栅格化（`tiny-skia`），系统字体排字 | [crate](https://crates.io/crates/resvg) |
| `flate2` | `^1.1.11` | MIT OR Apache-2.0 | image（feature `svg`、`codecs`） | 限量解开 `.svgz` 和 PNG 元数据、压缩 ICC、CRC | [crate](https://crates.io/crates/flate2) |
| `tungstenite` | `^0.30.0` | MIT OR Apache-2.0 | audio（feature `stream`） | WebSocket（百炼、OpenAI 的实时转写）：Mac 上系统 TLS，别的平台 rustls | [crate](https://crates.io/crates/tungstenite) |
| `native-tls` | `^0.2.18` | MIT OR Apache-2.0 | audio（feature `stream`，只在 Mac） | 实时转写连接的系统 TLS | [crate](https://crates.io/crates/native-tls) |
| `ureq` | `^3.5.1`（web、audio `^3.5.2`，开 `gzip`、`brotli`） | MIT OR Apache-2.0 | pdf、web、audio（feature `cloud`） | 同步 HTTP（Mathpix、抓取、Tavily、Parallel、DeepSeek、千帆、OpenAlex、云端转写）：Mac 上系统 TLS，别的平台 rustls | [crate](https://crates.io/crates/ureq) |
| `log` | `^0.4.35` | MIT OR Apache-2.0 | pdf、web、audio（feature `cloud`） | 不直接用：编译时去掉 TRACE，免得 HTTP 依赖记下鉴权头 | [crate](https://crates.io/crates/log) |
| `base64` | `^0.23.1` | MIT OR Apache-2.0 | audio（feature `cloud`） | 百炼直传音频的 Base64 data URL 编码 | [crate](https://crates.io/crates/base64) |
| `zip` | `^9.4.1`（excel、ppt `^9.8.2`） | MIT | core（feature `opc`）、word、txt、excel、ppt、pdf（feature `fake`） | 读写 .docx、.xlsx 的包，读 EPUB；模拟的 Mathpix 下载 | [crate](https://crates.io/crates/zip) |
| `dom_smoothie` | `^0.18.2` | MIT | web | 抽正文（Readability 的移植）、元数据 | [crate](https://crates.io/crates/dom_smoothie) |
| `dom_query` | `^0.28.0`（`markdown`） | MIT | web | HTML 解析、转 Markdown | [crate](https://crates.io/crates/dom_query) |
| `psl` | `^2.1.267` | MIT OR Apache-2.0 | web | 公共后缀表（编进库里）：同一可注册域名、cookie 的 `Domain` | [crate](https://crates.io/crates/psl) |
| `regex` | `^1.13.2`（word `^1.13.1`） | MIT OR Apache-2.0 | core（feature `regex`，txt 开）、web、word | find 按正则找；网页整理 Markdown 与搜索语种识别；排版计划里按文字认段落 | [crate](https://crates.io/crates/regex) |
| `url` | `^2.5.9` | MIT OR Apache-2.0 | web | 网址解析、相对链接补全 | [crate](https://crates.io/crates/url) |
| `quick-xml` | `^0.42.0` | MIT | word、excel、ppt | 可编辑的 XML 树，没改的标签按原字节写回 | [crate](https://crates.io/crates/quick-xml) |
| `roxmltree` | `^0.21.2` | MIT OR Apache-2.0 | word、ppt、image | 读关系部件、结构摘要、按字节范围编辑 XMP；独立核对用的另一个解析器 | [crate](https://crates.io/crates/roxmltree) |
| `sha2` | `^0.11.1` | MIT OR Apache-2.0 | word、ppt、audio | 核对部件和录音的指纹 | [crate](https://crates.io/crates/sha2) |
| `pulldown-cmark` | `^0.13.6`（不开默认 feature） | MIT | word、txt | Markdown 解析（带原文偏移）；Markdown → 中性文档 | [crate](https://crates.io/crates/pulldown-cmark) |
| `calamine` | `^0.38.0` | MIT | excel | 读 .xls、.xlsb、.ods；写出后独立核对 | [crate](https://crates.io/crates/calamine) |
| `ctrlc` | `^3.5.3` | MIT OR Apache-2.0 | cli | `engine` 收到 Ctrl-C、SIGTERM 时取消正在跑的工具 | [crate](https://crates.io/crates/ctrlc) |
| `memchr` | `^2.8.3` | Unlicense OR MIT | excel | 流式读一张表时跳过余下的行 | [crate](https://crates.io/crates/memchr) |

## 数据和预编译库

| 名称 | 版本 | 许可证 | 谁用 | 用途 | 链接 |
| --- | --- | --- | --- | --- | --- |
| OpenCC `TSCharacters.txt` | `ver.1.1.9` | Apache-2.0 | core | 离线逐字简繁折叠，许可证随 `core/src/find/data/` 保存 | [原表](https://github.com/BYVoid/OpenCC/blob/ver.1.1.9/data/dictionary/TSCharacters.txt) |
| PDFium | chromium/8085 | BSD-3-Clause | pdf（feature `pdfium`） | Mac 上静态链接的只读后端，关闭 V8 和 XFA；不进 Git，放 `local/pdf/pdfium/` | [预编译包](https://github.com/libviprs/libviprs-dep/releases/tag/pdfium-8085) · [许可证](https://pdfium.googlesource.com/pdfium/+/refs/heads/chromium/8085/LICENSE) |
| sherpa-onnx | v2.0.4 | Apache-2.0 | audio | 本机转写 C API，动态库不进 Git | [项目](https://github.com/k2-fsa/sherpa-onnx) |
| ONNX Runtime | sherpa-onnx v2.0.4 随附 | MIT | audio | 本机模型 CPU 推理 | [项目](https://github.com/microsoft/onnxruntime) |
| SenseVoice-Small | 2024-07-17 int8 | FunASR 模型许可 | audio | 中英文离线转写权重，不分发；署名 FunASR / Alibaba SGLab | [项目](https://github.com/FunAudioLLM/SenseVoice) |
