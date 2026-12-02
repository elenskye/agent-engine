# 0002 engine-core 发 tag 前，Cancel 和 Source 先放占位

> 2026-11-27 已换：engine-core 发了 `v0.2.0`，`src/cancel.rs` 删掉，根上 `pub use engine_core::{Cancel, Cancelled}` 和 `engine_core::find::Source`。

2026-11-27 站主定（提问）。

- `Unit.source` 要用 engine-core 的 `Source`，`Options.cancel` 要用它的 `Cancel`；engine-core v0.2.0 还没发 tag。
- 做法：在 `src/cancel.rs` 里放和 engine-core 设计稿（§5.3、§6）一模一样的 `Cancel`（`Arc<AtomicBool>`，`cancel`、`is_cancelled`、`check`）、`Cancelled`、`Source`（`Text`、`Ocr`）。
- v0.2.0 Phase 5 钉上 engine-core 的 tag 后，`src/cancel.rs` 换成 `pub use engine_core::{Cancel, Cancelled, Source}`；`engine_txt::Cancel` 这些名字不变，调用方不用改。
- 没选的：Phase 1、2 不带这两个类型（Phase 5 要改公共接口，长文件在那之前取消不了）；按路径依赖本机 engine-core 的 main（违反「钉 tag」，它的改动会直接弄坏本引擎）。
