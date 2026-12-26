---
name: engine-txt
description: 读、找、改文字文件时用本机命令 `engine` 的 txt_* 工具：txt（自己认 GBK、Big5、UTF-16 等编码，认出小说的章回）、Markdown（标题目录、Pomelo 的写法）、EPUB 电子书（目录、纸书页码、注释）、字幕 srt / vtt、RTF，也包括 .log、.json、代码。乱码、文件很大、要按章或页码读、要找原话或按正则找、要改 GBK 这类非 UTF-8 的文件时用。
---

# 文字文件：engine 的 txt_* 工具

续读时用顶层 next 覆盖原参数中的同名项，保留空字符串和从 1 开始的列号。按时间读字幕时，续取可能同时带 `time` 和 `cues`。遇到 `stale_cursor` 去掉续取参数从头读。

## 有哪些

| 要做什么 | 工具 | 常用参数 |
| --- | --- | --- |
| 先看是什么：格式、编码、大小、字数、书名作者 | `txt_info` | `file`；EPUB 要封面图加 `cover: true` |
| 目录：Markdown 标题、EPUB 目录、小说的章回 | `txt_outline` | `file` |
| 读一段 | `txt_read` | `file` 加下面一种：`lines`（如 `"10-200"`）、`section`（标题路径或目录序号，如 `"2.1"`）、`pages`（EPUB 纸书页码）、`cues` / `time`（字幕）；`max_chars` |
| 找一个词、一句话 | `txt_find` | `file`、`query`，可以用 `lines`、`section`、`pages`、`cues`、`time` 缩小范围；按正则找加 `regex: true` |
| 改几处字（照原编码、换行写回） | `txt_edit` | `file`、`edits`（每处 `old`、`new`，可加 `all`、`lines` / `section` / `cues` / `time`、`key`）；先预览加 `check_only: true` |

## 注意

- 位置：纯文本、RTF 是行号；Markdown 和认出章回的纯文本是标题路径、本节第几段和行号；EPUB 是章、第几段和纸书页码；字幕是第几条和时间。引用时照结果里的写。
- Markdown 的 front matter 属性（编号带 fm-，长属性照 next 续读） `txt_find` 找得到（位置是行号），用 `lines` 读、`txt_edit` 改。Obsidian 的写法（提示框、`%%注释%%`、块编号 `^id`、嵌入）照样读、找、改。
- `txt_find`、`txt_read`、`txt_outline` 结果 `data` 里的 `key` 是段落编号；看得到时 `txt_edit` 能用它指哪一段。
- 编码自己认；读出来是乱码再用 `encoding`（如 `gbk`、`big5`）强制。
- 没读完时结果最后写着接着读的参数（`next`），照原样传。
- 普通的小文本文件直接用你自己读文件的工具就行；大文件、EPUB、编码不是 UTF-8、要按章节或页码、要找原话时用这里。
- 正则（`regex: true`）在原文上找：不认简繁、全半角，Markdown 带 `**` 这些记号；不分大小写写 `(?i)`。找原话用不带正则的。
- **改**：UTF-8 的小文件用你自己的编辑工具就行；GBK、Big5、UTF-16、混着用换行的文件用 `txt_edit`，它照原样写回。`old` 照 `txt_read` 读出的原文抄（Markdown 带记号，不要用 `txt_find` 的前后文）；要正好一处，不止一处加范围、多带几个字，或 `all: true`。整批有一处不行就都不改：照结果里的原因改好，整批重交。EPUB、RTF 改不了。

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
