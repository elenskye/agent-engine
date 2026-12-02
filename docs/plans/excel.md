# Excel：还没做完的（原 engine-excel v0.3–v0.5）

读与查、`excel_find`、工具包和命令行做完，带进了 agent-engine 1.0.0。下面排进 1.0.0 之后的版本，开工时照根 `CLAUDE.md`「三」问程度、细化成 Phase 表。规矩见 `engines/excel/CLAUDE.md`。

| 先后 | 做什么 | 做完的样子 |
| --- | --- | --- |
| 1 改与建 | 从 Pomelo 搬改格子、增删行、新建表的写法和它的测试；`verify::compare` 独立核对；`excel_edit`、`excel_create`；借 Excel 的重算验收（Mac，`#[ignore]`）。CSV 顺带能改格子、增删行，原来的编码、分隔符、换行、引号写法照旧（`engines/excel/docs/decisions/0005`） | 同样的改动，新文件和 Pomelo 旧写法逐字节一样；Excel 打开不弹「修复」、重算结果对 |
| 2 列、表、格式 | `excel_edit` 加增删列；`excel_sheet`（增删改名工作表）、`excel_format` | 样本和真实副本上每种操作读回对、核对过 |
| 3 图表和表格对象 | `excel_chart`；表格对象、透视表的数据由 `excel_outline` 列出、`excel_read` 读；有表格对象的表能增删行（跟着移范围） | 同上；Excel 里看新建的图 |

- 确认卡片、能改哪些文件、知识库怎么分段归调用方；引擎给每处改动的前后对照和拒绝的原因。
