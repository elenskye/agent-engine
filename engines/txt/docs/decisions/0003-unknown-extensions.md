# 0003 不在计划里的扩展名：像文字就当 txt 读

2026-11-27 站主定（提问）。

| 文件 | 怎么办 |
| --- | --- |
| `.txt`、`.text` | 纯文本 |
| `.md`、`.markdown` 等 | Markdown |
| `.srt`、`.vtt` | 字幕 |
| `.rtf` | RTF（macOS） |
| `.epub` | EPUB（v0.3） |
| `.html`、`.htm`、`.xhtml`、`.mht` 等 | `other_engine` → `web_extract` |
| `.pdf` | `other_engine` → `pdf_read` |
| `.docx`、`.doc`、`.odt`、`.pages` 等 | `other_engine` → `word_read` |
| `.xlsx`、`.xls`、`.ods`、`.numbers`、**`.csv`、`.tsv`** | `other_engine` → `excel_read` |
| `.pptx`、`.ppt`、`.odp`、`.key` | `other_engine` → `ppt_read` |
| 图片（`.png`、`.jpg`、`.heic` 等） | `other_engine`（图片） |
| 别的扩展名（`.log`、`.json`、`.py`、`.ini`、`.xml`……）和没扩展名的 | 先看开头认格式（`%PDF-`、`{\rtf`、EPUB 的 `mimetype`、`<!doctype html` / `<html`）；认不出就解码：是文字就按 txt 读（行号），是二进制报 `not_text` |

- 好处：Peck 读代码、日志、JSON 这类文件也能用同一个引擎，编码一样能认。
- 没选的：`.csv` 也当 txt 读（和 engine-excel 重叠）；只认白名单（代码、日志要 App 自己读）。
