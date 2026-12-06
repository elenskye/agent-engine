# CHANGELOG

## 1.1.0（2026-12-06）

Excel 引擎能改、能建、能排版、能画图（三期，`ROADMAP.md`「1.1.0」）。别的引擎没变。做法见 `engines/excel/docs/design.md` §7，范围和定下的事见 `engines/excel/docs/decisions/0007`–`0012`。

- **新工具**（都在本机跑、不花钱、不用确认；改文件的只交回新文件的字节，写出后用另一种读法独立核对，不过就不交）：
  - `excel_edit`：改格子、增删行、增删列（.xlsx、.xlsm、CSV、TSV）。位置都按改之前读到的写；一批有一处被拒绝整批不交文件；同一张表一批里不能既增删行又增删列。
  - `excel_create`：新建 .xlsx。
  - `excel_sheet`：工作表的增、删、改名、挪动、隐藏 / 取消隐藏、复制。改名时公式、名称、图表里的表名跟着改；要删的表被别处用到就拒绝并列出是哪几处。
  - `excel_format`：数字格式、字体、底色、对齐、换行、边框、列宽、行高、冻结窗格。
  - `excel_chart`：列出图表；新建柱 / 条 / 折线 / 饼；改标题、数据、类型；删图。
- **读**：`excel_outline` 列出表格对象和透视表；`excel_read` 新参数 `table`（按表格对象或透视表的名字读，`where` 只算数据行）。
- **行为变了**：有图表、图片、表格对象的表能增删行列了（图表的数据范围和位置、表格对象的范围跟着移）；删行列碰到条件格式、数据验证、超链接时照 Excel 缩小或去掉它们并提醒，不再整条拒绝；公式里的小写引用（`sum(a2:a4)`）也跟着挪；概况里图表、表格对象不再算「只能改格子」。透视表仍挡增删行列。
- **新的错误种类**：`csv_no_format`（CSV 存不了格式）、`no_table`（没有这个表格对象或透视表）。`Error` 是 `#[non_exhaustive]`。
- **Rust 接口**：新模块 `engine_excel::{edit, format, sheets, chart}`，`Book::tables()`、`Book::pivots()`，`TableInfo`、`PivotInfo`、`PivotSource`；`Read` 多一项 `table`；`SheetOutline` 多 `tables`、`pivots`。
- 和 Pomelo 旧写法的对照：删行时条件格式的公式照 Excel 改正（旧的写成 `#REF!`），这一处不再逐字节一样，记在 `engines/excel/tests/fixtures/edit/README.md`。

### App 升级要改什么

- 两个 App 都只经 `engine` 用 Excel 工具：重装 `engine`（`./scripts/install.sh`）就有 `excel_edit`、`excel_create`、`excel_sheet`、`excel_format`、`excel_chart`。Pith 的 Agent 下一段对话就能用；Pomelo 的柚子不给会出新文件的工具，不受影响。要换掉 Pomelo 自己的 `youzi/excel.rs`，照 `engines/excel/docs/toolkit.md`「两家怎么接」。
- 提示词、测试里写着「有图表 / 表格对象的表不能增删行」的要跟着改。
- `Cargo.toml` 钉的 tag 换成 `v1.1.0`（engine-core、engine-pdf 的接口没变）。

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
