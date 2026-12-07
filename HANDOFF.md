# HANDOFF

更新于 2026-12-07。**1.2.0 第 3 期做完了**（Excel 基础对象，没发版、没打 tag，`Cargo.toml` 里还是 1.1.1）。装着的 `engine` 是 1.1.1，没重装：新工具等 1.2.0 发版、两家 App 换钉以后一起上。下一步是第 4 期，等站主说开。

## 这一轮做了什么

细目见 `CHANGELOG.md`「1.2.0」第 3 期；设计见 `engines/excel/docs/design.md` §7（§7.1、§7.2、§7.5、§7.6），决定 `engines/excel/docs/decisions/0014`。站主定的三样：并进现有工具、引擎筛好、新批注写成备注。

- **excel_format**：`merge`、`unmerge`、`conditional`（单元格值、包含、公式、重复、唯一、前后几名、色阶、数据条；按编号改、删；Excel 2010+ 的数据条按 id 配对当一条）、`validation`（下拉、整数、小数、日期、长度、自定义；新的盖掉旧的）、`filter`（引擎按存的值算好、把不符合的行藏起来，Excel 打开就是筛好的样子）。
- **excel_edit**：`replace`、`fill`（向下、向右，公式相对引用跟着挪）、`sort`（数字 < 文字 < 逻辑 < 错误，空的最后；汉字按 GBK；有隐藏行的拒绝）、`notes`（旧式备注：comments + VML；新式批注只能删）、`links`（http / https / mailto 和内部位置）。有旧式备注的表能增删行列（备注跟着挪）。
- **excel_sheet**：`names`（加、改指向、局部、改名跟着改公式等、删前查用处、内置名称不动）。
- **excel_outline**：写了 `sheet` 时列出条件格式（带编号）、数据验证、备注、超链接、筛选；整份的定义的名称总列。
- **增删行列**：停在加行（列）处的条件格式、数据验证、名称扩进新行（列）；分页符、`ignoredErrors`、`protectedRange` 跟着移；小写整列引用也挪。
- **安全**：所有能给字的地方拒控制字符、超长字（32767）和超长公式（8192）；属性里的换行转义；一批最多动 100 万格；新部件的名字一批里不撞。
- **审核**（Opus 子代理两份）提了 23 条，都修了，每条带测试。
- **接口变化**：`Fixed::Comments` 改成只指新式批注，新增 `Fixed::FormControl`（`CHANGELOG.md`「App 升级要改什么」写了）。

改的文件：`engines/excel/` 下 `src/`（新 `objects.rs`、`xml/el.rs`、`samples/objects.rs`、`format/write/objects.rs`、`edit/ooxml/{legacy,batch,cells,links,parts,remarks}.rs`、`sheets/names.rs`、`verify/{bulk,links,names,notes,req}.rs`、`verify/format/`；改了读、改、设格式、表、核对的多处）、`tools/excel_{format,edit,sheet,outline}.json`、`tests/`（新 `objects`、`format_objects`、`shift`、`edit_objects`、`names`、`safety`、`office_objects`，改了 `columns`、`query`、`read`、`rules`、`common`；baseline 只新增 `xlsx__objects.xlsx.txt`）、`docs/{design.md,toolkit.md,decisions/0008,0010,0014}`、`samples/README.md`、`CLAUDE.md`；`skills/engine-excel/SKILL.md`；`CHANGELOG.md`、`ROADMAP.md`。

## 测试

- `./scripts/check.sh`：全部通过（审核修完、最后一笔改动之后跑的）。
- 真 Excel（`cargo test -p engine-excel --features samples --test office --test office_objects -- --ignored --test-threads=1`，站主同意后跑的，第 2、3 期一起）：8 个全过。第 2 期 4 个：重算（.xlsx、.xls、.xlsb、.ods、.xlsm）、读找改建带 `recalc`、`excel_pages` 每张表出页图。第 3 期 4 个：新建的和 Excel 存过的表上加合并、条件格式、数据验证、筛选、备注、超链接、名称、排序、填充、替换，Excel 打开不报错、算出的值对；删光备注后的部件能打开；筛好的表打印只出筛下来的行。没有弹框。
- 没跑：真实文件的批量核对；两家 App 的 `pnpm check`（没改 App）。

## 已知问题

- 1904 日期系统的工作簿：筛选、查询比日期时，存成普通数字的日期格按 1900 的序号比，可能筛错（`read::Test` 共用的，第 6 期收口时修）。
- 概况不标「读不懂的备注」（VML 不是合法 XML 的）；`excel_edit` 会拒绝增删行列。
- 改名、删名称时 `docProps/app.xml` 里的名称列表不跟着改（Excel 打开不报错，只是属性里的列表旧）。
- 用户自己的文件要修复、要密码时，Excel 的对话框会弹在用户屏幕上，引擎等到时限报 `excel_failed` / `excel_stuck`。
- 1.2.0 发版、两家换钉时要跟着改的见 `CHANGELOG.md`「App 升级要改什么」。
- 排了期的见 `ROADMAP.md`「1.2.0」，不修的见「已知局限」。

## 等站主

- **推**：本仓库 `main`（这期没有新 tag）。
- 说「开第 4 期」再开。验收：`ROADMAP.md`「用户验收清单」。

## 下一步

- 第 4 期：表格对象、透视表。
