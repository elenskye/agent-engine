# 给调用方的工具包

骨架（清单、调用、上下文、覆盖、开关）见 `core/docs/design.md`；参数、结果、出错以 `tools/*.json` 为准，出错按清单的种类和建议处理。`engine_ppt::tools::toolkit()` 给默认工具包，`toolkit_with(Limits)` 可指定文件、部件等大小上限。

九件全部本机、免费、不问、按需加载。`ppt_create`、`ppt_edit`、`ppt_object`、`ppt_chart` 交回附件（新建 .pptx，编辑沿用 .pptx 或 .pptm），不动原文件和模板；其余只读。

## 读和找

- `ppt_read` 的正文分段交付并做保护性转义，`data.pages[].elements[].text` 是文件原文、未转义；重复编号的元素各自列出并标 `ambiguous: true`。续读提示在 `<file-text>` 内，不计入 `Reading.text`。
- `Output.next` 的 `after` 原样加回参数，文件、pages、parts 保持一样。
- 图片以字节附件交回，每页最多十张、一次最多二十张；同一图片只附一次，外链不取，省略了哪些按位置说明。
- .ppt 和 .key 借本机软件转 .pptx，`data.via` 标 powerpoint 或 keynote，游标按源文件摘要绑定。.key 包目录由调用方经 `Ctx::files.local_path` 交。
- `ppt_template_info` 版式过多时提示下一件版式的实际引用（可跨母版），传给 layout 单独看。

## 写

- 模板和图片的 `src` 都经 `Ctx::files` 读，调用方允许读才读得到；一张图最多 20 MB，转格式、转正、SVG 没留矢量写在 `data.warnings`。
- 一批一起过：有一处做不了就一个字节都不交，原因逐条写（`ppt_create` 最多列 20 条，再多只给数量）。`check_only` 只核对、不交文件。同样的输入交回逐字节一样的文件。
- `data.items` 一处一条，给调用方做确认卡片：`index` 是第几条改动、从 0 起，`page` 是改之前的页码（新加的页是新页码），`before`、`after` 太长时只列不一样的地方附近。
- `data.warnings` 是要给用户看的提醒（空着的占位符、页脚写的是什么、批注挂不住、链接跟着字没了、整稿替换换不到的地方、换版式接不上的占位符、原有的包缺陷……）。`data.checks` 是体检（估的），页码是改完以后的。

## 页图和体检

- 页图续取用 `data.next_pages`，总览续取用 `data.next_overview`，`data.cached` 标是否用上次导出的文件。
- 要图需 macOS 上对应软件；check 单独用可跨平台（老格式仍需转换）。

## 老格式

.ppt、.key 只在读、找、页图入口转换；`ppt_edit`、`ppt_object`、`ppt_chart` 报 `not_editable_format`，`ppt_readback` 报 `old_format`，`ppt_template_info`、`ppt_create` 的模板报 `unsupported`。

## 读回

- 收 `original`（交稿时的原样副本）、`file`（修改稿）。剩余配对或共享边展开超限报 `too_large`（拆分文稿再读回）。
- **判断留底和当前稿是否相同只调 `readback::same_content`**，不自己比指纹。见到旧前缀 `ppt1:` 要拿原稿重算 `ppt2:`。
- `counts` 是各节的总条数，`sections` 是本次列出的条目，`next` 是各未读完节的游标。调用方按（`data.fingerprints` 里的两份 SHA、节）记录连续已读到的偏移，只从当前应续的游标推进，重复请求不得重复计数。续读只返回指定节，其他节先前的游标仍有效；文件变化时废弃全部进度。全部节读完且 `incomplete` 为空才算读回完毕。
- `unmatched`、`uncovered` 是要阅读并向站主核实的节；源字节不同时即使指纹相同也可能出现这些条目。
- 每条 `before/after` 只含变动值，多叶按路径列出，新增、删除对象交阅读摘要，不能代替逐条阅读。字符范围、层叠邻居和统一候选见 `design.md` §6。

## Rust 接口

`Document::open`、`Document::read`、`Document::find`、`template::info`、`edit::create`、`edit::edit`、`edit::change(字节, &ObjectEdits, 取图, Limits, &Cancel)`、`edit::chart(字节, &ChartEdits, Limits, &Cancel)`、`check::check`、`readback::{run, fingerprint, same_content}`；`template::builtin()` 是自带模板的字节（Pith 拿它种进技能）。
