# engine-image 设计稿

读图、整理图、看局部、画 SVG、本机识别图里的字和找字，另给 PDF 和三家 Office 引擎当底层库用。为什么这样选见 `decisions.md`；调用方怎么接见 `toolkit.md`。

## 1. 分层和 feature

| 模块 | 管什么 | feature |
| --- | --- | --- |
| `sniff` | 按文件头认格式（JPEG、PNG、GIF、WebP、TIFF、BMP、HEIC/HEIF、AVIF、SVG；EMF、WMF、WDP、PDF 只点名），读宽高、方向标记、DPI、帧数；不解码 | 默认 |
| `bitmap` | 解码好的 RGBA8 位图和它的色彩空间；只在内存里，交出去之前一定编码 | `codecs` |
| `decode`、`encode` | 纯 Rust 的 `image`（PNG、JPEG、GIF 首帧、WebP、TIFF、BMP）；Mac 上 HEIC、AVIF、带 ICC 的转色经 ImageIO / CoreGraphics（`src/sys/imageio.rs`）。只出 PNG、JPEG | `codecs` |
| `transform` | 按方向转正（八种，含镜像）、Lanczos3 缩放、裁剪、给人看的方位；都是单线程 | `codecs` |
| `meta` | EXIF、XMP、ICC、AIGC 标识、C2PA 的读、搬、改（§6） | `codecs` |
| `svg` | SVG 安全检查和栅格化（`resvg`，§7） | `svg` |
| `vision` | Mac 上的 Vision 识别（`src/sys/vision.rs`，从 PDF 搬来）、方向和镜像（`pose.rs`）、切块补漏（`tiles.rs`）、排阅读顺序（`order.rs`） | `vision` |
| `vision::documents` | 竖排中文（§8）：找漏下的列、排先后是纯 Rust，识别经 `src/sys/documents.swift` | `documents`（带上 `vision`） |
| `office`、`verify` | 给三家 Office 引擎的插图前处理，和它们独立核对用的比对（§9） | `codecs` + `svg` |
| `pipeline` | `image_prep` 和 `office` 共用的收尾：编码、写元数据、压到体积以内（内部） | `codecs` + `svg` |
| `tools` | 六件工具 | `tools`（带上面全部） |

- **谁开什么**：engine-pdf 只开 `vision`；Word、Excel、PPT 开 `codecs`、`svg`；`engine` 命令开 `tools`。Cargo 会把一个 App 里各包开的 feature 合起来，所以 App 里图片处理的依赖照样会编进去。
- **Swift 垫片**：文档识别只有 Swift 的 async 接口。`build.rs` 只在目标是 macOS 又开了 `documents` 时用 `xcrun swiftc` 编成静态库，用系统自带的 Swift 运行时；没有 swiftc 或 SDK 早于 macOS 26 时打一条警告、照样编过，运行时当认不了竖排。新接口都是弱链接，macOS 12 起的旧系统照常启动。只有 `engine` 命令（`tools`）开它，PDF、Office、两家 App 编译时不需要 swiftc。
- **量出来的**（2026-12-21，`local/tmp/p1-measure/`，M3 Pro，一个最小的 release 程序，冷编译）：

  | 配置 | 编译 | 程序体积 | 依赖包数 |
  | --- | --- | --- | --- |
  | 什么都不开 | 2 秒 | 0.34 MB | 5 |
  | `vision`（PDF） | 2 秒 | 0.36 MB | 12 |
  | `codecs` + `svg`（Office） | 22 秒 | 4.78 MB | 93 |
  | 全开（加音频的解码、VAD、WebSocket） | 24 秒 | 5.08 MB | 124 |

  Vision、ImageIO、AudioToolbox 都是系统框架，几乎不占体积；重的是 `image` 和 `resvg`（含字体排版），约多 4.4 MB、二十秒编译。`engine` 和两家 App 本来就是十几 MB 起，能接受；不再往下拆。
- **依赖**（登记在 `THIRD_PARTY.md`）：`image` ^0.25（关掉默认 feature，只开 `png`、`jpeg`、`gif`、`webp`、`tiff`、`bmp`，不开 `rayon`）、`resvg` ^0.51（`text`、`system-fonts`、`memmap-fonts`，不开 `raster-images` 以外的网络能力）、`flate2`（限量解压、PNG 元数据块 CRC）、`kamadak-exif` ^0.6（读 EXIF）；Mac 上 `objc2-image-io`、`objc2-core-graphics`、`objc2-vision`（PDF 已经在用的那一系）。XMP 用仓库已有的 roxmltree 按命名空间和字节范围解析（只编辑 §6.2 的 RDF 写法）。
- **非 Mac**：纯 Rust 的照常；HEIC、AVIF、转色、识别报 `unsupported`。

## 2. 位置

- **像素框** `{x, y, w, h}`：在**转正以后**的图上，左上角为原点，整数像素。`image_info` 同时给文件里存的原始宽高和转正后的宽高。
- **给人看的方位**：把图分成三行三列，框的中心落在哪一格就写哪一格，如「上部偏左」「正中」「下部偏右」。
- 多帧（GIF、APNG、多页 TIFF、HEIC 图集）只处理第一帧（主图），`image_info` 报一共几帧；要别的帧这一版不做。APNG 的 IDAT 只是封面（第一个 `fcTL` 在它后面）时，封面不算帧，取的是第一个动画帧，结果里写明。
- **HEIC、AVIF 的宽高和方向照系统显示的**：宽高以裁切框 `clap` 为准（分数四舍五入；写得不合法就当没有，系统也解不开），解码前的上限仍按裁切前的算。方向有 `irot` / `imir` 就按关联里的先后折算、不看 EXIF（iPhone 两处都写，不然会转两次）；一个都没有、`ftyp` 品牌里也没有 `miaf` 时才用 EXIF 的方向（老 iPhone 只写在那里）。

