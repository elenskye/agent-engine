# HANDOFF

更新于 2026-12-10。**1.2.1 在本机发了**（1.2.0 的收尾；tag `v1.2.1`，还没推）；装着的 `engine` 是 1.2.1。两家 App 没动，还钉 `v1.2.0`（Pith 2.0.5、Pomelo 2.1.0），照常能用。改了什么见 `CHANGELOG.md`「1.2.1」。

## 测试

- `./scripts/check.sh`：全部通过（17 组配置，3118 项过、0 失败）。
- Word 真实副本核对（`ENGINE_WORD_REAL=<local/word> cargo test --release -p engine-word --features samples --test real -- --ignored --test-threads 1`）：18 项全过。
- 两家用本机的 1.2.1（引擎包指本机路径、`ENGINE_BIN` 指新编的 `engine`）跑 Rust 测试：Pith `cargo test --workspace` 933 项过，Pomelo `cargo test` 823 项过；两家的文件没改。
- 没跑：借本机 Word、Excel 的测试（`word_app`、`word_review`、`toc`、Excel 的 `#[ignore]`）；花钱的；两家检查里 Rust 以外的部分。

## 等站主

- **推本仓库的 `main` 和 tag `v1.2.1`**，推了说一声：引擎的会话去两家改钉 `v1.2.1`、各升一个补丁号（Pith 2.0.6、Pomelo 2.1.1）、装正式版。两家上一轮的提交也还没推。
- 总览画布发在原来「agent-engine 架构图」的链接上；旧的「engine-word 示意图」「engine-excel 示意图」删不删。
- 亲自看的在 `ROADMAP.md`「用户验收清单」；过目替站主选的在 `engines/word/docs/decisions.md`、`engines/excel/docs/decisions.md` 的「留给站主定的」。

## 要留意的

- 全量检查、两家的检查别和别的大编译挤在一起跑：内存吃紧时测试进程会被系统杀掉，不是断言失败。借本机 Word、Excel 的测试串行跑，别拿故意弄坏的文件去问 Word。
- 两家的锁文件钉着旧版本，`[patch]` 指本机路径后要 `cargo update -p engine-core …` 才真的用上本机的包；Pith 的测试还要装着的 `engine` 不比编进来的旧。
- Word 列修订时一行、一格的字取法（`revisions::text_as`）和按段的看法不是一套，是有意的；`verify/track.rs` 的逐字看法也没并。

## 下一步

`ROADMAP.md`「以后」。开工前先问站主属于哪种程度。
