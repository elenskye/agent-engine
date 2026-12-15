# 1.5.0 网页引擎：新搜索和 OpenAlex（设计稿）

> 1.5.0 第 1 期的设计稿。范围是站主的简报（`docs/plans/1.3-1.5.md`「三」），分期在根 `ROADMAP.md`。做完一期，把这里定下的并进 `engines/web/docs/design.md`、`toolkit.md`、`decisions.md` 和 `core/docs/design.md`，全部做完删掉本文件。清单草案在 `docs/plans/web-tools/`（第 2、3 期搬进 `engines/web/tools/`）。**第 2 期（第三、四、五节）已并进**引擎的 `docs/design.md` §11、§15、`toolkit.md`、`decisions.md` 和 `core/docs/design.md`，以那几处为准；下面只为第 3、4 期留着。站主 2026-12-15 看过，定了四处：多家计费走 core 的 `rates`、搜索按语言自动选路可覆盖、OpenAlex 分四个工具、`web_fetch` 有 Tavily 密钥只用 Tavily。

## 〇、一张图

```text
 web_search（新）  问题 ─ 认语言 ─┬─ 有汉字 ──► DeepSeek 搜索 ──没成 / 没搜到──► 千帆百度搜索
                                  └─ 别的 ────► Parallel 搜索（fast 默认 · basic · advanced）
                                  （source 能指定某一家）
 OpenAlex          web_paper 按 DOI 取（免费）· web_papers 搜论文 · web_citations 引用关系 · web_paper_pdf 全文 PDF
 web_fetch         本机 ─没成─► 交了 Tavily 密钥：Tavily ／ 没交：Parallel Extract ─► DeepSeek Fetch ─► App 的后备   （via: auto）
 web_tavily        就是今天的 web_search 改个名，只给 Pomelo；web_crawl、web_map 照旧
```

## 一、工具一览

| 工具 | 哪家 | 费用（默认单价） | 第几期 | 默认给谁（第 4 期） |
| --- | --- | --- | --- | --- |
| `web_search`（新） | Parallel / DeepSeek / 千帆 | fast $0.001，basic、advanced $0.005；DeepSeek $0.00075；千帆 $0.005 | 2 | Pith 开、Pomelo 关、外部关 |
| `web_tavily`（改名） | Tavily | 1 或 2 点 × $0.008 | 2 | 只给 Pomelo |
| `web_fetch`（加两个后备） | 本机 → Tavily；没 Tavily 密钥时 Parallel → DeepSeek | 本机 0；后备照各家 | 3 | 照旧 |
| `web_paper` | OpenAlex | 一篇 0；几篇一起 $0.0001 | 3 | Pith 开、Pomelo 关、外部关 |
| `web_papers` | OpenAlex | 一页 $0.001 | 3 | 同上 |
| `web_citations` | OpenAlex | 一页 $0.0001 | 3 | 同上 |
| `web_paper_pdf` | OpenAlex | 一篇 $0.01 | 3 | 同上 |

都是「花钱的规矩」管：过了门槛才问（根 `CLAUDE.md`「五」），清单的确认写 `never`。工具从 62 个到 67 个。

## 二、实测（2026-12-15，用站主的 Key，合计约 $0.012，记进了共用账本）

| 问的 | 结果 |
| --- | --- |
| Parallel `fast` 认不认中文 | **认**。两条中文问题（上海地铁 14 号线开通、2025 年 GDP 初步核算）前几条都是新华网、上海交委、国家统计局这类原始出处，0.8 秒；英文同一问题也找到中文原始出处。`basic` 摘录干净些（`fast` 摘录开头常带导航字）。`turbo` 文档写明只认英日文，不用。 |
| DeepSeek 中国站的地址和价钱 | 中英文站**同一个地址** `https://api.deepseek.com`，独立接口 `POST /v1/tools/search`、`/v1/tools/fetch`，和对话同一把 Key。价钱只差币种：英文站 $0.75 / 千次，中文站 ¥5 / 千次（约 $0.70），**只收成功的**（搜索要有结果、取页要有正文）。回复里没有用量字段。 |
| DeepSeek 搜索的样子 | 0.5 秒；同一页带不同 `#…` 的、繁体镜像会重复出现，引擎要去重；有 `summary`（600–800 字）、`authority`、`rerank_score`。 |
| 千帆 | 能用，2.7 秒；`references` 里有日期、网址、摘录。每月免费 1500 次（按天发，约每天 50 次），回复没有用量字段。 |
| OpenAlex | 按 DOI 取一篇 $0、搜一页 $0.001；**每个回复头都带这一次花了多少**（`X-RateLimit-Cost-USD`），按它记账；免费 Key 每天 $1。 |
| Parallel Extract | 两个网址一个连不上：`usage` 只记 1 个，**失败的不收**。 |

