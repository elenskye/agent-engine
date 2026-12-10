# core（engine-core）

各引擎共用的小库，模块见 `docs/design.md` 开头。它本身没有工具。根上的 `CLAUDE.md` 照样守，这里只写本库自己的。

- **用的人是别的引擎**：本库不写具体格式的工具；测试用 `examples/demo` 里的假引擎把全流程走一遍。
- **公共接口是各引擎的地基**：工具清单的字段、调用上下文、命中格式一改，所有引擎都要跟着改，同一轮改好、检查全过。改之前先在 `docs/design.md` 写清。
- **依赖要轻**：每个引擎都带上本库的依赖。只用纯 Rust 的库，不引 HTTP、异步运行时、Mac 框架；重的放进 feature；借系统程序（`osascript`、`open`）只经 `process` 起进程。
- **平台**：macOS 和 Linux 都要能编译、测试都要过（至少 `cargo check -p engine-core --target aarch64-unknown-linux-gnu --all-targets`）；`office` 不在 Mac 上报 `Unsupported`。
- **花钱和清理归本库**：`spend` 是所有引擎的花钱规矩（门槛只在这里改，改门槛是站主的事）；`clean` 是仓库的清理程序，`scripts/clean.sh` 调它。
- **检查**：`./scripts/check.sh core`（默认、`encoding`、`clean`、`regex` 四组）。
- 设计稿 `docs/design.md`，为什么 `docs/decisions.md`。
