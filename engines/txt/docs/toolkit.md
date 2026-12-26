# engine-txt 接线说明

> 清单、调用、上下文、覆盖、命令行、工具开关和 `caller` 是 engine-core 的（`core/docs/design.md`）。参数、结果、出错、例子以 `tools/*.json` 为准；各格式怎么读见 `docs/design.md`。

## 工具、费用和确认

全部本机、不联网、不花钱，确认方式是「不问」；不记账本。`txt_edit` 交回新文件的字节，`txt_info`、`txt_outline`、`txt_read`、`txt_find` 只读。

## 调用方要交什么

- **允许读的文件**：引擎只经上下文要文件的字节，调用方在这里管哪些路径能读（不许读的报 `file`）。RTF 也只要字节。
- **取消**；不用密钥、价格、确认的结果。
- **附件**：`txt_info` 写 `cover: true` 时 EPUB 的封面图在附件里（最大 10 MB）；`txt_edit` 的新文件在结果的附件里（命令行写进 `--out` 或临时文件夹）。写回原处还是另存、要不要先问用户、留不留备份，由调用方定；`check_only: true` 只预览、不交文件，可以先预览、用户点了再调一次拿文件。整批有一处不行就一处都不改：要让用户只勾一部分，把勾上的几处重新交一次。
- 没有要克隆的大文件；RTF 用系统自带的 `textutil`，只在 Mac 上。

## 能覆盖什么

照 engine-core 的覆盖（`core/docs/design.md` §3）。结果的格式不改，要别的样子在调用方转。

## 调用方要知道的契约

- **位置**写法见 `docs/design.md` §4.1；`next` 原样并进下一次 `txt_read` 的参数（上一次的 `from`、`column` 先去掉）。
- **稳定编号** `key` 只在 `data` 里，用来在文件改过、重读后对回同一段（`docs/design.md` §4.2），也能当 `txt_edit` 的范围。
- **Markdown** 照 Pomelo 见字如面和 Obsidian 的写法认标签、链接、嵌入、提示框、注释、块编号和 Bear 的记号（`docs/design.md` §3.7、§3.8）；`txt_find` 比的是去掉记号后的字，交回的前后文不能直接当 `txt_edit` 的 `old`。
- **EPUB 注释**：按注释引用的 `文件#id` 找注释正文时，id 可能落在一个没有字的单元上，往后看一个单元。
- **Rust 里直接用**：`engine_txt::open` 读成单元和目录，`Document::chunks` 切块，`engine_txt::edit` 改文件，`engine_txt::epub_cover` 取封面，`engine_txt::tools` 是工具包。
- **路由**：`engine_txt::detect(文件名, 开头的字节)` 先认格式，能省一次 `other_engine`。HTML → `web_extract`，PDF → `pdf_read`，Word → `word_read`，表格（含 CSV）→ `excel_read`，幻灯片 → `ppt_read`，图片 → `image_ocr` / `image_info`，录音、视频（没有扩展名的按文件头认）→ `audio_transcribe` / `audio_info`。别的扩展名是文字就按纯文本读。
