# HANDOFF

更新于 2026-12-15。发着的是 **1.4.0**（tag `v1.4.0`）。`main` 上的 **1.5.0 第 3 期**已按审查报告修复，工作区改动待复核。工具总数 67，其中网页工具 11 个。

## 这一轮做了什么

- `web_fetch` 加 Parallel Extract 和 DeepSeek Fetch。Tavily 有密钥时是唯一的付费后备。其余情况下依次试有密钥的 Parallel 和 DeepSeek，最后可交 App。批量保留逐页结果，分别按服务记账。实现和清单在 `engines/web/src/tools/fetch.rs`、`src/{parallel,deepseek,search_service}.rs` 和 `tools/web_fetch.json`。
- OpenAlex 四个工具支持查论文、搜索、引用和 PDF 附件。`engines/web/src/openalex.rs` 公开同步的 `Client`，工具层在 `src/tools/openalex.rs`，四份草案已移入正式清单。实际费用走 `openalex-ledger.jsonl`。文档见网页引擎设计 §7、§16 和接线说明。
- 审查修复涵盖报价门槛、多服务费用合计、后备网址和私网检查、取页失败说明、OpenAlex 分页、年份及 PDF 中断计费。改动和逐项测试见 `local/tmp/p3-fix-report.md`。
- Phase 2 已完成搜索改名和按语言选路，提交为 `c5869d1`。这轮按任务书留在工作区。

### 自己定了什么

- 跨服务取页仍按服务分别记账。首条用量沿用 `usage`，其余放在 `extra_usage`，调用日志和统计加总费用。OpenAlex 每组列表请求报 $0.0001，单查免费，美元单价固定为 1。
- Parallel 有计量数据就记账，缺少用量时按成功交回正文的页数估算。OpenAlex 收头后读体失败也保留已收到的费用。外部后备独立解析目标主机，本机抓取的代理设置继续用于本机抓取。
- PDF 按论文记录判断是否可取，下载用记录里的 OpenAlex 内容网址，沿用网页引擎 50 MB 的硬上限。单篇查询未命中时在结果末尾列出标识符，引用查询缺中心论文时报告 `not_found`。

## 测试

- `cargo test -p engine-web --all-features` 跳过 10 条依赖本机端口的用例后，231 条通过，另有 6 条原本忽略。新增取页和 OpenAlex 用例使用模拟服务。
- `cargo test -p engine-cli` 跳过沙箱内报 `ocr_failed` 的现有 OCR 用例后，20 条通过。`cargo test -p engine-core` 的 76 条通过。
- `cargo test --workspace --exclude engine-pdf` 另遇三个 Word 旧格式用例因沙箱限制无法借 `textutil` 生成样本，沙箱外复跑未获执行批准。过滤这些用例及上述端口和 OCR 用例后，工作区 768 条通过。
- PDF fake 测试编译通过。`cargo clippy --workspace --all-targets -- -D warnings`、网页全特性 Clippy、`cargo fmt --check`、`git diff --check` 通过。完整命令及过滤项见 `local/tmp/p3-fix-report.md`。全量 `./scripts/check.sh` 和真实服务验收留给沙箱外。

## 已知问题

- 读回只认清单里的那些属性；改了别的（字距、底纹、表格边框、表格条件格式）指纹不变，读回当成没改。
- 指纹变了、清单又列不出（只改了超链接地址、域代码）时，摘要请 Agent 问站主改了什么。
- 「重新编号」只验了带 `startOverride` 的写法，没在 Word 界面里点过（`ROADMAP.md`「用户验收清单」）。
- Parallel `fast` 的摘录开头常带网页的导航字（`basic` 干净些）。
- 开关不是安全边界；几个进程同时调同一个付费服务时各自按调用前的账本算门槛，没有预占。

## 等站主

- **推本仓库的 `main` 和 tag `v1.4.0`**（还没推的话；先推本仓库，Pith 再推）。
- 开关文件里站主若给某个调用方开过旧的 `web_search`（Tavily），现在落到新 `web_search` 上；要 Tavily 的话在 Pith「引擎工具」页给那一家打开 `web_tavily`。
- 亲自看的在 `ROADMAP.md`「用户验收清单」。

## 要留意的

- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找）。**装着的 `engine` 还是 1.4.0**，这一轮没重装（Pith、Pomelo 的正式版都还读它）。
- Codex 沙箱里绑不了本机端口（`tests/ureq.rs` 四条）、本机识别会 `ocr_failed`：这几条在沙箱外跑。
- 两家的锁文件换本机包后要 `cargo update -p engine-core …` 才真的用上本机的包。
- 全量检查、两家的检查别和别的大编译挤在一起跑。

## 下一步

- **第 4 期**按 `ROADMAP.md` 调整工具默认开关、实测和发版。等站主审核第 3 期后开始。
