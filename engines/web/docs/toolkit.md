# 工具包接线说明

网页引擎提供 11 个工具，见下表。参数、默认值、上限、结果字段（`result_schema`）、出错（`errors`）、费用和例子都在 `tools/<名字>.json`，这里只写调用方要交什么、能覆盖什么。格式照 engine-core（`Toolkit`、`Ctx`、`Overrides`、`to_anthropic` / `to_openai`）。

## 费用和确认

| 工具 | 费用 | 确认 | 影响 |
| --- | --- | --- | --- |
| `web_extract` | 本机 | 不问 | 只读、不联网 |
| `web_find` | 本机 | 不问 | 只给 `url` 时联网（本机抓，免费） |
| `web_fetch` | `via: local` 报价 0；`auto` 报第一家有密钥的服务；Tavily 按点数、Parallel $0.001/网址、DeepSeek $0.00075/次 | 照花钱的规矩 | 联网；PDF 这类原件作附件交回，不写文件 |
| `web_tavily`、`web_crawl`、`web_map` | Tavily 点数 | 照花钱的规矩 | 联网 |
| `web_search` | Parallel fast $0.001，basic / advanced $0.005，超 10 条每条加 $0.001；DeepSeek $0.00075/次；千帆 $0.005/次 | 按所选服务和档位确认，换千帆前再判断 | 联网 |
| `web_paper` | OpenAlex 单查免费，批量每组列表请求 $0.0001 | 照花钱的规矩 | 联网 |
| `web_papers` | OpenAlex：$0.001/页 | 照花钱的规矩 | 联网 |
| `web_citations` | OpenAlex：$0.0001/页 | 照花钱的规矩 | 联网 |
| `web_paper_pdf` | OpenAlex：$0.01/篇 | 照花钱的规矩 | 联网，PDF 作附件 |

- Tavily 的计点和报价见 `docs/design.md` §11；每点默认 $0.008，`Ctx::prices` 的 `("tavily", "credit")` 改。
- **花钱的规矩**见根 `CLAUDE.md`「五」：清单里的「不问」只表示规矩之外不另问；调用方能改严、不能放宽。换到第二家付费服务前（`web_search` 的 DeepSeek → 千帆、`web_fetch` 的 Parallel → DeepSeek）会用那家的账本和调用方覆盖后的 `confirm` 重新判断，需要确认时跳过该后备并说明原因。真花了钱（模拟服务不算）记进各自的共用账本 `<底>/engine-web/<服务>-ledger.jsonl`。查用量用 `web.book_for(服务).entries(起点)`，`web.book()` 取 Tavily 的账本。
- 调用方交的后备（下面 `fallback`）花的钱、要不要问、记不记账由调用方管，不进 `web_fetch` 的报价。

## 建工具包时交的（`tools::Web`）

```rust
use engine_web::tools::{self, Web};
use engine_web::{FetchOptions, HostPacer, PageCache, SeenUrls};

let mut web = Web::default();                        // ureq；Mac 上开了 feature render 时带 WebKit 渲染器
web.app = "MyApp".into();                            // 记账用的名字
web.fetch = FetchOptions {
    user_agent: "MyApp/1.0".into(),                  // 第一段也是 robots.txt 里找的名字
    pacer: Some(Arc::new(HostPacer::new(Duration::from_millis(1500)))),
    cache: Some(Arc::new(PageCache::new())),
    renderer: engine_web::webkit(),
    ..Default::default()
};
web.seen = Some(Arc::new(SeenUrls::new()));          // 一个对话一份
let toolkit = tools::toolkit_with(web).with_overrides(&overrides)?;
```

