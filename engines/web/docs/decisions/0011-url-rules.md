# 0011 网址的规矩：出现过的网址、名单、robots.txt、跳转时的 cookie、网页太薄时要 Markdown

2026-11-29，v0.5 Phase 1。范围站主定（2026-11-29 提问，`ROADMAP.md`「v0.5.0」）；做法由本机 Claude 定。Phase 4（2026-11-29）做完，和计划不一样的地方写在各节「Phase 4」那一条；「先要 Markdown」照真实网站比的结果改成「网页太薄时再要 Markdown」（站主 2026-11-29 定）。

## 谁发起的（`Origin`）

- 每次取页分「用户」「模型」两种：工具包里的调用都算模型；App 直接调 Rust 接口默认算用户（`FetchOptions::origin`，默认 `User`），比如用户贴一个网址进知识库。
- 出现过的网址、robots.txt 只管模型发起的；允许 / 禁止名单两种都管。
- Phase 4：`engine_web::Origin`（`User` 默认、`Model`），工具包每次调用把 `FetchOptions::origin` 设成 `Model`。

## 只取出现过的网址（`SeenUrls`，防外泄）

- 学 Claude API 的 web fetch：模型只能取对话里出现过的网址，不能把资料拼进网址里带出去。
- **App 持有、一个对话一份**：`Arc<SeenUrls>` 放进 `Web`。工具包是按 `Web` 建的，所以 App 一个对话建一份工具包（`toolkit_with` 只是读清单、很快），或者不给 `SeenUrls`（就不查）。
- **谁往里放**：App 放用户发的网址（`SeenUrls::add_text` 从一段话里认出网址）；引擎自动放它交回的网址：搜索结果、取回的网页里的链接、下一页、图、GitHub 接口的网址、`web_map` 列出的、`web_crawl` 每页的。
- **怎么比**：网址照 `url` 规范化（协议、主机小写，去掉默认端口和 `#…`）后整串一样才算；同一网站里的跳转跟着走（起点出现过就行）。
- **管哪些**：`web_fetch`（`via: tavily` 也算）、只给网址的 `web_find`、`web_crawl`、`web_map` 的起点。不在里面报 `url_not_seen`：先用 `web_search` 搜到它，或请用户贴给你。
- 防不了模型把资料写进搜索词（Claude API 也一样），记在 `ROADMAP.md`「以后」。
- Phase 4：
  - `engine_web::SeenUrls`（`add`、`add_text`、`contains`、`len`、`clear`），放进 `tools::Web::seen`。
  - 工具包每个工具调用完，把结果文字和 `data` 里的网址都放进去：网页的链接、图、下一页、合了几页的每页、搜索结果、爬站、地图、几个网址的每节，还有文献 DOI 对应的 `https://doi.org/…`（模型照着 DOI 去取是常事）。
  - 错误里只收 `redirect_elsewhere` 的新网址。
  - **参数里模型自己写的、调用前没出现过的网址不收**：`web_extract` 的 `url`、夹在 `query`、`focus` 里的、被挡的那个网址本身。不然模型可以把资料拼进网址，借结果「出现」一次再去取。测试里专门试了这几条。
  - 接着抓的下一页、网页太薄时的 Markdown 版是引擎从网页里找的，不查出现过没有（名单、robots.txt 照查）。

## 允许 / 禁止名单（`FetchOptions::rules`）

- App 的设置：每条是域名（含子域名，`example.com` 管 `a.example.com`）或网址前缀（`https://example.com/docs/`）。
- **禁止优先**；允许名单不空就只取名单里的。每一跳都查，渲染时代理也照它查（`0009`）。
- 报 `url_blocked`，说明里写是哪一条。
- Phase 4：`engine_web::UrlRules { allow, deny }`，放在 `FetchOptions::rules`。
  - 不写协议、带路径的（`example.com/docs/`）两种协议都算前缀；`*.example.com`、`.example.com` 当域名。
  - 网址前缀照 `url` 规范化以后比：`https://example.com` 是 `https://example.com/`，管不到 `example.com.evil.net`。
  - 查在缓存之前、每一跳都查。交给 Tavily 的网址（`via: tavily`、`web_crawl`、`web_map` 的起点）也照查。

