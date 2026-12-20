# 给调用方的工具包

`engine_ppt::tools::toolkit()` 给默认工具包，`toolkit_with(Limits)` 可指定文件、部件等大小上限。调用方交 `Ctx` 的文件读取和取消接口，清单用 `manifest()`，按名字调 `call()`。

| 工具 | 功能 | 费用 | 确认 |
| --- | --- | --- | --- |
| ppt_read | 概览、按页读、附位图 | 本机免费 | 不问 |
| ppt_find | 按词句找原文和位置 | 本机免费 | 不问 |
| ppt_template_info | 模板有哪些版式、占位符、主题色、字体；不写 file 看自带的 | 本机免费 | 不问 |
| ppt_create | 照模板（不写用自带的）新建整份，一个 .pptx 附件 | 本机免费 | 不问：只交回新文件，不动模板 |
| ppt_edit | 改已有文稿：加、删、挪、复制、隐藏页，换版式，换字、格子、备注，一个 .pptx 附件 | 本机免费 | 不问：只交回新文件，不动原文件 |
| ppt_object | 加、改、换、删页内元素、换表格数据，一个 .pptx 附件 | 本机免费 | 不问：只交回新文件，不动原文件 |
| ppt_pages | 页图、每张十二页的总览、体检 | 本机免费 | 不问 |
| ppt_readback | 对照原样副本读回修改，含内容指纹和统一候选 | 本机免费 | 不问 |
| ppt_chart | 加、改、换原生图表、换数据，一个 .pptx 附件 | 本机免费 | 不问：只交回新文件，不动原文件 |

页码从 1 起，含隐藏页。组合元素编号用 `6/4`；表格格子用 A1；段从 1 起。

读的正文分段交付，正文保护性转义，`data.pages[].elements[].text` 是文件原文，未转义；重复编号的元素各自列出并标 `ambiguous: true`。续读提示在 `<file-text>` 内，不计入 `Reading.text`。`Output.next` 的 `after` 原样加回参数，保持文件、pages 和 parts 一样。图片以字节附件交回，每页最多十张、一次最多二十张。同一图片只附一次；外链不取。

`ppt_create`：`template` 和图片的 `src` 都经 `Ctx::files` 读，调用方允许读才读得到；一张图最多 20 MB。整份核对、读回来比过才交；有一处要改就一个字节都不交，原因一次列全。`check_only` 只核对、不交文件。`data.checks` 是体检（估的），`data.warnings` 要给用户看的提醒（空着的占位符、页脚写的是什么）。同样的输入交回逐字节一样的文件。

`ppt_edit`：只收 .pptx。一批一起过：有一条做不了就一个字节都不交，逐条写原因。没点到的部件连压缩字节都不变，没点到的元素、备注、批注读回来比过。`data.items` 一处一条（`index` 是第几条改动、从 0 起，`page` 是改之前的页码，新加的页是新页码，`before`、`after` 太长时只列不一样的地方附近），给调用方做确认卡片；批注挂不住、链接跟着字没了、整稿替换换不到的地方、换版式接不上的占位符、没带的批注、去掉的放映写在 `data.warnings`。`data.checks` 里的页码是改完以后的。

Rust 里直接调：`template::builtin()`（自带模板的字节，Pith 拿它种进技能）、`template::info(&deck)`、`edit::create(模板, &Spec, 取图, Limits, &Cancel)`、`edit::edit(字节, &EditSpec, Limits, &Cancel)`、`check::check(&deck, 页, &Cancel)`。

出错按清单的种类和建议处理，取消、权限和大小上限沿用 core；旧格式只在读、找、页图入口转换，其余工具报 unsupported，游标不匹配报 stale_cursor。

`ppt_object`：沿用 `ppt_edit` 的批量、预览和附件回传约定，`expect` 也认元素名。新建和整件替换使用 `ppt_create` 的对象结构；改时只写要改的字段，`set_data` 只写 `table.rows`。图表、SmartArt、嵌入对象、音视频只改共同属性或删除。Rust 接口为 `edit::change(字节, &ObjectEdits, 取图, Limits, &Cancel)`。

`ppt_chart`：沿用 `ppt_edit` 的批量、预览和附件回传约定。add 用 area、grid、box 任一种位置，chart 写 type 和 data；edit 改标题、图例、轴、系列、标签和图型；set_data 只给整份新数据，replace 按 type 和 data 重做，省略的位置和名字沿用。内嵌工作簿随图表数据更新，外链数据、新式和其他不支持的图表只读。Rust 接口为 `edit::chart(字节, &ChartEdits, Limits, &Cancel)`。

`ppt_read`、`ppt_find` 的 .ppt 和 .key 借本机软件转 .pptx，`data.via` 标 powerpoint 或 keynote，游标按源文件摘要绑定。包目录由调用方经 `Ctx::files.local_path` 交。

`ppt_pages` 默认交前五页图及全稿体检。images、overview、check 可组合，隐藏页也计入。页图续取用 `data.next_pages`，总览续取用 `data.next_overview`，`data.cached` 标是否用上次导出的文件。要图需 macOS 上对应软件，check 单独用可跨平台（老格式仍需转换）。

`ppt_readback` 收 `original`（原样副本）、`file`（修改稿），只读 Open XML 文稿，老格式报 `old_format`。Rust 入口 `readback::run(&original, &file, &Cancel)`、`readback::fingerprint(&Document, &Cancel)`、`readback::same_content(&original, &file, &Cancel)`。Pith 判断留底和当前稿是否相同只调 `same_content`。

`data.fingerprints` 含两份内容指纹及 `original_sha256`、`file_sha256`，`counts` 是十二节各自的总条数，`sections` 是本次列出的条目，`next` 是各未读完节的游标。调用方按（两份 SHA、节）记录连续已读到的偏移，只从当前应续的游标推进，重复请求不得重复计数。续读只返回指定节，其他节先前的游标仍有效；文件变化时废弃全部进度。全部节读完且 `incomplete` 为空才算读回完毕。`unmatched`、`uncovered` 是要阅读并向站主核实的节；`uncovered` 布尔值标出未覆盖改动。每条 `before/after` 只含变动值，多叶按路径列出，新增、删除对象交阅读摘要。字符范围、批注位置、层叠邻居和统一候选范围见 `design.md` §6。摘要不能代替逐条阅读。
