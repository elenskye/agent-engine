# engine-web

网页引擎（Rust 库）：搜索、抓取、取正文和 OpenAlex 文献查询。调用方交进网址、字节或搜索词，拿回标题、Markdown 正文、链接和元数据，或者搜索结果和花费；怎么联网、要不要登录、结果存哪归调用方。

## 能力

- **取正文**：网页字节 → Markdown 正文（表格、链接、代码块、公式的 TeX 不丢）、标题作者日期站名；编码识别（GBK、Big5、Shift_JIS 不乱码）；认出 PDF、图片、Office 交回原件；抽正文和全部文字两种模式；每段带位置（「〈小标题〉第 3 段」）和稳定编号。
- **站点规则**：文献页的题名、作者、刊名卷期、DOI、PDF 网址；arXiv、PLOS、AEA、Nature、维基百科、GitHub、公众号；文中的图；多页文章合成一篇；认出挡程序的验证页。
- **抓取**：同一网站里的跳转、超时、大小上限，默认不抓本机和内网；缓存和站点间隔由调用方持有（`engine` 命令用磁盘上的、跨调用有效）；网页太薄时换网站给的 Markdown 版，还薄就在 Mac 上离屏用 WebKit 渲染（feature `render`）。
- **网址的规矩**：模型只能取对话里出现过的网址、守 robots.txt；调用方的允许 / 禁止名单。
- **搜索**：`web_search` 按语言选 Parallel、DeepSeek 或千帆。原 Tavily 搜索改名 `web_tavily`。付费请求先在本地报价，实际用量按服务记账。
- **取页后备**：`web_fetch` 的 `via: auto` 先本机，有 Tavily 密钥时只试 Tavily，否则依次试 Parallel 和 DeepSeek，最后交 App 的后备。
- **论文**：按 DOI、OpenAlex 编号或 PMID 查论文、按关键词搜索、查引用和取 PDF。调用方可直接链 `openalex::Client`。
- **工具包**：11 个 `web_*` 工具的清单在 `tools/`，见 `docs/toolkit.md`。

## 引用

```toml
engine-web = { git = "https://github.com/elenskye/agent-engine", tag = "v<版本>" }
```

要渲染加 `features = ["render"]`。版本和每版的变化见根 `README.md`、`CHANGELOG.md`。

```rust
use engine_web::{extract, fetch, ExtractOptions, FetchOptions, Ureq};
use engine_web::engine_core::Cancel;

let got = fetch("https://example.com/a.html", &FetchOptions::default(), &Ureq, &Cancel::new())?;
let article = extract(&got.bytes, got.content_type.as_deref(), &got.url, &ExtractOptions::default())?;
// article.title、article.markdown、article.blocks（block.label() 是「〈引言 › 方法〉第 3 段」）、article.needs_js
```

工具包、调用方要交什么、能覆盖什么见 `docs/toolkit.md`；设计见 `docs/design.md`，为什么见 `docs/decisions.md`。

## 命令行

```bash
engine call web_fetch '{"url":"https://www.rust-lang.org/"}'
engine call web_find '{"file":"tests/fixtures/html/zh-news.html","query":"起步 2 元"}'
```

付费工具需要调用方授权，并在 context 的 `keys` 交对应密钥（`tavily`、`parallel`、`deepseek`、`qianfan`、`openalex`）。

## 开发

```bash
./scripts/check.sh web   # 在仓库根跑：默认、fake、fake,render 三种配置
```

- 真跑（联网、花 Tavily 点数）的测试在 `tests/real.rs`，标 `#[ignore]`。Tavily 密钥放 600 权限的临时文件，用 `ENGINE_WEB_TAVILY_KEY_FILE` 交：`ENGINE_WEB_TAVILY_KEY_FILE=<密钥文件> cargo test --release --test real -- --ignored --nocapture`。渲染的现网测试不花钱：`cargo test --release --features render --test real real_render -- --ignored --nocapture`。
- 合成样本、真实网页快照怎么跑见 `docs/design.md` §13。
