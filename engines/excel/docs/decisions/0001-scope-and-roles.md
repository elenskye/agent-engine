# 0001 范围、版本、边界、分工

> 2026-12-02：引擎合并进 agent-engine 以后，谁开发、版本号、怎么引用、接哪些 App 一律以仓库根的 `CLAUDE.md` 为准；下面这几项里和它不一样的（各引擎各自的仓库和版本、Codex 的分工、Peck、接入 App 的先后）只是当时的记录。

2026-11-26、11-27 站主定（引擎家族的五轮提问、规划问卷和开工的安排）。这里抄成自足的一份。

## 范围

| 什么时候 | 要有的 |
| --- | --- |
| 第一个能接进 App 的版本 | 读（值、公式和上次的结果、日期和百分比）、大表按需查、CSV、改单元格、增删行（公式跟着移）、新建表 |
| 1.0 之前 | 增删列、增删改名工作表、格式（数字格式、加粗、颜色、列宽）、图表（读出用的数据、新建简单的图）、透视表和表格对象里的数据 |

- **公式交给 Excel**：引擎不算公式，写完让 Excel 打开时全量重算；读给模型时标「结果待 Excel 重算」（Pomelo 现在的做法）。
- **旧格式和苹果格式**（.xls、.ods、Numbers）只读，不改不写；要改就请用户另存成 .xlsx。
- **find 的位置**：表名 + 单元格地址，附这一格的表头。

## 边界

- **进引擎**：Pomelo 的 Excel 工具箱（`youzi/excel.rs`：读、改单元格、增删行并移公式、新建表）和读表（`youzi/office.rs`：读表、大表查询）；Pith 的读表和 CSV（`research/content.rs`）。
- **留在 App**：确认卡片（勾选、写入）、能改哪些文件、知识库分段和大表的门槛、Pith 下载时按内容类型分派。

## 接入顺序

> 2026-11-30 起：先做完引擎的功能，再接 App（`0006`）。

先接 Pomelo（它第一个接），再接 Pith（Pith 只读表）。Peck 先不接，列在后期。同一个 App 一次只接一个引擎，两个引擎刚好同时要接同一个 App，就并进 App 的同一个版本。

## 分工和规矩

- 照引擎开发准则（`CLAUDE.md`「一」到「五」）：Agent First、给 Agent 的工具包、App 只管接线、统一的 find；版本从 0.1.0 起，1.0.0 = 引擎完成、Pomelo 和 Pith 都接上并通过验收；App 钉 git tag。
- 本机 Claude 设计、审核、commit、打 tag；Codex 在本机实施。**云端 Claude 不做本引擎**（它只做 engine-web 里不涉及 Mac 专属的部分）。
- 提交说明 `v<版本>: <description>`，英文一行，不署名；`main` 和 tag 只由站主推。
- 验收用代码生成的样本，加站主给的真实副本的本机批量核对（放 `local/`，不进 Git）。
- 2026-11-27 站主定：引擎现在就开工，开发顺序不定死；工具包和 find 要等 engine-core 发 tag，之前先做不依赖它的部分。engine-excel 当天补建（原来照问卷排在 engine-web 之后）。

## 搬之前两家的代码

1.0.0 搬代码时两家各自的写法（搬法和取舍见设计稿 §0）。

| | 读 | 查 | 改和建 | CSV | 旧格式 |
| --- | --- | --- | --- | --- | --- |
| **Pomelo** `youzi/excel.rs`（2,295 行，只用 `zip` + `quick-xml`，calamine 只在测试里当另一个读法） | `Book::open`、`outline`、`read_rows`、`merged_text`：按单元格地址读，`行号：列=值 \| …`；公式写成 `=B3*2（结果 6000）`；日期、百分比按格式写成人看得懂的样子；先列出不能改的地方 | `read_rows` 的 `from`、`to`、`keyword` | `plan_cell`、`plan_add`、`plan_delete`（每处先核对，给前后对照进卡片）→ `apply`（只重写动过的表；增删行时移公式、合并格、条件格式、数据验证、超链接、筛选、定义的名称）；`new_xlsx`、`clean_sheets`、`preview` | — | — |
| **Pomelo** `youzi/office.rs` 表格部分（约 180 行） | `read_table`：calamine 读 .xlsx、.xlsm、.xls、.ods，第一行当表头；去掉空行空列；格子压成一行、`\|` 换成 `/`、截到 200 字 | `table_query`（`pomelo_table`：按行号、含某字、某列等于某值；行号按数据行从 1 数，不算表头）；`table_segments`：200 行以内整表交给模型，再大只交表头和前 50 行 | — | `parse_csv`：看第一行，逗号或制表符；编码只认 UTF-8、UTF-16 | 经 calamine |
| **Pith** `research/content.rs` 表格部分（约 90 行） | `sheet_text`：calamine（0.38）读每张表，表名一行，下面每行用制表符隔开 | — | — | `csv_rows`：看前 6 行猜逗号、制表符、分号；`decode`：BOM → 声明的编码 → UTF-8 → 退到 GB18030 | `.xls` 经 calamine |