- **`fetch: FetchOptions`**：
  - 超时、大小、跳转次数：有默认值，只能在引擎的上限（`LIMITS`）之内改。原件超过 `max_bytes` 报 `file_too_large`；要更大的原件就调高它。
  - `headers`（Cookie、Accept-Language……，值用 `Zeroizing`，不进日志）、`proxy`。给了代理就不渲染。
  - `follow_other_sites`：用户自己给的网址可以放开；`allow_private`：只在用户明说要读内网时放开。
  - `pacer`、`cache`：同一网站的间隔、网页缓存，调用方持有，几个工具包、线程共用；不给就不隔开、每次都抓。一份缓存对一套请求头：换了 Cookie 另建一份或 `clear()`。内存的 `PageCache::new()` / `HostPacer::new(间隔)`，磁盘上的 `on_disk(目录)` / `shared()`（几个进程共用，见 `docs/design.md` §8）。没给缓存时 robots.txt 只在这一次调用里存。
  - `rules: UrlRules { allow, deny }`：允许 / 禁止名单，报 `url_blocked`。
  - `markdown_rescue`：网页太薄时再要 Markdown 版，默认开。
  - `render`（`Auto` 默认、`Always`、`Off`）、`renderer`：要渲染得开 feature `render`（只在 Mac 上）并交渲染器，不交就不渲染。一次一个 WebKit 子进程，最多 30 s。
- **`seen: Option<Arc<SeenUrls>>`**：给了就只取对话里出现过的网址（`url_not_seen`）。用户每发一句话调 `seen.add_text(&那句话)`；工具交回的网址自动放进去。所以一个对话建一份工具包（`toolkit_with` 只读清单，很快）。不给就不查。
- **`fallback: Option<Arc<dyn Fallback>>`**：`web_fetch` 的 `via: auto` 本机和付费服务都没成时交给它，交回网址、类型、字节。网址已经照名单、出现过的、robots.txt 查过。
- **`app_article`**：调用方要自己存网页（快照、切块、引用回跳）时打开：`web_fetch` 取一页时 `data.article` 另带整篇的分段、图、文献信息，附件里带原件；给模型的文字不变。`urls` 时不带。
- **`transport`**：默认 `Ureq`；模拟模式交 feature `fake` 的 `Fake`（也能当渲染器）。自己写的模拟 `Transport` 让 `simulated()` 交 `true`（不记账）。
- **`tavily_base`**：默认 `https://api.tavily.com`。
- **`parallel_base`、`deepseek_base`、`qianfan_base`**：默认分别是 `https://api.parallel.ai`、`https://api.deepseek.com`、`https://qianfan.baidubce.com`。
- **`ledger`**：默认 `Ledger::Shared`；开发版、测试用 `Ledger::At(底)` 或 `Ledger::Off`。

工具包里的调用都算模型发起的（守出现过的网址和 robots.txt）；直接调 Rust 接口默认算用户（`FetchOptions::origin`）。

## 每次调用交的（`Ctx`）

| 上下文 | 拿来做什么 |
| --- | --- |
| `files` | `web_extract`、给了 `file` 的 `web_find` 读网页原件；不许读的报 `file` |
| `keys` | `tavily`、`parallel`、`deepseek`、`qianfan`、`openalex`。`parallel`、`deepseek` 也给 `web_fetch` 用。四个论文工具用 `openalex`。搜索和取页报价用 `Keys::contains` 查密钥名。执行时缺少所需密钥报 `auth`。**代调方（如 Pith MCP）应按本次调用的工具决定是否传入付费密钥**：不要因为外部 Agent 开了 `web_search` 就顺带在 `web_fetch` 里传入 `parallel`/`deepseek` 密钥，免得借默认开着的 `web_fetch` 触发付费取页 |
| `prices` | `("tavily", "credit")`、`("parallel", "search_fast")`、`("parallel", "search")`、`("parallel", "url")`、`("deepseek", "request")`、`("qianfan", "request")`。OpenAlex 的 `("openalex", "usd")` 固定为 1，覆盖成其他值时准备阶段报 `bad_args` |
| `approve` | 照花钱的规矩要问时问，带报价；先弹卡片的用 `prepare` 的 `needs_confirm()`、`why()` |
| `cancel` | 抓取每一跳、每读 64 KB、每页、等着重试时都查 |

