# HANDOFF

更新于 2026-12-15。发着的是 **1.4.0**（tag `v1.4.0`）；`main` 上的 **1.5.0**（新搜索和 OpenAlex，跟 Pith 3.4.0）四期都做完，**不打 tag**：`CHANGELOG.md` 和 tag `v1.5.0` 留给 Pith 3.4.0 第 8 期「审核和收尾」。工具 67 个（网页 11 个）。

## 这一轮（1.5.0 第 3、4 期）做了什么

- **第 3 期 取页后备和 OpenAlex**（工具 63 → 67）：
  - `web_fetch` 的 `via` 加 `parallel`、`deepseek`；`auto` 本机没成时：交了 Tavily 密钥只用 Tavily，没交时 Parallel Extract → DeepSeek Fetch → App 的后备。换到别家前用那家的账本再判断门槛；每家实花记进自己的账本。清单加 `rates`。
  - OpenAlex 四个工具 `web_paper`、`web_papers`、`web_citations`、`web_paper_pdf`；公开的 Rust 接口 `engine_web::openalex::Client`（Pith 的文献补全、引用线直接链它）。按回复头 `x-ratelimit-cost-usd` 记账，`openalex-ledger.jsonl`。
  - core：`Output`、`ToolError` 加 `extra_usage`（一次调用跨几家付费服务时，第一家照旧在 `usage`），`engine call` 的 JSON 回复非空时带它，调用日志和用量统计按整次合计；CLI 装密钥时跳过空白值。
  - 文档：`engines/web/docs/design.md` §7、§16，`toolkit.md`、`decisions.md`、`README.md`、`CLAUDE.md`、`skills/engine-web/SKILL.md`；设计稿 `docs/plans/web.md` 全部并进后删掉。
- **第 4 期 开关、Word 遗留、验收**：
  - 默认开关（`cli/src/defaults.rs`、`core/docs/design.md` §14.2）：Pith 原来整个网页引擎关，改成只关 `web_tavily`、`web_crawl`、`web_map`；Pomelo 再关 OpenAlex 四个；外部 Agent 照「花钱的全关」。
  - Word 九处（Pith「留给后面的」那一行，站主 12-15 定并进）：Strict Open XML 能读，简单的改完交回常规写法、复杂的报 `unsupported`；`word_compare` 在重庆大学那对真稿上出文件（862 条修订，接受、拒绝两头都核对过）；修订清单带前后各 8 字、空白显示成 ␣ ⇥ ↵；`word_read` 批注按编号排；`word_comment` 一批有失败就整批不出文件（同名能重试）、批注能落在插入修订的字上；`word_edit` 一处插入不再被原文空格拆成两条；`word_readback` 两份一样时不再猜「打开又保存过」。
  - **改已有行为**：core 的参数校验遇到清单外的键报 `bad_args`、列出能用的参数（所有工具；写了 `additionalProperties: true` 的对象放行）。两家塞进参数的键都在清单里，检查都过。
  - Pith（提交 `ebf8f8c`）：一条开关测试跟着新默认值改（见「测试」）。
  - Pomelo（提交 `7a7d423`，算进它还没装的 2.1.3）：工具快照 `real_keys.txt`（多了四个 OpenAlex 工具、`web_fetch` 的两个 `via`）、`Cargo.lock`、它的交接一句。
- 实现由 Codex（Sol 6.2 High）照任务书写，第 3 期另请 Codex Astra 6.3 Medium 做了一次架构审查（必须修 6、建议 5、小毛病 2，全修了、都补了测试）；我审、改、跑检查和验收。

- **Pith 3.4.0 第 1 期顺手加的**（12-15）：`engine_web::openalex::Work` 加 `referenced_works`（参考文献的 `W…` 编号，去前缀、去重，`#[serde(skip)]` 不进工具结果），Pith 画论文间引用的线用；`./scripts/check.sh web` 过。

### 自己定了什么

- Parallel Extract 用 v1 接口（`full_content` 放 `advanced_settings` 里，顶层会 422），单价 $0.001 / 网址；DeepSeek Fetch $0.00075 / 次，404 当「没有正文」、不收钱。
- `web_paper_pdf` 不先 HEAD：先免费取这篇的记录（`has_content.pdf`），有才花 $0.01 取。
- OpenAlex 的 `usd` 档单价固定为 1，调用方覆盖成别的值报 `bad_args`（防止把付费的报成免费、绕过门槛）；批量的报价和执行共用分组（每组列表请求 $0.0001，单篇免费）。
- 交给付费服务取页之前去掉 `#片段`，并照当前的私网规则独立查一遍主机（不靠 robots 缓存）。
- `Page::next_page` 到 OpenAlex 基本分页上限（`page × per_page ≤ 10000`）交 `None`。
- Strict 写回只放行基础正文标记；批注在工具层整批生效，Rust 直接调 `comments::apply` 仍逐条。
- 第 1 期设计稿第九节的几条（选路认「至少两个汉字、没有假名」、千帆按目录价记标估算、OpenAlex 没 Key 不调、`references` 用 `cited_by:` 过滤、日期统一、标题去空白）照做，已并进 `engines/web/docs/design.md`、`decisions.md`。

