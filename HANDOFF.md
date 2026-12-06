# HANDOFF

更新于 2026-12-06。**1.1.1 发版了**（tag `v1.1.1`，Excel 三期的审核修复，`CHANGELOG.md`）；装着的 `engine` 是 1.1.1。`main` 上 1.1.1 的提交和 tag `v1.1.1` 还没推。Pith 2.0.1、Pomelo 2.0.2 都钉已推的 `v1.1.0`，正式版都装了。**下一个是 1.2.0**（Excel、Word 完全体，16 期），计划在 `ROADMAP.md`，等站主看过再开第 1 期。

## 这一轮做了什么

- **审核 1.1.0 的 Excel 三期**（功能、结构、文档各一份，子代理做，记在 `local/runs/v1.1.1/`）：
  - 功能 15 条都修了：公式用到自己的拦下；删行列冒出 `#REF!`、范围末尾加行时图表 / 名称 / 数据验证 / 条件格式没扩的进提醒；拒绝的原因都带位置；没人用的超链接关系去掉；几处说明和报错改清楚（`CHANGELOG.md`「1.1.1」）。
  - 结构：模块重排成 `edit/`、`format/`、`sheets/`、`chart/`、`verify/`；包的读法和打包并成 `src/pkg.rs`，XML 小工具并成 `src/xml.rs`，四个写工具共用 `edit::guarded`；`excel_edit` 按关系找工作簿；大函数拆开；核对用自己的 `verify/pkg.rs`，`tests/rules.rs` 守着核对不调用写入器和 `crate::pkg`。公开接口只多了 `Error::TableScope`。
  - 文档：Excel 的设计稿、`toolkit.md`、Skill、清单对齐实现；txt、网页文档里过时的 App 计划标明；`cli/src/main.rs` 五段接线并成一个函数。
- **两家 App 改钉 `v1.1.0`**：
  - Pith 2.0.1：下载到的表格取正文换成 `engine_excel::Book::text`（删了自家的表格和 CSV 代码）；引擎写工具的状态行、插件说明、Excel 写回能撤销的测试。
  - Pomelo 2.0.2：只换钉。柚子写表仍走自己的 `youzi/excel.rs`，有图表、表格对象的表仍拒绝增删行，等 1.2.0 第 7 期换成引擎。
- **1.2.0 的范围和计划**：对照了别家的 Excel、Word 插件和两家 App 的需要，站主定的范围在 `docs/decisions/0001-v1.2.0-scope.md`，16 期的计划在 `ROADMAP.md`「1.2.0」，1.1.0 留下的已知问题分进了各期或「已知局限」。调研和需求分析的原稿在 `local/runs/v1.2.0/`（不进 Git）。

提交（本仓库，都没推）：`b137f8e`、`13ac017` 文档和接线；`21096ca`、`920f012`、`8009cc1` 模块重排；`830187d`、`938bdc8` 审核修复；`931d30b` 计划和范围决定；`531637e`…`c56aadc`（13 笔）包的读法合并、拆大函数；最后一笔发版。Pith：`b717de8`、`d1951fc`、`871a773`。Pomelo：`e673df0`。

## 测试

都在 2026-12-06、最后一笔代码提交之后跑的：

- `./scripts/check.sh`：全部通过。
- 借 Excel 的验收（`#[ignore]`，要串行）：7 项全过。`cargo test -p engine-excel --features samples --test write --test format --test chart -- --ignored --test-threads=1`
- 真实文件：7 项全过。`ENGINE_EXCEL_REAL="$PWD/local/excel" cargo test -q --release -p engine-excel --features samples --test real -- --ignored`
- Pith `pnpm check`、Pomelo `pnpm check`：全过（各自的 `HANDOFF.md`）。

## 已知问题

排了期的见 `ROADMAP.md`「1.2.0」，不修的见「已知局限」。这一轮新记下、排进第 6 期的：

- 工作表的元素带命名空间前缀（`x:sheetData` 这类，少见）时，`excel_edit` 写出的表是空的，被核对拦下报 `verify_failed`，不会交出坏文件。
- 新图的数据引用里表名总加引号（`'数据'!$B$1`），别处只在需要时加；两种 Excel 都认。
- 写入器读部件的 `read_part` 每次重开一遍包，只剩一两处在用。

## 等站主

- **推**：先推本仓库的 `main` 和 tag `v1.1.1`；再推 Pith、Pomelo 的 `main`（它们钉的 `v1.1.0` 已经在 GitHub 上，先后不影响编译）。
- **看 1.2.0 的计划**（`ROADMAP.md`），说「开第 1 期」再开工。
- 验收：`ROADMAP.md`「用户验收清单」。
- Pith 那边记下、要站主定的（都不挡开发）：下载到的 CSV、表格要不要种进知识库（算加功能）；Word 排版换成 engine-word 跟哪个 Pith 版本（计划里是 1.2.0 第 16 期）。

## 下一步

- 站主推了 `v1.1.1` 以后，两家 App 把钉换成 `v1.1.1`（接口没变，只换 tag；可以并进 1.2.0 第 1 期那一轮）。
- 1.2.0 第 1 期（地基和小项）：先写清单的短说明、读写分开标、借本机 Office 的槽位这三样的设计（`core/docs/design.md`），审过再写实现。
