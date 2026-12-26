# engine-core

agent-engine 各引擎共用的小库（纯 Rust，macOS、Linux 都能用）：工具清单、按名字调用、`engine` 命令的骨架、统一 find、取消、花钱的规矩和共用账本、段落的稳定编号、起帮手进程、借本机 Office；feature `encoding` 认文字编码，`regex` 让 find 按正则找，`opc` 读写 Office 文件的 zip 包，`clean` 是清理开发目录的 `engine-clean`。它自己没有工具，仓库里各引擎用它做工具包和 `<短名>_find`；仓库外的调用方钉仓库的 tag：

```toml
[dependencies]
engine-core = { git = "https://github.com/elenskye/agent-engine", tag = "v<版本>" }
# 要认文字编码（txt、CSV）的加 features = ["encoding"]
```

接口见 [设计稿](docs/design.md)，为什么见 [决定](docs/decisions.md)，照着抄的样子见 [examples/demo](examples/demo/main.rs)。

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
cd core                   # 下面几条在这里跑
cargo run --example demo -- tools
cargo run --example demo -- call demo_find '{"file":"examples/demo/sample.txt","query":"認知模型"}'
cargo run --example demo -- call demo_meter '{"units":2}'
```

最后一条只报价（退出码 3）；加 `--yes`，再用 `--context <文件>` 交 `{"keys":{"demo_key":"demo"}}` 才模拟执行。
