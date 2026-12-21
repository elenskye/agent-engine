# engine-image 设计稿

1.7.0 第 1 期写的设计，第 3 期起照它实现：读图、整理图、看局部、画 SVG、本机识别图里的字和找字，另给 PDF 和三家 Office 引擎当底层库用。范围和分期在 `docs/plans/1.7.0.md`；为什么这样选见 `decisions.md`；调用方怎么接到第 3 期写 `toolkit.md`。和计划不一样的地方以本文为准。

## 1. 分层和 feature

| 模块 | 管什么 | feature |
| --- | --- | --- |
| `sniff` | 按文件头认格式（JPEG、PNG、GIF、WebP、TIFF、BMP、HEIC/HEIF、AVIF、SVG），读宽高、方向标记、帧数；不解码 | 默认 |
| `bitmap` | 解码好的 RGBA8 位图和它的色彩空间；只在内存里，交出去之前一定编码 | `codecs` |
| `decode`、`encode` | 纯 Rust 的 `image`（PNG、JPEG、GIF 首帧、WebP、TIFF、BMP）；Mac 上 HEIC、AVIF、带 ICC 的转色经 ImageIO / CoreGraphics（`src/sys/imageio.rs`）。只出 PNG、JPEG | `codecs` |
| `transform` | 按方向转正（八种，含镜像）、Lanczos3 缩放、裁剪、给人看的方位；都是单线程 | `codecs` |
| `meta` | EXIF、XMP、ICC、AIGC 标识、C2PA 的读、搬、改（§6） | `codecs` |
| `svg` | SVG 安全检查和栅格化（`resvg`，§7） | `svg` |
| `vision` | Mac 上的 Vision 识别（`src/sys/vision.rs`，从 PDF 搬来）和排阅读顺序（`order.rs`） | `vision` |
| `office` | 给三家 Office 引擎的插图前处理（§9） | `codecs` + `svg` |
| `tools` | 六件工具 | `tools`（带上面全部） |

- **谁开什么**：engine-pdf 只开 `vision`；Word、Excel、PPT 开 `codecs`、`svg`；`engine` 命令开 `tools`。Cargo 会把一个 App 里各包开的 feature 合起来，所以 App 里图片处理的依赖照样会编进去。
- **量出来的**（2026-12-21，`local/tmp/p1-measure/`，M3 Pro，一个最小的 release 程序，冷编译）：

  | 配置 | 编译 | 程序体积 | 依赖包数 |
  | --- | --- | --- | --- |
  | 什么都不开 | 2 秒 | 0.34 MB | 5 |
  | `vision`（PDF） | 2 秒 | 0.36 MB | 12 |
  | `codecs` + `svg`（Office） | 22 秒 | 4.78 MB | 93 |
  | 全开（加音频的解码、VAD、WebSocket） | 24 秒 | 5.08 MB | 124 |

  Vision、ImageIO、AudioToolbox 都是系统框架，几乎不占体积；重的是 `image` 和 `resvg`（含字体排版），约多 4.4 MB、二十秒编译。`engine` 和两家 App 本来就是十几 MB 起，能接受；不再往下拆。
- **依赖**（第 3 期登记进 `THIRD_PARTY.md`）：`image` ^0.25（关掉默认 feature，只开 `png`、`jpeg`、`gif`、`webp`、`tiff`、`bmp`，不开 `rayon`）、`resvg` ^0.51（`text`、`system-fonts`、`memmap-fonts`，不开 `raster-images` 以外的网络能力）、`img-parts` ^0.4（JPEG、PNG、WebP 的段和块）、`kamadak-exif` ^0.6（读 EXIF）；Mac 上 `objc2-image-io`、`objc2-core-graphics`、`objc2-vision`（PDF 已经在用的那一系）。XMP 自己解析（只认 RDF 的那几种写法，§6.2），不引 XML 库以外的东西。
- **非 Mac**：纯 Rust 的照常；HEIC、AVIF、转色、识别报 `unsupported`。