## 3. 上限

| 什么 | 上限 | 超了 |
| --- | --- | --- |
| 交进来的文件 | 200 MB | `too_large` |
| 解码后的像素（解码前按文件头算） | 5000 万像素（够 1080×46000 的长截图）；单边 65535。Mac 上超 5000 万的：`image_prep` 不裁剪时经 ImageIO 缩略图接口边解边缩（直接解到要的长边），原图最多 2 亿像素；裁剪（`image_crop`、`image_prep` 的 `crop`）时只把框里那块画出来（`CGImageCreateWithImageInRect`，不先转正整张），原图最多 1 亿像素、这一块最多 5000 万 | `too_large`，说清宽高 |
| 元数据 | 每块 16 MB；一份文件里解压、拼接出来的（PNG `zTXt` / `iTXt` / `iCCP`、HEIF 分段的项）合计 16 MB，边解边查取消 | 超了不读那一块，在结果里说明；是 XMP 就报 `metadata_unsupported`（标识可能在没读到的那截里） |
| 交回的图 | 4000 万像素；`max_bytes` 给了就照它（元数据算在内） | 自动缩；缩不下来 `too_large` |
| 交给模型看的附件（`image_crop`） | 长边 1568、5 MiB 以内 | 自动缩并在结果里说明缩了多少 |
| 插进 Office 的（`office::prepare` 的默认，调用方能改） | 每一份 20 MB、5000 万像素；要重新编码的缩到长边 2400 | 静态图自动缩；动图 `too_large` |
| SVG | 文件 10 MB、嵌套 64 层、元素 20 万个、内嵌数据合计 20 MB、出图 4000 万像素 | `too_large` / `unsafe_svg` |

**图像数据写没写全**（`sniff::structure`，不解码）：PNG 要有 IDAT 和 IEND（索引色还要 PLTE），JPEG 要有扫描数据和 EOI，GIF 要有图像块和结尾，WebP 要有图像块、不短于自报的长度；CRC 不查，结尾之后的附加数据不管。没有图像数据的报 `decode_failed`，`image_info` 照读并注明；有数据但没写到结尾的不走「原样交回」「只换元数据」，解得开就重新编码并说明。

解码前先看像素数；解码、缩放、编码之间查取消。实测（M3 Pro）：5000 万像素的 PNG 解码、缩一半、编 JPEG 峰值 846 MB；5100 万像素的 HEIC 边解边缩到长边 2400 峰值 306 MB、3 秒；1 亿像素（10000×10000）裁 1000×800 一块：JPEG 峰值 27 MB、0.06 秒（系统只解用到的部分），PNG 峰值 407 MB、0.33 秒（`examples/peak.rs`）。

## 4. 六件工具

都按需（不进常驻），费用都是「本机」。清单在 `tools/`。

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
- **识别的缓存**：`engine` 每次调用是一个新进程，识别结果不跨调用缓存（同一张图先 `image_ocr` 再 `image_find` 会识别两次，一张一两秒）。续取也重新识别，行号不会变（同一个程序识别同一张图，结果一样）。

## 5. 管线（`image_prep`）

```text
文件 ─认格式→ 看上限 ─解码→ 位图 + 原始元数据
     ─转正（方向标记 1–8；HEIC 的 irot/imir 在文件头里折算）
     ─裁剪 ─缩放（有透明的先预乘再缩）
     ─编码（PNG / JPEG；超 max_bytes 时 JPEG 降质量到 60，再不行缩一档）
     ─写元数据（§6.3）─核对（重新认格式、读宽高和方向）→ 交回
```

- **转 sRGB 在解码时做**：Mac 上 HEIC、AVIF、CMYK、带非 sRGB ICC 的经 ImageIO 解、CoreGraphics 画进 sRGB 的 RGBA8，一步完成（比先裁再转多算被裁掉的部分，结果一样）；非 Mac 上非 sRGB 的照原样并在 `steps` 写明。
- **PNG 的 `cICP` 比 ICC、`sRGB`、`gAMA` 优先**：系统认得的（P3、BT.2020、PQ、HLG、线性这些）经系统转 sRGB，HDR 的高光会丢，步骤里写；系统认不得的它会悄悄当 sRGB，窄范围的它当全范围，所以先拿一张只写了这种 `cICP` 的小图问它，不行就像素照原样、写明没转，出 PNG 照带 `cICP`，出 JPEG 说颜色可能变。
- 转正以后方向标记写成 1（正常），宽高照转正后的写；镜像的四种也转成正的。
- **搬元数据**：照 §6.3 做计划，先扣掉元数据的字节预算，再编码；像素不用动时只换元数据段 / 块。
- 什么都不用动（格式、尺寸、方向、色彩都已合要求、`metadata: keep`）就原样交回，不重新编码。
- 透明图出 JPEG 时铺白底，并在 `data` 里说明。
- 16 位、CMYK 的 TIFF / JPEG：转成 8 位 sRGB；CMYK 只在 Mac 上转（经 CoreGraphics），非 Mac 报 `unsupported`。

## 6. 元数据

### 6.1 读

