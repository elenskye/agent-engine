# HANDOFF

更新于 2026-12-07。**1.2.0 第 1 期做完了**（地基和小项，没发版、没打 tag，`Cargo.toml` 里还是 1.1.1）。装着的 `engine` 是 1.1.1，没重装：新清单要等 1.2.0 发版、两家 App 换钉以后一起上。站主已推 `v1.1.1`；Pith、Pomelo 已改钉 `v1.1.1`（各自 `main` 上，没推）。下一步是第 2 期（Excel 值），等站主说开。

## 这一轮做了什么

细目见 `CHANGELOG.md`「1.2.0」第 1 期；设计见 `core/docs/design.md` §1.1、§1.2、§4.3、§4.4、§12、§13。

- **清单短、长两版**：清单多一项 `details`（工具和参数都能写），`engine tools` 默认交短版、`--full` 和 `describe` 交长版，交出去的格式和 1.1 一样。全部 5 个引擎的清单都拆了：短版约是长版的 32%。PDF、Word 的出错补上原因和要哪些字段。决定 `core/docs/decisions/0010`。
- **只看、改分开**：`excel_chart` 的列出并进 `excel_outline`（新参数 `sheet`），`web_fetch` 改标只读，`engine list` 每行注明。
- **core**：`process`（帮手进程：进程组、取消、时限、宽限期，五处并成一份）；`office`（借本机 Excel、Word 的槽位：固定目录 `~/Library/Application Support/engine-office/`、锁、时限、取消、宏设置临时关掉再还原、报 `Busy`/`Stuck`/`Cancelled`），第 2 期起用；find 认正则（feature `regex`）；两份 `Context` 理成一份格式；旧命令行骨架 `cli` 删了，测试走 `command::run_kit`。
- **网页**：`engine` 命令的页面缓存、robots、站点间隔落在磁盘（`~/Library/Caches/engine-web/`，15 分钟），几个进程共用；时钟往回调、文件写坏都不卡。超上限的原件报 `file_too_large`。决定 `engines/web/docs/decisions/0012`、`0013`。
- **txt**：`txt_find` 的 `regex`；新工具 `txt_edit`（按原编码、BOM、换行写回，独立核对，一批全过才交）；死代码和公开接口收窄。决定 `engines/txt/docs/decisions/0011`、`0012`。
- **审核**：core、txt、网页各审一遍（子代理），提到的都修了：进程正常退出后清掉留下的子孙进程；槽位打开超时也会关文档、宏设置认不出时还原成「按界面问」；txt 的行范围、替换字、正则按单元找；网页间隔的坏值和溢出。

## 测试

2026-12-07、最后一笔代码改动之后跑：

- `./scripts/check.sh`：全部通过（17 组，含 `cargo fmt --check`、各配置的 test 和 clippy）。
- 借 Excel 的槽位验收（`#[ignore]`）：过了，Excel 的宏安全设置跑完还原。`cargo test -p engine-excel --test office_slot -- --ignored --test-threads=1`
- 没跑：Linux 上交叉检查网页（本机没有 aarch64 的 gcc）；真实文件的批量核对（这期没动读写 Excel 的代码）；两家 App 的 `pnpm check`（这期没改 App）。

## 已知问题

- 槽位还没验的（第 2 期用到时验）：`.xlsm` 经 `open -g` 打开时宏的提示框；Word 导出 PDF 落在哪。槽位起的 `osascript` 若自己再开进程组，取消时管不到。
- 1.2.0 发版、两家换钉时要跟着改的（`CHANGELOG.md`「App 升级要改什么」）：Pith `engines.rs` 的 `built_in_manifest` 改用 `manifest_for(Detail::…)`；Pith 状态行里 `excel_chart` 只给 `file` 的那一支和 `docs/architecture.md` 里的说法。
- Word 第 8 期给 `word_math` 加插入时别把只看和改混进一个工具（`0010`「以后」）。
- 排了期的见 `ROADMAP.md`「1.2.0」，不修的见「已知局限」。

## 等站主

- **推**：本仓库 `main`（这期没有新 tag）；Pith、Pomelo 的 `main`（换钉 `v1.1.1` 的两笔，各带一笔交接）。先后不影响编译。
- 装 Pith 正式版时 Pomelo 被安装脚本关过，用的话重新打开。
- 说「开第 2 期」再开。验收：`ROADMAP.md`「用户验收清单」。

## 下一步

- 第 2 期（Excel 值）：先写那一期的工具清单和例子、审过再写实现；用到 Excel 重算时走 `core::office::Slot`。
