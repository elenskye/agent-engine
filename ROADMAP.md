# ROADMAP

现在：**1.1.0 三期做完、审过**（Excel 的改与建、格式、图表），等借本机 Excel 的验收跑完就打 tag。最近推上去的是 **1.0.1**（2026-12-03），见 `CHANGELOG.md`。

## 1.0.0

| 期 | 做什么 | 做完站主能 | 状态 |
| --- | --- | --- | --- |
| 1 合并 | 一个仓库、干净的第一笔、MIT；Cargo 工作区 `core/`、`engines/{pdf,web,word,txt,excel}/`，引擎之间改成本地路径依赖，一个版本号；准则重写进 `CLAUDE.md`；公开前过一遍私人内容；真实样本搬进 `local/` | 一个仓库里一条命令跑完所有引擎的检查（`./scripts/check.sh`） | 完成 |
| 2 命令行 | 一个 `engine` 命令（`cli/`）：`engine tools`（全部清单，带版本）、`engine call <工具> '<JSON>'`；调用方怎么交东西（允许读写的文件、密钥、取消、名字）；大结果和页图落到文件、交回路径；没带密钥时花钱的工具不可用；安装命令装到 `~/.local/bin/engine`；`skills/<引擎>/SKILL.md` 和给外面 Agent 看的说明；核实 Claude Work 能不能跑本机命令行（没留下结果，用到时再核） | 在 Claude Code 里打开本仓库，让它读一份 PDF、找一句话，不用写一行接线 | 完成 |
| 3 两个 App 改钉 | 站主建 GitHub 仓库、推 `v1.0.0`；Pomelo 改钉、接上运行时的工具清单；Pith 2.0.0 第 1 期同一轮做，PDF 阅读器网页套件存进 Pith；都过了以后给站主看清单、删旧的引擎文件夹 | 重装一次 `engine`，Pith 和 Pomelo 下一段对话里就有新工具 | 完成 |

## 1.1.0：Excel 改与建、格式、图表

站主 2026-12-06 定：三期算一个版本，第 3 期收尾时发；中间站主要求才发。做法和各项的草案见 `engines/excel/docs/design.md` §1、§7，范围见 `engines/excel/docs/decisions/0007`。

| 期 | 做什么 | 做完站主能 | 状态 |
| --- | --- | --- | --- |
| 1 改与建 | `excel_edit`（改格子、增删行；.xlsx、.xlsm、CSV、TSV）、`excel_create`（新建 .xlsx）；写法从 Pomelo 搬来，固定对照逐字节一样；写出后独立核对；借本机 Excel 重算验收 | 让 Agent 改一份表、加几行，Excel 打开不弹「修复」、合计是对的 | 完成 |
| 2 列、表、格式 | `excel_edit` 加增删列；`excel_sheet`（增删、改名、挪动、隐藏、复制工作表）；`excel_format`（数字格式、字体、底色、对齐、边框、列宽、行高、冻结） | 让 Agent 加一列、改表名、把一列设成百分比 | 完成 |
| 3 图表和表格对象 | `excel_chart`（列出、新建柱 / 条 / 折线 / 饼、改、删；增删行列时图跟着移）；表格对象、透视表的数据由 `excel_outline` 列出、`excel_read` 读；有表格对象的表能增删行 | 在 Excel 里看 Agent 新建的图 | 完成 |

- 确认卡片、能改哪些文件、知识库怎么分段归调用方；引擎给每处改动的前后对照和拒绝的原因。
- 两个 App 接 `excel_edit`、`excel_create`（Pomelo 换掉自己的 `youzi/excel.rs`）在发版以后，照 `engines/excel/docs/toolkit.md`「两家怎么接」。

## 1.1.0 之后（先后到时问站主）

- Word：LaTeX 写成公式、批注、表格、图片、页图、排版的遗留问题（`docs/plans/word.md`）
- PPT 引擎（`docs/plans/ppt.md`）、图片引擎（`docs/plans/image.md`）
- 网页的已知局限和以后（`docs/plans/web.md`）

## 用户验收清单

要站主亲自看、亲自做的，不挡开发：

- [ ] 第 1 期：在仓库根跑 `./scripts/check.sh`，最后一行是「全部通过」。
- [ ] 第 2 期：在本仓库里打开 Claude Code，说「读一下 <某份 PDF 的路径> 第 3 页，再找一下 <一句话> 在哪页」：它用 `engine` 读和找，不写代码；终端里 `engine list` 列出全部工具。
- [ ] 第 3 期：GitHub 上 `elenskye/agent-engine` 是公开的、有 `v1.0.0` 标签、首页认出 MIT；Pith「设置 → API 接口 → 其他」里 engine 那行是绿点、写着版本和工具数；Pomelo 里带一份 Word 问柚子，「查了」里有 `word_*`。
- [ ] 1.1.0 第 1 期：让 Agent 用 `excel_edit` 改一份自己的 .xlsx 副本（改两格、在合计上面加一行、删一行），用 Excel 打开：不弹「修复」，合计的范围扩进了新行、数是对的；再让它改一份 GBK 的 CSV，用文本编辑器看没改的行一字不差。
- [ ] 1.1.0 第 2 期：拿一份自己的 .xlsx 副本，让 Agent 在中间加一列（合计的范围扩进新列）、把一张表改名（别的表上引用它的公式跟着改）、把一列设成百分比并加粗、冻结第一行；Excel 打开不弹「修复」，样子和数都对。
- [ ] 1.1.0 第 3 期：让 Agent 用 `excel_chart` 给一块数据建柱形图、改标题，再在数据中间加一行；Excel 打开不弹「修复」，图在数据右边、范围扩进了新行。再找一份有表格对象（「插入 → 表格」）的副本，让它在表格中间加一行：表格扩进新行，汇总行的数对。