| 什么 | 在哪读 | 交回 |
| --- | --- | --- |
| EXIF | JPEG APP1、PNG `eXIf`、WebP `EXIF`、TIFF 本身、HEIC 的 `Exif` 项（经 ImageIO） | 方向、拍摄时间、设备、镜头、完整经纬度和海拔、序列号有没有 |
| XMP | JPEG APP1（含扩展 XMP）、PNG `iTXt XML:com.adobe.xmp`、WebP `XMP `、GIF 应用扩展 `XMP DataXMP`（整包直接放的、照子块分段的都认）、TIFF 700、HEIC `mime` 项 | 有没有；里面认得的属性（下面两行） |
| ICC | JPEG APP2、PNG `iCCP`（有 `cICP` 时名字照 `cICP`）、WebP `ICCP`、TIFF 34675、HEIC `colr`（自己解析 box，非 Mac 也能读） | 描述名（如「Display P3」） |
| AIGC 隐式标识 | XMP 的 `TC260:AIGC`（命名空间 `http://www.tc260.org.cn/ns/AIGC/1.0/`）；替代写法：EXIF `UserComment`、PNG `tEXt`/`iTXt` 的 `AIGC` 键 | 原文和解析出的字段（`Label`、`ContentProducer`、`ProduceID`、`ContentPropagator`、`PropagateID`、两个保留码）；几处都有且不一致时都列出并标「不一致」 |
| C2PA | JPEG APP11 的 JUMBF（标签 `c2pa`）、PNG `caBX`、WebP `C2PA` 块、HEIC / AVIF 的 `uuid` box、TIFF / 别的看到 JUMBF 就报 | 有没有、在哪、清单存储的字节数、能不能搬（§6.3）；**不验签**，结果写「未验证」 |
| 别的 | PNG 文字块（`tEXt` / `iTXt` / `zTXt`，键不是 `AIGC`、`XML:com.adobe.xmp` 的，如 SD 的 `parameters`、ImageMagick 的 `exif:*`）、JPEG 注释（`COM`）、Photoshop / IPTC 块（JPEG APP13） | 有哪些（文字块的键名、几段注释、有没有 APP13）；不读内容 |

- 实测：豆包下载的图其实是 PNG（存成 `.jpg`），`TC260:AIGC` 写在 PNG 的 XMP（`iTXt XML:com.adobe.xmp`）里，值是一段 JSON 字符串；同一个 `rdf:Description` 上还有 `exif:UserComment`（豆包自己的任务信息，不是国标字段，不当标识）。可灵、通义写 PNG `tEXt` 的 `AIGC` 键，LiblibAI 写 `iTXt` 的 `AIGC` 键；元宝写 PNG `eXIf` 里 EXIF 的 `UserComment`（开头 8 字节字符集标记 `ASCII\0\0\0`），值多包了一层 `{"AIGC": {…}}`。值里的保留码可能是一段嵌套 JSON 字符串（元宝的 `TC260PG` 绑定），原样留着、不展开。
- SVG 的标识（`metadata` 里的、内嵌图自己带的）`image_info` 和 `image_render_svg` 读的是同一份；SVG 解析不了时尺寸照给，`notes` 说没读成标识。
- 认标识：JSON 解析得出对象（或 `{"AIGC": 对象}`）、带 `Label` 才算；字段缺了的写 `null`。几处都有时逐字段比，不一样就标「不一致」。
- EXIF `UserComment` 什么都可能写：哪一层有 `AIGC` 这个键（包在字符串里的 JSON 也看）的是标识，只在某个值里提到的是普通注释；不是 JSON、又提到 AIGC 的说不准，报 `metadata_unsupported`。
- XMP 里 `TC260:AIGC` 只收得下文字：空的、写成 `rdf:resource` 的、几份 `rdf:li` 的报 `metadata_unsupported`。空标识搬过去前后核对都是空，等于没核对。
- 坐标：度、分、秒恰好三位，分母不为 0，分、秒小于 60，不超 90 / 180 度，方向写明 N / S、E / W 才给；差一样就不给坐标、`notes` 写明。海拔不合法只去掉海拔。

### 6.2 XMP 只认 RDF 的这几种写法

属性写法（`rdf:Description` 上的 `ns:Prop="…"`）、元素写法（`<ns:Prop>…</ns:Prop>`）、`rdf:Alt`/`rdf:Seq`/`rdf:Bag` 取第一项。按命名空间 URI 认，不按前缀认。改 XMP 只动要改的那一个属性，别的字节原样留着；要改、要删的属性出现在认不得的结构里（`rdf:parseType`、嵌套资源里的同名属性）就不改，报 `metadata_unsupported`（不用动的属性在哪种结构里都不管）。JPEG 的扩展 XMP（`xmpNote:HasExtendedXMP` 指的那几段，多是 Photoshop 的历史和 Camera Raw 设置）不搬，删掉 `xmpNote:HasExtendedXMP`，`data` 里写「扩展 XMP 没搬」；里面有标识的报 `metadata_unsupported`。

**读不懂的块**（坏的 EXIF、XMP 包、文字块 CRC 不对、坏 APP11、超了上限的 HEIF `iloc` / `iref`、范围互相重叠没法就地改的 EXIF、扩展 XMP、只换元数据时认不得的段和容器尾部的字节）：原始字节或解开的那截里有 `tc260.org.cn` 或 `aigc`（不分大小写，UTF-16 也认）的，和压缩的 XMP 没解全的，报 `metadata_unsupported`（保证不了标识完整）；没有的不搬，`dropped`、`notes` 和给模型的文字都写明（整份 EXIF 没了要说拍摄时间、设备也没了），图照常交回（为什么见 `decisions.md`）。AIGC 的值不是合法 JSON 时当标识原文照搬，字段全为 null。EXIF 里内嵌的 XMP（TIFF 标签 700）当一份 XMP 读：`keep` 随 EXIF 留，去位置、去全部时抽掉，里面的标识写到目标的 XMP。

