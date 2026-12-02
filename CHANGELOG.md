# CHANGELOG

## 1.0.0（2026-12-02）

八个引擎仓库合成一个 Cargo 工作区，一个版本号。各包从这些版本合过来，公共接口和工具清单都没变（Word 多了 `word_math`）：

| 包 | 原来的版本 | 变了什么 |
| --- | --- | --- |
| engine-core | v0.5.1 | `clean::plan` 也找工作区各包（`core/`、`engines/*/`）里可重装的输出 |
| engine-pdf | v1.0.3 | 不再带阅读器网页套件 `web/`（Pith、Pomelo 各存一份）和试用页 `examples/studio`；PDFium 静态库挪到 `local/pdf/pdfium/` |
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
- PDF 阅读器网页套件不再从引擎同步，存一份在 App 里。
- 模型用的工具改走 `engine`：启动时 `engine tools --context -` 读清单（覆盖照样交），调用时 `engine call <工具> '<JSON>' --json --context -`，context 里交 `app`、`keys`、`read`、`out`、`ledger`、`overrides`、`web.seen_urls`；要问的（退出码 3）问过用户再加 `--yes`。`engine version --json` 看版本和能力，没装或太旧时不给模型这些工具。