## 2. 位置

- **像素框** `{x, y, w, h}`：在**转正以后**的图上，左上角为原点，整数像素。`image_info` 同时给文件里存的原始宽高和转正后的宽高。
- **给人看的方位**：把图分成三行三列，框的中心落在哪一格就写哪一格，如「上部偏左」「正中」「下部偏右」。
- 多帧（GIF、多页 TIFF、HEIC 图集）只处理第一帧（主图），`image_info` 报一共几帧；要别的帧这一版不做。

## 3. 上限

| 什么 | 上限 | 超了 |
| --- | --- | --- |
| 交进来的文件 | 200 MB | `too_large` |
| 解码后的像素（解码前按文件头算） | 5000 万像素（够 1080×46000 的长截图）；单边 65535。Mac 上超 5000 万的：`image_prep` 不裁剪时经 ImageIO 缩略图接口边解边缩（直接解到要的长边），原图最多 2 亿像素；裁剪（`image_crop`、`image_prep` 的 `crop`）时只把框里那块画出来（`CGImageCreateWithImageInRect`，不先转正整张），原图最多 1 亿像素、这一块最多 5000 万 | `too_large`，说清宽高 |
| 元数据 | EXIF、XMP、ICC 各 16 MB；压缩的块（PNG `zTXt`/`iCCP`）解开后也算 | 超了不读那一块，在结果里说明 |
| 交回的图 | 4000 万像素；`max_bytes` 给了就照它（元数据算在内） | 自动缩；缩不下来 `too_large` |
| 交给模型看的附件（`image_crop`） | 长边 1568、5 MiB 以内 | 自动缩并在结果里说明缩了多少 |
| SVG | 文件 10 MB、嵌套 64 层、元素 20 万个、内嵌数据合计 20 MB、出图 4000 万像素 | `too_large` / `unsafe_svg` |

解码前先看像素数；解码、缩放、编码之间查取消。实测（第 3 期，M3 Pro）：5000 万像素的 PNG 解码、缩一半、编 JPEG 峰值 846 MB；5100 万像素的 HEIC 边解边缩到长边 2400 峰值 306 MB、3 秒；1 亿像素（10000×10000）裁 1000×800 一块：JPEG 峰值 27 MB、0.06 秒（系统只解用到的部分），PNG 峰值 407 MB、0.33 秒（`examples/peak.rs`）。

## 4. 六件工具

都按需（不进常驻），费用都是「本机」。清单在 `tools/`（`image_ocr`、`image_find` 的草案在 `docs/drafts/`，第 5 期搬回）。

| 工具 | 看 / 改 | 参数（要紧的） | 交回 |
| --- | --- | --- | --- |
| `image_info` | 看 | `file` | 格式、原始和转正后的宽高、方向、色彩空间和位深、有无透明、帧数、DPI；元数据概况：EXIF 摘要（拍摄时间、设备、完整的经纬度）、ICC 名称、XMP 有无、AIGC 标识的原文和解析、C2PA 有无及在哪一段 |
| `image_prep` | 改（独立副本） | `file`、`format`（`auto` / `png` / `jpeg`）、`fit`（`model` / `office` / `none`）、`max_edge`、`max_pixels`、`max_bytes`、`crop`、`quality`、`metadata`（`keep` / `strip_location` / `strip_all`） | 一张 PNG 或 JPEG 附件；`data` 写做了哪几步、最终宽高和字节、元数据搬了什么、没搬什么、为什么；什么都不用动时交回原文件的字节并写 `unchanged: true` |
| `image_crop` | 看 | `file`、`box`（像素）或 `region`（比例 0–1）、`zoom`（放大倍数上限） | 局部的 PNG 附件（原分辨率，超过 §3 的附件上限才缩）；文字写裁的是哪块、实际交回的尺寸 |
| `image_render_svg` | 改（独立副本） | `file`、`width` / `height` / `dpi`（三选一）、`background` | 一张 PNG 附件；用了哪些字体族、没找到的、拦掉的外链和特性 |
| `image_ocr` | 看 | `file`、`languages`、`box`（只认这一块）、`after`（续取） | 按阅读顺序的行：文字、像素框、置信度；太长分段，`next` 给续取参数 |
| `image_find` | 看 | 统一 find（`query`、`max_hits`、`context`）、`box` | 每处：像素框、方位、所在行号、命中文字和前后文、整句 / 按词、来源 `ocr` |