**整块删的东西里有标识**：PNG 的 `Raw profile type …`（ICC 除外，解压、解十六进制再看）、JPEG 的 APP13（几段接起来看）、EXIF 和 TIFF 里的 IPTC（0x83BB）和 Photoshop（0x8649）块，里面有写法像标识的，只要这次要删（去位置、去全部、换格式、来源是 TIFF）就报 `metadata_unsupported`，不搬运。像标识的写法有三种：带引号的键 `"AIGC":`；`"Label":` 和另一个标识字段（`ContentProducer`、`ProduceID` 等）的键同时在；TC260 命名空间下有值的 `AIGC` 属性或元素。不分大小写，引号转义过的、UTF-16 的也认；不解里面的容器，整块按字节看。正文里提到 AIGC（图片说明、关键词）、只声明了命名空间的不算。压缩的 `Raw profile type xmp`、`APP1` 没解全的也报。

### 6.3 搬（`image_prep` 交出新图时）

| 东西 | `keep`（默认） | `strip_location` | `strip_all` |
| --- | --- | --- | --- |
| EXIF | 带；方向改成 1、宽高改成新的；缩略图（IFD1）去掉 | 去掉 GPS 整个 IFD、`MakerNote`（厂商私有，可能带位置和序列号）、机身和镜头序列号、`CameraOwnerName`、IFD0 里的 IPTC（0x83BB）和 Photoshop（0x8649）块 | 去掉 |
| XMP | 带；`tiff:Orientation`、`exif:PixelXDimension` 这类跟着改 | 去掉：不管哪个命名空间，`GPS` 开头的、`SerialNumber` / `OwnerName` 结尾的（大疆的坐标和机身号写在自己的命名空间里），和 `LocationShown`、`LocationCreated`、`CountryCode`、`CountryName`、`ProvinceState`、`Sublocation`；`photoshop`、`Iptc4xmpCore`、`Iptc4xmpExt` 的 `City`、`State`、`Country`、`Location`、`WorldRegion`；XMP 里的缩略图。认不得结构、删不干净时报 `metadata_unsupported`，不交半干净的图 | 去掉 |
| ICC | 转了 sRGB 就换成 sRGB（或不写，PNG 写 `sRGB` 块）；没转就原样带 | 同左 | 不写（像素已是 sRGB） |
| AIGC 标识 | **一直带**：每一处原样搬到目标格式对应的位置（XMP 的照 XMP 写，替代写法照替代写法写），不合并、不改值；几处不一致时都留着并报「不一致」 | 一直带 | 一直带（国标要求不能去掉），并在 `data` 里说明 |
| C2PA | 能搬就搬（下面），结果写「凭证原样嵌进新图；图改过，验证器会显示凭证和内容不符；未验证」 | 搬，但说明「凭证里可能还有位置和缩略图」 | 去掉，结果写「删掉了内容凭证」（站主 2026-12-21 定） |
| 别的（站主 2026-12-22 定） | 同格式才搬：PNG → PNG 带文字块，JPEG → JPEG 带注释和 APP13；换格式不搬，列进 `dropped` | APP13 整块去掉（IPTC 可能有城市、地点，Photoshop 资源里有缩略图）；文字块里键名像位置、序列号的去掉（含 `gps`、`location`、`city`、`country`、`province`、`:state`、`latitude`、`longitude`、`serialnumber`、`ownername`，不分大小写，如 ImageMagick 的 `exif:GPSLatitude`；`Raw profile type` 除 ICC 外也去）；别的文字块和注释留着 | 去掉 |

