# engine-txt 接线说明

> 骨架（清单、调用、上下文、覆盖、命令行）是 engine-core 的（`core/docs/design.md`）。参数、结果、出错、例子以 `tools/*.json` 为准；各格式怎么读见 `docs/design.md`。

## 工具、费用和确认

| 工具 | 做什么 | 影响 |
| --- | --- | --- |
| `txt_info` | 格式、编码、大小、字数、书名作者、标签和链接数、页码范围 | 只读 |
| `txt_outline` | Markdown 标题、EPUB 目录、纯文本小说认出的章回 | 只读 |
| `txt_read` | 按范围读一段，带位置标记，`next` 接着读 | 只读 |
| `txt_find` | 找词、找原话，或按正则找 | 只读 |
| `txt_edit` | 改几处字，照原编码、BOM、换行交回新文件 | 交回新文件的字节 |

全部本机、不联网、不花钱，确认方式是「不问」；不记账本。

## 调用方要交什么

- **允许读的文件**：引擎只经上下文要文件的字节，调用方在这里管哪些路径能读（不许读的报 `file`）。RTF 也只要字节。
- **取消**：长文件读到一半能停；RTF 的子进程取消就杀。
- 不用密钥、价格、确认的结果。
- **附件**：`txt_edit` 的新文件在结果的附件里（命令行写进 `--out` 或临时文件夹）。写回原处还是另存、要不要先问用户、留不留备份，由调用方定；`check_only: true` 只预览、不交文件，可以先预览、用户点了再调一次拿文件。整批有一处不行就一处都不改：要让用户只勾一部分，把勾上的几处重新交一次。
- 没有要克隆的大文件；RTF 用系统自带的 `textutil`，只在 Mac 上。

## 能覆盖什么

站主在 Pith 设置里按调用方关掉的工具（core `docs/design.md` §14）不在清单里、调了报 `disabled`；App 读清单和调用时都在 context 里交 `caller`（`pith`、`pomelo`，或替哪家外部 Agent 代调）。默认值：§14.2。

照 engine-core 的覆盖，按工具名改说明、默认值（如 `txt_read.max_chars`）、上限（只能收紧）、确认方式，或关掉某个工具。结果的格式不改，要别的样子在调用方转。

## 调用方要知道的契约

- **位置**写法见 `docs/design.md` §4.1；`next` 原样并进下一次 `txt_read` 的参数（上一次的 `from`、`column` 先去掉）。
- **稳定编号** `key` 只在 `data` 里，用来在文件改过、重读后对回同一段（`docs/design.md` §4.2）。
- **Markdown** 照 Pomelo 见字如面的写法认标签、柚子链接、嵌入、提示框和 Bear 的记号（`docs/design.md` §3.7）；`txt_find` 比的是去掉记号后的字，交回的前后文不能直接当 `txt_edit` 的 `old`。
- **EPUB 注释**：按注释引用的 `文件#id` 找注释正文时，id 可能落在一个没有字的单元上，往后看一个单元。
- **Rust 里直接用**：`engine_txt::open` 读成单元和目录，`Document::chunks` 切块，`engine_txt::edit` 改文件，`engine_txt::tools` 是工具包。
- **路由**：`engine_txt::detect(文件名, 开头的字节)` 先认格式，能省一次 `other_engine`。HTML → `web_extract`，PDF → `pdf_read`，Word → `word_read`，表格（含 CSV）→ `excel_read`，幻灯片 → `ppt_read`，图片 → `image_ocr` / `image_info`；录音、视频（没有扩展名的按文件头认）也报 `other_engine`，只说引擎还读不了。别的扩展名是文字就按纯文本读。