## 三、core：一个工具对几家付费服务（`rates`）

今天一个计费工具只对一家服务（清单的 `cost`），报价只交单位数。新搜索一次走哪家要看问题和密钥，`web_fetch` 的后备也跨几家，所以：

- **清单顶层加 `rates`**：这个工具还会按哪些（服务、单位、单价）计费。`cost` 照旧写第一档（默认走的那家）。放顶层是因为 App 严格解析 `cost`、只认得顶层的新项（根 `docs/decisions.md`「清单只在顶层加新项」）：钉旧 tag 的 App 读到新清单，看到的是「花钱、Parallel」，不会丢工具。

  ```json
  "cost":  {"kind": "metered", "service": "parallel", "unit": "search_fast", "usd_per_unit": 0.001},
  "rates": [
    {"service": "parallel", "unit": "search", "usd_per_unit": 0.005},
    {"service": "deepseek", "unit": "request", "usd_per_unit": 0.00075},
    {"service": "qianfan", "unit": "request", "usd_per_unit": 0.005}
  ]
  ```

- **报价说走哪家**：新的 `Handler::routed(run, route)`，`route` 看参数和 `ctx` 里**有哪些密钥**（不看值），交回 `{service, unit, units}`，必须是 `cost` 或 `rates` 里的一档；core 照那一档的单价（`Prices` 能改）算钱、按那家的账本判断要不要问。原来的 `Handler::metered` 不变。
- **跑的时候换了一家**（DeepSeek 没成换千帆、`web_fetch` 一家家往下换）：换之前引擎用那家的账本再判断一次，要问的就不换、照实交回前面为什么没成；真花的记进实际那家的账本。
- **校验**：`rates` 只给 `metered` 的写，每档服务名、单位不空、单价有限非负，同一（服务、单位）不重复。
- **跟着改**：`engine list` 的费用一栏、`UsageReport` 的服务（Pith「引擎工具」页头每家一条）把 `rates` 里的服务也算上；Pith 测试里三处手写的 `Cost::Metered` 不受影响（`cost` 没改），只有手写 `ToolSpec { .. }` 的要加 `rates`。

## 四、`web_search`（新，第 2 期）

清单草案 `docs/plans/web-tools/web_search.json`。

- **参数**：`query`（必填，最多 200 字，关键词）、`objective`（可选，一句话说要找什么，最多 500 字；交给 Parallel 的 `objective`、DeepSeek 的 `ori_question`）、`max_results`（默认 10，1–20）、`depth`（`fast` 默认 / `basic` / `advanced`，只对 Parallel）、`source`（`auto` 默认 / `parallel` / `deepseek` / `qianfan`）、`recency`（`day` / `week` / `month` / `year`）、`domains`、`exclude_domains`（各最多 20 个）。没有 Tavily 的 `topic: news`：三家都没有这一档，要新闻就写 `recency`。
- **选路**（`source: auto`）：`query` 里有汉字（CJK 统一汉字，至少两个）且没有日文假名 → 中文；别的 → Parallel。中文先 DeepSeek，DeepSeek 出错（除了参数错）或一条没搜到 → 千帆；千帆也没成就报 DeepSeek 的错、说明里接上千帆的原因。没交 DeepSeek 密钥时中文直接走千帆；两家都没密钥、有 Parallel 的走 Parallel。指定了 `source` 就只走那一家、不换。
- **各家怎么翻**：

  | 参数 | Parallel `/v1/search` | DeepSeek `/v1/tools/search` | 千帆 `/v2/ai_search/web_search` |
  | --- | --- | --- | --- |
  | `query` | `search_queries: [query]` | `query`（超过 128 字截断，结果里写明） | `messages[0].content`（超过 72 字节只认前面的，写明） |
  | `objective` | `objective` | `ori_question`（截到 128 字） | — |
  | `max_results` | `advanced_settings.max_results` | `count` | `resource_type_filter: [{web, top_k}]` |
  | `depth` | `mode` | — | — |
  | `recency` | `source_policy.after_date`（今天往前推） | 查询后加 `after:YYYY-MM-DD` | `search_recency_filter`（`day` 用 `search_filter.range.page_time`） |
  | `domains` | `source_policy.include_domains` | 查询后加 `site:a OR site:b` | `search_filter.match.site` |
  | `exclude_domains` | `source_policy.exclude_domains` | 查询后加 `-site:a` | `block_websites` |