- **EXIF 怎么改**：在原来那份 TIFF 结构上就地改，不重新排（厂商私有的 `MakerNote` 里有按原位置算的偏移，重排会坏）：方向的值写 1；Exif 子 IFD 的 `PixelXDimension` / `PixelYDimension`、IFD0 的 `ImageWidth` / `ImageLength` 有就改成新宽高；去掉的条目从 IFD 里抽掉（后面的条目前移、条目数减一、下一个 IFD 的指针跟着前移），它在外面的值、整个 GPS IFD、IFD1 和缩略图的字节一律清零，原图的位置不会留在新文件里。核对看的是原来放这些值的地方清没清零、条目还在不在，不在全文件里搜同样的值（速度 0、分辨率 72 这种到处都有）。原图是 TIFF 文件（整个文件就是 TIFF）时 IFD0 是图像结构，不能照搬：新写一份，只带 IFD0 里描述性的几项（`Make`、`Model`、`DateTime`、`Artist`、`Copyright`、`Software`、`ImageDescription`、分辨率，方向写 1）和 Exif、GPS 子 IFD（`strip_location` 不带 GPS 和序列号），不带 `MakerNote`。
- **AIGC 标识写在哪**：XMP 里的跟着 XMP 走；EXIF `UserComment` 里的跟着 EXIF 走；PNG 文字块里的：出 PNG 照原样（同一种块、同一个键）写，出 JPEG 时 JPEG 没有文字块，改写进 XMP 的 `TC260:AIGC`（目标格式的通用写法，值是原来那段文字）；XMP 里已有不一样的 `TC260:AIGC` 时写进 EXIF 的 `UserComment`。`strip_all` 时别的都去掉，只留标识：XMP 里的写成只有 `TC260:AIGC` 一项的最小 XMP，EXIF 里的写成只有 `UserComment` 的最小 EXIF，文字块照原样。
- **ICC**：转了 sRGB 的：PNG 写 `sRGB` 块（感知意图），JPEG 不写；`cICP` 写明是 sRGB 的，旁边的 ICC 不带；没转（原来就是 sRGB 或没有 ICC、非 Mac 照原样的）带原来的字节。
- **三种结果**：「原文件逐字节交回」（`unchanged: true`）；「只改了元数据」：像素不用动、来源和目标同是 PNG 或 JPEG，只是 `metadata` 要去掉东西时，压缩的像素数据（JPEG 的扫描数据和解码所需段、PNG 的 `IDAT` 等关键块和影响显示的辅助块）逐字节留着；去位置或去全部元数据时，未知段 / 块和容器尾部附加数据按不可读块规则弃置（见 decisions.md）；「像素改了」：重新编码再写元数据。JPEG 里的顺序：APP0（JFIF）→ APP1 EXIF → APP1 XMP → APP2 ICC → APP11 C2PA → APP13 → COM；PNG 里都放在 `IHDR` 之后、第一个 `IDAT` 之前：`iCCP` / `sRGB` → `eXIf` → XMP 的 `iTXt` → 别的文字块 → `caBX`。
- **`data.metadata`**：`carried`（搬了的几样）、`dropped`（原图有、没搬的）、`changed`（改了什么，如「EXIF 方向写 1」「去掉 GPS」）、`aigc`（`{"marks":[{"place":"xmp","raw":"…","truncated":false,"fields":{…}}],"consistent":true}`；每处原文显示最多 4 KB，字段缺了写 null）、`c2pa`（没有为 null，否则 `{"at":"APP11","bytes":123,"carried":true,"result":"像素改了","verified":false,"note":"…"}`）、`notes`。
- **C2PA 能搬的**：JPEG → JPEG（把同一份清单的 APP11 分段按顺序拼回，再按目标的段长重新分段写）；JPEG → PNG（写成 `caBX`，放在 `IDAT` 前）。来源是 PNG `caBX`、HEIC / AVIF `uuid`、WebP 的这一版**不搬**，明确写「搬不了：……」，图照常交回。结果分三种写：「原文件逐字节交回」（`unchanged: true`，凭证和原图一模一样）、「只改了元数据」、「像素改了」；三种都写「未验签」。
- 体积上限把元数据算在内：元数据太大（C2PA 带缩略图能到几百 KB）时先照常缩图，仍超就报 `too_large` 并说是元数据占的。
- 裁剪时原图带 AIGC 标识或 C2PA 的，提醒「显式角标可能被裁掉」。

## 7. SVG

- **两道关**：
  - **解析关**（栅格化和交给 Office 都过）：DTD 里有外部实体或参数实体、超 §3 的上限、XML 解析不了 → 拒绝（`unsafe_svg` / `too_large`）。`PUBLIC` / `SYSTEM` 写的外部 DTD（Illustrator 等常带）不取，照常过，在 `blocked` 里记一笔「文件头：外部 DTD（没取）」；`<?xml-stylesheet?>` 也只记不取。过了这关，`usvg` 解析出的树里外部资源一律不取、脚本和动画一律不执行，所以画出来的 PNG 总是安全的。
  - **矢量关**（只有交给 Office 留矢量时才要）：白名单。元素只许静态图形和文字（`svg`、`g`、`defs`、`symbol`、`use`（只许指向本文件的 `#id`）、`path`、`rect`、`circle`、`ellipse`、`line`、`polyline`、`polygon`、`text`、`tspan`、`textPath`、`linearGradient`、`radialGradient`、`stop`、`clipPath`、`mask`、`pattern`、`filter` 和 `fe*` 原语、`image`（只许 `data:` 的 PNG / JPEG / GIF，解码后的像素计入上限，不许内嵌 SVG）、`marker`、`title`、`desc`、`metadata`、`style`）；属性不许 `on*`；所有引用（`href`、`xlink:href`、任何命名空间下的 `href`、CSS 里的 `url()`、`@import`）只许本文件的 `#id` 或上面那种 `data:`；CSS 的转义写法、`image-set()`、`src()` 一律不许。有一处不合就不留矢量。
    重写时能安全丢掉的不挡：外部 DTD、编辑器自己命名空间（Inkscape、sodipodi、Illustrator……）的元素和属性（网页命名空间的照旧挡）、`<a>` 的链接（元素换成 `<g>`，文字里换成 `<tspan>`；样式按元素名 `a`、`g`、`tspan` 选的会跟着变样，这时才挡）。`switch`、`foreignObject`、脚本、动画、外链、`xml-stylesheet` 照旧挡。
