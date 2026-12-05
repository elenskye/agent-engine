# CHANGELOG

## 1.0.1（2026-12-03）

审核 1.0.0 以后修的，都在 App 调 `engine` 的那一层（engine-core `runtime`）和文档；工具清单没变。

- **App 升级要改什么**：`runtime::Context.read` 从 `Option<Vec<PathBuf>>` 改成 `Vec<PathBuf>`，总是交过去，空着就是一份文件都不让读（以前忘了填等于整块盘都能读）。`Manifest` 多一项 `skipped`，不再能直接 `Deserialize`，用 `Manifest::parse`。
- 清单里某个工具读不懂（装着的 `engine` 比 App 编进来的新）：只跳过它，不再让整份清单作废。
- 问版本、读清单 15 秒没回应就结束它；以前卡住的 `engine` 会一直拖住 App。
- 叫停以后被强行结束的调用交回 `cancelled`，不再是「没有交回结果」。
- `Engine::find` 只认能执行的文件。
- `engine call --out <文件夹>`：文件夹里已有同名的附件时，新的名字后面加 `-2`、`-3`；以前工具跑完了才报错、白跑一次。
- 文档：旧的各引擎仓库地址换成本仓库的（`core/docs/design.md`、Word 的三份 schema、网页核对用的网址）；各引擎 `0001`、PDF `0002` 开头写明分工和引用方式以根 `CLAUDE.md` 为准；`engine-word` 的说明里 `word_format` 的 `spec` 写成对象。
- 测试：engine-web 的 SOCKS 代理测试不再因为端口被同时在跑的测试拿去用而偶尔不过。
- Claude Code 的开工钩子（清 `target/`）从 `.claude/settings.json` 挪到不进 Git 的 `.claude/settings.local.json`：公开仓库的访客打开不会自动跑。

## 1.0.0（2026-12-02）

八个引擎仓库合成一个 Cargo 工作区，一个版本号。各包从这些版本合过来，公共接口和工具清单都没变（Word 多了 `word_math`）：

| 包 | 原来的版本 | 变了什么 |
| --- | --- | --- |
| engine-core | v0.5.1 | `clean::plan` 也找工作区各包（`core/`、`engines/*/`）里可重装的输出 |
| engine-pdf | v1.0.3 | 移出阅读器网页套件 `web/` 和试用页 `examples/studio`；PDFium 静态库挪到 `local/pdf/pdfium/` |
| engine-web | v0.6.1 | 修：网页前 4 KB 的末尾落在多字节字符中间时 `web_extract` 读文件崩溃（找存网页时写的原网址那一步） |
| engine-word | v0.5.0 第 2 期 | 新工具 `word_math`（只读：正文、表格、文本框里的公式读成 LaTeX，带编号、独立 / 行内）；`word_read` 段说明带 LaTeX，MathType 这类嵌入对象不再算图片；新模块 `engine_word::math`、`patch` |
| engine-txt | v0.4.1 | — |
| engine-excel | v0.2.2 | — |

- **`engine` 命令**（新包 `engine-cli`，`cli/`）：一个命令管全部工具，`./scripts/install.sh` 装到 `~/.local/bin/engine`。`list`、`describe`、`call`（默认打印文字，`--json` 整个结果；`@文件` 交长参数；太长的全文落文件；`--progress`；Ctrl-C / SIGTERM 取消）、`tools`（全部清单，带版本和编进去的能力）、`skills <文件夹>`、`version`。调用方用 `--context`（文件或标准输入）交名字、密钥、允许读的文件、附件文件夹、账本、单价、清单的覆盖、网页的设置（`core/docs/design.md` §4.1）。**密钥只从 context 来，不读环境变量。**
- **App 调 `engine` 的客户端**（engine-core `runtime`）：找 `engine`、读清单、起 `engine call --json --context -`、收附件、问过再调、取消（`core/docs/design.md` §4.2）。Pith、Pomelo 都用它。
- 各引擎自己的命令行（`engine-pdf`、`engine-web`、`engine-word`、`engine-txt`、`engine-excel`）拿掉了，用 `engine`。engine-core 加 `call::Kit`（几套工具包放在一起）、`command`（`engine` 的骨架），`cli::write_attachments` 公开；`cli::run`、`LocalHost` 照旧，给测试用。
- **给 Agent 的说明**：`skills/engine-<引擎>/SKILL.md`，本仓库的 `.claude/skills`、`.agents/skills` 链过去。
- 最低 Rust 版本统一成 1.88；包的例子改了名，免得在工作区里重名（`<引擎>_samples`、`pdf_probe`、`txt_probe`）。
- 许可证 MIT。

### App 升级要改什么

- `Cargo.toml` 里每个引擎换成 `{ git = "https://github.com/elenskye/agent-engine", tag = "v1.0.0", … }`，包名、feature、代码里的 `engine_pdf::` 都不变。只引用一个 tag。
- PDFium 的克隆脚本改指 `local/pdf/pdfium/`。
- PDF 阅读器网页套件由 Pith 保存。Pomelo 只接引擎工具和 Rust 接口，无需保存这套网页。
- 模型用的工具改走 `engine`：启动时 `engine tools --context -` 读清单（覆盖照样交），调用时 `engine call <工具> '<JSON>' --json --context -`，context 里交 `app`、`keys`、`read`、`out`、`ledger`、`overrides`、`web.seen_urls`；要问的（退出码 3）问过用户再加 `--yes`。`engine version --json` 看版本和能力，没装或太旧时不给模型这些工具。
