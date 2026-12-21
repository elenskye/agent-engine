# 第 4 期才成立的清单说明（草案）

第 3 期的清单只写现在真做到的；元数据搬运（第 4 期）做完后，把下面这几段照实改回 `tools/` 里的清单。规则见 `docs/design.md` §6。

## image_info 的 details

按文件头识别格式，不解码。多帧图给帧数，其他图片工具只处理首帧或主图。元数据包括拍摄时间、设备、镜头、完整经纬度和海拔、序列号有无、ICC 名称、XMP 有无、AIGC 隐式标识的原文和解析字段（冲突时都列出），以及 C2PA 的位置、大小和能否搬运；C2PA 未验证、没有验签。DPI 和缺失的元数据依实际文件报告。

## image_prep 的 details

先转正（含镜像）再裁剪、转 sRGB 和缩放；model 适合给模型看，限长边 1568 和总像素 115 万，office 限长边 2400，none 不主动缩。显式上限只能进一步收紧；输出总像素最多 4000 万。超 5000 万像素的图不裁剪时在 Mac 上边解边缩（原图最多 2 亿像素），要裁先缩小。长图缩小后小字会糊，看字用 image_crop。auto 时透明图和截图类出 PNG，照片（含存成 PNG 的）出 JPEG；透明图出 JPEG 铺白底。体积不足时 JPEG 降质量至 60，再缩尺寸。仅处理首帧。格式、尺寸、方向、色彩和元数据均无需调整时原样交回。keep 保留可搬的元数据并改方向和宽高；strip_location 去 EXIF 的 GPS、厂商私有段、序列号和 XMP 里的位置、序列号、缩略图，删不干净报 metadata_unsupported，C2PA 留着但里面可能仍有位置；strip_all 去掉其余元数据并删掉 C2PA；AIGC 隐式标识每一处都原样保留。搬运 C2PA 只支持 JPEG 到 JPEG 或 PNG，结果分原样交回、只改元数据、改了像素三种，都未验签，改了像素凭证会与内容不符；不能搬时说明。裁剪带标识的图可能裁掉显式角标。

## image_prep 的 metadata 参数

`keep` / `strip_location` / `strip_all`：元数据保留方式。

## image_prep 的 metadata_unsupported 出错

```json
{
  "kind": "metadata_unsupported",
  "message": "这份图片的元数据结构改不了。",
  "hint": "看说明里是哪种结构；如需去除定位信息，先换可处理的图片格式。",
  "retry": false
}
```
