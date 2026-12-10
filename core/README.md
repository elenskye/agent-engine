# engine-core

agent-engine 各引擎共用的小库（纯 Rust，macOS、Linux 都能用）：工具清单的格式、自检、覆盖和导出，按名字调用（报价、确认、结果校验），`engine` 命令的接线（`command`），统一 find 的归一化、查询和命中，取消，花钱的规矩和共用账本（`spend`），段落的稳定编号（`stable_id`），起帮手进程（`process`），借本机 Office 的槽位（`office`，只在 Mac 上）；feature `encoding` 另有文字编码的识别，feature `regex` 另有 find 按正则找，feature `clean` 另有清理开发目录的 `engine-clean`。它自己没有工具，各引擎钉它的 tag 来做「给 Agent 的工具包」和 `<短名>_find`。

```toml
[dependencies]
engine-core = { git = "https://github.com/elenskye/agent-engine", tag = "v1.2.0" }
# 要认文字编码（txt、CSV）的：
# engine-core = { git = "https://github.com/elenskye/agent-engine", tag = "v1.2.0", features = ["encoding"] }
```

升级改 tag，回退改回上一个。接口见 [设计稿](docs/design.md)，照着抄的样子见 [examples/demo](examples/demo/main.rs)。

```rust
use engine_core::find::{Finder, Query, Source};

let page = "前認\n知後";
let mut finder = Finder::new(&Query::new("认知"));
finder.scan(page, Source::Text, |range| range);   // range：原文里的字节区间，引擎换成页码、行号……
let hit = &finder.finish().hits[0];
assert_eq!(&page[hit.location.clone()], "認\n知");
```

## 本机检查和试用

```bash
./scripts/check.sh core   # 在仓库根跑
cargo check --locked --target aarch64-unknown-linux-gnu --all-targets --features encoding,clean
cargo run --example demo -- tools
cargo run --example demo -- call demo_find '{"file":"examples/demo/sample.txt","query":"認知模型"}'
cargo run --example demo -- call demo_meter '{"units":2}'
```

最后一条只报价（退出码 3：`demo_meter` 的清单写了每次问）；加 `--yes` 并设 `ENGINE_KEY_DEMO_KEY=demo` 才模拟执行。

清理磁盘（根 `CLAUDE.md`「五」「清理」，在仓库根跑）：

```bash
./scripts/clean.sh            # 列出能清的，不动手
./scripts/clean.sh --round --yes
```

规则见根上的 `CLAUDE.md` 和本目录的 `CLAUDE.md`。
