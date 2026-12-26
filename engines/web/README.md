# engine-web

网页引擎（Rust 库）：搜索、抓取、取正文和 OpenAlex 文献查询。调用方交进网址、字节或搜索词，拿回标题、Markdown 正文、链接和元数据，或者搜索结果和花费；怎么联网、要不要登录、结果存哪归调用方。

## 能力

- **取正文**：网页字节 → Markdown 正文、标题和文献信息；编码自己认；每段带位置和稳定编号；常见站点有专门规则。
- **抓取**：默认不抓本机和内网；要开 JavaScript 的页在 Mac 上离屏渲染（feature `render`）。
- **网址的规矩**：模型只能取对话里出现过的网址、守 robots.txt；调用方的允许 / 禁止名单。
- **搜索**：`web_search` 按语言选 Parallel、DeepSeek 或千帆，Tavily 的是 `web_tavily`。付费请求先在本地报价，实际用量按服务记账。
- **取页后备**：`web_fetch` 的 `via: auto` 本机取不到时试付费服务和 App 的后备。
- **论文**：按 DOI、OpenAlex 编号或 PMID 查论文、按关键词搜索、查引用和取 PDF。调用方可直接链 `openalex::Client`。
- **工具包**：`web_*` 工具的清单在 `tools/`，见 `docs/toolkit.md`。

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
engine call web_find '{"file":"engines/web/tests/fixtures/html/zh-news.html","query":"起步 2 元"}'   # 在仓库根跑
```

付费工具需要调用方授权，并在 context 的 `keys` 交对应密钥（`tavily`、`parallel`、`deepseek`、`qianfan`、`openalex`）。

## 开发

```bash
./scripts/check.sh web   # 在仓库根跑：默认、fake、fake,render 三种配置
```

- 下面的命令在 `engines/web` 里跑。真跑（联网、花 Tavily 点数）的测试在 `tests/real.rs`，标 `#[ignore]`。Tavily 密钥放 600 权限的临时文件，用 `ENGINE_WEB_TAVILY_KEY_FILE` 交：`ENGINE_WEB_TAVILY_KEY_FILE=<密钥文件> cargo test --release --test real -- --ignored --nocapture`。渲染的现网测试不花钱：`cargo test --release --features render --test real real_render -- --ignored --nocapture`。
- `via: auto` 整条后备链的真跑在 `tests/live_auto.rs`（约 $0.03，用 Tavily、Parallel、DeepSeek 三把密钥），命令在它开头。
- 合成样本、真实网页快照怎么跑见 `docs/design.md` §13。
