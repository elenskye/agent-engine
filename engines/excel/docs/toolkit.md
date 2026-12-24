# 工具包接线说明

清单格式见 core `docs/design.md` §1。参数、默认值和上限、结果字段（`result_schema`）、出错、例子以 `tools/*.json` 为准，用 `engine describe <工具>` 看；这里只写调用方接线要知道、清单里看不到的。各工具做什么见 `docs/design.md` §1。

## 费用和确认

十二个工具都在本机跑，不联网、不花钱、没有账本，不用确认。改文件的七个工具（`excel_edit`、`excel_create`、`excel_format`、`excel_sheet`、`excel_chart`、`excel_image`、`excel_table`）只交回新文件的字节，要不要先给用户看、写回原处还是另存由调用方定。

要花本机时间的：

- **大表**：改的工具在十几 MB 的表上要几秒，放进 `spawn_blocking`。
- **Numbers**：读 `.numbers` 借本机的 Numbers 导出（macOS、装了 Numbers，一份约 2 秒，会打开再关掉 Numbers；第一次要用户允许控制 Numbers）。
- **借本机 Excel**：`excel_calc`、`excel_pages` 和各工具的 `recalc: true`（macOS、装了 Excel，一次约 5 秒）在后台打开引擎目录里的一份副本、用完关掉，不碰用户开着的文档、不退出 Excel；第一次要用户允许控制 Excel。用户的文件要修复时 Excel 的对话框弹在用户屏幕上，引擎等到时限报 `excel_failed` 或 `excel_stuck`（core `docs/design.md` §13）。不想在后台开 Excel 就关掉这两个工具，并把 `recalc` 从清单里去掉（不去掉也行：借不到时照常交存的值，不报错）。

## 调用方要交什么

```rust
let toolkit = engine_excel::tools::toolkit()          // 默认上限：文件 50 MB、每个部件解压后 500 MB；借本机 Excel
    .with_overrides(&app_overrides)?;                 // 可选：按工具名覆盖
// 或 engine_excel::tools::toolkit_with(Limits { max_file, max_part })
// 或 engine_excel::tools::toolkit_for(Settings { limits, office })   // office：Office::Excel（默认），测试用 Office::Fake（feature samples）
let out = toolkit.call("excel_read", &args, &ctx)?;
```

| `Ctx` | 用来 |
| --- | --- |
| `files` | 读 `file` 指的文件；调用方在这里管能读哪些路径，不许读就报 `file`。`excel_image` 还用它读 `ops` 中 add、replace 的每个 `path`，读不了的那一项进 `rejected`（原因照 `ToolError.message`）；要转格式的在本机转（经 engine-image，HEIC、AVIF 只在 Mac 上，SVG 里的字用本机字体）。.numbers 也只要字节 |
| `cancel` | 读、查、找、改、建、借 Excel 的取消信号 |
| `keys`、`approve`、`prices`、`progress` | 不用 |

- `file` 的文件名用来认 CSV、给 CSV 的表起名、给附件起名。
- 改、建的新文件在 `Output.attachments`：附件名和原文件一样（.xlsx 里有宏的交 `.xlsm`），`excel_create` 用 `name`（缺 `.xlsx` 补上），附件名同时在 `data.name`。`excel_pages` 的页图也在附件里（`预算-1.jpg`）。

## 能覆盖什么

工具开关、`caller`、`disabled` 见 core `docs/design.md` §14；能覆盖哪几样见 core `Overrides`。常见的：

- 读的量：`excel_read` 的 `limit`、`max_chars`；`excel_find` 的 `max_hits`、`context`；借 Excel 的 `excel_calc` 的 `limit`，`excel_pages` 的 `limit`、`max_side`。大表交给模型的门槛归调用方。
- 批量的上限只能用 `ops.maxItems` 或 `edits.maxItems` 收紧整批条数，不能按某个 action 单独收紧；独立数组可以单独收紧。
- 先预览再写：把改的工具的 `check_only` 默认值改为 `true`（`excel_create` 没有这个参数）；预览过了真写也过。
- 只要读、不要找：关掉 `excel_find`。

## 结果

- 表格内容包在 `<file-text>` 里。
- 读不完时 `Output.next` 是接着要的参数（`excel_read` 是 `{"rows": "201-"}`，`excel_pages` 是 `{"sheet": …, "pages": …}`），别的参数照旧再调一次。
- 顶层值为 `null` 的字段不给（`to`、`matched`、`next` 这类「有才给」）。
- 改的工具都交 `preview`、`rejected`、`warnings` 和 `items`；有一处被拒绝整批不出附件，调用方改了再整批交。整批做不了的（结构保护、CSV 只有一张表）只在顶层 `rejected`。
- `recalc: true`：`excel_read`、`excel_find` 的 `data.recalc` 是 `{status: "done"}` 或 `{status: "skipped", reason}`。

### 确认卡片用的 `items`

规则见 `docs/design.md` §8.8，为什么见 `docs/decisions.md`「给确认卡片的 `items`」。调用方要知道的：

- 勾选的单位是请求里的一项（`op` + `index`，从 0 数；`shared` 里的一起勾，`follow: true` 的不能单独勾）。只做其中几项：从存着的请求里去掉没勾的项、整批再调一次（位置照旧按改之前写）。`delete_rows`、`delete_cols` 一项列了几行几列时每行每列各出一条，要单勾就把那一项拆小。
- 有没有文件只看顶层 `rejected` 和 `name`。
- 存请求就存工具参数原样，重放时再调工具（工具参数和 Rust 请求的 JSON 写法不同）。

## 出错

错误种类、建议和能否重试见清单的 `errors`；说明不带路径。一批里某一处做不了不是错误，进 `rejected`（`docs/design.md` §1）。调用方要知道的：

- 借 Excel 的四种：`no_excel`（不在 Mac、没装）、`excel_busy`（别的调用借着，等了 2 分钟）、`excel_stuck`（没在时限内做完，多半停在对话框上）、`excel_failed`（打不开、没允许控制、导出没成功）。读找改建的 `recalc` 借不到 Excel 不报错。

## Rust 接口（不经工具包）

见 `docs/design.md` §2。程序自己读表（如取正文、知识库分段）用 `Book::text`、`Book::grid`。

在别的文件（.pptx）里放图表用 `chart::part`：`Data::parse` 认数据，`create`、`edit`、`set_data`、`read` 只收发图表部件的 XML 和内嵌工作簿的字节；挂部件、关系、内容类型、`c:externalData` 归调用方。没做成交 `Stop`：`Refused` 是给模型看的几句原因，`Engine` 是取消、太大、核对没过。`verify::chart_part`（能取消的是 `chart_part_with_cancel`）单独查引用、缓存和工作簿是不是同一份数据。规矩见 `docs/design.md` §8.4 最后。
