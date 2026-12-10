# engine-web

网页引擎（Rust 库）：搜索、抓取、取正文一起管。App 交进网址、字节或搜索词，拿回标题、Markdown 正文、链接和元数据，或者搜索结果和花费；怎么联网、要不要登录、结果存哪归各 App。

## 能力

- **取正文**：网页字节 → Markdown 正文（表格、链接、代码块、公式的 TeX 不丢）、标题作者日期站名、编码识别（GBK、Big5、Shift_JIS 不乱码）、类型判断（PDF、图片、Office 认出来交回 App）；抽正文和全部文字两种模式；每段带位置（「〈小标题〉第 3 段」）和按内容算的稳定编号（和 engine-txt 同一套）。
- **站点规则**：文献页的题名、作者、刊名卷期、DOI、PDF 网址（arXiv、PLOS、AEA、Nature 另去噪声）；维基百科、GitHub（README、代码、issue、PR）、公众号；文中的图；多页文章合成一篇；认出挡程序的验证页。
- **抓取**：自己跟同一个网站里的跳转（跳转里网站设的 cookie 只在这一次里带），超时、大小上限，默认不抓本机和内网（钉住检查过的地址），超过上限的原件报 `file_too_large`、不交半截；缓存和站点间隔 App 自己持有，`engine` 命令用磁盘上的、跨调用有效；网页太薄时换网站给的 Markdown 版，还薄就在本机离屏用 WebKit 渲染（Mac 上，feature `render`）。
- **网址的规矩**：模型只能取对话里出现过的网址，守 robots.txt；App 的允许 / 禁止名单。
- **Tavily**：搜索、取页、爬站、站内地图，本地报价、按 Tavily 报的点数记进共用账本，过了门槛才问。
- **给 Agent 的工具包**：`web_extract`、`web_find`、`web_fetch`、`web_search`、`web_crawl`、`web_map`。一份工具清单出 Rust 接口、App 里的工具和命令行（格式来自 engine-core）；`focus` 按问题挑段（本机，免费），`urls` 一次几个网址，`via: auto` 本机 → Tavily → App 的后备。

## App 怎么引用

钉住一个 tag：

```toml
[dependencies]
engine-web = { git = "https://github.com/elenskye/agent-engine", tag = "v1.2.0" }
```

升级改 tag，回退改回上一个 tag。每版接口变化见根上的 `CHANGELOG.md`。

## Rust 接口

```rust
use engine_web::{extract, fetch, ExtractOptions, FetchOptions, Ureq};
use engine_web::engine_core::Cancel;

let got = fetch("https://example.com/a.html", &FetchOptions::default(), &Ureq, &Cancel::new())?;  // 网址 → 字节
let article = extract(&got.bytes, got.content_type.as_deref(), &got.url, &ExtractOptions::default())?;
article.title;      // 标题
article.markdown;   // Markdown 正文（article 模式）或全部文字（Mode::Full）
article.blocks;     // 分段：Block { heading_path, paragraph, kind, text }，block.label() 是「〈引言 › 方法〉第 3 段」
article.needs_js;   // 正文很短而有脚本：可能要开 JavaScript
```

不是网页（PDF、图片、Office、压缩包、音视频）`extract` 交 `Error::NotWeb(Binary)`，App 再交给别的引擎。挡程序的验证页 `article.bot_check` 写着是哪一家。

抓取 + 取正文（太薄换 Markdown 版、还薄就渲染）+ 多页合并一步做完用 `fetch_article`（`max_pages` 默认 10）；自己抓的用 `follow`。别的：`find`（找字）、`focus`（按问题挑段）、`render`（渲染一个网址）、`sniff`（类型）、`decode`（编码）、`tavily::Client`、`tavily::quote`（本地报价）。

要渲染：`Cargo.toml` 里 `features = ["render"]`，再把渲染器交进去（不交就不渲染）：

```rust
let opts = FetchOptions { renderer: engine_web::webkit(), cache: Some(Arc::new(PageCache::new())), ..Default::default() };
```

## 给 Agent 的工具包

`engine_web::tools::toolkit()`（默认设置）或 `toolkit_with(Web { … })`（App 的 UA、上限、`Transport`）是 engine-core 格式的工具包，六个工具。清单在 `tools/*.json`，App 怎么接、能覆盖什么见 `docs/toolkit.md`。命令行：

```bash
engine tools
```

```bash
engine call web_fetch '{"url":"https://www.rust-lang.org/"}'
```

```bash
engine call web_find '{"file":"tests/fixtures/html/zh-news.html","query":"起步 2 元"}'
```

要 Tavily 的工具，调用方把密钥写进 context 的 `keys.tavily`、从标准输入交（`--context -`，根 `core/docs/design.md` §4.1）；不交就报 `auth`。花钱的照 `CLAUDE.md`「五」「花钱的规矩」：一次超过 $0.5、算不出、或 Tavily 最近 24 小时合计超过 $5 时只交回报价，加 `--yes` 才执行；别的直接执行，记进共用账本。

## 开发

```bash
./scripts/check.sh web   # 在仓库根跑
```

检查分三种配置跑：不加 feature、`fake`（模拟服务）、`fake,render`（Mac 上真开 WebKit，用本机起的夹具，不联网）。真跑（联网、花 Tavily 点数）的测试在 `tests/real.rs`，标了 `#[ignore]`。Tavily 的密钥放进一个 600 权限的临时文件，用 `ENGINE_WEB_TAVILY_KEY_FILE` 交给测试（不打印、不写进任何文件）：

```bash
ENGINE_WEB_TAVILY_KEY_FILE=<密钥文件> cargo test --release --test real -- --ignored --nocapture
```

渲染的现网测试不花钱、不要密钥：

```bash
cargo test --release --features render --test real real_render -- --ignored --nocapture
```

```bash
cargo run --example pages -- tests/fixtures/html
```

`examples/pages` 对一个目录里的每份网页跑两种模式，打印标题、字数、段数、开头几行，结果写进仓库根的 `local/tmp/web/out/`（不带参数时读仓库根 `local/web/pages/` 的真实网页快照：`cp docs/real-pages.txt ../../local/web/pages/urls.txt && ./scripts/snapshot.sh`）。合成样本在 `tests/fixtures/html/`，写法见那里的 `README.md`；不是 UTF-8 的和二进制的样本用 `cargo run --example web_samples` 生成。

规则见根上的 `CLAUDE.md` 和本目录的 `CLAUDE.md`。
