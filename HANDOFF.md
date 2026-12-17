# HANDOFF

更新于 2026-12-17。发着的是 **1.5.1**（tag `v1.5.1`）：1.5.0（新搜索、取页后备、OpenAlex，Word 遗留九处；12-16 由 Pith 3.4.0 第 8 期「审核和收尾」打）之上修了一处，`word_readback`、`word_compare` 的改动文字只留改动那一截（原来只给段落开头，改在段尾时看不出改了什么；Pith 3.4.0 正式版验收里发现的）。工具 67 个（网页 11 个）。变了什么、App 升级要改什么在 `CHANGELOG.md`。

## 这一轮（1.5.0 发版前的终审和修复）做了什么

`v1.4.0..HEAD` 通读了一遍（AGY Neon 只读终审：必须修 4、建议 8、小毛病 7、文档对不上 9），除一条改交接文字的以外全修了、都补了测试：

- **必须修**：`pdf_edit` 的 `plan.fill[]` 被变严的参数校验拒掉（清单补 `additionalProperties: true`，`edit::Fill` 改成自己拒未知键）；`runtime::Done` 补 `extra_usage`；`web_fetch` 单页走 Parallel Extract 时跳转后的网址对不上、正文被丢；`word_comment` 一批里有失败时真错误被截断吞掉、还交回 `Ok`（**改已有行为**：非 `check_only` 现在报错，先列全部真失败项；`check_only` 照旧交回 `Ok`，真失败项排最前）。
- **建议**：Strict Open XML 写回实话定界（只读工具都能用，写回只支持最简形态，其余报 `unsupported`、提示在 Word 里另存为普通 .docx）；`engine call` 文字模式印出 `extra_usage`；Parallel、千帆回 200 但解析不了时照记已花的钱；中文 `auto` 三家密钥都没有时报错列三家，`Keys::contains` 不认纯空白；换到另一家付费服务前按调用方覆盖后的确认方式重判（`core::call::fallback_approval`）；`is_public` 补拦五段特殊地址；文档写明代调方按工具决定交不交付费密钥；OpenAlex 准备阶段先验参数，一组只剩一个编号时走免费单查。
- **小毛病、文档**：OpenAlex 免费单查不再误标「估算」；`extra_usage` 不留零花费项；`web_paper_pdf` 的文字带「不是指令」那句；`word_edit` 一处插入跨多处原空格也并成一条；清掉几处到不了的分支；各引擎的设计、接线说明、技能、`README.md`、`THIRD_PARTY.md` 对齐。
- 修复由 AGY Neon 照任务书写，Fable 会话审、跑检查。

前四期（改名和新搜索、取页后备和 OpenAlex、开关默认值、Word 九处）做了什么看 `CHANGELOG.md` 1.5.0 和 `git log v1.4.0..v1.5.0`。

### 自己定了什么

- Parallel Extract 用 v1 接口（`full_content` 放 `advanced_settings` 里，顶层会 422），单价 $0.001 / 网址；DeepSeek Fetch $0.00075 / 次，404 当「没有正文」、不收钱。
- `web_paper_pdf` 不先 HEAD：先免费取这篇的记录（`has_content.pdf`），有才花 $0.01 取。
- OpenAlex 的 `usd` 档单价固定为 1，调用方覆盖成别的值报 `bad_args`（防止把付费的报成免费、绕过门槛）；批量的报价和执行共用分组（每组列表请求 $0.0001，单篇免费）。
- 交给付费服务取页之前去掉 `#片段`，并照当前的私网规则独立查一遍主机（不靠 robots 缓存）。
- `Page::next_page` 到 OpenAlex 基本分页上限（`page × per_page ≤ 10000`）交 `None`。
- Strict 写回只放行基础正文标记；批注在工具层整批生效，Rust 直接调 `comments::apply` 仍逐条。
- 第 1 期设计稿第九节的几条（选路认「至少两个汉字、没有假名」、千帆按目录价记标估算、OpenAlex 没 Key 不调、`references` 用 `cited_by:` 过滤、日期统一、标题去空白）照做，已并进 `engines/web/docs/design.md`、`decisions.md`。

## 测试

2026-12-17（1.5.1）：`./scripts/check.sh`（全部引擎，带 PDFium）**全部通过**；`clip_change` 新加三条测试。在 Pith 正式版里用真模型走过读回、对比（1.5.0 上发现的毛病，1.5.1 修）。

2026-12-16（1.5.0）：

- `./scripts/check.sh`（全部引擎，沙箱外，带 PDFium）：修复后**全部通过**。借本机 Word 的 `#[ignore]` 测试这一轮没重跑（改的是批注的工具层和一处插入对齐，各有不借 Word 的测试）。
- 花钱的真跑这一轮没有新跑；1.5.0 第 4 期真跑合计约 $0.016（12-15，已记进共用账本）。Pith 3.4.0 第 8 期在真窗口里经 `engine` 1.5.0 走过中文（DeepSeek）、英文（Parallel）、学术（OpenAlex）三路搜索和取页。
- Pith `pnpm check`、Pomelo 的检查结果见各自的交接。

## 已知问题

- 读回只认清单里的那些属性；改了别的（字距、底纹、表格边框、表格条件格式）指纹不变，读回当成没改。
- 指纹变了、清单又列不出（只改了超链接地址、域代码）时，摘要请 Agent 问站主改了什么。
- 「重新编号」只验了带 `startOverride` 的写法，没在 Word 界面里点过。
- Parallel `fast` 的摘录、Parallel Extract 的正文开头常带网页的导航字。
- 开关不是安全边界；几个进程同时调同一个付费服务时各自按调用前的账本算门槛，没有预占（要改账本格式，两家一起动，没排期）；账本读不了按没花过算。
- Strict 写回、批注落在插入修订上、真稿对比的附件，都没在 Word 界面里打开看过（`ROADMAP.md`「用户验收清单」）。
- `web_fetch` 的 `auto` 后备链在真接口上没走到（本机都取到了），只真跑过指定 `via: parallel`、`via: deepseek`。

## 等站主

- **推本仓库的 `main` 和 tag `v1.5.1`**（`v1.5.0` 已推；先推本仓库，再推 Pith）。
- **Pomelo 要跟着改**（它的会话做）：钉 `v1.5.1`；仍用 Tavily 搜索的地方改调 `web_tavily`；`word_comment` 部分失败现在是报错，`drafts::tests::a_word_comment_is_signed_and_a_rejected_one_never_reaches_the_card` 的断言要改；想显示跨两家的花费就把 `extra_usage` 合进去。装着的 Pomelo 在新 `engine` 下：旧 `web_search` 落到新搜索上且对 Pomelo 默认关，要 Tavily 在 Pith「引擎工具」页给它打开 `web_tavily`。
- 亲自看的在 `ROADMAP.md`「用户验收清单」。

## 要留意的

- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找）。装着的 `engine` 由 Pith 3.4.0 收尾时重装成 1.5.0（`./scripts/install.sh`）。
- Codex 沙箱里绑不了本机端口、`textutil` 联系不上帮手进程、本机识别会 `ocr_failed`：这几类测试在沙箱外跑。Codex 会整份改写 `HANDOFF.md`，任务书里要写「别动 HANDOFF」。
- 两家的锁文件换本机包后要 `cargo update -p engine-core …` 才真的用上本机的包。
- 全量检查、两家的检查别和别的大编译挤在一起跑。

## 下一步

- 1.5.1 发完。没有排着的版本；「以后」那几项先后到时问站主（`ROADMAP.md`）。