## robots.txt

- **模型发起的取页、多页接着抓**先看网站的 robots.txt；用户发起的照取。
- **照 RFC 9309**：按 User-Agent 的产品名（App 的 UA 第一段，如 `Pith`）找组，找不到用 `*`；同一组里最长的规则胜，一样长时允许胜；认 `*` 和 `$`；只读前 500 KiB。取的时候跟最多 5 次跳转。
- **取不到时**：4xx（含 404）当全都允许；5xx、连不上当全都不允许（RFC 的规矩），报 `robots_disallowed` 时说明里写「网站的 robots.txt 暂时取不到」。
- robots.txt 也存进 `PageCache`（最多 24 小时）；没给缓存就每次取。规则自己写（RFC 9309 很小），不引依赖。
- 报 `robots_disallowed`，说明里写是哪一条规则；请用户自己打开或贴进来，不换办法绕过。
- Phase 4：
  - 每一跳都查（跳转去的路径也算）。
  - **取不到时怎么算**：
    - 404 这类 4xx、跳转超过 5 次、跳到名单挡住的地方，都当全都允许。
    - 5xx、429、连不上、超时，当全都不允许。说明写「robots.txt 暂时取不到（HTTP 503）」，`retry: true`。
    - 解析不了域名、内网，照原样报那个错。
  - **怎么取**：robots.txt 自己的超时是连接 5 s、整次 10 s，不带 App 的 Cookie。
  - **怎么存**：存 24 小时；暂时取不到的只存 1 分钟。
  - **App 没给缓存时**：工具包这一次调用自己建一份只存 robots.txt 的缓存（`PageCache::robots_only`，不存网页）。多页接着抓时 robots.txt 只取一次；下一次调用再取。
  - **交给 Tavily 的网址也查**：robots.txt 明写不让的就不交，不换办法绕过。暂时取不到的照样交给 Tavily：本机连不上这个网站时 robots.txt 也取不到，这正是要用 Tavily 的时候。
  - **`via: auto`**：robots.txt 不让的不换 Tavily；暂时取不到的换。

## 跳转时临时收 cookie、同一主域名也跟（修 Nature）

- **同一网站**从「只差 `www.`」放宽到「同一个可注册域名」：按公共后缀表算（`psl`），`idp.nature.com` → `www.nature.com` 跟，`a.github.io` → `b.github.io` 不跟（`github.io` 本身是公共后缀）。https 降成 http 照旧不跟。
- **一次抓取里**网站设的 cookie（`Set-Cookie`）带给同一可注册域名的下一跳（`Domain`、`Path`、`Secure` 照规矩，只认名字和值），这次抓完就丢：不存、不进缓存、不带给别的网站。App 自己给的 Cookie 头照旧（跟到别的网站不带）。
- 改了已有行为：现在还没有 App 用 engine-web，写进 `CHANGELOG.md`。
- Phase 4：
  - `same_site` 用 `psl::domain_str` 比可注册域名（IP 要一样）。
  - cookie 照 RFC 6265 的简化做，不认 `SameSite`：
    - 写了 `Domain` 的要盖住设它的主机、不能是公共后缀；没写的只给那个主机。
    - `Path` 照 `Path` 和默认路径；`Secure` 的只给 https；`Max-Age<=0`、`Expires` 已经过了的删掉。
  - App 的 Cookie 头只给起点那个主机（只差 `www.`），网站设的拼在后面。
  - 现网核对：
    - Nature 文章页先跳 `idp.nature.com` 设 cookie 再跳回来，现在默认就能读到全文和 34 位作者。
    - 用户给的 DOI（App 放开 `follow_other_sites`）从 doi.org 一路跳到文章页（`tests/real.rs` 的 `real_nature_doi_reaches_the_article`）。
    - 模型给的 DOI 照旧停在 doi.org → nature.com 这一跳、交回新网址，新网址算出现过。

## 网页太薄时再要 Markdown（原计划「先要 Markdown」，Phase 4 照比的结果改）

