# HANDOFF

更新于 2026-12-08。**1.2.0 第 4 期做完了**（Excel 表格对象、透视表，没发版、没打 tag，`Cargo.toml` 里还是 1.1.1）。装着的 `engine` 是 1.1.1，没重装：新工具等 1.2.0 发版、两家 App 换钉以后一起上。下一步是第 5 期，等站主说开。

## 这一轮做了什么

细目见 `CHANGELOG.md`「1.2.0」第 4 期；决定 `engines/excel/docs/decisions/0015`（站主定的三样：新工具 `excel_table`、透视表只写定义由 Excel 刷新、基本项加日期分组；「替站主选的」是这一轮替站主选的，请过目），做法和 Excel 验收的结论 `engines/excel/docs/design.md` §7.7。

- **新工具 `excel_table`**：表格对象建（表头格子照 Excel 改写并提醒、汇总行）、改（范围、改名、样式、开关汇总行）、删（照「转换为区域」，结构化引用改成普通引用）；透视表建（数据源是表加范围、表格对象或定义的名称；行、列、值（求和、计数、平均、最大、最小，显示名、数字格式）、报表筛选、日期按年季月分组；放新表或已有表）、删（清格子、去部件和没人用的缓存）。`recalc` 借本机 Excel 刷新这一批建的、改的透视表并读回。
- **`excel_edit`**：表格对象里能增删列、改表头格子就是改列名，结构化引用跟着改，删被用着的列拒绝；有透视表的表、数据源所在的表能增删行列（位置、数据源跟着挪和扩，缓存设成打开时刷新并提醒；压到透视表、删用着的字段、认不出范围的数据源拒绝）。
- **`excel_outline`**：表格对象加样式；透视表加行、列、值、筛选字段，数据源是名称的写出指向，等刷新的标出来。
- **借 Excel**：交给 Excel 的副本只给这一批引擎建、改的透视缓存留刷新，脚本里逐张刷新（Excel 用 AppleScript 打开时不按 `refreshOnLoad` 刷新）；用户文件里原有的刷新、外部数据照旧关掉。
- **审核**（Opus 子代理两份）提了 21 条（表格对象 9、透视表 12），都修了，每条带测试，核对盲点带篡改样例。
- **core**：`office` 的一个测试放开锁后改成等一会儿再取（机器忙时偶发失败）。

改的文件：`engines/excel/` 下 `src/`（新 `table.rs`、`table/{apply,objects,names,pivot}.rs`、`structured.rs`、`edit/ooxml/{columns,pivots}.rs`、`verify/{table,structured,pivots}.rs`、`samples/ledger.rs`；改了读、改、核对、借 Excel 的多处）、`tools/excel_{table,edit,outline,read}.json`、`tests/`（新 `table_objects`、`table_columns`、`pivots`、`pivot_shift`、`office_tables`，改了 `tools`、`tables`、`read`、`rules`、`common`；baseline 新增 `xlsx__ledger.xlsx.txt`）、`docs/{design.md,toolkit.md,decisions/0011,0015}`、`samples/README.md`；`skills/engine-excel/SKILL.md`；`cli/tests/engine.rs`；`core/src/office.rs`（测试）；`CHANGELOG.md`、`ROADMAP.md`。

## 测试

- `./scripts/check.sh`：全部通过（审核修完以后跑的；之后只改了 Excel 引擎，又跑了 `./scripts/check.sh excel cli`，全过）。
- 真 Excel（`cargo test -p engine-excel --features samples --test office --test office_objects --test office_tables -- --ignored --test-threads=1`，站主同意后跑的）：12 个全过，第 2、3、4 期一起。第 4 期 4 个：表格对象建改删、表格里增删列和改列名，Excel 打开不修复、算出的值不变；三种数据源的透视表刷新出来、读回的合计和测试自己算的一样；数据源加行加列、整块挪、透视表上面加行左边加列、删透视表后打开都不修复、刷新对。没有弹框。
- 没跑：真实文件的批量核对；两家 App 的 `pnpm check`（没改 App）。

## 已知问题

- 分组项的字（「1月」「第一季」「2025年」）、总计以外的列总计表头，Excel 刷新时按它的界面语言重写（英文界面是 `Jan`、`Total …`）。
- `excel_read`、`excel_calc`、`excel_pages` 不刷新用户文件里原来就等着刷新的透视表，读到的是旧数或空的（0015「已知」）。
- 改列名、改表格名、删表格时，超链接的位置（`location`）里写的结构化引用不跟着改（少见）。
- 1904 日期系统的工作簿：筛选、查询比日期时，存成普通数字的日期格按 1900 的序号比，可能筛错（第 6 期收口时修）。
- 概况不标「读不懂的备注」（VML 不是合法 XML 的）；`excel_edit` 会拒绝增删行列。
- 改名、删名称时 `docProps/app.xml` 里的名称列表不跟着改。
- 用户自己的文件要修复、要密码时，Excel 的对话框会弹在用户屏幕上，引擎等到时限报 `excel_failed` / `excel_stuck`。
- 1.2.0 发版、两家换钉时要跟着改的见 `CHANGELOG.md`「App 升级要改什么」；排了期的见 `ROADMAP.md`「1.2.0」，不修的见「已知局限」。

## 等站主

- 过目 0015「替站主选的」（尤其：建表格时表头格子会被改写成字并提醒；删表格不留样式的颜色）。
- **推**：本仓库 `main`（这期没有新 tag）。
- 说「开第 5 期」再开。验收：`ROADMAP.md`「用户验收清单」。

## 下一步

- 第 5 期：图表补全、图片。