- **结果**：给模型「搜到 N 条（DeepSeek）」，每条序号、标题（去掉首尾空白和换行）、网址和日期、摘录（截到 300 字：Parallel 取 `excerpts` 头一段，DeepSeek 取 `summary`，千帆取 `content`）。网址规范化后去重（去 `#…`；同一页的 `?kuid=` 这类不去，不猜）。`data` 带 `query`、`source`（实际哪家）、`fallback_from`（换过家时前面为什么没成）、`results[]`（`title`、`url`、`content` 全文摘录、`published` 统一成 `YYYY-MM-DD`、`score` 各家原样，`site`）、`request_id`。交回的网址照旧放进「出现过的网址」。
- **报价**（`route`）：Parallel fast 1 × $0.001，basic、advanced 1 × $0.005，`max_results` 超过 10 的每条另加 $0.001（一次报价只能是一档，所以折进同一档：fast 每条 +1 单位，basic / advanced 每条 +0.2 单位；没有单独的 `result` 档）；DeepSeek 1 次；千帆 1 次。
- **记账**：Parallel 按回复的 `usage`（`sku_search` 等）记；DeepSeek 没结果不收、有结果记 1 次；千帆没有用量字段，按目录价记、标估算（不知道这一次是不是抵了免费次数，宁可多记）。账本各一份：`parallel-ledger.jsonl`、`deepseek-ledger.jsonl`、`qianfan-ledger.jsonl`。
- **出错**：401 → `auth`；402、Parallel 403、千帆 `QUOTA_USER_DAILY_FREE` / `BILLING_INSUFFICIENT_BALANCE` → `quota`；400、422 → `bad_args`；408、429、5xx、529 → 等了再试（照 Tavily：`Retry-After` 或 1、3、8 秒，最多 3 次，能取消）后 `rate_limited` / `service`；千帆 HTTP 200 带 `code` 的照 `code` 分。服务原文不交出去。
- **密钥**：context 的 `keys.parallel`、`keys.deepseek`、`keys.qianfan`（千帆的是 `bce-v3/…` 那种通用 Key）。一个都没有报 `auth`。

## 五、`web_tavily`（改名，第 2 期）

今天的 `web_search` 原样改名，参数、结果、计点都不变（草案 `docs/plans/web-tools/web_tavily.json` 只改名字、短名和说明里的提法）。`web_crawl`、`web_map`、`web_fetch` 说明里「先用 web_search 搜到它」照旧（新 `web_search` 也交网址）。

改已有接口：Pomelo 同一轮改（`enginekit.rs` 的测试快照、注释里的 Tavily 提法；柚子自己的 `pomelo_web_search` 不动）；Pith 3.0.0 起网页引擎整个关着，不受影响。开关文件里站主改过的 `web_search` 格子会落到新的 `web_search` 上：今天的文件只有 `other` 开过它（`engine callers`），第 2 期照实写进 `HANDOFF.md`，不自动搬。

## 六、`web_fetch` 的两个后备（第 3 期）

