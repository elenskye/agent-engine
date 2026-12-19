# 给调用方的工具包

`engine_ppt::tools::toolkit()` 给默认工具包，`toolkit_with(Limits)` 可指定文件、部件等大小上限。调用方交 `Ctx` 的文件读取和取消接口，清单用 `manifest()`，按名字调 `call()`。

| 工具 | 功能 | 费用 | 确认 |
| --- | --- | --- | --- |
| ppt_read | 概览、按页读、附位图 | 本机免费 | 不问 |
| ppt_find | 按词句找原文和位置 | 本机免费 | 不问 |

页码从 1 起，含隐藏页。组合元素编号用 `6/4`；表格格子用 A1；段从 1 起。

读的正文分段交付，正文保护性转义，`data.pages[].elements[].text` 是文件原文，未转义；重复编号的元素各自列出并标 `ambiguous: true`。续读提示在 `<file-text>` 内，不计入 `Reading.text`。`Output.next` 的 `after` 原样加回参数，保持文件、pages 和 parts 一样。图片以字节附件交回，每页最多十张、一次最多二十张。同一图片只附一次；外链不取。

出错按清单的种类和建议处理，取消、权限和大小上限沿用 core；旧格式报 unsupported，游标不匹配报 stale_cursor。