- **`fit` 的预设**：`model` = 长边 1568 且总像素不超过 115 万（给模型看）；`office` = 长边 2400（插进文档打印也清楚）；`none` = 不缩，只转格式、转正、转色。`max_edge` 这些显式写了的再在预设上收紧。
- **`format: auto`**：有实际透明像素的、看起来像截图的（缩放前抽样：颜色不超过 256 种，或和右邻相同的占六成以上且颜色不超过 16384 种；原图是 JPEG 的不判）出 PNG；别的是照片，出 JPEG（质量 85），存成 PNG 的照片（AI 出图常这样）也出 JPEG（站主 2026-12-21 定）。`fit: model` 时原图是 PNG、本来什么都不用动的也先解码看一眼，像照片就转 JPEG；`office`、`none` 照旧原样交回。
- **长图**：高宽比 3 以上、整张缩到一半以下时，结果里提醒看字用 `image_crop` 分段看。
- **`image_crop` 和 `image_prep` 的裁剪**：`image_crop` 是「看」，交给模型的附件，不是给用户的文件；要把裁好的存成文件用 `image_prep` 的 `crop`。两件的框写法一样。
- **识别的缓存**：`engine` 每次调用是一个新进程，识别结果不跨调用缓存（同一张图先 `image_ocr` 再 `image_find` 会识别两次，一张一两秒）。Rust 库里同一个 `Toolkit` 内按内容指纹记住（照 PDF 的 `sys/cache.rs`）。

## 5. 管线（`image_prep`）

```text
文件 ─认格式→ 看上限 ─解码→ 位图 + 原始元数据
     ─转正（方向标记 1–8；HEIC 的 irot/imir 在文件头里折算）
     ─裁剪 ─缩放（有透明的先预乘再缩）
     ─编码（PNG / JPEG；超 max_bytes 时 JPEG 降质量到 60，再不行缩一档）
     ─写元数据（§6.3）─核对（重新认格式、读宽高和方向）→ 交回
```

- **转 sRGB 在解码时做**：Mac 上 HEIC、AVIF、CMYK、带非 sRGB ICC 的经 ImageIO 解、CoreGraphics 画进 sRGB 的 RGBA8，一步完成（比先裁再转多算被裁掉的部分，结果一样）；非 Mac 上非 sRGB 的照原样并在 `steps` 写明。
- 转正以后方向标记写成 1（正常），宽高照转正后的写；镜像的四种也转成正的。
- **元数据这一期不搬**：重新编码的图不带 EXIF、XMP、ICC，`data.metadata` 写 `carried`、`dropped`、`note`；`metadata` 不是 `keep` 而原图带 EXIF / XMP 时不原样交回（免得把要去掉的位置原样交出去）。第 4 期照 §6 补上。
- 什么都不用动（格式、尺寸、方向、色彩都已合要求、`metadata: keep`）就原样交回，不重新编码。
- 透明图出 JPEG 时铺白底，并在 `data` 里说明。
- 16 位、CMYK 的 TIFF / JPEG：转成 8 位 sRGB；CMYK 只在 Mac 上转（经 CoreGraphics），非 Mac 报 `unsupported`。

## 6. 元数据（第 4 期做，这里先定规则）

### 6.1 读