- **`image_render_svg`**：过了解析关就画，矢量关没过的地方（脚本、外链、`foreignObject` 这些）在结果里列出「画的时候忽略了」，每类最多 200 处、另给总数（`blocked_total`、`unsupported_total`）。`metadata` 里面的不看（Illustrator 的 RDF）；别的命名空间的元素（编辑器自己的记录）画的时候本来不理，不进 `blocked`。SVG 自己的和内嵌图里的 AIGC 标识写进 PNG 的 XMP（和 `office::prepare` 同一套），`data.aigc` 照列；标识读不全报 `metadata_unsupported`。内嵌图的像素合计（每用一次都算）最多 8000 万。
- **栅格化**：`usvg` 解析（`max_depth` 64）、`resvg` 画，外部图片的解析器换成「一律不取」；字体用系统字体（`fontdb` 加载系统字体目录），中文缺字时按 PingFang SC → Hiragino Sans GB → Songti SC 补；没写 `font-family` 的用无衬线体的真实字体名（usvg 的默认值按名字找，写 `sans-serif` 会找不到）；`font-family` 都找不到的报出族名（最多 50 个）。不支持的特性（滤镜里的个别原语、`<animate>`）照 `usvg` 的报告如实写。
- 输出尺寸：`width` / `height` / `dpi` 只能给一个，默认按 SVG 自己的 `viewBox` 以 96 DPI；超 4000 万像素报 `too_large`。

## 8. 识别

`vision`（feature `vision`，只带 objc2 一系，PDF 只开它）：灰度位图进，一行一条出（文字、置信度、归一化框、逐字左右边界）。PDF 的画页、坐标换算、缓存、查找、写文字层留在 PDF。

- **请求**：`VNRecognizeTextRequest`，准确模式、语言纠正，默认简体、繁体、英文，多语言时自动检测；置信度只有 0.3、0.5、1 三档。图片先转灰度（实测和彩色差不多），透明处垫底色：不透明的像素平均偏亮就垫黑、否则垫白。
- **先整张、再补漏**（`vision/tiles.rs`）：Vision 找字时把整张图缩到固定大小，字高不到长边 1% 左右的行会整行漏掉、不报错，把图放大也没用。所以：
  1. 整张识别一遍。
  2. 看灰度图上还有没有「像字、却不在任何行框里」的地方：小格里横向明暗跳变够多、连着好几格（行框先放宽三分之一行高，字的上下伸出不算）。没有就到此为止，结果和只识别一遍完全一样。
  3. 有就把那几块单独再识别：块边长上限取 1700 像素和图长边四分之一里大的，相邻两块重叠 10%。
  4. 合并：整张识别时 0.5 以上的行一律不动，块里认的不见得更准，还可能把左右两栏连成一行。补的行和它们重叠时，只把没被盖住的那几段另加成行；没有逐字框时切口是估的，只在切口附近按共同的文字对齐，别处重复的字不算重复。原行是最低一档的可以换掉。原行只是补的行的一截（字被它含着、多两成以上，框更宽，位置也对得上）就接长：原行的字、符号、位置不动，只接上多出来的头尾；中间隔着一道宽缝的是另一栏，不接。
  5. 被竖切成两半的行在重叠区中间按逐字边界接起来，没有逐字框就按共同的文字接（缝边各容许两个切坏的字，重几个字照重叠的宽度估）；接出来的字框不合法就不给。切坏的半个字常把整行的置信度拉到最低一档，这样的半行接得上就留、接不上才丢。被横切的半行等全部认完，隔壁没盖住的字才并进来。最低一档的、不到两个字的补行不要，行首的编号（`8.`）除外（照片纹理、图表线段常被认成字）。
- **量过的**（2026-12-22，生成的 A4 密排页，对照文字层）：5.5 磅中文认出的字 64% → 98%，7 磅横版 67% → 99.5%，7.5 磅双栏 84% → 99%；真实的 67 页 PDF 里原来 0.5 以上的行全部没变，另补回几处整行漏掉的正文，平均每页 0.31 → 0.39 秒，密排页 3–5 秒。
- **方向、歪斜、镜像**（`vision/pose.rs`）：每行按像素比例算文字方向，取多数字的方向当整页的；不到 3 度当没歪，框和字都不动。
  - 倒着、横着、歪了 10 度以上：把灰度图转正再认一遍，不比原来差就用（歪 10 度以内 Vision 认得一样好，不多花一遍）。不管用哪一遍，先后都按转正后的框（`Line::place`）排。
  - 镜像：Vision 认镜像字照样给字，只是大多拿不准（0.5 以下；英文 0.5 也算）。工整的英文会一个字都不给。拿得准的字不到一半，或几乎没认出字、图上却有像字的地方，就左右翻过来再认，拿得准的字翻倍还多、按置信度加权的总分也高出四分之一才算镜像。拿不准的行多的正常页（英文、中英对照）常见，所以先只翻中间几行试，不如原来就不翻整张。
  - 交回的框仍是原图上的横平竖直的框；转过、翻过的行另带四角（`Line::quad`），一段字的框按它取。
  - 写 PDF 文字层的路线只排先后，不转正、不翻（`Options::straighten` 关掉）：文字层的字框要和页面同向。
