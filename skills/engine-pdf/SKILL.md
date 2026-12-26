---
name: engine-pdf
description: 读、找、看、拆、拼、改 PDF 时用本机命令 `engine` 的 pdf_* 工具（只在 Mac 上）：按物理页取字和页图、扫描页本机识别、精确找一句话（简繁、连字、断词都认）、目录、标注、表单、拆页拼页、改动单、可搜索副本、永久涂黑。用户给了 PDF、要引用页码、要从 PDF 里找原话时用。
---

# PDF：engine 的 pdf_* 工具

续取把顶层 `next` 整个并入原参数，遇到 `stale_cursor` 去掉续取参数从头读。

## 有哪些

| 要做什么 | 工具 | 常用参数 |
| --- | --- | --- |
| 先看一眼：页数、标题、作者、题录、权限 | `pdf_info` | `file` |
| 读几页的字（可带页图） | `pdf_read` | `file`、`pages`（如 `[1,2,3]`；不写从 `start_page` 起读 5 页）、`images`（默认 true，只要字时写 false）、`ocr`（文字层坏了时 true） |
| 找一个词、一句话在哪页 | `pdf_find` | `file`、`query`、`pages`（如 `"1,3-5"`） |
| 看一页原来的样子（图表、公式、版面） | `pdf_render` | `file`、`page` |
| 扫描页识别成字；表格成行列 | `pdf_ocr` | `file`、`pages`、`tables`（要 macOS 26；带「?」「[没认出]」的格看页图核对） |
| 目录、标注、表单字段 | `pdf_outline`、`pdf_annotations`、`pdf_fields` | `file`（标注要 `page`） |
| 抽几页成新 PDF | `pdf_split` | `file`、`pages` |
| 几份拼成一份；图片做成 PDF | `pdf_assemble`、`pdf_compose_images` | `files` |
| 改页序、旋转、标注、目录、填表、元数据、移动删除对象 | `pdf_edit` | `file`、顶层 `pages/marks/fields/objects/outline/info`（先 `engine describe pdf_edit` 看格式和例子） |
| 扫描件加文字层（之后能搜能选） | `pdf_searchable` | `file`、`pages` |
| 永久涂黑（要 PDFium 版） | `pdf_redact` | `file`、`areas`；动手前把页码和区域告诉用户 |
| 页面对象编号（要 PDFium 版） | `pdf_objects` | `file`、`page` |

`pdf_mathpix` 是花钱的识别（`pdf_mathpix_quote` 是它的本机免费报价），这里不用。

## 位置怎么写

- 页码一律是**原文件的物理页码，从 1 起**（第一张纸是 1），不是书上印的页码；印的页码（页标签）在 `pdf_read`、`pdf_find` 的结果里另写。给用户引用时两个都可以说清楚。
- 框用原 PDF 坐标，左下角是原点，单位 pt，含 CropBox 偏移。
- `pdf_edit` 新标注的 rect 用 [x,y,宽,高]；高亮、下划线、删除线直接填 pdf_find 的 location.rects，rect 可省；颜色写 #RRGGBB 或 #RRGGBBAA，AA 省略为不透明；图片由调用方提供；删除标注用 kind=remove 和原页从 0 起的 index。填写复选框用 checked（false 取消勾选），目录按先序列表写 depth（0 起）和目标。

## 小窍门

- 题录看 `pdf_info` 的 `bibliography`，优先用非占位 XMP，再看 Info。知网叠印脚注直接用 ⑪ 等圈码查找。
- 长文档先 `pdf_info`、`pdf_outline`，再按需 `pdf_read` 几页；要原话就 `pdf_find`，别整本读。
- 扫描件 `pdf_find` 每页要现场识别（约半秒一页），用 `pages` 缩小范围。
- 加密的 PDF 要密码：问用户；用户给了，就把 `{"keys":{"pdf_password:<文件路径>":"<密码>"}}` 从标准输入交进去：`engine call pdf_info '{"file":"…"}' --context -`。密码不写进任何文件、不打印。

## 怎么调

```bash
engine describe <工具>                         # 参数（JSON Schema）、默认值和例子：第一次用一个工具先看
engine call <工具> '<JSON 参数>'               # 调用；文件一律写绝对路径
engine call <工具> @/某处/args.json            # 参数长（几百字以上）时先写进文件
```

- 打印的是给你看的文字。页图、新文件写进一个临时文件夹，打印「附件：路径（类型）」；要放到指定的地方加 `--out <文件夹>`。图片可以直接用读文件的工具看。
- 结果太长只印开头，最后一行写着全文在哪个文件。没读完时打印「接着取（… 的 next）：{…}」：把这几项并进这次的参数再调一次。
- 退出码：0 成功；1 工具出错（「出错（种类）：…」加一行建议，照建议改）；2 参数或命令写错；3 要先问用户（只报价，用户同意了加 `--yes` 再调一次）。
- 改文件的工具从不动原文件：交回新文件（附件）。要不要覆盖原文件、存到哪，问用户。
- 花钱的工具默认关闭，调了报 `disabled`（站主在 Pith 设置里按调用方开关工具）。不要找密钥、不要设环境变量、不要跑 `engine callers` 去打开，换不花钱的做法或告诉用户；别的工具报 `disabled` 也一样。
- 命令找不到（`command -v engine` 没有结果）：告诉用户在 agent-engine 仓库里跑 `./scripts/install.sh` 装上。