| 什么 | 在哪读 | 交回 |
| --- | --- | --- |
| EXIF | JPEG APP1、PNG `eXIf`、WebP `EXIF`、TIFF 本身、HEIC 的 `Exif` 项（经 ImageIO） | 方向、拍摄时间、设备、镜头、完整经纬度和海拔、序列号有没有 |
| XMP | JPEG APP1（含扩展 XMP）、PNG `iTXt XML:com.adobe.xmp`、WebP `XMP `、TIFF 700、HEIC `mime` 项 | 有没有；里面认得的属性（下面两行） |
| ICC | JPEG APP2、PNG `iCCP`、WebP `ICCP`、TIFF 34675、HEIC `colr`（自己解析 box，非 Mac 也能读） | 描述名（如「Display P3」） |
| AIGC 隐式标识 | XMP 的 `TC260:AIGC`（命名空间 `http://www.tc260.org.cn/ns/AIGC/1.0/`）；替代写法：EXIF `UserComment`、PNG `tEXt`/`iTXt` 的 `AIGC` 键 | 原文和解析出的字段（`Label`、`ContentProducer`、`ProduceID`、`ContentPropagator`、`PropagateID`、两个保留码）；几处都有且不一致时都列出并标「不一致」 |
| C2PA | JPEG APP11 的 JUMBF（标签 `c2pa`）、PNG `caBX`、WebP `C2PA` 块、HEIC / AVIF 的 `uuid` box、TIFF / 别的看到 JUMBF 就报 | 有没有、在哪、清单存储的字节数、能不能搬（§6.3）；**不验签**，结果写「未验证」 |

- 实测：豆包 App 直接下载的 JPEG 把 `TC260:AIGC` 写在 XMP 里，值是一段 JSON 字符串（`{"Label":"1","ContentProducer":"doubao",…}`）；同一个 `rdf:Description` 上还有 `exif:UserComment`（豆包自己的任务信息，不是国标字段）。元宝、LiblibAI、可灵、通义的 PNG 也带 TC260 字段（具体写法第 4 期逐个核）。

### 6.2 XMP 只认 RDF 的这几种写法

属性写法（`rdf:Description` 上的 `ns:Prop="…"`）、元素写法（`<ns:Prop>…</ns:Prop>`）、`rdf:Alt`/`rdf:Seq`/`rdf:Bag` 取第一项。按命名空间 URI 认，不按前缀认。改 XMP 只动要改的那一个属性，别的字节原样留着；认不得的结构（`rdf:parseType`、嵌套资源里的同名属性）就不改，报 `metadata_unsupported`。

### 6.3 搬（`image_prep` 交出新图时）

| 东西 | `keep`（默认） | `strip_location` | `strip_all` |
| --- | --- | --- | --- |
| EXIF | 带；方向改成 1、宽高改成新的；缩略图（IFD1）去掉 | 去掉 GPS 整个 IFD、`MakerNote`（厂商私有，可能带位置和序列号）、机身和镜头序列号、`CameraOwnerName` | 去掉 |
| XMP | 带；`tiff:Orientation`、`exif:PixelXDimension` 这类跟着改 | 去掉 `exif:GPS*`、`photoshop:City`/`State`/`Country`、`Iptc4xmpCore:Location` 和 `Iptc4xmpExt:LocationShown`/`LocationCreated`、`exifEX:BodySerialNumber`/`LensSerialNumber`、`aux:SerialNumber`、XMP 里的缩略图；认不得结构、删不干净时报 `metadata_unsupported`，不交半干净的图 | 去掉 |
| ICC | 转了 sRGB 就换成 sRGB（或不写，PNG 写 `sRGB` 块）；没转就原样带 | 同左 | 不写（像素已是 sRGB） |
| AIGC 标识 | **一直带**：每一处原样搬到目标格式对应的位置（XMP 的照 XMP 写，替代写法照替代写法写），不合并、不改值；几处不一致时都留着并报「不一致」 | 一直带 | 一直带（国标要求不能去掉），并在 `data` 里说明 |
| C2PA | 能搬就搬（下面），结果写「凭证原样嵌进新图；图改过，验证器会显示凭证和内容不符；未验证」 | 搬，但说明「凭证里可能还有位置和缩略图」 | 去掉，结果写「删掉了内容凭证」（站主 2026-12-21 定） |