- 原计划：认不出站点规则的网址，`Accept` 先要 Markdown（学 Peck）；Phase 4 逐页比，丢作者日期、文献信息的多就改。
- **比的结果**（2026-11-29，41 个网站，快照在 `local/pages/markdown/`，不进 Git）：
  - 14 个用 `Accept: text/markdown` 要时交 Markdown，多是文档站：Cloudflare 的博客和文档、Claude 文档、Vercel、Next.js、Stripe、GitHub Docs、Mintlify、Cursor、Hono、Docker。react.dev、Prisma 交的是 `text/plain` 的 Markdown。
  - **Markdown 版常常更全**：Stripe 5149 字对网页的 389 字，Mintlify 3406 字对 199 字，这两个网页要开 JavaScript。GitHub Docs 24712 字对 3038 字。
  - **但 YAML 头里只有标题、简介**：Cloudflare 博客那篇丢了发表日期和站名，文档站的站名大多丢了。用 Cloudflare「Markdown for Agents」的期刊，`citation_*` 的作者、DOI 也会丢。
  - 有的站不管怎么要都给 Markdown（Claude 文档、Cursor、Docker、react.dev），对它们没有差别。
- **定下的做法**（站主 2026-11-29 定）：照旧先要网页（`Accept` 和 v0.4 一样）。网页正文太薄（`needs_js`，或没读到正文）时再要一次 Markdown 版：
  - 网页写了同一网站的 Markdown 版网址（`<link rel="alternate" type="text/markdown">`，`Article::markdown_link`）就取它，不然同一个网址用 `Accept: text/markdown` 再要一次。
  - 拿到的是 Markdown（`Content-Type` 写了 markdown，或者取的是那个 Markdown 版网址）、字比网页多才换。
  - 标题、作者、日期、站名、语言、文献信息，Markdown 里没有的照网页补（脚本外壳的 `<head>` 里常有）。
  - `Article::markdown_source` 记从哪个网址取的；工具结果开头写「正文是网站给的 Markdown 版（网页本身要开 JavaScript 才有正文）」。
  - 有站点规则的、验证页、App 关了（`FetchOptions::markdown_rescue = false`）的不再要。
  - Markdown 版在缓存里和网页分开存（`FetchOptions::markdown`）。
  - `fetch_article` 和工具包都这样做；接着抓的下一页不做。顺序排在 Phase 5 的渲染前面：先试 Markdown，不行再渲染。
- 现网核对：Stripe（同一网址再要）、Mintlify（Markdown 版网址）都换成了全文；Cloudflare 博客那篇照旧读网页，留着日期和站名。只有太薄的页多发一次请求。
- **YAML 头**：网站给的、本机的 Markdown 都从 YAML 头里读日期和作者。
  - 日期认 `date`、`published`、`pubDate`、`publishDate`、`published_at`、`datePublished`；`last_updated` 这类更新日期不当发表日期。
  - 作者认 `author`、`authors`：一个字串、`[a, b]`，或下面一行一个 `- 名字`。
  - 正文照旧原样（YAML 头还在 `markdown` 里，分段跳过它）。

## 依赖

- `psl`（`^2.1.267`，MIT OR Apache-2.0）：公共后缀表编进库里，不用运行时下载；Phase 4 加了，登记在 `THIRD_PARTY.md`。
- robots.txt（`src/robots.rs`）、cookie（`src/cookies.rs`）自己写；SOCKS5 代理（`0009`）从 Peck 搬（Phase 5）。

## 没选的

- 出现过的网址按前缀或同一网站算：模型可以在出现过的网站下面拼路径带资料出去。
- robots.txt 用户发起的也守：用户自己贴的网址就是要读，挡了没道理（Claude Code 也只管模型自己找的）。
- 用 `texting_robots` 这类库：规矩不多，自己写的好测、好控制取不到时的说法。
- 照原计划先要 Markdown：文档站一次就有全文，但网站给了 Markdown 时网页 `<head>` 里的日期、站名、文献信息就没了，Pith 读文献页最在意这些（比的结果见上）。
- 默认不要 Markdown、App 能开：最省事，但 Stripe、Mintlify 这类要等渲染或 Tavily 才有全文。
