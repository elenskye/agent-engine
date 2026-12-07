# HANDOFF

更新于 2026-12-07。**1.2.0 第 2 期做完了**（Excel 算好的值、页图，没发版、没打 tag，`Cargo.toml` 里还是 1.1.1）。装着的 `engine` 是 1.1.1，没重装：新工具等 1.2.0 发版、两家 App 换钉以后一起上。下一步是第 3 期，等站主说开。

## 这一轮做了什么

细目见 `CHANGELOG.md`「1.2.0」第 2 期；设计见 `engines/excel/docs/design.md` §14、core `docs/design.md` §13，决定 `engines/excel/docs/decisions/0013`。

- **新工具**：`excel_calc`（借本机 Excel 重算整份，列公式格的值、错误值、和存的不一样的）、`excel_pages`（借 Excel 按表导出 PDF，engine-pdf 画页图）。
- **`recalc` 参数**：`excel_read`、`excel_find` 在算好的值上读、找；`excel_edit`、`excel_create` 交回的仍是引擎写的字节，结果多一段「重算」（按这批增删行列对上新旧格子）。借不到 Excel 不报错，照常交存的值并写明没重算。
- **交给 Excel 的副本**（`engines/excel/src/office.rs`）：去掉 VBA、calcChain，全量重算，模板改成普通工作簿，外部链接不更新、数据连接不刷新；有 Excel 4.0 宏表、对话框表的，带 VBA 的 .xls、.xlsb 不借。
- **假 Excel**（`office/fake.rs`，feature `samples`）：清单的例子和 `tests/tools.rs` 用它，不开真 Excel。
- **core `office`**：`reserve`、`renamed`；宏设置的原值记进槽位目录，没还原成功下次先还原，原值不会被「强制禁用」盖掉；`Script` 的说明只留错误号，不带路径和英文原话。
- **Rust 接口**：`engine_excel::tools::toolkit*` 交回 `Toolkit<Settings>`（两家都没用到 Excel 的工具包类型，不用改）；engine-excel 在 Mac 上依赖 engine-pdf。
- **审核**（Opus 子代理）提了 14 条，都修了：列字母小写时行列对不上、大批删行时对应很慢、宏设置原值被盖、.xls/.xlsb 和宏表里的宏会交给 Excel、外部链接和数据连接、导出失败说成空表、Numbers 先开了再拒、模板、页图的 `next` 漏页和多页、非 Mac 的提醒、关系文件的文字手术。

改的文件：`core/src/office.rs`、`core/docs/design.md`；`engines/excel/` 下 `src/{office.rs,office/fake.rs,calc.rs,pages.rs,tools.rs,error.rs,lib.rs,samples/mod.rs}`、`tools/*.json`（新 `excel_calc`、`excel_pages`，读找改建加 `recalc`）、`tests/{tools.rs,office.rs}`、`tests/fixtures/baseline/xlsx__calc.xlsx.txt`、`samples/README.md`、`Cargo.toml`、`CLAUDE.md`、`docs/{design.md,toolkit.md,decisions/0013-borrow-excel.md}`；`cli/tests/engine.rs`；`skills/engine-excel/SKILL.md`；`CHANGELOG.md`、`ROADMAP.md`。

## 测试

- `./scripts/check.sh`：全部通过（审核修完、最后一笔改动之后跑的）。
- Linux 交叉检查：`cargo check -p engine-excel -p engine-core --all-targets --features engine-excel/samples --target aarch64-unknown-linux-gnu` 过了，没有提醒。
- 真 Excel（`#[ignore]`，`cargo test -p engine-excel --features samples --test office -- --ignored --test-threads=1`）：审核前跑过一次，重算的四个过了（.xlsx、.xls、.xlsb、.ods、.xlsm 都算对）；`excel_pages` 的导出脚本当时报 -50，之后照 Excel 的字典改了（`visible` 是枚举、按序号取表），**还没拿真 Excel 验**；审核后改的副本处理（外部链接、数据连接、模板、宏表）也没验。跑之前要先问站主（会在后台开 Excel，约 1–2 分钟）。
- 没跑：真实文件的批量核对（读写 Excel 的代码没动）；两家 App 的 `pnpm check`（没改 App）。

## 已知问题

- 用户自己的文件要修复、要密码时，Excel 的对话框会弹在用户屏幕上，引擎等到时限报 `excel_failed` / `excel_stuck`，要用户自己关。
- 1.2.0 发版、两家换钉时要跟着改的见 `CHANGELOG.md`「App 升级要改什么」；`excel_calc`、`excel_pages` 给不给两家的模型，第 7 期接 Pomelo 时定。
- Word 第 8 期给 `word_math` 加插入时别把只看和改混进一个工具（core `docs/decisions/0010`「以后」）。
- 排了期的见 `ROADMAP.md`「1.2.0」，不修的见「已知局限」。

## 等站主

- **真 Excel 验收**：同意后跑上面那条命令（`excel_pages` 和审核后的副本处理）；过程中 Excel 弹任何框都点「否」。
- **推**：本仓库 `main`（这期没有新 tag）。
- 说「开第 3 期」再开。验收：`ROADMAP.md`「用户验收清单」。

## 下一步

- 真 Excel 验收过了再开第 3 期；没过先修。