- **C2PA 能搬的**：JPEG → JPEG（把同一份清单的 APP11 分段按顺序拼回，再按目标的段长重新分段写）；JPEG → PNG（写成 `caBX`，放在 `IDAT` 前）。来源是 PNG `caBX`、HEIC / AVIF `uuid`、WebP 的这一版**不搬**，明确写「搬不了：……」，图照常交回。结果分三种写：「原文件逐字节交回」（`unchanged: true`，凭证和原图一模一样）、「只改了元数据」、「像素改了」；三种都写「未验签」。
- 体积上限把元数据算在内：元数据太大（C2PA 带缩略图能到几百 KB）时先照常缩图，仍超就报 `too_large` 并说是元数据占的。
- 裁剪时原图带 AIGC 标识或 C2PA 的，提醒「显式角标可能被裁掉」。

## 7. SVG

- **两道关**：
  - **解析关**（栅格化和交给 Office 都过）：DTD 里有外部实体或参数实体、超 §3 的上限、XML 解析不了 → 拒绝（`unsafe_svg` / `too_large`）。`PUBLIC` / `SYSTEM` 写的外部 DTD（Illustrator 等常带）不取，照常过，在 `blocked` 里记一笔「文件头：外部 DTD（没取）」；`<?xml-stylesheet?>` 也只记不取。过了这关，`usvg` 解析出的树里外部资源一律不取、脚本和动画一律不执行，所以画出来的 PNG 总是安全的。
  - **矢量关**（只有交给 Office 留矢量时才要）：白名单。元素只许静态图形和文字（`svg`、`g`、`defs`、`symbol`、`use`（只许指向本文件的 `#id`）、`path`、`rect`、`circle`、`ellipse`、`line`、`polyline`、`polygon`、`text`、`tspan`、`textPath`、`linearGradient`、`radialGradient`、`stop`、`clipPath`、`mask`、`pattern`、`filter` 和 `fe*` 原语、`image`（只许 `data:` 的 PNG / JPEG / GIF，解码后的像素计入上限，不许内嵌 SVG）、`title`、`desc`、`metadata`、`style`）；属性不许 `on*`；所有引用（`href`、`xlink:href`、任何命名空间下的 `href`、CSS 里的 `url()`、`@import`）只许本文件的 `#id` 或上面那种 `data:`。有一处不合就不留矢量。
- **`image_render_svg`**：过了解析关就画，矢量关没过的地方（脚本、外链、`foreignObject` 这些）在结果里列出「画的时候忽略了」，每类最多 200 处、另给总数（`blocked_total`、`unsupported_total`）。`metadata` 里面的不看（Illustrator 的 RDF）；别的命名空间的元素（编辑器自己的记录）画的时候本来不理，不进 `blocked`，只在矢量关算不合。内嵌图的像素合计（每用一次都算）最多 8000 万。
- **栅格化**：`usvg` 解析（`max_depth` 64）、`resvg` 画，外部图片的解析器换成「一律不取」；字体用系统字体（`fontdb` 加载系统字体目录），中文缺字时按 PingFang SC → Hiragino Sans GB → Songti SC 补；没写 `font-family` 的用无衬线体的真实字体名（usvg 的默认值按名字找，写 `sans-serif` 会找不到）；`font-family` 都找不到的报出族名（最多 50 个）。不支持的特性（滤镜里的个别原语、`<animate>`）照 `usvg` 的报告如实写。
- 输出尺寸：`width` / `height` / `dpi` 只能给一个，默认按 SVG 自己的 `viewBox` 以 96 DPI；超 4000 万像素报 `too_large`。

## 8. 识别（第 5 期做）