## 怎么接

```rust
use engine_web::engine_core::overrides::to_anthropic;

let tools_for_model = to_anthropic(toolkit.manifest());   // 或 to_openai
let prepared = toolkit.prepare(name, &args, &ctx)?;       // 先报价、看要不要问
let output = toolkit.run(prepared, &ctx)?;
// output.text 给模型；output.data 给界面；output.usage 是用量；output.attachments 是 web_fetch 或 web_paper_pdf 交回的原件；
// output.next 不为空时没交完，是接着取的参数
```

- 全部同步；异步的调用方用 `spawn_blocking` 包。用 `engine_web::engine_core`，不会和引擎钉的版本对不上。
- 不经工具也行：`fetch`（网址 → 字节）、`extract`（字节 → `Article`）、`fetch_article`（抓取 + 取正文 + 多页）、`follow`（自己抓第一页、交取页的函数接着合）、`render`、`focus`、`find`、`sniff`、`decode`、`tavily::Client`、`tavily::quote`。
- 文献库可以直接用 `engine_web::openalex::Client::new(key, transport)`，调用 `work`、`works`、`search`、`citations`、`pdf`，各方法都接 `&Cancel`。成功带 `Spent { usd, estimated }`，失败由 `Failure` 带回已经产生的费用。工具调用已写入 `web.book_for("openalex")`，直接用 Rust 的调用方自行决定是否记账。
- 直接用 `extract` 时自己看 `Article::bot_check`（有值就是验证页，别当正文）和 `Article::listing`（列表页，`follow` 不合并）；`fetch` 截断了看 `Fetched::truncated`。
- 段落的稳定编号 `Article::blocks[].key` 和 engine-txt 同一套；存库、引用回跳用它，重抓后按它对回同一段。

## 能覆盖的

站主在 Pith 设置里按调用方关掉的工具（core `docs/design.md` §14）不在清单里、调了报 `disabled`；App 读清单和调用时都在 context 里交 `caller`（`pith`、`pomelo`，或替哪家外部 Agent 代调）。默认值：§14.2。

按工具名（engine-core `Overrides`）：改说明；改默认值（`mode`、`max_chars`、`max_hits`、`context`、`via`、`depth`、`max_results`、`limit`……，想默认先本机、不行再用后备 就把 `via` 改成 `auto`）；收紧上限；改确认方式（只能改严）；关掉不用的工具。结果的格式不改，要别的样子在调用方里转。

## 命令行

```bash
engine call web_fetch '{"url":"https://www.rust-lang.org/"}'
engine call web_tavily '{"query":"Rust","topic":"news"}' --context tavily-context.json
engine call web_search '{"query":"示例市 地铁五号线 开通"}' --context search-context.json
```

- 命令行用 `tools::Web::from_context` 建工具包（别的程序要照它的样子建也可以用）。密钥由 context 的 `keys` 提供。付费工具可用性由站主按调用方设置。
- context 的 `web` 一段：`seen_urls`（网址数组，只取出现过的）、`article`（同 `app_article`）、`cache`（默认 `true`：用磁盘上的网页缓存；`false` 时 robots.txt 只在这一次调用里存）。不认得的字段报错、退出码 2。
- 同一网站两次请求至少隔 1 秒，跨调用、跨进程，不跟着 `cache` 关。测试、模拟模式要不碰真目录：设 `ENGINE_CACHE_DIR` 或交 `web.cache: false`。
- 调用方的后备经命令行接不上：`via: auto` 本机和付费服务都没取到时调用方自己接着做。
- 照花钱的规矩要问的，不加 `--yes` 只交回报价和原因（退出码 3）；`web_fetch`、`web_paper_pdf` 交回的原件用 `--out <目录>` 存下来。退出码照 `core/docs/design.md` §4.1。
