# engine-ppt

给 Agent 用的演示文稿引擎（Rust 库）：读、找 PowerPoint 文稿，照模板（自带一份默认的）新建，改已有 .pptx 且只动点到的地方，读回用户改过什么，借本机 PowerPoint、Keynote 读 .ppt 和 .key、出页图。全部在本机；.ppt 里外链的图可能由 PowerPoint 自己去取。

## 引用

```toml
engine-ppt = { git = "https://github.com/elenskye/agent-engine", tag = "v<版本>" }
```

给 Agent 的工具见 `docs/toolkit.md`，设计 `docs/design.md`，为什么 `docs/decisions.md`。Rust 入口是 `Document::open`、`Document::read`、`Document::find`、`template::info`、`edit::create`、`edit::edit`、`edit::change`、`edit::chart`、`check::check`、`readback::{run, fingerprint, same_content}`。

## 样本

```sh
cargo run -p engine-ppt --features samples --example ppt_samples
cargo test -p engine-ppt --features samples
```

代码生成样本在 `samples/out/`，真实文稿副本在仓库根的 `local/ppt/`。