- **搬家**：PDF 现在的 `sys/ocr.rs`（Vision 调用：位图 → 行、框、字符范围）和 `ocr/order.rs`（排阅读顺序）里和 PDF 无关的部分搬进 `vision`；PDF 的画页、坐标换算、缓存、搜索和写文字层用的两种字符框留在原处，PDF 对外接口不变。用固定的识别结果测阅读顺序、字符映射、坐标，搬前搬后逐字一样。
- **超长图分块**：高宽比超过 3（或高超过 8000 像素）时切成高约 2 倍宽的块，上下重叠 10%；重叠区里同一行（框重合过半且字相同）只留一份。分块的框换算回整图坐标。
- **语言**：`languages` 默认 `["zh-Hans", "en-US"]`；Vision 的识别等级用「准确」。
- **结果**：一行 = 文字、框、置信度（0–1）；`text` 里按行列出，前面带 `[行号]`，置信度低于 0.5 的行标「?」。

## 9. 给 Office 引擎的接口（第 6 期做）

```rust
let prepared = engine_image::office::prepare(&bytes, file_name, &OfficeLimits::default(), &cancel)?;
// prepared.raster: PNG 或 JPEG 字节（已转正，方向归一）
// prepared.svg: Option<SafeSvg>（原图是 SVG 且过了安全检查时）
// prepared.width_px, prepared.height_px, prepared.dpi
// prepared.notes: 转了什么、拦了什么（给模型的话）
```

- HEIC、AVIF、TIFF、WebP、BMP 一律转成 PNG / JPEG；PNG、JPEG、GIF 原样（只转正：方向不是 1 的要转，转了就不再在文档里旋转）；交回实际的格式，三家各自查自己收不收、多大。
- SVG：过了解析关和矢量关的留矢量（交回的是解析后重新写出的 SVG，不是原文件的字节），加一张 `resvg` 画的 PNG 后备；只过了解析关的只插 PNG 并说明；解析关没过的拒绝插入。
- 部件、关系、内容类型、共用部件的回收、各自的独立核对由各家自己改（计划 §3.4）。
- 三家现有的「按文件头认图片格式」并成 `sniff::image_format(&bytes)`，各家删掉自己的那份。

## 10. 出错种类

通用种类之外（清单里各自列出用到的）：

| 种类 | 什么时候 | 能重试 |
| --- | --- | --- |
| `not_image` | 文件头认不出是图片 | 否 |
| `decode_failed` | 认得格式但解不开（文件坏了） | 否 |
| `unsafe_svg` | SVG 过不了解析关（DTD 外部实体、解析不了）；交给 Office 时过不了矢量关不报错，只插 PNG | 否 |
| `metadata_unsupported` | 元数据的结构认不得、改不了（只在显式要求改元数据时） | 否 |
| `no_text` | 识别没认出字（`image_find` 交空结果，不报错；只 `image_ocr` 在 `data` 里标） | — |

`unsupported`（非 Mac 的 HEIC、识别）、`too_large`、`file`、`cancelled` 用通用的。

## 11. 测试和样本

- **生成样本**（进 Git，`samples/`，由 `--features samples` 的例子生成）：代码画的 PNG / JPEG / TIFF / WebP / BMP / GIF / SVG（带中文字、带外链、带脚本、超深嵌套），八种方向标记的 JPEG，Mac 上 ImageIO 编出的竖拍 HEIC，照国标写的带 AIGC 标识的 JPEG / PNG，带 ICC（Display P3）的 JPEG。
- **真实样本**（不进 Git）：`local/image/samples/`，来源见 `local/image/SOURCES.md`（豆包四张、iPhone HEIC、黑板和白板、长截图、C2PA、各平台 AI 图）。
- 写元数据后用另一种办法读回逐项对（Mac 上用 ImageIO 的 `CGImageSourceCopyPropertiesAtIndex`，别处用 `kamadak-exif` 和自己的 XMP 解析交叉核）。
