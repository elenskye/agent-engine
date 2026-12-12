# HANDOFF

更新于 2026-12-13。**1.2.1 已发**（tag `v1.2.1` 站主 12-10 推了）；装着的 `engine` 是 1.2.1。Pith 3.0.0 钉 `v1.2.1`（12-13 做完）；Pomelo 2.1.2 还钉 `v1.2.0`，照常能用。

**12-12 排好了接下来三版**（只动文档）：1.3.0 工具开关和调用日志、1.4.0 `word_readback`、1.5.0 新搜索和 OpenAlex，各跟 Pith 3.1.0、3.3.0、3.4.0 一起发。站主的简报在 `docs/plans/1.3-1.5.md`（开头列了和现状对不上的几处），分期在 `ROADMAP.md`「接下来」。**谁做**（12-12 站主定）：每期由 Opus 会话做、不打 tag，每版的发版留给 Pith 那一版的「审核和收尾」（Fable 会话），写在 `ROADMAP.md`「接下来」开头。

## 测试

- `./scripts/check.sh`：全部通过（17 组配置，3118 项过、0 失败）。
- Word 真实副本核对（`ENGINE_WORD_REAL=<local/word> cargo test --release -p engine-word --features samples --test real -- --ignored --test-threads 1`）：18 项全过。
- 两家用本机的 1.2.1（引擎包指本机路径、`ENGINE_BIN` 指新编的 `engine`）跑 Rust 测试：Pith `cargo test --workspace` 933 项过，Pomelo `cargo test` 823 项过；两家的文件没改。
- 没跑：借本机 Word、Excel 的测试（`word_app`、`word_review`、`toc`、Excel 的 `#[ignore]`）；花钱的；两家检查里 Rust 以外的部分。

## 等站主

- **推本仓库的 `main`**（12-12、12-13 的两笔只动文档）。
- **看一眼 `ROADMAP.md`「接下来」的分期**。
- 总览画布发在原来「agent-engine 架构图」的链接上；旧的「engine-word 示意图」「engine-excel 示意图」删不删。
- 亲自看的在 `ROADMAP.md`「用户验收清单」；过目替站主选的在 `engines/word/docs/decisions.md`、`engines/excel/docs/decisions.md` 的「留给站主定的」。

## 要留意的

- 全量检查、两家的检查别和别的大编译挤在一起跑：内存吃紧时测试进程会被系统杀掉，不是断言失败。借本机 Word、Excel 的测试串行跑，别拿故意弄坏的文件去问 Word。
- 两家的锁文件钉着旧版本，`[patch]` 指本机路径后要 `cargo update -p engine-core …` 才真的用上本机的包；Pith 的测试还要装着的 `engine` 不比编进来的旧。
- Word 列修订时一行、一格的字取法（`revisions::text_as`）和按段的看法不是一套，是有意的；`verify/track.rs` 的逐字看法也没并。

## 下一步

Pith 3.0.0 做完了（没动本仓库的代码）。Pith 3.1.0 做完第 5 期以后开 **1.3.0 第 1 期**（设计稿和默认值表，站主看过再实现），三期做完再接 Pith 3.1.0 第 6 期（先后写在 Pith `ROADMAP.md`）。原来说的「两家改钉 `v1.2.1`、各升补丁号」：Pith 并进 3.0.0；Pomelo 等 1.3.0 一起钉，站主要先钉就说一声。
