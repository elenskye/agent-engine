# HANDOFF

更新于 2026-12-08。**1.2.0 第 5 期做完了**（Excel 图表补全、图片，没发版、没打 tag，`Cargo.toml` 里还是 1.1.1）。装着的 `engine` 是 1.1.1，没重装：新工具等 1.2.0 发版、两家 App 换钉以后一起上。下一步是第 6 期（Excel 收口），等站主说开。

## 这一轮做了什么

细目见 `CHANGELOG.md`「1.2.0」第 5 期；决定 `engines/excel/docs/decisions/0016`（站主定的三样：新工具 `excel_image`、图片只认本机文件路径、组合图每个系列可选类型和次坐标轴；「替站主选的」是这一轮替站主选的，请过目），做法和 Excel 验收的结论 `engines/excel/docs/design.md` §7.8。

- **`excel_chart`**：新类型面积、散点；组合图（`series[].type`、`secondary`）；图例、轴标题、数据标签、系列颜色、数字格式，新建和改都能给；换类型留着隐藏的系列（修了原来会丢的 Bug）；组合里的图能删（组合的位置不动，剩一个也留着组合）。
- **`excel_edit`**：在图的数据最后一行（列）后面加行（列），图的范围跟着扩并提醒。
- **新工具 `excel_image`**：插入本机的 PNG、JPEG、GIF（路径受调用方允许读的范围管），换图（框不变或按新图比例），删图；`excel_outline` 列出图片。
- **共用件**：图表和图片的 drawing 读写挪进 `src/drawing.rs`。
- **样本**：新 `xlsx/gallery.xlsx` 和图片样本（代码生成）；`samples/fixed/gallery.xlsx` 是站主同意后 Excel 另存的。
- 按站主要求这期没派审核子代理；整版的审查站主另开会话。

改的文件：`engines/excel/` 下 `src/`（新 `drawing.rs`、`image.rs`、`image/`、`chart/{combo,style}.rs`、`verify/{chart_doc,images}.rs`、`samples/gallery.rs`；重写 `chart/apply.rs`，改了 `chart.rs`、`chart/{build,model}.rs`、`edit/ooxml/{charts,notes}.rs`、`book.rs`、`tools.rs`、`verify.rs`、`verify/charts.rs` 等）、`tools/excel_{image,chart,outline,edit}.json`、`tests/`（新 `chart_more`、`images`、`office_visuals`，改了 `chart`、`tools`、`rules`、`baseline`、`common`；baseline 新增 gallery 两份）、`samples/fixed/gallery.xlsx`、`docs/{design.md,toolkit.md,decisions/0016}`、`samples/README.md`、`README.md`、`CLAUDE.md`；`skills/engine-excel/SKILL.md`；`cli/tests/engine.rs`；`CHANGELOG.md`、`ROADMAP.md`。

## 测试

- `./scripts/check.sh`：全部通过；加了 `fixed/gallery.xlsx` 和它的 baseline 以后又跑 `./scripts/check.sh excel`，全过。
- 真 Excel（`cargo test -p engine-excel --features samples --test office --test office_objects --test office_tables --test office_visuals -- --ignored --test-threads=1`，站主同意后跑的）：16 个全过，第 2–5 期一起。第 5 期 4 个：新建书上的散点、面积、组合图（次坐标轴、数据标签、图例、颜色、数字格式）、换类型、删组合里的图、末尾加行扩图；Excel 存过的 gallery 上改图、插图、换图、删共用数据的图、增删行列后图片跟着挪。打开都不修复、读回对。没有弹框。
- 没跑：真实文件的批量核对；两家 App 的 `pnpm check`（没改 App）。

## 已知问题

- 删图时「图片数据还给图片 N 用着」只点第一张还在用的图；换图的「框不变」提醒只在读得出显示大小时给。
- 不看 JPEG 的 EXIF 方向，图按 96 DPI 算大小（0016）。
- 第 4 期的：分组项和部分总计表头 Excel 刷新时按界面语言重写；`excel_read`、`excel_calc`、`excel_pages` 不刷新用户文件里原来就等着刷新的透视表；改列名、改表格名、删表格时超链接 `location` 里的结构化引用不跟着改。
- 1904 日期系统的工作簿：筛选、查询比日期时可能筛错（第 6 期收口时修）。
- 概况不标「读不懂的备注」；改名、删名称时 `docProps/app.xml` 里的名称列表不跟着改。
- 用户自己的文件要修复、要密码时，Excel 的对话框会弹在用户屏幕上，引擎等到时限报 `excel_failed` / `excel_stuck`。
- 1.2.0 发版、两家换钉时要跟着改的见 `CHANGELOG.md`「App 升级要改什么」；排了期的见 `ROADMAP.md`「1.2.0」，不修的见「已知局限」。

## 等站主

- 过目 0016「替站主选的」（尤其：条形图只和条形图组合；删组合里的图不取消组合；图片按 96 DPI、不看 EXIF 方向；换图去掉裁剪）。
- **推**：本仓库 `main`（这期没有新 tag）。
- 说「开第 6 期」再开。验收：`ROADMAP.md`「用户验收清单」。

## 下一步

- 第 6 期：Excel 收口（`items` 接口、复制带对象的表、核对补盲点、大表提速、`.xlsm` 借 Excel 验、命名空间前缀、真实文件全量核对）。