### 留给审核看的

- `extra_usage` 是 core 公共接口的新字段：两家 App 目前只读 `usage`，跨两家取页时 App 显示的花费偏少（账本和调用日志是对的）。Pith 3.4.0 接新搜索时要不要读它，审核时定。
- 参数变严以后，钉 1.5.0 的 App 若有别的路径往参数里塞清单外的键会直接报错；两家的检查都过了，但只覆盖测试走到的路径。
- Strict 写回、批注落在插入修订上、真稿对比的附件，都没在 Word 界面里打开看过（有没有修复提示、显示对不对）：写进了 `ROADMAP.md`「用户验收清单」。
- `web_fetch` 的 `auto` 后备链在真接口上没走到（本机都取到了），只真跑了指定 `via: parallel`、`via: deepseek`；链条靠模拟服务的测试。

## 测试

2026-12-15：

- `./scripts/check.sh`（全部引擎，沙箱外，带 PDFium）：第 3 期提交前、Word 修复后各跑一遍，**全部通过**。默认开关改后 `cargo test -p engine-cli`、`cargo clippy -p engine-cli --all-targets -- -D warnings` 过。
- 真跑（release 的 `engine` 1.5.0，临时底，`caller: pith`）：`web_fetch` 指定 Parallel（两个网址一个连不上，只收 1 个 $0.001）、指定 DeepSeek（$0.00075）；`web_paper` 单篇 $0、三篇混着给（一篇没找到，列在最后）$0.0002；`web_papers` $0.001；`web_citations` 两个方向各 $0.0001；`web_paper_pdf` 686 KB $0.01。账本合计和 `engine usage` 一致。另：抓接口回复样子直接调了一次（$0.003）。**这一轮合计约 $0.016**，已记进共用账本。
- Pomelo `pnpm check`（`ENGINE_BIN=<本仓库>/target/release/engine`）：全过，Rust 831 条。
- Pith `pnpm check`、`cargo clippy --workspace --all-targets -- -D warnings`（同上 `ENGINE_BIN`；Pith 还钉 `v1.4.0`，只有经 `engine` 命令的测试用到新版）：全过，Rust 826 条。先挂了一条 `engine_defaults_match_pith_3_0`（还按「网页全关」写），改成照引擎报的 Pith 默认开关叠 `app_allows` 算，新旧 `engine` 都过（Pith 提交 `ebf8f8c`，算进 3.4.0；Pith 的 `HANDOFF.md`、`ROADMAP.md` 有别人没提交的改动，没动，这一条没写进 Pith 的交接）。

## 已知问题

- 读回只认清单里的那些属性；改了别的（字距、底纹、表格边框、表格条件格式）指纹不变，读回当成没改。
- 指纹变了、清单又列不出（只改了超链接地址、域代码）时，摘要请 Agent 问站主改了什么。
- 「重新编号」只验了带 `startOverride` 的写法，没在 Word 界面里点过。
- Parallel `fast` 的摘录、Parallel Extract 的正文开头常带网页的导航字。
- 开关不是安全边界；几个进程同时调同一个付费服务时各自按调用前的账本算门槛，没有预占。

## 等站主

- **推本仓库的 `main`**（`v1.4.0` 没推的话一起；先推本仓库，再推 Pith、Pomelo）。
- 开关文件里站主若给某个调用方开过旧的 `web_search`（Tavily），现在落到新 `web_search` 上；要 Tavily 的话在 Pith「引擎工具」页给那一家打开 `web_tavily`。
- 亲自看的在 `ROADMAP.md`「用户验收清单」。

## 要留意的

- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找）。**装着的 `engine` 还是 1.4.0**，这一轮没重装（Pith、Pomelo 的正式版都还读它）。
- Codex 沙箱里绑不了本机端口、`textutil` 联系不上帮手进程、本机识别会 `ocr_failed`：这几类测试在沙箱外跑。Codex 会整份改写 `HANDOFF.md`，任务书里要写「别动 HANDOFF」。
- 两家的锁文件换本机包后要 `cargo update -p engine-core …` 才真的用上本机的包。
- 全量检查、两家的检查别和别的大编译挤在一起跑。

## 下一步

- 1.5.0 的开发做完。接下来是 Pith 3.4.0 第 1 期（联网：按中文、英文、学术选路，接 OpenAlex）；引擎这边等第 8 期「审核和收尾」打 `v1.5.0`、写 `CHANGELOG.md`。