- **长条图**（长短边之比超过 3，长边又超过 1700 像素；横幅、单行的裁图照常整张认）：整张识别没有用（540×9881 的截图只认出 3 个字），直接全部切块，块长取短边的两倍、不短于 1000 像素（太短会把一行字切成好几截）；没有整张的结果兜底，单字和拿不准的行都留着。
- **竖排中文**（`vision/documents.rs`，feature `documents`）：`VNRecognizeTextRequest` 大多认不出竖着写的字，也不报错（干净的截图、排版图偶尔整列认得出，框是竖长的，算普通识别认过）。横排认完以后：
  1. 用 `VNDetectTextRectanglesRequest` 把图当成转了 90 度的看，找成行的字（只找框，几十毫秒，旧系统也有）；四个字以上、长是宽的三倍以上、宽不小于图长边 1%（凑够三列的放宽到 0.5%）、中轴线没被横排行盖住一半的才算漏下的列。没有就到此为止，结果和不带这一步逐字节一样。
  2. 有就用 macOS 26 的 `RecognizeDocumentsRequest` 认整张，只收竖排、有汉字、置信度 0.4 以上（再低的多半是错字，算没认出来）、普通识别没认过的列；横竖看四角的形状，不看它给的方向标记（对的列也常标成横排）。它认的横排一律不要（错字比老接口多）。
  3. 先后：页面放倒，一列当一行，用同一套切块规则（右到左、上下分栏、标题和正文分块）；拍斜的先按多数列的斜度扶正。竖排的块插在离它最近的横排行前面：页眉在前，页码在后，左边那页的横排整页在前，横排各行的先后不变。
  4. 列的字框是从上到下的，`image_find` 的命中框收紧到那几个字。
  5. 认不了（系统旧、没编进垫片、识别出错），或认出几列、还剩字差不多大的几列没认出，`text` 和 `data.vertical_missed` 都说明。旧系统上只凭第 1 步判断，照片里的花纹偶尔会误报，所以写「可能」；新系统上一列都没认出来的当成花纹，不说明。
  - 每个新装的程序第一次认竖排，系统要先编译模型，约 20 秒，等的时候能取消；以后每张约半秒到一秒。
- **阅读顺序**（`vision/order.rs`，纯 Rust）：递归切块（XY-cut），规则见 `engines/pdf/docs/design.md` §2.2。图片另加一条：竖缝两边的行要有一半以上左右并排（高度差不超过一行字高）才算分栏，不然聊天截图的左右气泡会被读成两栏；纸面不平的照片（各行方向不一致或歪着）里栏缝可以斜、容许个别认坏的行跨过去，取跨的行最少的那条；左右两页的行常错开，四分之一并排就够；被图边切掉一截的窄行也算一栏。拍歪的表格会一路低下去，所以左右有重叠的两项不算同一行，高度只和左右离得最近的那项比，大小字底边对齐也算同一行。
- **整机排队**：同一时刻整台机器只识别一份，锁文件仍叫 `engine-pdf-ocr.lock`（已装的旧版也用这个名字），等的时候能取消。一次没认成就改用 CPU 再认（原因见 `engines/pdf/docs/decisions.md`），还不行报能重试的 `ocr_failed`。
- **`image_ocr`**：`text` 每行 `[行号] 文字`，块之间空一行，置信度低于 0.5（竖排 0.7，两种识别的分数算法不同）的在行末标「?」；竖排的行带 `vertical`，占八成字以上算整页竖排（`data.vertical` 为 `page`，否则 `part`）；行号从 1 起按阅读顺序排，框是转正后整图的像素。图是镜像的、字歪了 10 度以上，`text` 开头说一句；`data` 标 `mirrored` 和顺时针度数 `turned`（`image_find` 也一样）。超 5000 万像素的整图边解边缩后识别，框换算回去；给了 `box` 就只识别那一块。
- **`image_find`**：在排好顺序的整篇文字里找，跨行的命中按行给几个框。没有字的图交空结果，说明没认出字。

## 9. 给 Office 引擎的接口

```rust
let p = engine_image::office::prepare(&bytes, file_name, &OfficeLimits::default(), &cancel)?;
// p.raster: format（只会是 Png、Jpeg、Gif）、bytes、width、height、dpi、unchanged
// p.svg: Option<SafeSvg>（原图是 SVG 且过了矢量关时；这时 raster 是它的 PNG 后备）
// p.natural_inches（另有 natural_emu()、natural_cm()）: 显示用的自然大小
// p.notes: 给模型的短句；原样交回的是空的（`raster.unchanged`：字节真和原文件一样）
```

- **原样交回**：PNG、JPEG、GIF，方向是 1、在上限以内、文件写全了（§3）。动图、CMYK、16 位、非 sRGB 的 ICC 都不动。
- **位置和序列号一律去掉**（站主 2026-12-22 定）：规则就是 §6.3 的 `strip_location`，拍摄时间、机型、AIGC 标识照留，去掉了就在 `notes` 说一句（重新编码的并进转换那句）。
  - **能原样插的**先看有没有要去的（`meta/private.rs`）：GPS、序列号、机主名、`MakerNote`、XMP / IPTC 的地点、扩展 XMP 里的（按 GUID、偏移拼回再解析，拼不齐、读不懂的整个去掉）、键名像位置的 PNG 文字块、写在 `tEXt` / `zTXt` 里的 XMP、读不懂的 EXIF / XMP、附加图像里的 EXIF 和 XMP。没有就原字节交回；有就只换元数据，像素数据逐字节不变，动画也在。这时未知段和附加数据（HDR 增益图、实况照片的视频）照 §6.3 一起去掉。GIF 只有 XMP 会写位置，在原处抹成空格，读不懂的整份抹掉。去完反而超过字节上限的（压缩的 XMP 改成了明文）报 `too_large`。
  - **单独去不干净的**（XMP 结构认不得、EXIF 范围重叠）：EXIF、XMP 整份不要，只留 AIGC 标识，并说明；标识也保不住才报 `metadata_unsupported`。
  - **SVG 里内嵌的照片**同样处理；去不掉的不留矢量，只插 PNG。
  - **C2PA 凭证**照 §6.3 原样搬、不查里面的位置：只有凭证里写了位置的图不动。