- `via` 加 `parallel`、`deepseek`；`auto` 先本机（含 Markdown 版、渲染），没成再换付费的后备（站主 2026-12-15 定）：**交了 Tavily 密钥就只用 Tavily**；没交时先 Parallel Extract、再 DeepSeek Fetch（各自要交了密钥）；最后是 App 的后备。今天 Pomelo 交 Tavily，Pith 交 Parallel、DeepSeek。往下换的条件照旧（`docs/design.md` §7）。
- 报价（`route`）：指定了哪家就报哪家；`auto` 报 context 里第一家后备的价（本机成了不花钱，记 0）。
- Parallel Extract：`full_content: true`，一次最多 20 个网址（`urls` 最多 10，够）；`errors` 里的网址写进那一节，不收钱。DeepSeek Fetch 一次一个网址，`urls` 时逐个取；404 是「没有正文」，不收钱。
- 两家交回的都是 Markdown 正文、只有标题，照 Tavily 取页那样处理（没有元数据、不进缓存、`via` 写哪家）。

## 七、OpenAlex（第 3 期）

都走 `https://api.openalex.org`，`Authorization: Bearer <keys.openalex>`；没有 Key 报 `auth`（无 Key 每个网络每天只有 $0.10，不值得）。花了多少按回复头 `X-RateLimit-Cost-USD` 记进 `openalex-ledger.jsonl`（单位 `usd`），没有这个头按报价记、标估算。429 带 `reason: daily_budget` → `quota`（「今天 OpenAlex 的 $1 用完了，UTC 零点重置」）；别的 429 → `rate_limited`。

| 工具 | 做什么 | 怎么调 | 报价 |
| --- | --- | --- | --- |
| `web_paper` | 按 DOI、OpenAlex 编号（`W…`）、PMID 取一篇或几篇（最多 50）：标题、作者和机构、年、刊、卷期页、DOI、摘要（倒排索引还原成文字）、类型、语言、被引数、参考文献数、开放获取（`oa_url`、有没有缓存 PDF）、主题 | 一篇 `/works/doi:…`；几篇 `/works?filter=doi:a\|b` | 一篇 0，几篇 $0.0001 |
| `web_papers` | 搜论文：`query`（标题、摘要、全文）、`year_from` / `year_to`、`open_access`、`type`、`sort`（相关度 / 被引多 / 新），`max_results` 默认 10、最多 50，`page` 翻页 | `/works?search=…&filter=…` | 一页 $0.001 |
| `web_citations` | 一篇的引用关系：`direction: references`（它引了谁）/ `cited_by`（谁引了它），`max_results` 默认 25、最多 100，`page` | `cited_by` 用 `filter=cites:W…`；`references` 用 `filter=cited_by:W…` | 一页 $0.0001（先按 DOI 换编号的那一次免费） |
| `web_paper_pdf` | 取 OpenAlex 存的全文 PDF，作附件交回（交给 `pdf_*` 读）；没有就报 `no_pdf` 并给 `oa_url` | 先免费的 `HEAD content.openalex.org/works/W….pdf` 看有没有，再取 | 一篇 $0.01 |

- 交回的论文写法统一（`data.works[]`）：`id`、`doi`、`title`、`authors[]`、`year`、`venue`、`volume`、`issue`、`pages`、`abstract`、`type`、`language`、`cited_by`、`references`、`oa_url`、`has_pdf`。给模型的文字一篇一段，带「OpenAlex W…」和 DOI 网址；DOI 网址、`oa_url` 放进「出现过的网址」。
- Pith 的「文献库联网补全」「脉上论文间引用的线」直接链 Rust 库用这几个函数（`openalex::Client`），不经工具。

## 八、默认开关（第 4 期）

照简报「开关默认值」，`cli/src/defaults.rs` 加三条：`web_tavily` 只给 Pomelo；新 `web_search` 和 OpenAlex 四个给 Pith、Pomelo 默认关；Pith 的「网页引擎全关」改成只关 `web_tavily`、`web_crawl`、`web_map`。外部 Agent 照「花钱的全关」。

## 九、自己定的（不用站主再看，审核时看）

- 选路认「至少两个汉字、没有假名」；日文走 Parallel。
- `max_results` 默认 10（Parallel 前 10 条同价）。
- 千帆按目录价记、标估算；超过 72 字节、DeepSeek 超过 128 字都截断并写明，不报错。
- OpenAlex 没有 Key 不调（不用无 Key 的 $0.10）；`web_citations` 的 `references` 方向用 `filter=cited_by:`（一页列出，不逐篇取）。
- 结果里的日期统一成 `YYYY-MM-DD`；各家的分数原样放 `score`，不换算。
- 交回的标题去首尾空白和换行（Parallel 的标题常带）。
