# HANDOFF

更新于 2026-12-18。发着的是 **1.5.2**（tag `v1.5.2`）：工具规范和给模型的瘦身。**不改任何已有工具的名字、参数、行为**；工具 67 个。变了什么、App 升级要改什么在 `CHANGELOG.md`。

## 这一轮（1.5.2）做了什么

三家（Pomelo、Pith、引擎）一起做的「工具瘦身」里引擎的那一份：

- **工具规范** `docs/tool-spec.md`（新，正本）：三层披露（目录行 / 定义 / 细则）、估算口径、常驻和按需、单件预算和豁免名单、「加载」工具的语义、合并规则、套话只写一处、新增工具的清单。根 `CLAUDE.md`「工具包」指过去；为什么这样定在 `docs/decisions.md`「工具规范」。**以后新增、改工具都先对一遍它。**
- **目录行**：`ToolSpec` 加可选项 `summary`（≤ 30 字，一句「什么时候要用它」），67 件各写了一句；`engine_core::tool::index` 出目录文字，`engine tools --index` 印同一份（走调用方开关）。App 的「加载」工具拿它当目录。
- **估算** `engine_core::tool::estimate` / `definition_estimate`：三家算预算用同一个口径（不是分词，只用来比大小、守预算）。
- **给模型的 Schema 机械压缩** `schema::slim`（`overrides::to_anthropic`、`to_openai` 自动过；另有公开入口 `overrides::slim_params`）：去掉空数组、空字符串的默认值，去掉 ≥ 16384 的上限，同一件里同名同说明的参数只留第一处说明。`engine tools` 的 JSON、`describe`、参数校验、示例都不变。
- **自检**（`cli/tests`，全家一起算）：每件有 summary；压缩后单件 ≤ 1000 token，超的等于豁免名单；目录 ≤ 2200 token；压缩后总量不涨。
- 实现由 Codex Sol High 照任务书写，设计经 Codex Astra Medium 审过一次，Fable 会话写规范、审 diff、跑检查。

### 量出来的

- 目录：67 行、约 1510 token。
- 给模型的短版定义合计：37,796 → 35,928（省 4.9%）。**机械压缩省得不多**（Schema 的体积主要在结构本身），省上下文的主力是 App 那边的按需加载。
- 豁免名单七件（压缩后仍 > 1000）：`pdf_edit` 2798、`excel_format` 2596、`excel_chart` 2245、`excel_table` 1924、`excel_edit` 1881、`word_ref` 1311、`word_table` 1201。只许减不许加。

### 自己定了什么

- `summary` 上限 30 字、常驻单件 500、按需单件 1000（Astra 审查后由 40 / 400 调的）。
- `slim` 只去「去了不改变意思」的：布尔和数字的默认值留着（`recalc=false`、`limit=1000` 有意义）。
- 重的七件这一版只机械压缩、不拆（站主 12-18 定），进豁免名单；再瘦排在 `ROADMAP.md`「以后」。

## 测试

2026-12-18（1.5.2）：`./scripts/check.sh`（全部引擎，沙箱外，带 PDFium）**全部通过**（385 组测试结果全 ok）。没有新的花钱真跑。Pomelo、Pith 的检查结果见各自的交接。

## 已知问题

- 读回只认清单里的那些属性；改了别的（字距、底纹、表格边框、表格条件格式）指纹不变，读回当成没改。
- 指纹变了、清单又列不出（只改了超链接地址、域代码）时，摘要请 Agent 问站主改了什么。
- 「重新编号」只验了带 `startOverride` 的写法，没在 Word 界面里点过。
- Parallel `fast` 的摘录、Parallel Extract 的正文开头常带网页的导航字。
- 开关不是安全边界；几个进程同时调同一个付费服务时各自按调用前的账本算门槛，没有预占（要改账本格式，两家一起动，没排期）；账本读不了按没花过算。
- Strict 写回、批注落在插入修订上、真稿对比的附件，都没在 Word 界面里打开看过（`ROADMAP.md`「用户验收清单」）。
- `web_fetch` 的 `auto` 后备链在真接口上没走到（本机都取到了），只真跑过指定 `via: parallel`、`via: deepseek`。

## 等站主

- **推本仓库的 `main` 和 tag `v1.5.2`**（`v1.5.1` 已推）。先推本仓库，再推 Pomelo、Pith：两家这一轮先用 `[patch]` 指本机路径提交，推了之后换回钉 `v1.5.2` 再装正式版。
- 亲自看的在 `ROADMAP.md`「用户验收清单」。

## 要留意的

- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找）。装着的 `engine` 这一轮重装成 1.5.2（`./scripts/install.sh`）。
- Codex 沙箱里绑不了本机端口、`textutil` 联系不上帮手进程、本机识别会 `ocr_failed`：这几类测试在沙箱外跑。Codex 会整份改写 `HANDOFF.md`，任务书里要写「别动 HANDOFF」。
- 两家的锁文件换本机包后要 `cargo update -p engine-core …` 才真的用上本机的包。
- 全量检查、两家的检查别和别的大编译挤在一起跑。
- Codex 沙箱里别跑 `pnpm install`、`pnpm exec`、`npx`（会去下载、把 App 的 `node_modules` 弄空）；任务书里写明用 `node_modules/.bin/` 下的命令。

## 下一步

- 1.5.2 发完。没有排着的版本；「以后」那几项（重工具再瘦、各家原生的延迟加载等）先后到时问站主（`ROADMAP.md`）。