- **重新编码**：HEIC、AVIF、TIFF、WebP、BMP，方向不是 1 的，超了上限的静态图。转正、转 sRGB、缩到长边 2400；原图是 PNG 的、有透明的、像截图的出 PNG，别的出 JPEG（质量 90）；多帧只取首帧。元数据照 §6.3 的 `strip_location` 搬，标识保证不了完整就报 `metadata_unsupported`。
- **方向只转一次**：交回的位图像素已经是正的，方向标记是 1 或没写；三家不许再照 EXIF 转对象。
- **动图超了上限报 `too_large`**：缩了就没有动画。
- **自然大小**：位图是转正后的像素 ÷ 原图写的 DPI；没写、不在 10–2400 之间、横竖不一样的（TIFF 除外）按 96；HEIC、AVIF 不读 DPI，按 96。为上限缩过像素的，自然大小不变，`dpi` 跟着变小。SVG 按自己的宽高（缺了用 `viewBox`，都没有就按画出来的范围）、96 DPI。重新编码的把 `dpi` 写进 `pHYs` / JFIF，EXIF 里的分辨率照原图。
- **SVG 的矢量**（`svg/clean.rs`）：过了 §7 的矢量关才有。从解析好的树重新写：只写白名单里的元素；DTD、处理指令、注释、`metadata`、别的命名空间的元素和属性、链接都不写（有链接时 `notes` 说一句），实体已展开；CSS 去掉注释（检查的和写出的是同一份）；内嵌图按查过的字节重新编成 base64；引用统一写 `xlink:href`；根上补全 `xmlns`、`width`、`height`、`viewBox`；`font-family` 和样式照原样。写完再过一遍两道关，不过就只给 PNG。
- **SVG 的 PNG 后备**：300 DPI，长边 1200–2400（图标常按几十像素画，插进文档会放大）。没过矢量关的只给它，`notes` 写前三种原因和一共几处；本机没有的字体也写。
- **SVG 里的 AIGC 标识**：`metadata` 里的和内嵌图自己带的，写进后备 PNG 的 XMP 和矢量的 `metadata`。
- **上限**由各家给：交进来的字节、写进文档的字节和像素（转出来的也查）、重新编码的长边；默认见 §3。
- EMF、WMF、WDP、PDF 报 `unsupported` 并说清是什么。
- 部件、关系、内容类型、共用部件的回收、各自的独立核对由各家自己管。
- **核对共用的一段**（`verify`，只读，不用 `office` 和元数据写入的代码）：`bitmap(交来的, 部件)` 查部件里读不出位置和序列号、AIGC 标识一处不少（§6.2 整块删的东西里有标识的也不放过），字节和像素没超上限，再比像素：`Same`（逐字节一样）、`Stripped`（只少了元数据，原图里确实有可能要去的才许）、`Redone`（重新编码过，宽高比由各家查）；另设了字节、像素上限的用 `bitmap_within`（同一份 `OfficeLimits`），原图超了的才许 `Redone`，部件超了的一律不过（逐字节一样的也是）；`vector(部件)` 查 SVG 里内嵌的图。XMP 哪些属性算位置、扩展 XMP 怎么拼都另写一份，不和清理共用，改名单两边都要改；读不懂的 XMP 也不放过。
- **认格式**只有一份：点名用 `sniff::recognize`（`Kind::name()` 小写、`label()` 给人看），宽高、DPI、方向、帧数用 `sniff::probe`。文件坏了时 `recognize` 仍点得出名，`probe` 报 `decode_failed`。各家的独立核对另有自己的读法，不并。

## 10. 出错种类

通用种类之外（清单里各自列出用到的）：

| 种类 | 什么时候 | 能重试 |
| --- | --- | --- |
| `not_image` | 文件头认不出是图片 | 否 |
| `decode_failed` | 认得格式但解不开（文件坏了、没有图像数据） | 否 |
| `unsafe_svg` | SVG 过不了解析关（DTD 外部实体、解析不了）；交给 Office 时过不了矢量关不报错，只插 PNG | 否 |
| `metadata_unsupported` | 元数据的结构认不得、改不了（要重写元数据且不能安全搬运时） | 否 |
| `verify_failed` | 写完读回核对没过（格式、宽高、方向、AIGC 原文和位置、C2PA 字节、位置有没有删净、`strip_all` 剩下的只有标识），没交出文件；是引擎的错 | 否 |
| `no_text` | 识别没认出字（`image_find` 交空结果，不报错；只 `image_ocr` 在 `data` 里标） | — |

`unsupported`（非 Mac 的 HEIC、识别）、`too_large`、`file`、`cancelled` 用通用的。

## 11. 测试和样本

- **生成样本**（进 Git，`samples/`，由 `--features samples` 的例子生成）：代码画的 PNG / JPEG / TIFF / WebP / BMP / GIF / SVG（带中文字、带外链、带脚本、超深嵌套），八种方向标记的 JPEG，Mac 上 ImageIO 编出的竖拍 HEIC，照国标写的带 AIGC 标识的 JPEG / PNG，带 ICC（Display P3）的 JPEG。
- **真实样本**（不进 Git）：`local/image/samples/`，来源见 `local/image/SOURCES.md`（豆包四张、iPhone HEIC、黑板和白板、长截图、C2PA、各平台 AI 图）。
- 写元数据后用另一种办法读回逐项对（Mac 上用 ImageIO 的 `CGImageSourceCopyPropertiesAtIndex`，别处用 `kamadak-exif` 和自己的 XMP 解析交叉核）。
